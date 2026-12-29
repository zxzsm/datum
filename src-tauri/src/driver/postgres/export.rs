use sqlx::postgres::PgPool;
use sqlx::Row;

use crate::driver::{ExportHandle, ExportJob, Session};
use crate::dto::{
    ExportReq, InsertColumn, InsertScriptReq, StmtCol, TableExportBatch, TableExportOpen, ValueKind,
};
use crate::error::AppError;
use super::codec::cell_json;
use super::conn::PgSession;
use super::lexer::has_top_level_semicolon;
use super::meta::read_table_info;
use super::sql::{esc_id, ident_ok, is_sql_number_literal, pg_sql_str_lit};
use super::table::{build_where_clause, col_list, sort_order_clause};

/// 全表导出游标：固定一条连接，显式 REPEATABLE READ + READ ONLY 事务；
/// COUNT 与后续每一批 SELECT 都在同一快照内，期间其它连接的已提交修改不会影响本次导出。
pub(crate) struct PgExportJob {
    pool: PgPool,
    conn_id: i32,
    prefix: String,
    /// 列筛选的绑定参数（与 prefix/COUNT 中的 $n 占位符同序；COUNT、0 行探测、每批 fetch 复用）
    params: Vec<String>,
    total: u64,
    offset: u64,
    page_size: u32,
}

pub(crate) async fn open(
    session: &PgSession,
    req: &ExportReq,
) -> Result<(TableExportOpen, ExportHandle), AppError> {
    let ns = req.ns.as_str();
    let table = req.table.as_str();
    if !ident_ok(ns) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：Schema/表名不能为空、不能含控制字符、长度不超过 63 字节",
        ));
    }
    let where_frag = req
        .where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let order_frag = req
        .order_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon)
        || order_frag.is_some_and(has_top_level_semicolon)
    {
        return Err(AppError::invalid("WHERE/ORDER BY 不能包含分号或多条语句"));
    }
    if req.sort.is_some() && order_frag.is_some() {
        return Err(AppError::invalid("排序方式 sort 与 orderExpr 不能同时指定"));
    }
    let page = req.page_size;
    let pool = session.pool().await?;
    let built: Result<(TableExportOpen, PgExportJob), AppError> = async {
        session.begin_snapshot().await?;
        let conn_id = super::query::conn_id(&pool).await?;
        let info = read_table_info(&pool, ns, table).await?;
        let is_view = info.is_view();
        let from = format!("{}.{}", esc_id(ns), esc_id(table));
        let (where_sql, params) = build_where_clause(where_frag, &req.col_filters, &info)?;
        let pk_order = info
            .pk
            .iter()
            .map(|c| format!("{} ASC", esc_id(c)))
            .collect::<Vec<_>>()
            .join(", ");
        // 分页确定性：LIMIT/OFFSET 分批必须有稳定全序。普通表无显式 ORDER 时用主键 ASC；
        // 无主键普通表与视图没有可用的默认全序，必须要求用户显式填写 ORDER BY。
        if order_frag.is_none() && req.sort.is_none() {
            if is_view {
                return Err(AppError::invalid(
                    "视图导出必须填写 ORDER BY：视图没有主键，分批读取需要显式排序以保证行不重不漏",
                ));
            }
            if pk_order.is_empty() {
                return Err(AppError::invalid(format!(
                    "表 {}.{} 没有主键：请在 ORDER BY 中填写能唯一确定行顺序的列后再导出全表",
                    esc_id(ns),
                    esc_id(table)
                )));
            }
        }
        let order_sql = if let Some(s) = req.sort.as_ref() {
            sort_order_clause(&info, s)?
        } else if let Some(o) = order_frag {
            if pk_order.is_empty() {
                format!(" ORDER BY {}\n", o)
            } else {
                format!(" ORDER BY {}\n, {}\n", o, pk_order)
            }
        } else if !pk_order.is_empty() {
            format!(" ORDER BY {}\n", pk_order)
        } else {
            String::new()
        };
        let cols_sql = col_list(&info);
        let prefix = format!(
            "SELECT {} FROM {}{}{}\n",
            cols_sql, from, where_sql, order_sql
        );
        let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
        let mut count_q = sqlx::query(&count_sql);
        for p in &params {
            count_q = count_q.bind(p.as_str());
        }
        let row = count_q
            .fetch_one(&pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let total = row
            .try_get::<i64, _>(0)
            .map(|v| v as u64)
            .map_err(|e| AppError::driver(e.to_string()))?;
        // 0 行探测：校验完整查询（含手写 ORDER BY / 绑定参数）可执行；列头直接来自表 meta
        let probe_sql = format!("{}LIMIT 0", prefix);
        let mut probe_q = sqlx::query(&probe_sql);
        for p in &params {
            probe_q = probe_q.bind(p.as_str());
        }
        probe_q
            .fetch_all(&pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let columns: Vec<StmtCol> = info
            .columns
            .iter()
            .map(|c| StmtCol {
                name: c.name.clone(),
                ty: c.ty.clone(),
                kind: c.kind,
            })
            .collect();
        Ok((
            TableExportOpen {
                session_id: String::new(),
                columns,
                total,
                page_size: page,
            },
            PgExportJob {
                pool: pool.clone(),
                conn_id,
                prefix,
                params,
                total,
                offset: 0,
                page_size: page,
            },
        ))
    }
    .await;
    match built {
        Ok((open, job)) => Ok((open, ExportHandle::Postgres(job))),
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&pool).await;
            pool.close().await;
            Err(e)
        }
    }
}

impl ExportJob for PgExportJob {
    async fn next_batch(&mut self) -> Result<TableExportBatch, AppError> {
        // ponytail: 快照内 OFFSET 分批，深分页代价 O(offset)；千万行级导出可升级为键集游标或服务端流式游标。
        let cur = super::query::conn_id(&self.pool).await;
        if !matches!(cur, Ok(id) if id == self.conn_id) {
            return Err(AppError::SessionGone);
        }
        let sql = format!(
            "{}LIMIT {} OFFSET {}",
            self.prefix, self.page_size, self.offset
        );
        let mut q = sqlx::query(&sql);
        for p in &self.params {
            q = q.bind(p.as_str());
        }
        let fetched = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::with_capacity(fetched.len());
        for r in fetched.iter() {
            let n = r.columns().len();
            let mut row = Vec::with_capacity(n);
            for i in 0..n {
                row.push(cell_json(r, i));
            }
            rows.push(row);
        }
        let start = self.offset;
        self.offset += rows.len() as u64;
        let done = rows.is_empty() || self.offset >= self.total;
        Ok(TableExportBatch {
            rows,
            offset: start,
            next_offset: self.offset,
            done,
        })
    }

    async fn close(&mut self) {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&self.pool).await;
        self.pool.close().await;
    }
}

/* ============ SQL INSERT 脚本生成（纯函数；PostgreSQL 双引号标识符 + 单引号双写字面量） ============ */

fn scalar_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn encode_insert_value(col: &InsertColumn, v: &serde_json::Value) -> Result<String, AppError> {
    if v.is_null() {
        return Ok("NULL".to_string());
    }
    match col.kind {
        ValueKind::Binary => Err(AppError::invalid("二进制列不支持生成 SQL INSERT")),
        ValueKind::Bool => match v {
            serde_json::Value::Bool(b) => {
                Ok(if *b { "TRUE" } else { "FALSE" }.to_string())
            }
            serde_json::Value::Number(n) => Ok(if n.as_f64() == Some(0.0) { "FALSE" } else { "TRUE" }.to_string()),
            serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "t" => Ok("TRUE".to_string()),
                "false" | "0" | "f" => Ok("FALSE".to_string()),
                _ => Err(AppError::invalid(format!("布尔列 {} 的值不合法", col.name))),
            },
            _ => Err(AppError::invalid(format!("布尔列 {} 的值不合法", col.name))),
        },
        ValueKind::Num => {
            let raw = scalar_text(v)
                .ok_or_else(|| AppError::invalid("行值只能是字符串、数字、布尔或 null"))?;
            let trimmed = raw.trim();
            if is_sql_number_literal(trimmed) {
                Ok(trimmed.to_string())
            } else {
                pg_sql_str_lit(&raw).map_err(AppError::invalid)
            }
        }
        ValueKind::Text | ValueKind::Date | ValueKind::Json | ValueKind::Other => {
            let raw = scalar_text(v)
                .ok_or_else(|| AppError::invalid("行值只能是字符串、数字、布尔或 null"))?;
            pg_sql_str_lit(&raw).map_err(AppError::invalid)
        }
    }
}

/// 生成整段 PostgreSQL INSERT 脚本：每行一条 `INSERT INTO "db"."t" ("c", ...) VALUES (...);`，行间换行、结尾换行；
/// 0 行返回空串；字符串按 standard_conforming_strings=on 口径单引号双写（反斜杠原样），Binary 列/值拒绝。
pub(crate) fn encode_sql_insert(req: &InsertScriptReq) -> Result<String, AppError> {
    if req.columns.is_empty() {
        return Err(AppError::invalid("没有可生成 INSERT 的非二进制、非生成列"));
    }
    let db = req.target.db.as_str();
    let table = req.target.table.as_str();
    if !ident_ok(db) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：Schema/表名不能为空、不能含控制字符、长度不超过 63 字节",
        ));
    }
    let mut col_names: Vec<String> = Vec::with_capacity(req.columns.len());
    for c in &req.columns {
        if !ident_ok(&c.name) {
            return Err(AppError::invalid(format!("非法列名：{:?}", c.name)));
        }
        if c.kind == ValueKind::Binary {
            return Err(AppError::invalid("二进制列不支持生成 SQL INSERT"));
        }
        col_names.push(esc_id(&c.name));
    }
    let head = format!(
        "INSERT INTO {}.{} ({}) VALUES (",
        esc_id(db),
        esc_id(table),
        col_names.join(", ")
    );
    let mut out = String::new();
    for (ri, row) in req.rows.iter().enumerate() {
        if row.len() != req.columns.len() {
            return Err(AppError::invalid(format!(
                "第 {} 行的列数与 columns 不一致",
                ri + 1
            )));
        }
        let mut vals: Vec<String> = Vec::with_capacity(row.len());
        for (ci, v) in row.iter().enumerate() {
            vals.push(encode_insert_value(&req.columns[ci], v)?);
        }
        out.push_str(&head);
        out.push_str(&vals.join(", "));
        out.push_str(");\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{InsertColumn, InsertTarget};
    use serde_json::json;

    fn col(name: &str, kind: ValueKind) -> InsertColumn {
        InsertColumn { name: name.into(), kind }
    }

    fn enc(cols: Vec<InsertColumn>, rows: Vec<Vec<serde_json::Value>>) -> Result<String, AppError> {
        encode_sql_insert(&InsertScriptReq {
            target: InsertTarget { db: "public".into(), table: "items".into() },
            columns: cols,
            rows,
        })
    }

    #[test]
    fn encode_insert_uses_pg_quotes_and_single_quote_doubling() {
        let cols = vec![
            col("id", ValueKind::Num),
            col("name", ValueKind::Text),
            col("price", ValueKind::Num),
            col("note", ValueKind::Text),
            col("created", ValueKind::Date),
            col("meta", ValueKind::Json),
            col("flag", ValueKind::Bool),
        ];
        let rows = vec![
            vec![json!(1), json!("O'Reilly"), json!("12.50"), serde_json::Value::Null, json!("2024-01-02 03:04:05+08"), json!(r#"{"a":1}"#), json!(true)],
            vec![json!(" 9223372036854775807 "), json!("a\\b"), json!("not-a-num"), json!(""), json!(false), json!(3.5), json!("0")],
        ];
        let want = concat!(
            "INSERT INTO \"public\".\"items\" (\"id\", \"name\", \"price\", \"note\", \"created\", \"meta\", \"flag\") VALUES (1, 'O''Reilly', 12.50, NULL, '2024-01-02 03:04:05+08', '{\"a\":1}', TRUE);\n",
            "INSERT INTO \"public\".\"items\" (\"id\", \"name\", \"price\", \"note\", \"created\", \"meta\", \"flag\") VALUES (9223372036854775807, 'a\\b', 'not-a-num', '', 'false', '3.5', FALSE);\n"
        );
        assert_eq!(enc(cols, rows).unwrap(), want);
    }

    #[test]
    fn encode_insert_empty_rows_binary_and_bad_rows_rejected() {
        assert_eq!(enc(vec![col("a", ValueKind::Num)], vec![]).unwrap(), "");
        let e = enc(vec![], vec![vec![json!(1)]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert_eq!(e.user_message(), "没有可生成 INSERT 的非二进制、非生成列");
        let e = enc(vec![col("id", ValueKind::Num), col("blob", ValueKind::Binary)], vec![vec![json!(1), serde_json::Value::Null]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("二进制"), "{}", e.user_message());
        let e = enc(vec![col("a", ValueKind::Num)], vec![vec![json!(1)], vec![json!(1), json!(2)]]).unwrap_err();
        assert_eq!(e.user_message(), "第 2 行的列数与 columns 不一致");
        let e = enc(vec![col("a", ValueKind::Text)], vec![vec![json!({"x": 1})]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        let e = encode_sql_insert(&InsertScriptReq {
            target: InsertTarget { db: "".into(), table: "t".into() },
            columns: vec![col("a", ValueKind::Num)],
            rows: vec![],
        })
        .unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
    }

    #[test]
    fn encode_insert_number_bool_text_and_identifier_escaping() {
        let values = vec![
            json!(42), json!(-2), json!(1.5), json!(" 42 "), json!("3.14"), json!("-1e3"), json!("+0.5"),
            json!(".5"), json!("5."), json!("1e+2"), json!("9223372036854775807"), json!("abc"),
            json!("  abc  "), json!(""), json!("1e"), json!(true), json!(false), serde_json::Value::Null,
        ];
        let rows: Vec<Vec<serde_json::Value>> = values.into_iter().map(|v| vec![v]).collect();
        let text = enc(vec![col("n", ValueKind::Num)], rows).unwrap();
        let got: Vec<&str> = text
            .lines()
            .map(|l| l.split("VALUES (").nth(1).unwrap().trim_end_matches(");"))
            .collect();
        assert_eq!(
            got,
            vec![
                "42", "-2", "1.5", "42", "3.14", "-1e3", "+0.5", ".5", "5.", "1e+2",
                "9223372036854775807", "'abc'", "'  abc  '", "''", "'1e'", "'true'", "'false'", "NULL"
            ]
        );
        // Text 中单引号双写、反斜杠按原样（standard_conforming_strings=on）；控制字符原样在引号内
        let special = "a'b\\c\nd\re\u{0}f";
        let e = enc(vec![col("v", ValueKind::Text)], vec![vec![json!(special)]]).unwrap_err();
        assert!(e.user_message().contains("NUL"), "{}", e.user_message());
        let special2 = "a'b\\c\nd\re\tf";
        let text = enc(vec![col("v", ValueKind::Text)], vec![vec![json!(special2)]]).unwrap();
        assert!(text.contains("'a''b\\c\nd\re\tf'"), "{text}");
        // bool 列矩阵与列名转义
        let text = encode_sql_insert(&InsertScriptReq {
            target: InsertTarget { db: "a\"b".into(), table: "t\"x".into() },
            columns: vec![col("flag", ValueKind::Bool), col("c\"d", ValueKind::Bool)],
            rows: vec![
                vec![json!(true), json!(false)],
                vec![json!("true"), json!("0")],
                vec![json!(1), json!(0)],
                vec![serde_json::Value::Null, json!(-3)],
            ],
        })
        .unwrap();
        let want = concat!(
            "INSERT INTO \"a\"\"b\".\"t\"\"x\" (\"flag\", \"c\"\"d\") VALUES (TRUE, FALSE);\n",
            "INSERT INTO \"a\"\"b\".\"t\"\"x\" (\"flag\", \"c\"\"d\") VALUES (TRUE, FALSE);\n",
            "INSERT INTO \"a\"\"b\".\"t\"\"x\" (\"flag\", \"c\"\"d\") VALUES (TRUE, FALSE);\n",
            "INSERT INTO \"a\"\"b\".\"t\"\"x\" (\"flag\", \"c\"\"d\") VALUES (NULL, TRUE);\n"
        );
        assert_eq!(text, want);
        let e = enc(vec![col("b", ValueKind::Bool)], vec![vec![json!("maybe")]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
    }
}
