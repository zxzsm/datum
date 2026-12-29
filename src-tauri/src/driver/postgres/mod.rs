use std::future::Future;

mod alter;
mod codec;
mod conn;
mod export;
mod lexer;
mod meta;
mod query;
mod sql;
mod table;

use crate::dto::{
    AlterCaps, AlterReq, AlterResult, ApplyEditsReq, Badge, Capabilities, ColumnInfo,
    CreateDatabaseSpec, CreateTableSpec, DdlDescriptor, DriverDescriptor, EditResult,
    EditorDescriptor, ExportCaps, ExportReq, InsertScriptReq, OptionField, QueryCaps, SelectOption,
    StmtMode, StmtResult, StmtSpan, StmtVerdict, TableCaps, TableExportOpen, TableMeta, TableRows,
    TableRowsReq, TableValues, TableValuesReq, TransactionCaps, TypeSpec,
};
use crate::error::AppError;
use conn::PgOptions;
pub(crate) use conn::PgSession;
pub(crate) use export::PgExportJob;
use super::{
    CancelHandle, Canceller, Driver, ExportHandle, ExportJob, Session, SessionHandle,
};

/// PostgreSQL 驱动句柄（零状态）
#[derive(Clone)]
pub(crate) struct PgDriver;

const KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "NULL", "IS", "IN", "EXISTS",
    "BETWEEN", "LIKE", "ILIKE", "GROUP", "BY", "ORDER", "LIMIT", "OFFSET", "AS", "JOIN",
    "LEFT", "RIGHT", "INNER", "OUTER", "FULL", "CROSS", "LATERAL", "ON", "USING",
    "UNION", "ALL", "DISTINCT", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
    "CREATE", "TABLE", "ALTER", "DROP", "INDEX", "VIEW", "SCHEMA", "SEQUENCE", "PRIMARY",
    "KEY", "FOREIGN", "REFERENCES", "DEFAULT", "CONSTRAINT", "EXPLAIN", "ANALYZE", "VERBOSE",
    "INTERVAL", "CASE", "WHEN", "THEN", "ELSE", "END", "ASC", "DESC", "NULLS", "FIRST",
    "LAST", "HAVING", "WITH", "RECURSIVE", "RETURNING", "TRUNCATE", "CASCADE", "IF",
    "BEGIN", "COMMIT", "ROLLBACK", "CONFLICT", "DO", "NOTHING", "ONLY", "FETCH", "NEXT",
    "ROWS", "ONLY", "ARRAY", "CAST", "TRUE", "FALSE", "GRANT", "REVOKE", "FUNCTION",
    "TRIGGER", "TYPE", "DOMAIN", "EXTENSION", "VACUUM", "REFRESH", "MATERIALIZED",
];

const FUNCTIONS: &[&str] = &[
    "COUNT", "SUM", "AVG", "MIN", "MAX", "COALESCE", "NULLIF", "GREATEST", "LEAST",
    "NOW", "CURRENT_TIMESTAMP", "CURRENT_DATE", "CURRENT_TIME", "DATE_TRUNC", "EXTRACT",
    "TO_CHAR", "TO_DATE", "TO_TIMESTAMP", "LOWER", "UPPER", "LENGTH", "CHAR_LENGTH",
    "SUBSTRING", "TRIM", "CONCAT", "REPLACE", "ROUND", "CEIL", "FLOOR", "ABS", "CAST",
    "PG_SIZE_PRETTY", "PG_TOTAL_RELATION_SIZE", "PG_RELATION_SIZE", "PG_TABLE_SIZE",
    "ARRAY_AGG", "STRING_AGG", "JSON_AGG", "JSONB_AGG", "JSONB_BUILD_OBJECT",
    "GENERATE_SERIES", "ROW_NUMBER", "RANK", "DENSE_RANK", "LAG", "LEAD", "REGEXP_REPLACE",
];

fn opt_field(
    key: &str,
    label: &str,
    field_type: &str,
    required: bool,
    default: Option<serde_json::Value>,
) -> OptionField {
    OptionField {
        key: key.to_string(),
        label: label.to_string(),
        field_type: field_type.to_string(),
        required,
        default,
        placeholder: None,
        options: None,
        clear_on_copy: None,
    }
}

fn type_spec(name: &str, params: &str, placeholder: Option<&str>, auto_increment: bool) -> TypeSpec {
    TypeSpec {
        name: name.to_string(),
        params: params.to_string(),
        placeholder: placeholder.map(str::to_string),
        auto_increment,
    }
}

/// PostgreSQL 驱动描述符（契约见 architecture-plan §2.2 与 §5 Phase 2）
pub(crate) fn descriptor() -> DriverDescriptor {
    use serde_json::json;
    let mut ssl_mode = opt_field("sslMode", "SSL 模式", "select", true, Some(json!("prefer")));
    ssl_mode.options = Some(
        ["disable", "prefer", "require", "verify-ca", "verify-full"]
            .iter()
            .map(|v| SelectOption {
                value: v.to_string(),
                label: v.to_string(),
            })
            .collect(),
    );
    let connection_fields = vec![
        opt_field("host", "主机", "text", true, Some(json!("localhost"))),
        opt_field("port", "端口", "number", true, Some(json!(5432))),
        opt_field("user", "用户", "text", true, None),
        opt_field("password", "密码", "password", false, Some(json!(""))),
        opt_field("database", "数据库", "text", true, None),
        ssl_mode,
    ];

    let types = vec![
        type_spec("SMALLINT", "none", None, true),
        type_spec("INTEGER", "none", None, true),
        type_spec("BIGINT", "none", None, true),
        type_spec("BOOLEAN", "none", None, false),
        type_spec("TEXT", "none", None, false),
        type_spec("VARCHAR", "required", Some("如 100"), false),
        type_spec("CHAR", "optional", Some("如 10"), false),
        type_spec("NUMERIC", "optional", Some("如 10,2"), false),
        type_spec("REAL", "none", None, false),
        type_spec("DOUBLE PRECISION", "none", None, false),
        type_spec("DATE", "none", None, false),
        type_spec("TIME", "optional", Some("如 6"), false),
        type_spec("TIMESTAMP", "optional", Some("如 6"), false),
        type_spec("TIMESTAMPTZ", "optional", Some("如 6"), false),
        type_spec("UUID", "none", None, false),
        type_spec("JSON", "none", None, false),
        type_spec("JSONB", "none", None, false),
        type_spec("BYTEA", "none", None, false),
    ];

    DriverDescriptor {
        id: "postgres".to_string(),
        label: "PostgreSQL".to_string(),
        badge: Badge {
            text: "Pg".to_string(),
            color: "#336791".to_string(),
        },
        default_name: "PostgreSQL@localhost".to_string(),
        url_prefix: None,
        namespace_label: "Schema".to_string(),
        connection_fields,
        capabilities: Capabilities {
            query: QueryCaps {
                cancel: "serverSide".to_string(),
                readonly: "serverTx".to_string(),
                explain: true,
            },
            transaction: TransactionCaps { manual: true },
            table: TableCaps {
                edit: true,
                values_filter: true,
                show_create: false,
            },
            alter: AlterCaps {
                table: true,
                create_database: true,
                create_table: true,
                add: true,
                drop: true,
                rename: true,
                change_type: true,
                change_nullable: true,
                change_default: true,
            },
            export: ExportCaps {
                full_table: true,
                sql_insert: true,
            },
        },
        ddl: DdlDescriptor {
            types,
            // PostgreSQL 的 CREATE SCHEMA 没有字符集/排序规则属性，不暴露这些字段
            database_fields: vec![],
        },
        editor: EditorDescriptor {
            keywords: KEYWORDS.iter().map(|s| s.to_string()).collect(),
            functions: FUNCTIONS.iter().map(|s| s.to_string()).collect(),
            identifier_quote: "\"".to_string(),
        },
    }
}

/// 契约 v2 normalize_options（错误统一带 postgres 标识，不回显密码）
pub(crate) fn normalize_options(raw: &serde_json::Value) -> Result<serde_json::Value, AppError> {
    PgOptions::normalize(raw)
}

/// 驱动引用标识符：每段双引号双写后以 `.` 连接；空 parts 或空段（含纯空白）→ InvalidInput。仅用于展示/复制。
pub(crate) fn quote_identifier(parts: &[String]) -> Result<String, AppError> {
    if parts.is_empty() {
        return Err(AppError::invalid("标识符不能为空"));
    }
    let mut out: Vec<String> = Vec::with_capacity(parts.len());
    for p in parts {
        if p.trim().is_empty() {
            return Err(AppError::invalid("标识符段不能为空"));
        }
        out.push(sql::esc_id(p));
    }
    Ok(out.join("."))
}

impl Driver for PgDriver {
    fn descriptor(&self) -> DriverDescriptor {
        descriptor()
    }

    fn normalize_options(&self, raw: &serde_json::Value) -> Result<serde_json::Value, AppError> {
        normalize_options(raw)
    }

    fn keyword(&self, stmt: &str) -> String {
        lexer::first_keyword(stmt)
    }

    fn quote_identifier(&self, parts: &[String]) -> Result<String, AppError> {
        quote_identifier(parts)
    }

    fn encode_sql_insert(&self, req: &InsertScriptReq) -> Result<String, AppError> {
        export::encode_sql_insert(req)
    }

    fn connect(
        &self,
        options: &serde_json::Value,
        _binding: Option<&str>,
    ) -> impl Future<Output = Result<SessionHandle, AppError>> + Send {
        // PostgreSQL：一个数据源绑定一个 database，db 参数表示 schema；binding 不参与建连
        let opts = PgOptions::from_json(options);
        async move {
            let opts = opts?;
            Ok(SessionHandle::Postgres(PgSession::new(opts)))
        }
    }

    fn split_script(&self, sql: &str) -> Result<Vec<StmtSpan>, AppError> {
        Ok(lexer::split_stmts(sql))
    }

    fn check_stmt(&self, stmt: &str, mode: StmtMode) -> StmtVerdict {
        lexer::check_stmt_mode(stmt, mode)
    }
}

impl Session for PgSession {
    async fn conn_token(&self) -> Result<String, AppError> {
        let pool = self.pool().await?;
        Ok(query::conn_id(&pool).await?.to_string())
    }

    async fn ping(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::ping(&pool).await
    }

    async fn close(&self) {
        PgSession::shutdown(self).await
    }

    async fn list_namespaces(&self) -> Result<Vec<String>, AppError> {
        let pool = self.pool().await?;
        meta::list_namespaces(&pool).await
    }

    async fn list_tables(&self, ns: &str) -> Result<Vec<String>, AppError> {
        let pool = self.pool().await?;
        meta::list_tables(&pool, ns).await
    }

    async fn list_columns(&self, ns: &str, table: &str) -> Result<Vec<ColumnInfo>, AppError> {
        let pool = self.pool().await?;
        meta::list_columns(&pool, ns, table).await
    }

    async fn table_meta(&self, ns: &str, table: &str) -> Result<TableMeta, AppError> {
        let pool = self.pool().await?;
        meta::read_table_meta(&pool, ns, table).await
    }

    async fn table_ddl(&self, _ns: &str, _table: &str) -> Result<String, AppError> {
        // 首版不声明 table.showCreate（catalog 拼接 DDL 属独立工作量），直接调用也返回 Unsupported
        Err(AppError::unsupported("PostgreSQL", "查看建表语句"))
    }

    async fn exec(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        let pool = self.pool().await?;
        query::exec(&pool, stmt, row_cap).await
    }

    async fn explain(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        // 单条/ANALYZE 校验在驱动词法内完成（纯函数），非法输入不建连、不执行
        let prefixed = lexer::explain_sql(stmt).map_err(AppError::invalid)?;
        let pool = self.pool().await?;
        query::exec(&pool, &prefixed, row_cap).await
    }

    async fn begin_manual(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::begin_manual(&pool).await
    }

    async fn begin_readonly(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::begin_readonly(&pool).await
    }

    async fn commit(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::commit(&pool).await
    }

    async fn rollback(&self) -> Result<(), AppError> {
        // 清理路径：尚未建连时为空操作，不因回滚而重试建连
        match self.existing_pool() {
            Some(pool) => query::rollback(&pool).await,
            None => Ok(()),
        }
    }

    async fn begin_snapshot(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::begin_snapshot(&pool).await
    }

    async fn canceller(&self) -> Result<CancelHandle, AppError> {
        let pool = self.pool().await?;
        let backend_pid = query::conn_id(&pool).await?;
        Ok(CancelHandle::Postgres(PgCanceller {
            opts: self.opts().clone(),
            backend_pid,
        }))
    }

    async fn table_rows(&self, req: &TableRowsReq) -> Result<TableRows, AppError> {
        table::table_rows(self, req).await
    }

    async fn table_values(&self, req: &TableValuesReq) -> Result<TableValues, AppError> {
        table::table_values(self, req).await
    }

    async fn apply_edits(&self, req: &ApplyEditsReq) -> Result<EditResult, AppError> {
        table::apply_edits(self, req).await
    }

    async fn alter(&self, req: &AlterReq) -> Result<AlterResult, AppError> {
        alter::alter(self, req).await
    }

    async fn create_database(
        &self,
        spec: &CreateDatabaseSpec,
        dry_run: bool,
    ) -> Result<AlterResult, AppError> {
        alter::create_database(self, spec, dry_run).await
    }

    async fn create_table(
        &self,
        spec: &CreateTableSpec,
        dry_run: bool,
    ) -> Result<AlterResult, AppError> {
        alter::create_table(self, spec, dry_run).await
    }

    async fn export_start(
        self,
        req: &ExportReq,
    ) -> Result<(TableExportOpen, ExportHandle), AppError> {
        export::open(&self, req).await
    }
}

/// 取消句柄：持有建立取消连接所需的 options（含密码，仅在内存）与目标后端 backend pid；
/// 通过独立连接执行 `SELECT pg_cancel_backend($1)`。
#[derive(Clone)]
pub(crate) struct PgCanceller {
    opts: PgOptions,
    backend_pid: i32,
}

impl Canceller for PgCanceller {
    async fn cancel(&self) -> Result<(), AppError> {
        let pool = conn::connect_pinned(&self.opts).await?;
        let r = sqlx::query_scalar::<_, bool>("SELECT pg_cancel_backend($1)")
            .bind(self.backend_pid)
            .fetch_one(&pool)
            .await;
        pool.close().await;
        match r {
            // false 表示目标后端已结束（查询刚好跑完），对用户等同已停止
            Ok(_) => Ok(()),
            Err(e) => {
                let msg = e.to_string();
                let low = msg.to_ascii_lowercase();
                // 查询在取消信号发出前刚好结束：后端已不存在，对用户同样等同已停止
                if low.contains("does not exist") || low.contains("not a postgresql backend") || low.contains("no such process") {
                    Ok(())
                } else {
                    Err(AppError::driver(msg))
                }
            }
        }
    }
}

#[allow(dead_code)]
fn _assert_export_job<T: ExportJob>() {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Driver;
    use serde_json::json;
    use std::collections::HashSet;

    #[test]
    fn descriptor_matches_contract_shape() {
        let d = descriptor();
        assert_eq!(d.id, "postgres");
        assert_eq!(d.label, "PostgreSQL");
        assert_eq!(d.badge, Badge { text: "Pg".into(), color: "#336791".into() });
        assert_eq!(d.badge.text.chars().count(), 2);
        assert_eq!(d.badge.color.len(), 7);
        assert!(d.badge.color.starts_with('#'));
        assert!(d.badge.color[1..].chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(d.default_name, "PostgreSQL@localhost");
        assert!(d.url_prefix.is_none());
        assert_eq!(d.namespace_label, "Schema");

        let v = serde_json::to_value(&d).unwrap();
        let keys: HashSet<&str> = v.as_object().unwrap().keys().map(|s| s.as_str()).collect();
        let want: HashSet<&str> = [
            "id", "label", "badge", "defaultName", "urlPrefix", "namespaceLabel",
            "connectionFields", "capabilities", "ddl", "editor",
        ]
        .into_iter()
        .collect();
        assert_eq!(keys, want);
        assert_eq!(v["badge"], json!({"text":"Pg","color":"#336791"}));
        assert_eq!(v["defaultName"], "PostgreSQL@localhost");
        assert_eq!(v["urlPrefix"], serde_json::Value::Null);
        assert_eq!(v["namespaceLabel"], "Schema");
        assert_eq!(PgDriver.descriptor(), d);
    }

    #[test]
    fn connection_fields_match_phase2_contract() {
        let d = descriptor();
        let keys: Vec<&str> = d.connection_fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, vec!["host", "port", "user", "password", "database", "sslMode"]);
        let mut seen = HashSet::new();
        for f in &d.connection_fields {
            assert!(seen.insert(f.key.clone()), "duplicate key {}", f.key);
            assert!(["text", "password", "number", "select", "namespaces"].contains(&f.field_type.as_str()));
            let fv = serde_json::to_value(f).unwrap();
            for k in fv.as_object().unwrap().keys() {
                assert!(["key", "label", "type", "required", "default", "placeholder", "options", "clearOnCopy"].contains(&k.as_str()), "unexpected field {k}");
            }
        }
        let by_key = |k: &str| d.connection_fields.iter().find(|f| f.key == k).unwrap();
        assert_eq!((by_key("host").field_type.as_str(), by_key("host").required, by_key("host").default.clone()), ("text", true, Some(json!("localhost"))));
        assert_eq!((by_key("port").field_type.as_str(), by_key("port").required, by_key("port").default.clone()), ("number", true, Some(json!(5432))));
        assert_eq!((by_key("user").field_type.as_str(), by_key("user").required, by_key("user").default.clone()), ("text", true, None));
        assert_eq!((by_key("password").field_type.as_str(), by_key("password").required, by_key("password").default.clone()), ("password", false, Some(json!(""))));
        assert_eq!((by_key("database").field_type.as_str(), by_key("database").required, by_key("database").default.clone()), ("text", true, None));
        let ssl = by_key("sslMode");
        assert_eq!((ssl.field_type.as_str(), ssl.required, ssl.default.clone()), ("select", true, Some(json!("prefer"))));
        let opts = ssl.options.as_ref().unwrap();
        assert_eq!(opts.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), vec!["disable", "prefer", "require", "verify-ca", "verify-full"]);
        assert_eq!(d.connection_fields.iter().filter(|f| f.field_type == "namespaces").count(), 0);
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["connectionFields"][0], json!({"key":"host","label":"主机","type":"text","required":true,"default":"localhost"}));
        assert_eq!(v["connectionFields"][1], json!({"key":"port","label":"端口","type":"number","required":true,"default":5432}));
        assert_eq!(v["connectionFields"][2], json!({"key":"user","label":"用户","type":"text","required":true}));
        assert_eq!(v["connectionFields"][3], json!({"key":"password","label":"密码","type":"password","required":false,"default":""}));
        assert_eq!(v["connectionFields"][4], json!({"key":"database","label":"数据库","type":"text","required":true}));
        assert_eq!(v["connectionFields"][5]["default"], json!("prefer"));
        assert_eq!(v["connectionFields"][5]["options"].as_array().unwrap().len(), 5);
        // 默认 options + 必填 user/database 必须通过 normalize_options
        let norm = PgDriver
            .normalize_options(&json!({"host":"localhost","port":5432,"user":"pgadmin","password":"","database":"postgres","sslMode":"prefer"}))
            .unwrap();
        assert_eq!(norm, json!({"host":"localhost","port":5432,"user":"pgadmin","password":"","database":"postgres","sslMode":"prefer"}));
        assert_eq!(normalize_options(&json!({"user":"u","database":"d"})).unwrap(), json!({"host":"localhost","port":5432,"user":"u","password":"","database":"d","sslMode":"prefer"}));
    }

    #[test]
    fn capabilities_reflect_implemented_subset_honestly() {
        let d = descriptor();
        let v = serde_json::to_value(&d.capabilities).unwrap();
        assert_eq!(
            v,
            json!({
                "query": {"cancel":"serverSide","readonly":"serverTx","explain":true},
                "transaction": {"manual":true},
                "table": {"edit":true,"valuesFilter":true,"showCreate":false},
                "alter": {"table":true,"createDatabase":true,"createTable":true,"add":true,"drop":true,"rename":true,"changeType":true,"changeNullable":true,"changeDefault":true},
                "export": {"fullTable":true,"sqlInsert":true}
            })
        );
        assert_eq!(d.capabilities.table.show_create, false);
        assert!(d.capabilities.query.cancel == "serverSide");
        assert!(d.capabilities.query.readonly == "serverTx");
        assert!(v["alter"].get("showCreate").is_none());
        assert!(v["export"].get("snapshot").is_none());
    }

    #[test]
    fn ddl_and_editor_descriptor_are_pg_specific() {
        let d = descriptor();
        let names: Vec<&str> = d.ddl.types.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "SMALLINT", "INTEGER", "BIGINT", "BOOLEAN", "TEXT", "VARCHAR", "CHAR",
                "NUMERIC", "REAL", "DOUBLE PRECISION", "DATE", "TIME", "TIMESTAMP",
                "TIMESTAMPTZ", "UUID", "JSON", "JSONB", "BYTEA",
            ]
        );
        assert!(d.ddl.database_fields.is_empty());
        let mut seen = HashSet::new();
        for t in &d.ddl.types {
            assert!(seen.insert(t.name.as_str()));
            assert!(["none", "optional", "required"].contains(&t.params.as_str()));
            match t.name.as_str() {
                "SMALLINT" | "INTEGER" | "BIGINT" => assert!(t.auto_increment),
                "VARCHAR" => {
                    assert_eq!(t.params, "required");
                    assert_eq!(t.placeholder.as_deref(), Some("如 100"));
                    assert!(!t.auto_increment);
                }
                _ => assert!(!t.auto_increment, "{}", t.name),
            }
            // 每个 descriptor 类型都必须能通过驱动类型白名单（自增开关不参与类型串）
            let assembled = sql::assemble_pg_type(&t.name, if t.params == "none" { None } else { Some("10") });
            if t.name == "NUMERIC" {
                assert!(assembled.is_err() || assembled.unwrap().starts_with("numeric"));
            } else {
                assert!(assembled.is_ok(), "{}: {:?}", t.name, assembled);
            }
        }
        assert_eq!(d.editor.identifier_quote, "\"");
        assert!(d.editor.keywords.contains(&"RETURNING".to_string()));
        assert!(d.editor.keywords.contains(&"ILIKE".to_string()));
        assert!(d.editor.functions.contains(&"DATE_TRUNC".to_string()));
        assert!(d.editor.functions.contains(&"JSONB_AGG".to_string()));
        let ev = serde_json::to_value(&d.editor).unwrap();
        assert_eq!(ev["identifierQuote"], "\"");
        assert_eq!(d.editor.keywords.len(), KEYWORDS.len());
        assert_eq!(d.editor.functions.len(), FUNCTIONS.len());
    }

    #[test]
    fn quote_identifier_quotes_each_part_and_rejects_empty() {
        assert_eq!(quote_identifier(&["public".into(), "users".into()]).unwrap(), "\"public\".\"users\"");
        assert_eq!(quote_identifier(&["a\"b".into()]).unwrap(), "\"a\"\"b\"");
        assert!(matches!(quote_identifier(&[]), Err(AppError::InvalidInput(_))));
        assert!(matches!(quote_identifier(&["  ".into()]), Err(AppError::InvalidInput(_))));
        assert_eq!(PgDriver.quote_identifier(&["x".into()]).unwrap(), "\"x\"");
    }

    #[test]
    fn driver_pure_functions_route_to_pg_lexer_and_encoder() {
        let spans = PgDriver.split_script("SELECT 1; SELECT 2;").unwrap();
        assert_eq!(spans.len(), 2);
        assert_eq!(PgDriver.keyword(" -- c\n select 1"), "SELECT");
        assert_eq!(PgDriver.check_stmt("DELETE FROM t", StmtMode::ReadOnly), StmtVerdict::Deny(crate::dto::DenyReason::ReadOnly));
        assert_eq!(PgDriver.check_stmt("SELECT 1", StmtMode::ReadOnly), StmtVerdict::Allow);
        assert_eq!(PgDriver.check_stmt("DROP TABLE t", StmtMode::Tx), StmtVerdict::Deny(crate::dto::DenyReason::TxBlocked));
        let req: InsertScriptReq = serde_json::from_str(
            r#"{"target":{"db":"public","table":"t"},"columns":[{"name":"a","kind":"text"}],"rows":[["x"]]}"#,
        )
        .unwrap();
        assert_eq!(PgDriver.encode_sql_insert(&req).unwrap(), "INSERT INTO \"public\".\"t\" (\"a\") VALUES ('x');\n");
    }
}
