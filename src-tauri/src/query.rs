use serde::Serialize;
use sqlx::mysql::MySqlPool;
use sqlx::Column;
use sqlx::Executor;
use sqlx::Row;
use sqlx::TypeInfo;
use std::sync::Mutex;
use tauri::State;

use crate::db::{pool_of, pool_of_single};

/* ============ 控制台真实执行（run_query） ============ */

pub(crate) const ROW_CAP: usize = 500;

/// 当前正在执行的查询（供 cancel_query KILL QUERY 用）
#[derive(Default)]
pub(crate) struct QueryCtl {
    pub(crate) thread_id: Option<u64>,
    pub(crate) cancel: bool,
}

pub(crate) struct QueryState(pub(crate) Mutex<QueryCtl>);

#[derive(Serialize)]
pub(crate) struct StmtCol {
    pub(crate) name: String,
    pub(crate) ty: String,
}

#[derive(Serialize)]
pub(crate) struct StmtResult {
    kind: &'static str, // "select" | "dml"
    columns: Vec<StmtCol>,
    rows: Vec<Vec<serde_json::Value>>,
    affected: Option<u64>,
    truncated: bool,
    ms: u64,
}

/// 按首词判断是否返回结果集（SHOW/DESC/EXPLAIN/WITH 等也返回行），其余按 DML 处理；
/// 复用 first_keyword 以正确跳过前导空白/注释（避免 `-- note\nSELECT ...` 被误判为 DML）；
/// 纯空/纯注释或 /*! 可执行注释按 DML 处理（/*! 在只读/手动事务模式已被拒绝）。
fn is_query_stmt(sql: &str) -> bool {
    match first_keyword(sql) {
        Ok(w) => matches!(
            w.as_str(),
            "SELECT"
                | "SHOW"
                | "DESC"
                | "DESCRIBE"
                | "EXPLAIN"
                | "WITH"
                | "TABLE"
                | "VALUES"
                | "CHECK"
                | "ANALYZE"
        ),
        Err(_) => false,
    }
}

#[tauri::command]
pub(crate) async fn run_query(
    sql: String,
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, String> {
    let stmts = split_stmts(&sql)?;
    // 新一轮执行重置取消标记（早于建连，避免 stop 点击早于线程登记时被覆盖）
    {
        let mut ctl = state.0.lock().unwrap();
        ctl.cancel = false;
        ctl.thread_id = None;
    }
    // 单连接池：CONNECTION_ID() 即 cancel_query 要 KILL QUERY 的目标，后续语句复用同一条连接
    let pool = pool_of_single(&host, port, &user, &password, Some(&default_db)).await?;
    let tid: u64 = sqlx::query_scalar("SELECT CONNECTION_ID()")
        .fetch_one(&pool)
        .await
        .map_err(|e| e.to_string())?;
    {
        let mut ctl = state.0.lock().unwrap();
        ctl.thread_id = Some(tid);
    }
    let result = run_stmt_loop(&pool, &stmts, &state, StmtMode::Auto).await;
    {
        let mut ctl = state.0.lock().unwrap();
        ctl.thread_id = None;
        ctl.cancel = false;
    }
    pool.close().await;
    result
}

/// SQL 空白口径：UTF-8 BOM 与全部 Unicode 空白（含 \x0B），与前端 JS \s 覆盖范围对齐。
fn is_sql_ws(c: char) -> bool {
    c == '\u{FEFF}' || c.is_whitespace()
}

fn trim_sql(sql: &str) -> &str {
    sql.trim_matches(is_sql_ws)
}

/// `--` 行注释需后跟空白/控制字符或位于输入末尾（MySQL 规则）。
fn is_dash_comment(sql: &str, i: usize) -> bool {
    let b = sql.as_bytes();
    b.get(i) == Some(&b'-')
        && b.get(i + 1) == Some(&b'-')
        && match sql[i + 2..].chars().next() {
            None => true,
            Some(c) => is_sql_ws(c) || c.is_ascii_control(),
        }
}

pub(crate) fn split_stmts(sql: &str) -> Result<Vec<&str>, String> {
    // 仅切分引号/反引号与注释之外的分号；保留语句原文（含前导注释与字符串内容，不含分隔符）。
    // 单/双引号支持双写与反斜杠转义；反引号仅双写与闭合（反斜杠是普通字符）；`--` 注释规则见 is_dash_comment。
    #[derive(Clone, Copy, PartialEq)]
    enum Scan {
        Normal,
        Single,
        Double,
        Backtick,
        LineComment,
        BlockComment,
    }
    fn push_stmt<'a>(out: &mut Vec<&'a str>, raw: &'a str) {
        let stmt = trim_sql(raw);
        // first_keyword 为空：纯空白/注释（以及仅有括号），不执行；`/*!` 返回 Err，保留交后续校验/执行。
        if !stmt.is_empty() && !matches!(first_keyword(stmt), Ok(kw) if kw.is_empty()) {
            out.push(stmt);
        }
    }
    let b = sql.as_bytes();
    let mut stmts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut state = Scan::Normal;
    while i < b.len() {
        let c = b[i];
        if state == Scan::Normal && c == b';' {
            push_stmt(&mut stmts, &sql[start..i]);
            start = i + 1;
            i += 1;
            continue;
        }
        match state {
            Scan::Normal => match c {
                b'\'' => state = Scan::Single,
                b'"' => state = Scan::Double,
                b'`' => state = Scan::Backtick,
                b'#' => state = Scan::LineComment,
                b'-' if is_dash_comment(sql, i) => {
                    state = Scan::LineComment;
                    i += 1;
                }
                b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                    state = Scan::BlockComment;
                    i += 1;
                }
                _ => {}
            },
            Scan::Single | Scan::Double => {
                let quote = match state {
                    Scan::Single => b'\'',
                    Scan::Double => b'"',
                    _ => unreachable!(),
                };
                if c == b'\\' {
                    i += 1; // 反斜杠转义下一个字节（默认 MySQL 字符串转义）
                } else if c == quote {
                    if i + 1 < b.len() && b[i + 1] == quote {
                        i += 1; // 双写引号：仍在引号内
                    } else {
                        state = Scan::Normal;
                    }
                }
            }
            Scan::Backtick => {
                // 反引号内反斜杠不是转义符；仅双写反引号保留在标识符内，其余反引号闭合。
                if c == b'`' {
                    if i + 1 < b.len() && b[i + 1] == b'`' {
                        i += 1;
                    } else {
                        state = Scan::Normal;
                    }
                }
            }
            Scan::LineComment => {
                if c == b'\n' {
                    state = Scan::Normal;
                }
            }
            Scan::BlockComment => {
                if c == b'*' && i + 1 < b.len() && b[i + 1] == b'/' {
                    state = Scan::Normal;
                    i += 1;
                }
            }
        }
        i += 1;
    }
    push_stmt(&mut stmts, &sql[start..]);
    if stmts.is_empty() {
        return Err("没有可执行的 SQL：请输入以 ; 结尾的语句".into());
    }
    Ok(stmts)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum StmtMode {
    Auto,
    ReadOnly,
    Tx,
}

/// 提取 SQL 首个关键字（大写），跳过空白、`(` 与前导 `--` / `#` 行注释、`/* */` 块注释；
/// 遇 MySQL 可执行注释 `/*!` 返回 Err（其内容会被服务器执行，不能当普通注释放过）。
fn first_keyword(sql: &str) -> Result<String, ()> {
    let b = sql.as_bytes();
    let mut i = 0;
    loop {
        while i < b.len() {
            let c = sql[i..].chars().next().unwrap();
            if !is_sql_ws(c) && c != '(' {
                break;
            }
            i += c.len_utf8();
        }
        if i >= b.len() {
            return Ok(String::new());
        }
        if b[i] == b'#' || is_dash_comment(sql, i) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            if i + 2 < b.len() && b[i + 2] == b'!' {
                return Err(());
            }
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = if i + 1 < b.len() { i + 2 } else { b.len() };
            continue;
        }
        break;
    }
    let start = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    Ok(sql[start..i].to_ascii_uppercase())
}

const TX_BLOCKED_MSG: &str =
    "手动事务中不支持该语句（会结束或隐式提交事务），请使用提交/回滚按钮；DDL 请切换到自动提交模式";
pub(crate) const TX_GONE_MSG: &str = "事务会话已失效（连接已断开或事务已结束），请重新执行";

/// 按执行模式做语句级防线：Auto 不限制（保持 run_query 行为）；
/// ReadOnly 仅放行查询白名单（纯注释/纯空白视为无操作，返回 false 跳过不执行）；
/// Tx 拒绝会结束/隐式提交事务的语句、DDL 与 PREPARE/EXECUTE 一类绕过手段。
/// 返回 Ok(true)=允许执行，Ok(false)=无操作跳过，Err=拒绝。
fn check_stmt_mode(sql: &str, mode: StmtMode) -> Result<bool, String> {
    if mode == StmtMode::Auto {
        return Ok(true);
    }
    let kw = first_keyword(sql).map_err(|_| match mode {
        StmtMode::Tx => TX_BLOCKED_MSG,
        _ => "只读模式仅允许查询语句",
    })?;
    match mode {
        StmtMode::ReadOnly => {
            if kw.is_empty() {
                // 纯注释/纯空白：无操作，不送服务器（避免 SELECT 1; -- 说明 整批报错）
                Ok(false)
            } else if matches!(
                kw.as_str(),
                "SELECT"
                    | "SHOW"
                    | "DESC"
                    | "DESCRIBE"
                    | "EXPLAIN"
                    | "TABLE"
                    | "VALUES"
                    | "WITH"
                    | "CHECK"
            ) {
                Ok(true)
            } else {
                Err("只读模式仅允许查询语句".into())
            }
        }
        StmtMode::Tx => {
            if matches!(
                kw.as_str(),
                "COMMIT"
                    | "ROLLBACK"
                    | "BEGIN"
                    | "START"
                    | "SAVEPOINT"
                    | "RELEASE"
                    | "XA"
                    | "LOCK"
                    | "UNLOCK"
                    | "SET"
                    | "CREATE"
                    | "ALTER"
                    | "DROP"
                    | "RENAME"
                    | "TRUNCATE"
                    | "GRANT"
                    | "REVOKE"
                    | "ANALYZE"
                    | "OPTIMIZE"
                    | "REPAIR"
                    | "INSTALL"
                    | "UNINSTALL"
                    | "FLUSH"
                    | "RESET"
                    | "CALL"
                    | "LOAD"
                    | "HANDLER"
                    | "PREPARE"
                    | "EXECUTE"
                    | "DEALLOCATE"
                    | "IMPORT"
            ) {
                Err(TX_BLOCKED_MSG.into())
            } else {
                Ok(true)
            }
        }
        StmtMode::Auto => Ok(true),
    }
}

/// 逐条执行（run_query / run_readonly_query / tx_query 共用）：每条前检查取消标志与模式白名单，错误文案不变
pub(crate) async fn run_stmt_loop(
    pool: &MySqlPool,
    stmts: &[&str],
    state: &State<'_, QueryState>,
    mode: StmtMode,
) -> Result<Vec<StmtResult>, String> {
    let mut out = Vec::new();
    for (idx, stmt) in stmts.iter().enumerate() {
        if state.0.lock().unwrap().cancel {
            return Err("查询已取消".into());
        }
        if !check_stmt_mode(stmt, mode)? {
            continue; // 只读模式下的纯注释/空白片段：跳过不执行
        }
        let t0 = std::time::Instant::now();
        match exec_stmt(pool, stmt).await {
            Ok(mut r) => {
                r.ms = t0.elapsed().as_millis() as u64;
                out.push(r);
            }
            Err(e) => return Err(format!("第 {} 条语句执行失败：{}", idx + 1, e)),
        }
    }
    Ok(out)
}

/// 只读模式：单连接上开 START TRANSACTION READ ONLY，并且只放行查询关键字白名单；
/// 写语句/DDL/事务控制由白名单与 MySQL 只读事务双重拒绝；结束一律 ROLLBACK 并关池
#[tauri::command]
pub(crate) async fn run_readonly_query(
    sql: String,
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, String> {
    let stmts = split_stmts(&sql)?;
    {
        let mut ctl = state.0.lock().unwrap();
        ctl.cancel = false;
        ctl.thread_id = None;
    }
    let pool = pool_of_single(&host, port, &user, &password, Some(&default_db)).await?;
    let result: Result<Vec<StmtResult>, String> = async {
        sqlx::raw_sql("START TRANSACTION READ ONLY")
            .execute(&pool)
            .await
            .map_err(|e| e.to_string())?;
        let tid: u64 = sqlx::query_scalar("SELECT CONNECTION_ID()")
            .fetch_one(&pool)
            .await
            .map_err(|e| e.to_string())?;
        {
            let mut ctl = state.0.lock().unwrap();
            ctl.thread_id = Some(tid);
        }
        run_stmt_loop(&pool, &stmts, &state, StmtMode::ReadOnly).await
    }
    .await;
    let _ = sqlx::raw_sql("ROLLBACK").execute(&pool).await;
    {
        let mut ctl = state.0.lock().unwrap();
        ctl.thread_id = None;
        ctl.cancel = false;
    }
    pool.close().await;
    result
}

/// 停止执行：另开一条连接 KILL QUERY 正在跑的那条线程（同用户可 kill 自己的查询）
#[tauri::command]
pub(crate) async fn cancel_query(
    host: String,
    port: u16,
    user: String,
    password: String,
    state: State<'_, QueryState>,
) -> Result<(), String> {
    let tid = {
        let mut ctl = state.0.lock().unwrap();
        ctl.cancel = true;
        ctl.thread_id
    };
    let tid = match tid {
        Some(t) => t,
        None => return Ok(()),
    };
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let r = sqlx::query(&format!("KILL QUERY {}", tid))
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
                Err(msg)
            }
        }
    }
}

async fn exec_stmt(pool: &MySqlPool, sql: &str) -> Result<StmtResult, String> {
    if is_query_stmt(sql) {
        // raw_sql 走文本协议（COM_QUERY）：DATETIME/DECIMAL/JSON 等按服务器文本原样返回
        let rows = sqlx::raw_sql(sql)
            .fetch_all(pool)
            .await
            .map_err(|e| e.to_string())?;
        let mut cols = Vec::new();
        if let Some(first) = rows.first() {
            cols = first
                .columns()
                .iter()
                .map(|c| StmtCol {
                    name: c.name().to_string(),
                    ty: c.type_info().name().to_string(),
                })
                .collect();
        } else if let Ok(desc) = pool.describe(sql).await {
            // 0 行结果拿不到首行元数据 → 走 COM_STMT_PREPARE 探测列定义（SHOW CREATE 等不可 prepare 的语句退回空列）
            cols = desc
                .columns()
                .iter()
                .map(|c| StmtCol {
                    name: c.name().to_string(),
                    ty: c.type_info().name().to_string(),
                })
                .collect();
        }
        let mut out = Vec::new();
        let mut truncated = false;
        if !cols.is_empty() {
            for r in rows.iter() {
                if out.len() >= ROW_CAP {
                    truncated = true;
                    break;
                }
                out.push(
                    (0..cols.len())
                        .map(|i| cell_json(r, i, &cols[i].ty))
                        .collect(),
                );
            }
        }
        Ok(StmtResult {
            kind: "select",
            columns: cols,
            rows: out,
            affected: None,
            truncated,
            ms: 0,
        })
    } else {
        let res = sqlx::raw_sql(sql)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
        Ok(StmtResult {
            kind: "dml",
            columns: vec![],
            rows: vec![],
            affected: Some(res.rows_affected()),
            truncated: false,
            ms: 0,
        })
    }
}

/// 单元格序列化：NULL→null；整数/浮点→数字；日期时间/DECIMAL/字符串等→字符串
pub(crate) fn cell_json(r: &sqlx::mysql::MySqlRow, i: usize, ty: &str) -> serde_json::Value {
    use serde_json::Value;
    use sqlx::types::chrono::{DateTime, Local, NaiveDate, NaiveDateTime, Utc};
    use sqlx::types::{Decimal, Json};
    let s = |v: String| Value::String(v);
    match ty {
        "NULL" => Value::Null,
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT" => r
            .try_get::<Option<i64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "TINYINT UNSIGNED" | "SMALLINT UNSIGNED" | "MEDIUMINT UNSIGNED" | "INT UNSIGNED"
        | "BIGINT UNSIGNED" => r
            .try_get::<Option<u64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        // TINYINT(1) 被 sqlx 命名为 BOOLEAN；先按有符号解，失败再按无符号解，避免非空被吞成 NULL
        "BOOLEAN" => r
            .try_get::<Option<i64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .or_else(|_| {
                r.try_get::<Option<u64>, _>(i)
                    .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            })
            .unwrap_or(Value::Null),
        "YEAR" => r
            .try_get::<Option<u16>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .or_else(|_| {
                r.try_get::<Option<i32>, _>(i)
                    .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            })
            .unwrap_or(Value::Null),
        "FLOAT" | "DOUBLE" => r
            .try_get::<Option<f64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "DATE" => r
            .try_get::<Option<NaiveDate>, _>(i)
            .map(|o| o.map(|d| s(d.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "DATETIME" => r
            .try_get::<Option<NaiveDateTime>, _>(i)
            .map(|o| o.map(|d| s(d.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        // TIMESTAMP：sqlx 的 NaiveDateTime 只兼容 DATETIME 列类型，对 TIMESTAMP 直接 try_get 会类型失配；
        // 连接不发送 time_zone（见 connect_options），MySQL 按会话时区返回墙钟文本；DateTime<Utc> 解码只是把
        // 该墙钟按 UTC 装填、不做换算，取 naive_utc() 即原样墙钟字符串（与 MySQL 客户端会话一致）；失败再退回 Local。
        "TIMESTAMP" => r
            .try_get::<Option<DateTime<Utc>>, _>(i)
            .map(|o| {
                o.map(|d| s(d.naive_utc().to_string()))
                    .unwrap_or(Value::Null)
            })
            .or_else(|_| {
                r.try_get::<Option<DateTime<Local>>, _>(i).map(|o| {
                    o.map(|d| s(d.naive_local().to_string()))
                        .unwrap_or(Value::Null)
                })
            })
            .unwrap_or(Value::Null),
        "TIME" => r
            .try_get::<Option<sqlx::mysql::types::MySqlTime>, _>(i)
            .map(|o| o.map(|t| s(t.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "DECIMAL" => r
            .try_get::<Option<Decimal>, _>(i)
            .map(|o| o.map(|d| s(d.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "JSON" => r
            .try_get::<Option<Json<serde_json::Value>>, _>(i)
            .map(|o| o.map(|v| s(v.0.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        _ => r
            .try_get::<Option<String>, _>(i)
            .map(|o| o.map(Value::String).unwrap_or(Value::Null))
            .unwrap_or_else(|_| {
                // 二进制列（BLOB/VARBINARY 等）：按 UTF-8 有损展示
                r.try_get::<Option<Vec<u8>>, _>(i)
                    .map(|o| {
                        o.map(|b| Value::String(String::from_utf8_lossy(&b).into_owned()))
                            .unwrap_or(Value::Null)
                    })
                    .unwrap_or(Value::Null)
            }),
    }
}

/// BIGINT / BIGINT UNSIGNED 超出 JS Number 安全范围（2^53-1），统一转十进制字符串；NULL 保持 null
pub(crate) fn bigint_strings(cols: &[StmtCol], rows: &mut [Vec<serde_json::Value>]) {
    let bigint_cols: Vec<usize> = cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.ty == "BIGINT" || c.ty == "BIGINT UNSIGNED")
        .map(|(i, _)| i)
        .collect();
    for row in rows.iter_mut() {
        for &i in &bigint_cols {
            if let Some(cell) = row.get_mut(i) {
                if let serde_json::Value::Number(n) = cell {
                    *cell = serde_json::Value::String(n.to_string());
                }
            }
        }
    }
}
