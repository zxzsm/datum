use sqlx::mysql::MySqlPool;
use sqlx::{Column, Executor, Row, TypeInfo};

use crate::driver::{ExportHandle, ExportJob, Session};
use crate::dto::{
    ExportReq, InsertColumn, InsertScriptReq, StmtCol, TableExportBatch, TableExportOpen, ValueKind,
};
use crate::error::AppError;
use super::codec::{bigint_strings, binary_display_expr, cell_json, stmt_col};
use super::conn::MySqlSession;
use super::meta::read_table_meta;
use super::sql::{esc_id, has_top_level_semicolon, ident_ok, sql_str_lit};

/// 全表导出游标：固定一条连接，显式 REPEATABLE READ + READ ONLY 事务；
/// COUNT 与后续每一批 SELECT 都在同一快照内，期间其它连接的已提交修改不会影响本次导出。
pub(crate) struct MySqlExportJob {
    pool: MySqlPool,
    conn_id: u64,
    prefix: String,
    /// 列筛选的绑定参数（与 prefix/COUNT 中的 ? 占位符同序；在 COUNT、describe 探测、每批 fetch 复用）
    params: Vec<String>,
    total: u64,
    offset: u64,
    page_size: u32,
}

pub(crate) async fn open(
    session: &MySqlSession,
    req: &ExportReq,
) -> Result<(TableExportOpen, ExportHandle), AppError> {
    let db = req.ns.as_str();
    let table = req.table.as_str();
    if !ident_ok(db) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64",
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
    // 事务专用单连接池：导出会话期间连接不会被池回收/替换，快照得以跨多次 fetch 保持
    let pool = session.pool().await?;
    let built: Result<(TableExportOpen, MySqlExportJob), AppError> = async {
        // 先 REPEATABLE READ 再 READ ONLY（顺序与现状一致），由会话统一开启快照
        session.begin_snapshot().await?;
        let conn_id = super::query::conn_id(&pool).await?;
        let meta = read_table_meta(&pool, db, table).await?;
        let table_type = super::meta::table_type(&pool, db, table).await?;
        let is_view = table_type
            .as_deref()
            .map(|t| t.to_ascii_uppercase().contains("VIEW"))
            .unwrap_or(false);
        let from = format!("{}.{}", esc_id(db), esc_id(table));
        // 有效 WHERE：手写 whereExpr + 结构化 colFilters（绑定参数）；多行包裹防行注释吞并
        let (where_sql, params) = super::table::build_where_clause(where_frag, &req.col_filters, &meta)?;
        let pk_order = meta
            .pk
            .iter()
            .map(|c| format!("{} ASC", esc_id(c)))
            .collect::<Vec<_>>()
            .join(", ");
        // 分页确定性：LIMIT/OFFSET 分批必须有稳定全序。普通表无显式 ORDER 时用主键 ASC；
        // 无主键普通表与视图没有可用的默认全序，必须要求用户显式填写 ORDER BY，避免跨批漏行/重行。
        if order_frag.is_none() && req.sort.is_none() {
            if is_view {
                return Err(AppError::invalid(
                    "视图导出必须填写 ORDER BY：视图没有主键，分批读取需要显式排序以保证行不重不漏",
                ));
            }
            if pk_order.is_empty() {
                return Err(AppError::invalid(format!(
                    "表 {}.{} 没有主键：请在 ORDER BY 中填写能唯一确定行顺序的列后再导出全表",
                    esc_id(db),
                    esc_id(table)
                )));
            }
        }
        // sort 给出时 ORDER BY col dir, <其余主键列 ASC>；order_expr 保持现状（追加主键防行注释吞并）；都无则主键 ASC
        let order_sql = if let Some(s) = req.sort.as_ref() {
            super::table::sort_order_clause(&meta, s)?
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
        // 与 table_rows 相同的列投影：BLOB/BINARY/BIT/空间列只读展示（HEX/BIN/WKT），保留原列名
        let col_list = meta
            .columns
            .iter()
            .map(|c| match binary_display_expr(&c.name, &c.ty) {
                Some(expr) => format!("{} AS {}", expr, esc_id(&c.name)),
                None => esc_id(&c.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let prefix = format!(
            "SELECT {} FROM {}{}{}\n",
            col_list, from, where_sql, order_sql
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
            .or_else(|_| row.try_get::<u64, _>(0))
            .map_err(|e| AppError::driver(e.to_string()))?;
        // 零行时也能拿到列头：COM_STMT_PREPARE 探测列定义（prepare 只发送带 ? 的 SQL，不需要绑定值；与 table_rows 同一路径）
        let desc = pool
            .describe(&format!("{}LIMIT 0", prefix))
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let columns = desc
            .columns()
            .iter()
            .map(|c| stmt_col(c.name(), c.type_info().name()))
            .collect();
        Ok((
            TableExportOpen {
                session_id: String::new(), // 由共享层生成导出会话序号并回填
                columns,
                total,
                page_size: page,
            },
            MySqlExportJob {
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
        Ok((open, job)) => Ok((open, ExportHandle::MySql(job))),
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&pool).await;
            pool.close().await;
            Err(e)
        }
    }
}

impl ExportJob for MySqlExportJob {
    async fn next_batch(&mut self) -> Result<TableExportBatch, AppError> {
        // 读下一批（最多 pageSize 行，LIMIT/OFFSET 在固定快照内执行，内存中只保留这一批）。
        // 取完（done=true）或出错时会话由共享层回滚并关闭；会话在 fetch 期间从 map 取出，天然串行。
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
        let cols: Vec<StmtCol> = fetched
            .first()
            .map(|first| {
                first
                    .columns()
                    .iter()
                    .map(|c| stmt_col(c.name(), c.type_info().name()))
                    .collect()
            })
            .unwrap_or_default();
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::with_capacity(fetched.len());
        if !cols.is_empty() {
            for r in fetched.iter() {
                rows.push(
                    (0..cols.len())
                        .map(|i| cell_json(r, i, &cols[i].ty))
                        .collect(),
                );
            }
        }
        bigint_strings(&cols, &mut rows);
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

/* ============ SQL INSERT 脚本生成（纯函数；MySQL 输出逐字节对齐旧 export.js） ============ */

/// 旧 sqlNumLiteral 的数字正则：^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$
fn is_sql_number_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut int_digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        int_digits += 1;
    }
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            frac_digits += 1;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let mut exp_digits = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            exp_digits += 1;
        }
        if exp_digits == 0 {
            return false;
        }
    }
    i == b.len()
}

/// JSON 标量 → 与 JS String(v) 对齐的文本（对象/数组拒绝）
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
        // Binary 列在入口已拒绝；这里兜底
        ValueKind::Binary => Err(AppError::invalid("二进制列不支持生成 SQL INSERT")),
        ValueKind::Bool => match v {
            serde_json::Value::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.to_string()),
            serde_json::Value::Number(n) => {
                Ok(if n.as_f64() == Some(0.0) { "FALSE" } else { "TRUE" }.to_string())
            }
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
                // 数值格被改成非法文本时退回字符串字面量编码（与旧 sqlValue 降级一致）
                Ok(sql_str_lit(&raw, false))
            }
        }
        ValueKind::Text | ValueKind::Date | ValueKind::Json | ValueKind::Other => {
            let raw = scalar_text(v)
                .ok_or_else(|| AppError::invalid("行值只能是字符串、数字、布尔或 null"))?;
            Ok(sql_str_lit(&raw, false))
        }
    }
}

/// 生成整段 MySQL INSERT 脚本：每行一条 INSERT INTO `db`.`t` (`c`, ...) VALUES (...); 行间换行、结尾换行；
/// 0 行返回空串；字符串固定按默认反斜杠规则转义（导入 NO_BACKSLASH_ESCAPES 会话需注意）。
pub(crate) fn encode_sql_insert(req: &InsertScriptReq) -> Result<String, AppError> {
    if req.columns.is_empty() {
        return Err(AppError::invalid("没有可生成 INSERT 的非二进制、非生成列"));
    }
    let db = req.target.db.as_str();
    let table = req.target.table.as_str();
    if !ident_ok(db) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64",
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
            target: InsertTarget { db: "shop".into(), table: "items".into() },
            columns: cols,
            rows,
        })
    }

    #[test]
    fn number_literal_matcher_matches_old_js_regex() {
        for ok in ["0", "42", "-5", "+7", "3.14", "-0.5", ".5", "5.", "1e3", "1E3", "1e+3", "2e-2", "001", "123456789012345678901234567890"] {
            assert!(is_sql_number_literal(ok), "{ok}");
        }
        for bad in ["", "+", "-", ".", "e3", "1e", "1e+", "1.2.3", "1 ", " 1", "abc", "1_000", "0x10", "Infinity", "NaN", "\u{0661}\u{0662}"] {
            assert!(!is_sql_number_literal(bad), "{bad}");
        }
    }

    #[test]
    fn encode_insert_snapshot_matches_old_export_format() {
        let cols = vec![
            col("id", ValueKind::Num),
            col("name", ValueKind::Text),
            col("price", ValueKind::Num),
            col("note", ValueKind::Text),
            col("created", ValueKind::Date),
            col("meta", ValueKind::Json),
        ];
        let rows = vec![
            vec![json!(1), json!("O'Reilly"), json!("12.50"), serde_json::Value::Null, json!("2024-01-02 03:04:05"), json!("{\"a\":1}")],
            vec![json!(" 9223372036854775807 "), json!("a\\b"), json!("not-a-num"), json!(""), json!(false), json!(3.5)],
        ];
        let want = concat!(
            "INSERT INTO \x60shop\x60.\x60items\x60 (\x60id\x60, \x60name\x60, \x60price\x60, \x60note\x60, \x60created\x60, \x60meta\x60) VALUES (1, 'O''Reilly', 12.50, NULL, '2024-01-02 03:04:05', '{\"a\":1}');\n",
            "INSERT INTO \x60shop\x60.\x60items\x60 (\x60id\x60, \x60name\x60, \x60price\x60, \x60note\x60, \x60created\x60, \x60meta\x60) VALUES (9223372036854775807, 'a\\\\b', 'not-a-num', '', 'false', '3.5');\n"
        );
        assert_eq!(enc(cols, rows).unwrap(), want);
    }

    #[test]
    fn encode_insert_empty_rows_is_empty_string_and_empty_columns_rejected() {
        assert_eq!(enc(vec![col("a", ValueKind::Num)], vec![]).unwrap(), "");
        let e = enc(vec![], vec![vec![json!(1)]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert_eq!(e.user_message(), "没有可生成 INSERT 的非二进制、非生成列");
    }

    #[test]
    fn encode_insert_rejects_binary_columns_and_bad_rows() {
        let e = enc(vec![col("id", ValueKind::Num), col("blob", ValueKind::Binary)], vec![vec![json!(1), serde_json::Value::Null]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("二进制"), "{}", e.user_message());

        let e = enc(vec![col("a", ValueKind::Num)], vec![vec![json!(1)], vec![json!(1), json!(2)]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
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
    fn encode_insert_literal_matrix_by_value_kind() {
        // Num：合法十进制/科学计数裸输出（trim 后）；非法退回字符串字面量；null→NULL；bool 按旧 String(true) 降级为字符串
        let values = vec![
            json!(42), json!(-2), json!(1.5), json!(" 42 "), json!("3.14"), json!("-1e3"), json!("+0.5"),
            json!(".5"), json!("5."), json!("1e+2"), json!("9223372036854775807"), json!("abc"),
            json!("  abc  "), json!(""), json!("1e"), json!(true), json!(false), serde_json::Value::Null,
        ];
        let rows: Vec<Vec<serde_json::Value>> = values.into_iter().map(|v| vec![v]).collect();
        let text = enc(vec![col("n", ValueKind::Num)], rows).unwrap();
        let got: Vec<&str> = text.lines().map(|l| l.split("VALUES (").nth(1).unwrap().trim_end_matches(");")).collect();
        assert_eq!(
            got,
            vec![
                "42", "-2", "1.5", "42", "3.14", "-1e3", "+0.5", ".5", "5.", "1e+2",
                "9223372036854775807", "'abc'", "'  abc  '", "''", "'1e'", "'true'", "'false'", "NULL"
            ]
        );

        // Text/Date/Json/Other：字符串字面量转义（默认反斜杠规则）
        let special = "a'b\\c\nd\re\u{0}f\u{1a}g";
        for kind in [ValueKind::Text, ValueKind::Date, ValueKind::Json, ValueKind::Other] {
            let text = enc(vec![col("v", kind)], vec![vec![json!(special)]]).unwrap();
            assert!(text.contains(r"'a''b\\c\nd\re\0f\Zg'"), "{kind:?}: {text}");
        }
        // 数字在文本列按 String(v) 转义为字符串
        let text = enc(vec![col("v", ValueKind::Text)], vec![vec![json!(12)], vec![json!(true)]]).unwrap();
        let got: Vec<&str> = text.lines().map(|l| l.split("VALUES (").nth(1).unwrap().trim_end_matches(");")).collect();
        assert_eq!(got, vec!["'12'", "'true'"]);
    }

    #[test]
    fn encode_insert_bool_kind_and_identifier_escaping() {
        let text = encode_sql_insert(&InsertScriptReq {
            target: InsertTarget { db: "a\x60b".into(), table: "t\x60x".into() },
            columns: vec![col("flag", ValueKind::Bool), col("c\x60d", ValueKind::Bool)],
            rows: vec![
                vec![json!(true), json!(false)],
                vec![json!("true"), json!("0")],
                vec![json!(1), json!(0)],
                vec![serde_json::Value::Null, json!(-3)],
            ],
        })
        .unwrap();
        let want = concat!(
            "INSERT INTO \x60a\x60\x60b\x60.\x60t\x60\x60x\x60 (\x60flag\x60, \x60c\x60\x60d\x60) VALUES (TRUE, FALSE);\n",
            "INSERT INTO \x60a\x60\x60b\x60.\x60t\x60\x60x\x60 (\x60flag\x60, \x60c\x60\x60d\x60) VALUES (TRUE, FALSE);\n",
            "INSERT INTO \x60a\x60\x60b\x60.\x60t\x60\x60x\x60 (\x60flag\x60, \x60c\x60\x60d\x60) VALUES (TRUE, FALSE);\n",
            "INSERT INTO \x60a\x60\x60b\x60.\x60t\x60\x60x\x60 (\x60flag\x60, \x60c\x60\x60d\x60) VALUES (NULL, TRUE);\n"
        );
        assert_eq!(text, want);
        // 布尔列非法文本值拒绝
        let e = enc(vec![col("b", ValueKind::Bool)], vec![vec![json!("maybe")]]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
    }
}
