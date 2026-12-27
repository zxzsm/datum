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
use conn::MySqlOptions;
pub(crate) use conn::MySqlSession;
pub(crate) use export::MySqlExportJob;
use super::{
    CancelHandle, Canceller, Driver, ExportHandle, ExportJob, Session, SessionHandle,
};

/// MySQL 驱动句柄（零状态）
#[derive(Clone)]
pub(crate) struct MySqlDriver;

const KEYWORDS: [&str; 71] = [
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "NULL", "IS", "IN", "EXISTS",
    "BETWEEN", "LIKE", "ILIKE", "GROUP", "BY", "ORDER", "LIMIT", "OFFSET", "AS", "JOIN",
    "LEFT", "RIGHT", "INNER", "OUTER", "FULL", "ON", "USING", "UNION", "ALL", "DISTINCT",
    "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE", "TABLE", "ALTER", "DROP",
    "INDEX", "VIEW", "SCHEMA", "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "DEFAULT", "CONSTRAINT",
    "EXPLAIN", "ANALYZE", "BUFFERS", "VERBOSE", "INTERVAL", "CASE", "WHEN", "THEN", "ELSE", "END",
    "ASC", "DESC", "HAVING", "WITH", "RECURSIVE", "RETURNING", "TRUNCATE", "CASCADE", "IF", "BEGIN",
    "COMMIT", "ROLLBACK",
];

const FUNCTIONS: [&str; 18] = [
    "COUNT", "SUM", "AVG", "MIN", "MAX", "COALESCE", "DATE_TRUNC", "NOW", "LOWER", "UPPER",
    "LENGTH", "ROUND", "CAST", "PG_SIZE_PRETTY", "PG_TOTAL_RELATION_SIZE", "PG_RELATION_SIZE",
    "SUBSTRING", "CONCAT",
];

fn opt_field(
    key: &str,
    label: &str,
    field_type: &str,
    required: bool,
    default: serde_json::Value,
) -> OptionField {
    OptionField {
        key: key.to_string(),
        label: label.to_string(),
        field_type: field_type.to_string(),
        required,
        default: Some(default),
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

/// MySQL 驱动描述符（唯一契约见 architecture-plan §2.2）
pub(crate) fn descriptor() -> DriverDescriptor {
    use serde_json::json;
    let mut default_db = opt_field("defaultDb", "默认数据库", "namespaces", false, json!(""));
    default_db.placeholder = Some("先「测试连接」加载服务器数据库".to_string());
    default_db.clear_on_copy = Some(true);
    let connection_fields = vec![
        opt_field("host", "主机", "text", true, json!("localhost")),
        opt_field("port", "端口", "number", true, json!(3306)),
        opt_field("user", "用户", "text", true, json!("root")),
        opt_field("password", "密码", "password", false, json!("")),
        default_db,
    ];

    let mut types: Vec<TypeSpec> = Vec::with_capacity(21);
    for name in ["INT", "BIGINT", "TINYINT", "SMALLINT", "MEDIUMINT"] {
        types.push(type_spec(name, "optional", None, true));
    }
    for name in [
        "INT UNSIGNED",
        "BIGINT UNSIGNED",
        "TINYINT UNSIGNED",
        "SMALLINT UNSIGNED",
        "MEDIUMINT UNSIGNED",
    ] {
        types.push(type_spec(name, "optional", None, true));
    }
    types.push(type_spec("VARCHAR", "required", Some("如 100"), false));
    types.push(type_spec("CHAR", "optional", Some("如 100"), false));
    types.push(type_spec("TEXT", "none", None, false));
    types.push(type_spec("DATETIME", "optional", None, false));
    types.push(type_spec("TIMESTAMP", "optional", None, false));
    types.push(type_spec("DATE", "none", None, false));
    types.push(type_spec("DECIMAL", "optional", Some("如 10,2"), false));
    types.push(type_spec("DECIMAL UNSIGNED", "optional", Some("如 10,2"), false));
    types.push(type_spec("FLOAT UNSIGNED", "optional", None, false));
    types.push(type_spec("DOUBLE UNSIGNED", "optional", None, false));
    types.push(type_spec("JSON", "none", None, false));

    let mut charset = opt_field("charset", "字符集", "select", false, json!("utf8mb4"));
    charset.options = Some(
        ["utf8mb4", "utf8", "latin1"]
            .iter()
            .map(|v| SelectOption {
                value: v.to_string(),
                label: v.to_string(),
            })
            .collect(),
    );
    let mut collation = opt_field("collation", "排序规则", "text", false, json!(""));
    collation.placeholder = Some("留空使用数据库默认，如 utf8mb4_general_ci".to_string());

    DriverDescriptor {
        id: "mysql".to_string(),
        label: "MySQL".to_string(),
        badge: Badge {
            text: "My".to_string(),
            color: "#0e739a".to_string(),
        },
        default_name: "MySQL@localhost".to_string(),
        url_prefix: Some("jdbc:mysql://".to_string()),
        namespace_label: "数据库".to_string(),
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
                show_create: true,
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
            database_fields: vec![charset, collation],
        },
        editor: EditorDescriptor {
            keywords: KEYWORDS.iter().map(|s| s.to_string()).collect(),
            functions: FUNCTIONS.iter().map(|s| s.to_string()).collect(),
            identifier_quote: "`".to_string(),
        },
    }
}

/// 契约 v2 normalize_options（委托给 options 解析/补默认值）
pub(crate) fn normalize_options(raw: &serde_json::Value) -> Result<serde_json::Value, AppError> {
    conn::MySqlOptions::normalize(raw)
}

/// 驱动引用标识符：每段反引号双写后以 `.` 连接；空 parts 或空段（含纯空白）→ InvalidInput。仅用于展示/复制。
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

impl Driver for MySqlDriver {
    fn descriptor(&self) -> DriverDescriptor {
        descriptor()
    }

    fn normalize_options(&self, raw: &serde_json::Value) -> Result<serde_json::Value, AppError> {
        normalize_options(raw)
    }

    fn keyword(&self, stmt: &str) -> String {
        lexer::first_keyword(stmt).unwrap_or_default()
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
        binding: Option<&str>,
    ) -> impl Future<Output = Result<SessionHandle, AppError>> + Send {
        let opts = MySqlOptions::from_json(options);
        let binding = binding.map(str::to_string);
        async move {
            let opts = opts?;
            Ok(SessionHandle::MySql(MySqlSession::new(
                opts,
                binding.as_deref(),
            )))
        }
    }

    fn split_script(&self, sql: &str) -> Result<Vec<StmtSpan>, AppError> {
        Ok(lexer::split_stmts(sql))
    }

    fn check_stmt(&self, stmt: &str, mode: StmtMode) -> StmtVerdict {
        lexer::check_stmt_mode(stmt, mode)
    }
}

impl Session for MySqlSession {
    async fn conn_token(&self) -> Result<String, AppError> {
        let pool = self.pool().await?;
        Ok(query::conn_id(&pool).await?.to_string())
    }

    async fn ping(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::ping(&pool).await
    }

    async fn close(&self) {
        MySqlSession::shutdown(self).await
    }

    async fn list_namespaces(&self) -> Result<Vec<String>, AppError> {
        let pool = self.pool().await?;
        meta::list_databases(&pool).await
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

    async fn table_ddl(&self, ns: &str, table: &str) -> Result<String, AppError> {
        if !sql::ident_ok(ns) || !sql::ident_ok(table) {
            return Err(AppError::invalid(
                "非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64",
            ));
        }
        let pool = self.pool().await?;
        meta::table_ddl(&pool, ns, table).await
    }

    async fn exec(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        let pool = self.pool().await?;
        query::exec(&pool, stmt, row_cap).await
    }

    async fn explain(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        // 输入单条校验在驱动词法内完成（纯函数），非法输入不建连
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
        let conn_id = query::conn_id(&pool).await?;
        let mut opts = self.opts().clone();
        // 取消连接与既有实现一致：不选默认库（凭据只留在内存）
        opts.default_db.clear();
        Ok(CancelHandle::MySql(MySqlCanceller { opts, conn_id }))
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

/// 取消句柄：持有建立取消连接所需的 options（含密码，仅在内存）与目标连接 id
#[derive(Clone)]
pub(crate) struct MySqlCanceller {
    opts: MySqlOptions,
    conn_id: u64,
}

impl Canceller for MySqlCanceller {
    async fn cancel(&self) -> Result<(), AppError> {
        let pool = conn::connect_pinned(&self.opts, None).await?;
        let r = sqlx::query(&format!("KILL QUERY {}", self.conn_id))
            .execute(&pool)
            .await;
        pool.close().await;
        match r {
            Ok(_) => Ok(()),
            Err(e) => {
                let msg = e.to_string();
                // 1094 = 线程已结束（查询刚好跑完），对用户来说等同已停止
                if msg.contains("1094") {
                    Ok(())
                } else {
                    Err(AppError::driver(msg))
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn test_cancel_handle() -> CancelHandle {
    CancelHandle::MySql(MySqlCanceller {
        opts: MySqlOptions {
            host: "localhost".to_string(),
            port: 3306,
            user: "root".to_string(),
            password: String::new(),
            default_db: String::new(),
        },
        conn_id: 1,
    })
}

// 让 ExportJob 的 trait 方法在转发处可用（编译期断言实现关系）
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
        assert_eq!(d.id, "mysql");
        assert_eq!(d.label, "MySQL");
        assert_eq!(d.badge, Badge { text: "My".into(), color: "#0e739a".into() });
        assert_eq!(d.badge.text.chars().count(), 2);
        assert_eq!(d.badge.color.len(), 7);
        assert!(d.badge.color.starts_with('#'));
        assert!(d.badge.color[1..].chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(d.default_name, "MySQL@localhost");
        assert_eq!(d.url_prefix.as_deref(), Some("jdbc:mysql://"));
        assert_eq!(d.namespace_label, "数据库");

        let v = serde_json::to_value(&d).unwrap();
        let keys: HashSet<&str> = v.as_object().unwrap().keys().map(|s| s.as_str()).collect();
        let want: HashSet<&str> = [
            "id", "label", "badge", "defaultName", "urlPrefix", "namespaceLabel",
            "connectionFields", "capabilities", "ddl", "editor",
        ]
        .into_iter()
        .collect();
        assert_eq!(keys, want);
        assert_eq!(v["badge"], json!({"text":"My","color":"#0e739a"}));
        assert_eq!(v["defaultName"], "MySQL@localhost");
        assert_eq!(v["urlPrefix"], "jdbc:mysql://");
        assert_eq!(v["namespaceLabel"], "数据库");
    }

    #[test]
    fn descriptor_connection_fields_are_unique_and_defaults_normalize() {
        let d = descriptor();
        let keys: Vec<&str> = d.connection_fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, vec!["host", "port", "user", "password", "defaultDb"]);
        let mut seen = HashSet::new();
        for f in &d.connection_fields {
            assert!(seen.insert(f.key.clone()), "duplicate key {}", f.key);
            assert!(
                ["text", "password", "number", "select", "namespaces"].contains(&f.field_type.as_str()),
                "{}",
                f.field_type
            );
            // 只允许契约字段：不出现已砍掉的 help/min/max/input 等
            let fv = serde_json::to_value(f).unwrap();
            for k in fv.as_object().unwrap().keys() {
                assert!(
                    ["key", "label", "type", "required", "default", "placeholder", "options", "clearOnCopy"]
                        .contains(&k.as_str()),
                    "unexpected field {k}"
                );
            }
        }
        assert_eq!(
            d.connection_fields.iter().filter(|f| f.field_type == "namespaces").count(),
            1
        );
        let by_key = |k: &str| d.connection_fields.iter().find(|f| f.key == k).unwrap();
        assert_eq!((by_key("host").label.as_str(), by_key("host").field_type.as_str(), by_key("host").required), ("主机", "text", true));
        assert_eq!(by_key("host").default, Some(json!("localhost")));
        assert_eq!((by_key("port").label.as_str(), by_key("port").field_type.as_str(), by_key("port").required), ("端口", "number", true));
        assert_eq!(by_key("port").default, Some(json!(3306)));
        assert_eq!((by_key("user").label.as_str(), by_key("user").field_type.as_str(), by_key("user").required), ("用户", "text", true));
        assert_eq!(by_key("user").default, Some(json!("root")));
        assert_eq!((by_key("password").label.as_str(), by_key("password").field_type.as_str(), by_key("password").required), ("密码", "password", false));
        assert_eq!(by_key("password").default, Some(json!("")));
        let db = by_key("defaultDb");
        assert_eq!((db.label.as_str(), db.field_type.as_str(), db.required), ("默认数据库", "namespaces", false));
        assert_eq!(db.default, Some(json!("")));
        assert_eq!(db.placeholder.as_deref(), Some("先「测试连接」加载服务器数据库"));
        assert_eq!(db.clear_on_copy, Some(true));

        let v = serde_json::to_value(&d).unwrap();
        let fields = v["connectionFields"].as_array().unwrap();
        assert_eq!(fields[0], json!({"key":"host","label":"主机","type":"text","required":true,"default":"localhost"}));
        assert_eq!(fields[1], json!({"key":"port","label":"端口","type":"number","required":true,"default":3306}));
        assert_eq!(fields[4], json!({"key":"defaultDb","label":"默认数据库","type":"namespaces","required":false,"default":"","placeholder":"先「测试连接」加载服务器数据库","clearOnCopy":true}));

        // 默认 options（按 connectionFields 的 default 组装）必须能通过 normalize_options
        let mut defaults = serde_json::Map::new();
        for f in &d.connection_fields {
            defaults.insert(f.key.clone(), f.default.clone().unwrap());
        }
        let norm = MySqlDriver.normalize_options(&serde_json::Value::Object(defaults)).unwrap();
        assert_eq!(norm, json!({"host":"localhost","port":3306,"user":"root","password":"","defaultDb":""}));
        assert_eq!(MySqlDriver.descriptor(), d);
        assert_eq!(normalize_options(&json!({"host":"h","user":"u"})).unwrap(), json!({"host":"h","port":3306,"user":"u","password":"","defaultDb":""}));
    }

    #[test]
    fn descriptor_capabilities_are_complete_and_all_supported() {
        let d = descriptor();
        let v = serde_json::to_value(&d.capabilities).unwrap();
        assert_eq!(
            v,
            json!({
                "query": {"cancel":"serverSide","readonly":"serverTx","explain":true},
                "transaction": {"manual":true},
                "table": {"edit":true,"valuesFilter":true,"showCreate":true},
                "alter": {"table":true,"createDatabase":true,"createTable":true,"add":true,"drop":true,"rename":true,"changeType":true,"changeNullable":true,"changeDefault":true},
                "export": {"fullTable":true,"sqlInsert":true}
            })
        );
        // YAGNI 砍掉的字段不得出现
        assert!(v["alter"].get("showCreate").is_none());
        assert!(v["alter"].get("modify").is_none());
        assert!(v["alter"].get("typeInput").is_none());
        assert!(v["export"].get("snapshot").is_none());
        assert!(v["export"].get("requiresOrderWithoutPk").is_none());
    }

    #[test]
    fn descriptor_ddl_types_are_exactly_21_with_params_rules() {
        let d = descriptor();
        let names: Vec<&str> = d.ddl.types.iter().map(|t| t.name.as_str()).collect();
        let expected = [
            "INT", "BIGINT", "TINYINT", "SMALLINT", "MEDIUMINT",
            "INT UNSIGNED", "BIGINT UNSIGNED", "TINYINT UNSIGNED", "SMALLINT UNSIGNED", "MEDIUMINT UNSIGNED",
            "VARCHAR", "CHAR", "TEXT", "DATETIME", "TIMESTAMP", "DATE", "DECIMAL", "DECIMAL UNSIGNED",
            "FLOAT UNSIGNED", "DOUBLE UNSIGNED", "JSON",
        ];
        assert_eq!(names, expected);
        assert_eq!(d.ddl.types.len(), 21);
        let mut seen = HashSet::new();
        for t in &d.ddl.types {
            assert!(seen.insert(t.name.as_str()), "duplicate type {}", t.name);
            assert!(["none", "optional", "required"].contains(&t.params.as_str()), "{}", t.name);
            match t.name.as_str() {
                "VARCHAR" => {
                    assert_eq!(t.params, "required");
                    assert_eq!(t.placeholder.as_deref(), Some("如 100"));
                    assert!(!t.auto_increment);
                }
                "CHAR" => {
                    assert_eq!(t.params, "optional");
                    assert_eq!(t.placeholder.as_deref(), Some("如 100"));
                    assert!(!t.auto_increment);
                }
                "TEXT" | "DATE" | "JSON" => {
                    assert_eq!(t.params, "none");
                    assert!(t.placeholder.is_none());
                    assert!(!t.auto_increment);
                }
                "DECIMAL" | "DECIMAL UNSIGNED" => {
                    assert_eq!(t.params, "optional");
                    assert_eq!(t.placeholder.as_deref(), Some("如 10,2"));
                    assert!(!t.auto_increment);
                }
                "DATETIME" | "TIMESTAMP" | "FLOAT UNSIGNED" | "DOUBLE UNSIGNED" => {
                    assert_eq!(t.params, "optional");
                    assert!(t.placeholder.is_none());
                    assert!(!t.auto_increment);
                }
                _ => {
                    assert_eq!(t.params, "optional", "{}", t.name);
                    assert!(t.placeholder.is_none(), "{}", t.name);
                    assert!(t.auto_increment, "{}", t.name);
                }
            }
        }
        assert_eq!(d.ddl.types.iter().filter(|t| t.auto_increment).count(), 10);
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["ddl"]["types"][0], json!({"name":"INT","params":"optional","autoIncrement":true}));
        assert_eq!(v["ddl"]["types"][10], json!({"name":"VARCHAR","params":"required","placeholder":"如 100","autoIncrement":false}));
    }

    #[test]
    fn descriptor_ddl_database_fields_and_editor() {
        let d = descriptor();
        let keys: Vec<&str> = d.ddl.database_fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, vec!["charset", "collation"]);
        for f in &d.ddl.database_fields {
            assert!(!f.required);
        }
        let cs = &d.ddl.database_fields[0];
        assert_eq!((cs.label.as_str(), cs.field_type.as_str(), cs.default.clone()), ("字符集", "select", Some(json!("utf8mb4"))));
        let opts = cs.options.as_ref().unwrap();
        assert_eq!(opts.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), vec!["utf8mb4", "utf8", "latin1"]);
        for o in opts {
            assert_eq!(o.value, o.label);
        }
        let col = &d.ddl.database_fields[1];
        assert_eq!((col.label.as_str(), col.field_type.as_str(), col.default.clone()), ("排序规则", "text", Some(json!(""))));
        assert_eq!(col.placeholder.as_deref(), Some("留空使用数据库默认，如 utf8mb4_general_ci"));
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["ddl"]["databaseFields"][0]["required"], false);
        assert_eq!(v["ddl"]["databaseFields"][0]["options"][2], json!({"value":"latin1","label":"latin1"}));

        assert_eq!(d.editor.identifier_quote, "`");
        assert_eq!(d.editor.keywords.len(), 71);
        assert_eq!(d.editor.functions.len(), 18);
        assert_eq!(
            d.editor.keywords.iter().map(String::as_str).collect::<Vec<_>>().join(" "),
            "SELECT FROM WHERE AND OR NOT NULL IS IN EXISTS BETWEEN LIKE ILIKE GROUP BY ORDER LIMIT OFFSET AS JOIN LEFT RIGHT INNER OUTER FULL ON USING UNION ALL DISTINCT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW SCHEMA PRIMARY KEY FOREIGN REFERENCES DEFAULT CONSTRAINT EXPLAIN ANALYZE BUFFERS VERBOSE INTERVAL CASE WHEN THEN ELSE END ASC DESC HAVING WITH RECURSIVE RETURNING TRUNCATE CASCADE IF BEGIN COMMIT ROLLBACK"
        );
        assert_eq!(
            d.editor.functions.iter().map(String::as_str).collect::<Vec<_>>().join(" "),
            "COUNT SUM AVG MIN MAX COALESCE DATE_TRUNC NOW LOWER UPPER LENGTH ROUND CAST PG_SIZE_PRETTY PG_TOTAL_RELATION_SIZE PG_RELATION_SIZE SUBSTRING CONCAT"
        );
        let ev = serde_json::to_value(&d.editor).unwrap();
        assert_eq!(ev["identifierQuote"], "`");
        assert_eq!(ev["keywords"].as_array().unwrap().len(), 71);
        assert_eq!(ev["functions"].as_array().unwrap().len(), 18);
    }
}
