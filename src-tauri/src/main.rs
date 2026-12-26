#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use sqlx::mysql::MySqlPool;
use sqlx::Executor;
use sqlx::Row;
use sqlx::Column;
use sqlx::TypeInfo;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::State;

#[derive(Serialize, Deserialize, Clone)]
struct Datasource {
    id: String,
    name: String,
    host: String,
    port: u16,
    user: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    default_db: String,
}

#[derive(Serialize)]
struct ColumnInfo {
    name: String,
    ty: String,
    pk: bool,
    uq: bool,
}

fn config_path() -> std::path::PathBuf {
    // ponytail: 项目根 datasources.json —— exe 位于 <root>/src-tauri/target/release/，向上三层；
    // 目录结构不符时退回 exe 同目录。不放 target/ 内，避免 cargo clean 误删用户配置。
    let exe = std::env::current_exe().expect("no exe path");
    let dir = exe.parent().expect("no exe dir");
    let root = dir
        .ancestors()
        .nth(3)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.to_path_buf());
    root.join("datasources.json")
}

fn esc_id(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

fn connect_options(host: &str, port: u16, user: &str, password: &str, db: Option<&str>) -> sqlx::mysql::MySqlConnectOptions {
    let mut o = sqlx::mysql::MySqlConnectOptions::new()
        .host(host)
        .port(port)
        .username(user)
        .password(password)
        // sqlx 默认 SET time_zone='+00:00'，会让 TIMESTAMP 读出/写入偏离 MySQL 客户端与服务器默认会话时区；
        // 显式不发送 time_zone，沿用服务器会话时区（与 mysql CLI/常规客户端一致），
        // 使 table_rows / 全表与单页导出 / table_apply_edits 的时间文本读写往返保持一致。
        .timezone(None::<String>);
    if let Some(d) = db {
        if !d.is_empty() {
            o = o.database(d);
        }
    }
    o
}

async fn pool_of(host: &str, port: u16, user: &str, password: &str, db: Option<&str>) -> Result<MySqlPool, String> {
    MySqlPool::connect_with(connect_options(host, port, user, password, db)).await.map_err(|e| e.to_string())
}

/// 单连接池：CONNECTION_ID() 与随后语句必须落在同一条 MySQL 连接上，KILL QUERY 才能命中
async fn pool_of_single(host: &str, port: u16, user: &str, password: &str, db: Option<&str>) -> Result<MySqlPool, String> {
    sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(1)
        .connect_with(connect_options(host, port, user, password, db))
        .await
        .map_err(|e| e.to_string())
}

/// 手动事务专用单连接池：min=1 且关闭 idle_timeout / max_lifetime，池 reaper 不会回收、换掉事务连接
async fn pool_for_tx(host: &str, port: u16, user: &str, password: &str, db: &str) -> Result<MySqlPool, String> {
    sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(connect_options(host, port, user, password, Some(db)))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn load_datasources() -> Result<Vec<Datasource>, String> {
    let p = config_path();
    if !p.exists() {
        return Ok(vec![]);
    }
    let s = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
    if s.trim().is_empty() {
        return Ok(vec![]);
    }
    serde_json::from_str(&s).map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_datasources(list: Vec<Datasource>) -> Result<(), String> {
    let s = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    std::fs::write(config_path(), s).map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_connection(host: String, port: u16, user: String, password: String) -> Result<String, String> {
    let start = std::time::Instant::now();
    let pool = pool_of(&host, port, &user, &password, None).await?;
    sqlx::query("SELECT 1").execute(&pool).await.map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(format!("已成功 · {} ms", start.elapsed().as_millis()))
}

#[tauri::command]
async fn list_databases(host: String, port: u16, user: String, password: String) -> Result<Vec<String>, String> {
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let rows: Vec<(String,)> = sqlx::query_as("SHOW DATABASES").fetch_all(&pool).await.map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

#[tauri::command]
async fn list_tables(host: String, port: u16, user: String, password: String, db: String) -> Result<Vec<String>, String> {
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let sql = format!("SHOW TABLES FROM {}", esc_id(&db));
    let rows: Vec<(String,)> = sqlx::query_as(&sql).fetch_all(&pool).await.map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

#[tauri::command]
async fn list_columns(host: String, port: u16, user: String, password: String, db: String, table: String) -> Result<Vec<ColumnInfo>, String> {
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let sql = format!("SHOW COLUMNS FROM {}.{}", esc_id(&db), esc_id(&table));
    let rows = sqlx::query(&sql).fetch_all(&pool).await.map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows
        .iter()
        .map(|r| ColumnInfo {
            name: r.try_get::<String, _>("Field").unwrap_or_default(),
            ty: r.try_get::<String, _>("Type").unwrap_or_default(),
            pk: r.try_get::<Option<String>, _>("Key").ok().flatten().as_deref() == Some("PRI"),
            uq: r.try_get::<Option<String>, _>("Key").ok().flatten().as_deref() == Some("UNI"),
        })
        .collect())
}

/* ============ 控制台真实执行（run_query） ============ */

const ROW_CAP: usize = 500;

/// 当前正在执行的查询（供 cancel_query KILL QUERY 用）
#[derive(Default)]
struct QueryCtl {
    thread_id: Option<u64>,
    cancel: bool,
}

struct QueryState(Mutex<QueryCtl>);

#[derive(Serialize)]
struct StmtCol {
    name: String,
    ty: String,
}

#[derive(Serialize)]
struct StmtResult {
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
            "SELECT" | "SHOW" | "DESC" | "DESCRIBE" | "EXPLAIN" | "WITH" | "TABLE" | "VALUES"
                | "CHECK" | "ANALYZE"
        ),
        Err(_) => false,
    }
}

#[tauri::command]
async fn run_query(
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

fn split_stmts(sql: &str) -> Result<Vec<&str>, String> {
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
enum StmtMode {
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

const TX_BLOCKED_MSG: &str = "手动事务中不支持该语句（会结束或隐式提交事务），请使用提交/回滚按钮；DDL 请切换到自动提交模式";
const TX_GONE_MSG: &str = "事务会话已失效（连接已断开或事务已结束），请重新执行";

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
            } else if matches!(kw.as_str(), "SELECT" | "SHOW" | "DESC" | "DESCRIBE" | "EXPLAIN" | "TABLE" | "VALUES" | "WITH" | "CHECK") {
                Ok(true)
            } else {
                Err("只读模式仅允许查询语句".into())
            }
        }
        StmtMode::Tx => {
            if matches!(
                kw.as_str(),
                "COMMIT" | "ROLLBACK" | "BEGIN" | "START" | "SAVEPOINT" | "RELEASE" | "XA" | "LOCK"
                    | "UNLOCK" | "SET" | "CREATE" | "ALTER" | "DROP" | "RENAME" | "TRUNCATE"
                    | "GRANT" | "REVOKE" | "ANALYZE" | "OPTIMIZE" | "REPAIR" | "INSTALL"
                    | "UNINSTALL" | "FLUSH" | "RESET" | "CALL" | "LOAD" | "HANDLER"
                    | "PREPARE" | "EXECUTE" | "DEALLOCATE" | "IMPORT"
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
async fn run_stmt_loop(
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
async fn run_readonly_query(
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

/* ============ 手动事务会话（每个会话独占一条永不自动回收的连接） ============ */

#[derive(Clone)]
struct TxSession {
    pool: MySqlPool,
    conn_id: u64,
}

struct TxState(Mutex<HashMap<String, TxSession>>);

static TX_SEQ: AtomicU64 = AtomicU64::new(1);

#[tauri::command]
async fn tx_open(
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, TxState>,
) -> Result<String, String> {
    // 事务专用池：min=1、无 idle_timeout / max_lifetime，连接不会被池 reaper 回收换成新连接
    let pool = pool_for_tx(&host, port, &user, &password, &default_db).await?;
    if let Err(e) = sqlx::raw_sql("START TRANSACTION").execute(&pool).await {
        pool.close().await;
        return Err(e.to_string());
    }
    // 记下事务所在连接；以后每次操作前校验，连接一旦换过就作废会话（绝不能在新连接上继续）
    let conn_id: u64 = match sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&pool).await {
        Ok(id) => id,
        Err(e) => {
            pool.close().await;
            return Err(e.to_string());
        }
    };
    let id = format!("tx-{}", TX_SEQ.fetch_add(1, Ordering::Relaxed));
    {
        let mut map = state.0.lock().unwrap();
        map.insert(id.clone(), TxSession { pool, conn_id });
    }
    Ok(id)
}

/// 校验会话仍绑在 tx_open 时那条连接上；失效则移除、关池并返回 false
async fn tx_alive(state: &TxState, session_id: &str, session: &TxSession) -> bool {
    let cur: Result<u64, _> = sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&session.pool).await;
    if matches!(cur, Ok(id) if id == session.conn_id) {
        return true;
    }
    state.0.lock().unwrap().remove(session_id);
    session.pool.close().await;
    false
}

#[tauri::command]
async fn tx_query(
    session_id: String,
    sql: String,
    state: State<'_, TxState>,
    qstate: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, String> {
    let stmts = split_stmts(&sql)?;
    let session = {
        let map = state.0.lock().unwrap();
        match map.get(&session_id) {
            Some(s) => s.clone(),
            None => return Err("事务会话不存在或已关闭".into()),
        }
    };
    {
        let mut ctl = qstate.0.lock().unwrap();
        ctl.cancel = false;
        ctl.thread_id = None;
    }
    let result: Result<Vec<StmtResult>, String> = async {
        if !tx_alive(&state, &session_id, &session).await {
            return Err(TX_GONE_MSG.into());
        }
        {
            let mut ctl = qstate.0.lock().unwrap();
            ctl.thread_id = Some(session.conn_id);
        }
        // 手动事务模式：禁止事务控制/隐式提交语句，逐条执行且失败不关会话
        run_stmt_loop(&session.pool, &stmts, &qstate, StmtMode::Tx).await
    }
    .await;
    {
        let mut ctl = qstate.0.lock().unwrap();
        ctl.thread_id = None;
        ctl.cancel = false;
    }
    result
}

#[tauri::command]
async fn tx_commit(session_id: String, state: State<'_, TxState>) -> Result<(), String> {
    let session = { state.0.lock().unwrap().remove(&session_id) };
    let session = match session {
        Some(p) => p,
        None => return Err("没有进行中的事务".into()),
    };
    // 已从 map 移除；连接失效时不能假装提交成功，直接报错并关池
    if !tx_alive(&state, &session_id, &session).await {
        return Err(TX_GONE_MSG.into());
    }
    let r = sqlx::raw_sql("COMMIT").execute(&session.pool).await.map_err(|e| e.to_string());
    // 无论 COMMIT 成败都关池：失败时连接被丢弃，服务器回滚未提交事务，不悬挂
    session.pool.close().await;
    r.map(|_| ())
}

#[tauri::command]
async fn tx_rollback(session_id: String, state: State<'_, TxState>) -> Result<(), String> {
    let session = { state.0.lock().unwrap().remove(&session_id) };
    let session = match session {
        Some(p) => p,
        None => return Ok(()),
    };
    let r = sqlx::raw_sql("ROLLBACK").execute(&session.pool).await.map_err(|e| e.to_string());
    session.pool.close().await;
    r.map(|_| ())
}

/// 页面刷新/重载后前端丢失旧手动事务会话 id（O-1）：整体取出全部遗留会话（不持锁跨 await），
/// 逐个尽力 ROLLBACK 并关连接以释放行锁；单个 ROLLBACK 失败也继续清其余会话。返回关闭数量。
async fn tx_reset_all_impl(state: &TxState) -> u64 {
    let sessions: Vec<TxSession> = {
        let mut map = state.0.lock().unwrap();
        map.drain().map(|(_, s)| s).collect()
    };
    let count = sessions.len() as u64;
    for s in sessions {
        // 失败也继续：close 会丢弃连接，服务器随连接关闭自动回滚未提交事务
        let _ = sqlx::raw_sql("ROLLBACK").execute(&s.pool).await;
        s.pool.close().await;
    }
    count
}

/// 清空全部后端手动事务会话（应用启动恢复前调用一次，清理页面重载遗留的未提交事务/行锁）
#[tauri::command]
async fn tx_reset_all(state: State<'_, TxState>) -> Result<u64, String> {
    Ok(tx_reset_all_impl(&state).await)
}

/// 停止执行：另开一条连接 KILL QUERY 正在跑的那条线程（同用户可 kill 自己的查询）
#[tauri::command]
async fn cancel_query(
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
    let r = sqlx::query(&format!("KILL QUERY {}", tid)).execute(&pool).await;
    pool.close().await;
    match r {
        Ok(_) => Ok(()),
        Err(e) => {
            let msg = e.to_string();
            // 1094 = 线程已结束（查询刚好跑完），对用户来说等同已停止
            if msg.contains("1094") { Ok(()) } else { Err(msg) }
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
                out.push((0..cols.len()).map(|i| cell_json(r, i, &cols[i].ty)).collect());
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
        let res = sqlx::raw_sql(sql).execute(pool).await.map_err(|e| e.to_string())?;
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
fn cell_json(r: &sqlx::mysql::MySqlRow, i: usize, ty: &str) -> serde_json::Value {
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
            .map(|o| o.map(|d| s(d.naive_utc().to_string())).unwrap_or(Value::Null))
            .or_else(|_| {
                r.try_get::<Option<DateTime<Local>>, _>(i)
                    .map(|o| o.map(|d| s(d.naive_local().to_string())).unwrap_or(Value::Null))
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
fn bigint_strings(cols: &[StmtCol], rows: &mut [Vec<serde_json::Value>]) {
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

/* ============ 表数据编辑（table_meta / table_rows / table_apply_edits） ============ */

#[derive(Serialize)]
struct TableColumnMeta {
    name: String,
    ty: String,
    nullable: bool,
    #[serde(rename = "default")]
    default_value: Option<String>,
    extra: String,
    pk: bool,
    auto: bool,
    generated: bool,
    binary: bool,
}

/// 按 Type 的基础类型（'(' 之前，忽略大小写）判断二进制类列；enum/set/json/char/varchar/text 等不算
fn is_binary_type(ty: &str) -> bool {
    binary_display_expr("", ty).is_some()
}

/// 二进制类列的只读展示表达式（按 Type 基础类型，'(' 之前忽略大小写）；非二进制列返回 None。
/// NULL 经 CONCAT/HEX/BIN/ST_AsText 自然保持 NULL；仅用于 SELECT 展示，WHERE/ORDER BY 仍用原列。
fn binary_display_expr(col: &str, ty: &str) -> Option<String> {
    let c = esc_id(col);
    let base = ty.split('(').next().unwrap_or("").trim().to_ascii_lowercase();
    match base.as_str() {
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => {
            Some(format!("CONCAT('0x', HEX({}))", c))
        }
        "bit" => Some(format!("CONCAT('0b', BIN({}))", c)),
        "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
        | "multipolygon" | "geometrycollection" | "geomcollection" => Some(format!("ST_AsText({})", c)),
        _ => None,
    }
}

#[derive(Serialize)]
struct TableMeta {
    columns: Vec<TableColumnMeta>,
    pk: Vec<String>,
    editable: bool,
    reason: String,
}

/// SHOW FULL COLUMNS + information_schema.TABLES：仅 BASE TABLE 且有主键时可编辑
async fn read_table_meta(pool: &MySqlPool, db: &str, table: &str) -> Result<TableMeta, String> {
    let table_type: Option<String> = sqlx::query_scalar(
        "SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(db)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    let table_type = match table_type {
        Some(t) => t,
        None => return Err(format!("表 {}.{} 不存在", esc_id(db), esc_id(table))),
    };
    let sql = format!("SHOW FULL COLUMNS FROM {}.{}", esc_id(db), esc_id(table));
    let rows = sqlx::query(&sql).fetch_all(pool).await.map_err(|e| e.to_string())?;
    let mut columns = Vec::with_capacity(rows.len());
    let mut pk = Vec::new();
    for r in rows.iter() {
        let name: String = r.try_get("Field").map_err(|e| e.to_string())?;
        let ty: String = r.try_get("Type").map_err(|e| e.to_string())?;
        let extra: String = r
            .try_get::<Option<String>, _>("Extra")
            .map(|o| o.unwrap_or_default())
            .unwrap_or_default();
        let default_value: Option<String> = r
            .try_get::<Option<String>, _>("Default")
            .map_err(|e| e.to_string())?;
        let is_pk = r.try_get::<Option<String>, _>("Key").ok().flatten().as_deref() == Some("PRI");
        let nullable = r.try_get::<Option<String>, _>("Null").ok().flatten().as_deref() == Some("YES");
        let up = extra.to_ascii_uppercase();
        // 只认 VIRTUAL/STORED GENERATED；DEFAULT_GENERATED（如 CURRENT_TIMESTAMP）仍可编辑
        let generated = up.contains("VIRTUAL GENERATED") || up.contains("STORED GENERATED");
        let auto = up.contains("AUTO_INCREMENT");
        let binary = is_binary_type(&ty);
        if is_pk {
            pk.push(name.clone());
        }
        columns.push(TableColumnMeta {
            name,
            ty,
            nullable,
            default_value,
            extra,
            pk: is_pk,
            auto,
            generated,
            binary,
        });
    }
    let is_base = table_type.eq_ignore_ascii_case("BASE TABLE");
    let binary_pk = columns.iter().any(|c| c.pk && c.binary);
    let editable = is_base && !pk.is_empty() && !binary_pk;
    let reason = if editable {
        String::new()
    } else if !is_base {
        if table_type.to_ascii_uppercase().contains("VIEW") {
            "视图只读".to_string()
        } else {
            format!("{} 只读", table_type)
        }
    } else if binary_pk {
        "主键为二进制类型，只读".to_string()
    } else {
        "无主键，只读".to_string()
    };
    Ok(TableMeta { columns, pk, editable, reason })
}

#[tauri::command]
async fn table_meta(host: String, port: u16, user: String, password: String, db: String, table: String) -> Result<TableMeta, String> {
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result = read_table_meta(&pool, &db, &table).await;
    pool.close().await;
    result
}

#[derive(Serialize)]
struct TableRows {
    columns: Vec<StmtCol>,
    rows: Vec<Vec<serde_json::Value>>,
    total: u64,
    limit: u32,
    offset: u32,
}

/// 引号感知的顶层分号检测：单引号/双引号/反引号内部（含 ''/""/`` 双写转义）的 `;` 放行；
/// 不把反斜杠当转义（避免与 NO_BACKSLASH_ESCAPES 误判）；prepared 单语句协议是最终安全兜底
fn has_top_level_semicolon(s: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match quote {
            Some(q) if c == q => {
                if it.peek() == Some(&q) {
                    it.next();
                } else {
                    quote = None;
                }
            }
            Some(_) => {}
            None => match c {
                '\'' | '"' | '`' => quote = Some(c),
                ';' => return true,
                _ => {}
            },
        }
    }
    false
}

/// where_expr / order_expr 是用户原始 SQL 片段（DataGrip 风格），空/纯空白忽略；limit 钳制 1..=ROW_CAP。
/// 数据查询走 prepared 单语句（拒绝多语句）；显式列出 SHOW FULL COLUMNS 的全部列（含 INVISIBLE）；
/// 无 order_expr 且有主键时默认按主键 ASC 排序；count 与数据在同一只读事务中读取。
#[tauri::command]
async fn table_rows(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<TableRows, String> {
    let lim = limit.clamp(1, ROW_CAP as u32);
    let where_frag = where_expr.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let order_frag = order_expr.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon) || order_frag.is_some_and(has_top_level_semicolon) {
        return Err("WHERE/ORDER BY 不能包含分号或多条语句".to_string());
    }
    let from = format!("{}.{}", esc_id(&db), esc_id(&table));
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result: Result<TableRows, String> = async {
        let meta = read_table_meta(&pool, &db, &table).await?;
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag.map(|w| format!(" WHERE (\n{}\n)", w)).unwrap_or_default();
        let order_sql = if let Some(o) = order_frag {
            format!(" ORDER BY {}", o)
        } else if !meta.pk.is_empty() {
            // 分页顺序稳定：无 order_expr 时默认按主键 ASC 排序
            format!(
                " ORDER BY {}",
                meta.pk.iter().map(|c| format!("{} ASC", esc_id(c))).collect::<Vec<_>>().join(", ")
            )
        } else {
            String::new()
        };
        // 二进制类列只读展示：HEX/BIN/ST_AsText 表达式保留原列名 alias，其余列原样；WHERE/ORDER BY/COUNT 不受影响
        let col_list = meta
            .columns
            .iter()
            .map(|c| match binary_display_expr(&c.name, &c.ty) {
                Some(expr) => format!("{} AS {}", expr, esc_id(&c.name)),
                None => esc_id(&c.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
        // LIMIT 独立成行：order_expr 以 -- / # 行注释结尾时不会吞掉 LIMIT
        let data_sql = format!("SELECT {} FROM {}{}{}\nLIMIT {} OFFSET {}", col_list, from, where_sql, order_sql, lim, offset);
        // 单连接池上开启只读事务：COUNT 与数据 SELECT 看到同一个快照
        let mut tx = pool.begin_with("START TRANSACTION READ ONLY").await.map_err(|e| e.to_string())?;
        let run: Result<TableRows, String> = async {
            let row = sqlx::query(&count_sql).fetch_one(&mut *tx).await.map_err(|e| e.to_string())?;
            let total = row
                .try_get::<i64, _>(0)
                .map(|v| v as u64)
                .or_else(|_| row.try_get::<u64, _>(0))
                .map_err(|e| e.to_string())?;
            // prepared 单语句协议：天然拒绝分号后的第二条语句（raw_sql 带 CLIENT_MULTI_STATEMENTS，禁用）
            let fetched = sqlx::query(&data_sql).fetch_all(&mut *tx).await.map_err(|e| e.to_string())?;
            let mut cols: Vec<StmtCol> = Vec::new();
            if let Some(first) = fetched.first() {
                cols = first
                    .columns()
                    .iter()
                    .map(|c| StmtCol {
                        name: c.name().to_string(),
                        ty: c.type_info().name().to_string(),
                    })
                    .collect();
            } else if let Ok(desc) = (&mut *tx).describe(&data_sql).await {
                // 0 行结果拿不到首行元数据 → 同 exec_stmt 用 COM_STMT_PREPARE 探测列定义
                cols = desc
                    .columns()
                    .iter()
                    .map(|c| StmtCol {
                        name: c.name().to_string(),
                        ty: c.type_info().name().to_string(),
                    })
                    .collect();
            }
            let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
            if !cols.is_empty() {
                for r in fetched.iter() {
                    if rows.len() >= ROW_CAP {
                        break;
                    }
                    rows.push((0..cols.len()).map(|i| cell_json(r, i, &cols[i].ty)).collect());
                }
            }
            // B1：BIGINT / BIGINT UNSIGNED 超出 JS Number 安全范围（2^53-1），只在 table_rows 结果转十进制字符串；NULL 保持 null
            bigint_strings(&cols, &mut rows);
            Ok(TableRows {
                columns: cols,
                rows,
                total,
                limit: lim,
                offset,
            })
        }
        .await;
        match run {
            Ok(r) => {
                tx.commit().await.map_err(|e| format!("提交只读事务失败：{}", e))?;
                Ok(r)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }
    .await;
    pool.close().await;
    result
}

#[derive(Serialize)]
struct TableValues {
    values: Vec<Option<String>>,
    truncated: bool,
}

/// 列头按值筛选：返回该列 DISTINCT 值（JSON string 或 null；数字统一转十进制字符串，避免 JS 丢 BIGINT）。
/// where_expr 沿用 table_rows 的原始 SQL 片段约定；limit 钳制 1..=200，多取 1 条判断 truncated。
#[tauri::command]
async fn table_values(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    column: String,
    where_expr: Option<String>,
    limit: u32,
) -> Result<TableValues, String> {
    let lim = limit.clamp(1, 200);
    let where_frag = where_expr.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result: Result<TableValues, String> = async {
        let meta = read_table_meta(&pool, &db, &table).await?;
        let col = meta
            .columns
            .iter()
            .find(|c| c.name == column)
            .ok_or_else(|| format!("列 {} 不存在", esc_id(&column)))?;
        if col.binary {
            return Err("二进制列不支持按值筛选".to_string());
        }
        if where_frag.is_some_and(has_top_level_semicolon) {
            return Err("WHERE 不能包含分号或多条语句".to_string());
        }
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag.map(|w| format!(" WHERE (\n{}\n)", w)).unwrap_or_default();
        // 统一 CAST 成字符串再 DISTINCT/ORDER BY（别名 val）：BIGINT/日期/YEAR/BOOLEAN 等不丢不错，NULL 仍为 NULL；
        // WHERE 仍用原列。prepared 单语句：CAST 不被该列类型支持时数据库错误原样返回。
        // COLLATE utf8mb4_bin：按二进制排序规则去重/排序，避免连接默认 ci 排序规则把仅大小写/重音不同的值合并
        let cast_expr = format!("CAST({} AS CHAR) COLLATE utf8mb4_bin", esc_id(&column));
        let sql = format!(
            "SELECT DISTINCT {} AS val FROM {}.{}{} ORDER BY val ASC LIMIT {}",
            cast_expr, esc_id(&db), esc_id(&table), where_sql, lim + 1
        );
        let fetched = sqlx::query(&sql).fetch_all(&pool).await.map_err(|e| e.to_string())?;
        let mut values = Vec::with_capacity(fetched.len().min(lim as usize));
        for r in fetched.iter() {
            if values.len() >= lim as usize {
                break;
            }
            // CAST AS CHAR 结果：NULL→None，其余按字符串原样取出。
            // MySQL 5.7 对 CAST(... AS CHAR) COLLATE utf8mb4_bin 返回 VARBINARY：先按 String 解，失败按字节解再转 UTF-8；
            // 两种解码都失败时返回解码错误，不吞成 NULL。
            match r.try_get::<Option<String>, _>(0) {
                Ok(v) => values.push(v),
                Err(_) => match r.try_get::<Option<Vec<u8>>, _>(0) {
                    Ok(v) => values.push(v.map(|b| String::from_utf8_lossy(&b).into_owned())),
                    Err(e) => return Err(e.to_string()),
                },
            }
        }
        Ok(TableValues { values, truncated: fetched.len() > lim as usize })
    }
    .await;
    pool.close().await;
    result
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CellVal {
    col: String,
    val: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowUpdate {
    #[serde(default)]
    pk: Vec<CellVal>,
    #[serde(default)]
    set: Vec<CellVal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowDelete {
    #[serde(default)]
    pk: Vec<CellVal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowInsert {
    #[serde(default)]
    values: Vec<CellVal>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TableEdits {
    #[serde(default)]
    updates: Vec<RowUpdate>,
    #[serde(default)]
    deletes: Vec<RowDelete>,
    #[serde(default)]
    inserts: Vec<RowInsert>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EditResult {
    updated: u64,
    deleted: u64,
    inserted: u64,
}

/// 校验 pk 恰好覆盖全部主键列（顺序不限、不重不漏），返回 列名→绑定值
fn pk_bindings(
    label: &str,
    pk: &[CellVal],
    cols: &HashMap<&str, &TableColumnMeta>,
    pk_cols: &[String],
) -> Result<HashMap<String, Option<String>>, String> {
    let pk_set: HashSet<&str> = pk_cols.iter().map(|s| s.as_str()).collect();
    let mut map: HashMap<String, Option<String>> = HashMap::new();
    for c in pk {
        if !cols.contains_key(c.col.as_str()) {
            return Err(format!("{}失败：列 {} 不存在", label, esc_id(&c.col)));
        }
        if !pk_set.contains(c.col.as_str()) {
            return Err(format!(
                "{}失败：{} 不是主键列，主键必须恰好包含全部主键列（{}）",
                label,
                esc_id(&c.col),
                pk_cols.join(", ")
            ));
        }
        if map.insert(c.col.clone(), c.val.clone()).is_some() {
            return Err(format!("{}失败：主键列 {} 重复", label, esc_id(&c.col)));
        }
    }
    if map.len() != pk_cols.len() {
        let missing: Vec<&str> = pk_cols.iter().filter(|c| !map.contains_key(c.as_str())).map(|c| c.as_str()).collect();
        return Err(format!("{}失败：主键缺少列（{}），主键必须恰好包含全部主键列", label, missing.join(", ")));
    }
    Ok(map)
}

/// 整批编辑在单个 MySQL 事务中按 deletes → updates → inserts 执行；任一失败整体回滚
#[tauri::command]
async fn table_apply_edits(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    edits: TableEdits,
) -> Result<EditResult, String> {
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result: Result<EditResult, String> = async {
        let meta = read_table_meta(&pool, &db, &table).await?;
        if !meta.editable {
            return Err(if meta.reason.is_empty() { "表只读".to_string() } else { meta.reason.clone() });
        }
        let cols: HashMap<&str, &TableColumnMeta> = meta.columns.iter().map(|c| (c.name.as_str(), c)).collect();
        let full = format!("{}.{}", esc_id(&db), esc_id(&table));
        let pk_where = meta.pk.iter().map(|c| format!("{} = ?", esc_id(c))).collect::<Vec<_>>().join(" AND ");
        let mut tx = pool.begin().await.map_err(|e| format!("开启事务失败：{}", e))?;
        let run: Result<EditResult, String> = async {
            let (mut updated, mut deleted, mut inserted) = (0u64, 0u64, 0u64);
            for (i, d) in edits.deletes.iter().enumerate() {
                let label = format!("第 {} 条删除", i + 1);
                let vals = pk_bindings(&label, &d.pk, &cols, &meta.pk)?;
                let sql = format!("DELETE FROM {} WHERE {}", full, pk_where);
                let mut q = sqlx::query(&sql);
                for c in &meta.pk {
                    q = q.bind(vals[c.as_str()].clone());
                }
                let res = q.execute(&mut *tx).await.map_err(|e| format!("{}失败：{}", label, e))?;
                if res.rows_affected() != 1 {
                    return Err(format!(
                        "{}失败：应删除 1 行，实际影响 {} 行（可能已被修改或删除）",
                        label,
                        res.rows_affected()
                    ));
                }
                deleted += 1;
            }
            for (i, u) in edits.updates.iter().enumerate() {
                let label = format!("第 {} 条更新", i + 1);
                if u.set.is_empty() {
                    return Err(format!("{}失败：没有要修改的列", label));
                }
                for c in &u.set {
                    let m = cols
                        .get(c.col.as_str())
                        .ok_or_else(|| format!("{}失败：列 {} 不存在", label, esc_id(&c.col)))?;
                    if m.generated {
                        return Err(format!("{}失败：列 {} 是生成列，不能写入", label, esc_id(&c.col)));
                    }
                    if m.binary {
                        return Err(format!("{}失败：列 {} 为二进制类型，不能写入", label, esc_id(&c.col)));
                    }
                }
                let vals = pk_bindings(&label, &u.pk, &cols, &meta.pk)?;
                // 先锁定并确认目标行存在（原主键值定位）
                let find_sql = format!("SELECT 1 FROM {} WHERE {} FOR UPDATE", full, pk_where);
                let mut q = sqlx::query(&find_sql);
                for c in &meta.pk {
                    q = q.bind(vals[c.as_str()].clone());
                }
                let found = q.fetch_optional(&mut *tx).await.map_err(|e| format!("{}失败：{}", label, e))?;
                if found.is_none() {
                    return Err(format!("{}要定位的行不存在（可能已被修改或删除）", label));
                }
                let set_sql = u.set.iter().map(|c| format!("{} = ?", esc_id(&c.col))).collect::<Vec<_>>().join(", ");
                let sql = format!("UPDATE {} SET {} WHERE {}", full, set_sql, pk_where);
                let mut q = sqlx::query(&sql);
                for c in &u.set {
                    q = q.bind(c.val.clone());
                }
                for c in &meta.pk {
                    q = q.bind(vals[c.as_str()].clone());
                }
                q.execute(&mut *tx).await.map_err(|e| format!("{}失败：{}", label, e))?;
                // MySQL 对“值未变化”的行报 rows_affected=0，但行已锁定存在，不算错；按成功更新 1 行计数
                updated += 1;
            }
            for (i, ins) in edits.inserts.iter().enumerate() {
                let label = format!("第 {} 条新增", i + 1);
                for c in &ins.values {
                    let m = cols
                        .get(c.col.as_str())
                        .ok_or_else(|| format!("{}失败：列 {} 不存在", label, esc_id(&c.col)))?;
                    if m.generated {
                        return Err(format!("{}失败：列 {} 是生成列，不能写入", label, esc_id(&c.col)));
                    }
                    if m.binary {
                        return Err(format!("{}失败：列 {} 为二进制类型，不能写入", label, esc_id(&c.col)));
                    }
                }
                let sql = if ins.values.is_empty() {
                    format!("INSERT INTO {} () VALUES ()", full)
                } else {
                    let cs = ins.values.iter().map(|c| esc_id(&c.col)).collect::<Vec<_>>().join(", ");
                    let ph = vec!["?"; ins.values.len()].join(", ");
                    format!("INSERT INTO {} ({}) VALUES ({})", full, cs, ph)
                };
                let mut q = sqlx::query(&sql);
                for c in &ins.values {
                    q = q.bind(c.val.clone());
                }
                let res = q.execute(&mut *tx).await.map_err(|e| format!("{}失败：{}", label, e))?;
                if res.rows_affected() != 1 {
                    return Err(format!("{}失败：应新增 1 行，实际影响 {} 行", label, res.rows_affected()));
                }
                inserted += 1;
            }
            Ok(EditResult { updated, deleted, inserted })
        }
        .await;
        match run {
            Ok(r) => {
                tx.commit().await.map_err(|e| format!("提交事务失败：{}", e))?;
                Ok(r)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }
    .await;
    pool.close().await;
    result
}

/* ============ 表结构修改（alter_table：列级 ALTER，dry-run / 执行） ============ */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlterOp {
    op: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    new_name: Option<String>,
    #[serde(default)]
    ty: Option<String>,
    #[serde(default)]
    nullable: Option<bool>,
    /// None（缺省或 null）= 无默认值；Some("") = 空字符串默认值
    #[serde(default, rename = "default")]
    default_value: Option<String>,
}

#[derive(Serialize)]
struct AlterResult {
    sql: String,
    executed: bool,
}

/// information_schema.COLUMNS 一行的完整列定义（仅读取；不修改任何列定义）
struct ColDef {
    name: String,
    column_type: String,
    nullable: bool,
    default: Option<String>,
    extra: String,
    comment: String,
    charset: Option<String>,
    collation: Option<String>,
    generation_expression: String,
}

/// 标识符校验：非空、≤64 字符、无控制字符、首尾无空白；拼入 SQL 时一律再经 esc_id 转义
fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 64 && s.trim() == s && !s.chars().any(|c| c.is_control())
}

/// 类型比较口径：引号外忽略大小写与空白，引号内（enum/set 值等）原样保留
fn norm_type(s: &str) -> String {
    let mut out = String::new();
    let mut quote = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if quote {
            out.push(c);
            if c == '\'' {
                if it.peek() == Some(&'\'') {
                    out.push(it.next().unwrap());
                } else {
                    quote = false;
                }
            }
        } else if c == '\'' {
            quote = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn type_base(ty: &str) -> String {
    ty.trim().chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase()
}

fn is_char_base(base: &str) -> bool {
    matches!(base, "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set")
}

fn is_binary_base(base: &str) -> bool {
    matches!(base, "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob")
}

fn is_word(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 严格校验用户可编辑的列类型：白名单基础类型 + 纯数字括号参数 + unsigned/signed/zerofill 修饰符；
/// 不接受引号/反引号/分号/注释/字符集子句，杜绝经由类型字段拼入任意 SQL
fn validate_type(input: &str) -> Result<String, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("列类型不能为空".into());
    }
    let base: String = raw.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    let int_family = matches!(base.as_str(), "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint");
    let num_family = int_family || matches!(base.as_str(), "decimal" | "numeric" | "dec" | "fixed" | "float" | "double" | "real");
    let simple = [
        "bit", "bool", "boolean", "char", "varchar", "tinytext", "text", "mediumtext", "longtext", "binary", "varbinary",
        "tinyblob", "blob", "mediumblob", "longblob", "date", "datetime", "timestamp", "time", "year", "json",
        "geometry", "point", "linestring", "polygon", "multipoint", "multilinestring", "multipolygon",
        "geometrycollection", "geomcollection",
    ];
    if !num_family && !simple.contains(&base.as_str()) {
        return Err(format!("不支持的列类型：{}（仅支持常见 MySQL 列类型）", raw));
    }
    let b = raw.as_bytes();
    let mut i = base.len();
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut params = String::new();
    if i < b.len() && b[i] == b'(' {
        let close = raw[i + 1..].find(')').ok_or_else(|| format!("列类型 {} 的括号未闭合", raw))? + i + 1;
        let mut nums = Vec::new();
        for part in raw[i + 1..close].split(',') {
            let p = part.trim();
            if p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()) {
                return Err(format!("列类型 {} 的括号参数只能是数字（如 VARCHAR(64)、DECIMAL(10,2)）", raw));
            }
            nums.push(p.to_string());
        }
        let param_ok = match base.as_str() {
            "tinytext" | "text" | "mediumtext" | "longtext" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "date"
            | "json" | "bool" | "boolean" | "geometry" | "point" | "linestring" | "polygon" | "multipoint"
            | "multilinestring" | "multipolygon" | "geometrycollection" | "geomcollection" => false,
            "decimal" | "numeric" | "dec" | "fixed" | "float" | "double" | "real" => nums.len() == 1 || nums.len() == 2,
            _ => nums.len() == 1,
        };
        if !param_ok {
            return Err(format!("列类型 {} 的参数个数不合法", raw));
        }
        params = format!("({})", nums.join(","));
        i = close + 1;
    }
    // MySQL 的 VARCHAR / VARBINARY 必须带长度；dry-run 阶段就拒绝裸类型，避免"预览通过、执行才报错"
    if matches!(base.as_str(), "varchar" | "varbinary") && params.is_empty() {
        return Err(format!("列类型 {} 必须带长度参数（如 {}(64)）", raw, base.to_ascii_uppercase()));
    }
    let mut mods: Vec<&str> = Vec::new();
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        let word = raw[start..i].to_ascii_lowercase();
        let m = match word.as_str() {
            "unsigned" if num_family => "unsigned",
            "signed" if num_family => "signed",
            "zerofill" if num_family => "zerofill",
            _ => return Err(format!("列类型 {} 含不支持的修饰符或内容；字符集/排序规则/注释等不支持通过类型字段修改", raw)),
        };
        mods.push(m);
    }
    let mut out = format!("{}{}", base, params);
    for m in mods {
        out.push(' ');
        out.push_str(m);
    }
    Ok(out)
}

/// 按会话 sql_mode 生成 MySQL 字符串字面量（单引号双写两种模式通用；反斜杠/控制字符仅在非 NO_BACKSLASH_ESCAPES 时转义）
fn sql_str_lit(s: &str, no_backslash: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' if !no_backslash => out.push_str("\\\\"),
            '\0' if !no_backslash => out.push_str("\\0"),
            '\n' if !no_backslash => out.push_str("\\n"),
            '\r' if !no_backslash => out.push_str("\\r"),
            '\u{1a}' if !no_backslash => out.push_str("\\Z"),
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// CURRENT_TIMESTAMP[([n])]（忽略大小写/首尾空白）→ 规范化表达式；其余返回 None
fn current_timestamp_expr(v: &str) -> Option<String> {
    let t = v.trim();
    if !t.as_bytes().get(..17).is_some_and(|b| b.eq_ignore_ascii_case(b"CURRENT_TIMESTAMP")) {
        return None;
    }
    let rest = &t[17..];
    if rest.is_empty() {
        return Some("CURRENT_TIMESTAMP".into());
    }
    let r = rest.strip_prefix('(')?.strip_suffix(')')?;
    if r.is_empty() || !r.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("CURRENT_TIMESTAMP({})", r))
}

/// 把请求里的默认值（字面值，非原始 SQL）按列类型编码为 DEFAULT 子句右侧的 SQL 片段
fn encode_default(ty: &str, value: &str, no_backslash: bool) -> Result<String, String> {
    let base = type_base(ty);
    if base == "bit" {
        let t = value.trim();
        let tb = t.as_bytes();
        let bits: &str = if tb.len() >= 3 && (tb[0] == b'b' || tb[0] == b'B') && tb[1] == b'\'' && t.ends_with('\'') {
            &t[2..t.len() - 1]
        } else if t.len() > 2 && (t.starts_with("0b") || t.starts_with("0B")) {
            &t[2..]
        } else {
            return Err(format!("BIT 列默认值应写成 b'0101' 形式：{}", value));
        };
        if bits.is_empty() || !bits.bytes().all(|c| c == b'0' || c == b'1') {
            return Err(format!("BIT 列默认值只能包含 0/1：{}", value));
        }
        return Ok(format!("b'{}'", bits));
    }
    if matches!(base.as_str(), "timestamp" | "datetime") {
        if let Some(e) = current_timestamp_expr(value) {
            return Ok(e);
        }
    }
    if is_binary_base(&base) {
        let t = value.trim();
        let hex_ok = (t.starts_with("0x") || t.starts_with("0X"))
            && t.len() > 2
            && (t.len() - 2) % 2 == 0
            && t[2..].bytes().all(|c| c.is_ascii_hexdigit());
        let x_ok = t.len() >= 3
            && (t.starts_with("X'") || t.starts_with("x'"))
            && t.ends_with('\'')
            && (t.len() - 3) % 2 == 0
            && t[2..t.len() - 1].bytes().all(|c| c.is_ascii_hexdigit());
        if hex_ok || x_ok {
            return Ok(t.to_string());
        }
    }
    Ok(sql_str_lit(value, no_backslash))
}

/// MySQL 5.7 的 information_schema / SHOW CREATE 对含非法 UTF-8 字节的二进制默认值会截断/替换为 '?'；
/// 这类默认值原样保留会悄悄改坏，宁可拒绝修改该列。
/// ponytail: 仅拦二进制类型的非纯文本默认值；升级路径是要求用户显式重填默认值（覆盖默认值时不走此分支）。
fn binary_default_unsafe(base: &str, cur_default: &str) -> bool {
    is_binary_base(base) && cur_default.bytes().any(|b| !(0x20..=0x7e).contains(&b))
}

/// 用新的类型/可空/默认值重建完整列定义；未修改属性（字符集、排序规则、ON UPDATE、AUTO_INCREMENT、注释）从当前定义原样保留
fn rebuild_col_def(cur: &ColDef, new_ty: &str, nullable: bool, default_lit: Option<&str>, no_backslash: bool) -> String {
    let mut d = new_ty.to_string();
    if is_char_base(&type_base(new_ty)) {
        if let Some(cs) = cur.charset.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" CHARACTER SET {}", cs));
        }
        if let Some(coll) = cur.collation.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" COLLATE {}", coll));
        }
    }
    d.push_str(if nullable { " NULL" } else { " NOT NULL" });
    if let Some(lit) = default_lit {
        d.push_str(" DEFAULT ");
        d.push_str(lit);
    }
    let up = cur.extra.to_ascii_uppercase();
    if let Some(p) = up.find("ON UPDATE ") {
        let rest = cur.extra[p + 10..].trim();
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'(' || b == b')') {
            d.push_str(" ON UPDATE ");
            d.push_str(rest);
        }
    }
    if up.contains("AUTO_INCREMENT") {
        d.push_str(" AUTO_INCREMENT");
    }
    if !cur.comment.is_empty() {
        d.push_str(" COMMENT ");
        d.push_str(&sql_str_lit(&cur.comment, no_backslash));
    }
    d
}

/// 生成列定义重建（用于仅重命名生成列）：保留生成表达式、VIRTUAL/STORED、字符集/排序规则、注释
fn rebuild_generated_def(cur: &ColDef, no_backslash: bool) -> String {
    let mut d = cur.column_type.clone();
    if is_char_base(&type_base(&cur.column_type)) {
        if let Some(cs) = cur.charset.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" CHARACTER SET {}", cs));
        }
        if let Some(coll) = cur.collation.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" COLLATE {}", coll));
        }
    }
    let up = cur.extra.to_ascii_uppercase();
    let kind = if up.contains("STORED GENERATED") { "STORED" } else { "VIRTUAL" };
    d.push_str(&format!(" GENERATED ALWAYS AS ({}) {}", cur.generation_expression, kind));
    if !cur.comment.is_empty() {
        d.push_str(" COMMENT ");
        d.push_str(&sql_str_lit(&cur.comment, no_backslash));
    }
    d
}

async fn read_col_defs(pool: &MySqlPool, db: &str, table: &str) -> Result<Vec<ColDef>, String> {
    let rows = sqlx::query(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT, CHARACTER_SET_NAME, COLLATION_NAME, GENERATION_EXPRESSION \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(db)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        let opt = |name: &str| -> Result<Option<String>, String> {
            r.try_get::<Option<String>, _>(name).map_err(|e| format!("读取列定义失败（{}）：{}", name, e))
        };
        let name = opt("COLUMN_NAME")?.ok_or_else(|| "读取列定义失败：COLUMN_NAME 为空".to_string())?;
        out.push(ColDef {
            name,
            column_type: opt("COLUMN_TYPE")?.unwrap_or_default(),
            nullable: opt("IS_NULLABLE")?.as_deref() == Some("YES"),
            default: opt("COLUMN_DEFAULT")?,
            extra: opt("EXTRA")?.unwrap_or_default(),
            comment: opt("COLUMN_COMMENT")?.unwrap_or_default(),
            charset: opt("CHARACTER_SET_NAME")?,
            collation: opt("COLLATION_NAME")?,
            generation_expression: opt("GENERATION_EXPRESSION")?.unwrap_or_default(),
        });
    }
    Ok(out)
}

fn alter_exec_err(e: &sqlx::Error) -> String {
    if let sqlx::Error::Database(db) = e {
        if let Some(m) = db.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>() {
            return match m.number() {
                1044 | 1142 => format!("无权限修改表结构：{}", e),
                1290 => format!("数据库处于只读状态，无法修改表结构：{}", e),
                _ => format!("执行 ALTER TABLE 失败：{}", e),
            };
        }
    }
    format!("执行 ALTER TABLE 失败：{}", e)
}

/// 校验全部列级操作并生成单条 ALTER TABLE 语句（纯函数：不执行任何 SQL；全部校验通过才返回 SQL）
fn build_alter_sql(full: &str, cols: &[ColDef], ops: &[AlterOp], no_backslash: bool) -> Result<String, String> {
    let mut final_names: Vec<String> = cols.iter().map(|c| c.name.clone()).collect();
    let mut touched: HashSet<usize> = HashSet::new();
    let mut clauses: Vec<String> = Vec::with_capacity(ops.len());
    for (oi, o) in ops.iter().enumerate() {
        let label = format!("第 {} 项操作", oi + 1);
        let name = o.name.trim();
        if !ident_ok(name) {
            return Err(format!("{}：非法列名 {:?}（不能为空、不能含控制字符、长度不超过 64）", label, o.name));
        }
        match o.op.trim().to_ascii_lowercase().as_str() {
            "add" => {
                if final_names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    return Err(format!("{}：列 {} 已存在，不能重复新增", label, esc_id(name)));
                }
                let ty_in = o.ty.as_deref().ok_or_else(|| format!("{}：新增列 {} 缺少列类型", label, esc_id(name)))?;
                let ty = validate_type(ty_in).map_err(|e| format!("{}：{}", label, e))?;
                let nullable = o.nullable.ok_or_else(|| format!("{}：新增列 {} 缺少 nullable", label, esc_id(name)))?;
                let mut def = ty.clone();
                def.push_str(if nullable { " NULL" } else { " NOT NULL" });
                if let Some(dv) = o.default_value.as_deref() {
                    def.push_str(" DEFAULT ");
                    def.push_str(&encode_default(&ty, dv, no_backslash).map_err(|e| format!("{}：{}", label, e))?);
                }
                clauses.push(format!("ADD COLUMN {} {}", esc_id(name), def));
                final_names.push(name.to_string());
            }
            "drop" => {
                let idx = cols
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("{}：列 {} 不存在，无法删除", label, esc_id(name)))?;
                if !touched.insert(idx) {
                    return Err(format!("{}：列 {} 在同一次 ALTER 中被重复操作，请合并为一条", label, esc_id(&cols[idx].name)));
                }
                final_names.retain(|n| !n.eq_ignore_ascii_case(&cols[idx].name));
                clauses.push(format!("DROP COLUMN {}", esc_id(&cols[idx].name)));
            }
            "modify" => {
                let idx = cols
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("{}：列 {} 不存在，无法修改", label, esc_id(name)))?;
                if !touched.insert(idx) {
                    return Err(format!("{}：列 {} 在同一次 ALTER 中被重复操作，请合并为一条", label, esc_id(&cols[idx].name)));
                }
                let cur = &cols[idx];
                let new_name = match o.new_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(n) => {
                        if !ident_ok(n) {
                            return Err(format!("{}：非法新列名 {:?}（不能含控制字符、长度不超过 64）", label, n));
                        }
                        n
                    }
                    None => cur.name.as_str(),
                };
                if new_name != cur.name {
                    let pos = final_names
                        .iter()
                        .position(|n| n.eq_ignore_ascii_case(&cur.name))
                        .ok_or_else(|| format!("{}：列 {} 不存在，无法修改", label, esc_id(&cur.name)))?;
                    if final_names.iter().enumerate().any(|(j, n)| j != pos && n.eq_ignore_ascii_case(new_name)) {
                        return Err(format!("{}：目标列名 {} 已存在", label, esc_id(new_name)));
                    }
                    final_names[pos] = new_name.to_string();
                }
                let ty_in = o
                    .ty
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("{}：修改列 {} 缺少列类型", label, esc_id(&cur.name)))?;
                let nullable = o.nullable.ok_or_else(|| format!("{}：修改列 {} 缺少 nullable", label, esc_id(&cur.name)))?;
                let up = cur.extra.to_ascii_uppercase();
                let generated = up.contains("VIRTUAL GENERATED") || up.contains("STORED GENERATED");
                let auto_inc = up.contains("AUTO_INCREMENT");
                let type_same = norm_type(ty_in) == norm_type(&cur.column_type);
                let new_ty = if type_same {
                    cur.column_type.clone()
                } else {
                    validate_type(ty_in).map_err(|e| format!("{}：{}", label, e))?
                };
                let name_changed = new_name != cur.name;
                let nullable_changed = nullable != cur.nullable;
                let default_changed = o.default_value != cur.default;
                if generated {
                    if !type_same || nullable_changed || o.default_value.is_some() {
                        return Err(format!(
                            "{}：列 {} 是生成列，仅支持重命名（类型/可空/默认值由生成表达式决定，不能修改）",
                            label,
                            esc_id(&cur.name)
                        ));
                    }
                    if !name_changed {
                        return Err(format!("{}：列 {} 未发生任何变更（空操作）", label, esc_id(&cur.name)));
                    }
                    clauses.push(format!(
                        "CHANGE COLUMN {} {} {}",
                        esc_id(&cur.name),
                        esc_id(new_name),
                        rebuild_generated_def(cur, no_backslash)
                    ));
                    continue;
                }
                if !name_changed && type_same && !nullable_changed && !default_changed {
                    return Err(format!("{}：列 {} 未发生任何变更（空操作）", label, esc_id(&cur.name)));
                }
                if auto_inc && (nullable_changed || default_changed) {
                    return Err(format!("{}：列 {} 是自增列，不支持修改可空性或默认值", label, esc_id(&cur.name)));
                }
                let default_lit: Option<String> = if default_changed {
                    match o.default_value.as_deref() {
                        Some(v) => Some(encode_default(&new_ty, v, no_backslash).map_err(|e| format!("{}：{}", label, e))?),
                        None => None,
                    }
                } else if let Some(d) = cur.default.as_deref() {
                    if binary_default_unsafe(&type_base(&new_ty), d) {
                        return Err(format!(
                            "{}：列 {} 为二进制类型且带非纯文本默认值，MySQL 5.7 元数据无法无损读取，暂不支持修改该列；如仅需改默认值可直接覆盖默认值",
                            label,
                            esc_id(&cur.name)
                        ));
                    }
                    Some(encode_default(&new_ty, d, no_backslash).map_err(|e| format!("{}：{}", label, e))?)
                } else {
                    None
                };
                clauses.push(format!(
                    "CHANGE COLUMN {} {} {}",
                    esc_id(&cur.name),
                    esc_id(new_name),
                    rebuild_col_def(cur, &new_ty, nullable, default_lit.as_deref(), no_backslash)
                ));
            }
            _ => unreachable!("op 已在 alter_table_impl 预校验"),
        }
    }
    Ok(format!("ALTER TABLE {} {}", full, clauses.join(", ")))
}

async fn alter_table_impl(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    db: &str,
    table: &str,
    ops: &[AlterOp],
    dry_run: bool,
) -> Result<AlterResult, String> {
    if ops.is_empty() {
        return Err("没有要执行的表结构变更（ops 为空）".into());
    }
    if !ident_ok(db) || !ident_ok(table) {
        return Err("非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64".into());
    }
    // 操作类型预校验：索引/外键等一律明确拒绝，且不连接数据库、不执行任何 DDL
    for o in ops {
        let k = o.op.trim().to_ascii_lowercase();
        if matches!(k.as_str(), "add" | "drop" | "modify") {
            continue;
        }
        if ["index", "key", "foreign", "primary", "unique", "constraint", "fulltext", "spatial", "partition"]
            .iter()
            .any(|w| k.contains(w))
        {
            return Err(format!("不支持索引/外键操作（{}）：仅支持列级操作 add / drop / modify", o.op));
        }
        return Err(format!("不支持的操作：{}（仅支持列级操作 add / drop / modify）", o.op));
    }
    let pool = pool_of_single(host, port, user, password, Some(db)).await?;
    let result: Result<AlterResult, String> = async {
        let table_type: Option<String> =
            sqlx::query_scalar("SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?")
                .bind(db)
                .bind(table)
                .fetch_optional(&pool)
                .await
                .map_err(|e| e.to_string())?;
        let tt = match table_type {
            Some(t) => t,
            None => return Err(format!("表 {}.{} 不存在", esc_id(db), esc_id(table))),
        };
        if !tt.eq_ignore_ascii_case("BASE TABLE") {
            return Err(if tt.to_ascii_uppercase().contains("VIEW") {
                format!("视图 {}.{} 是只读的，不支持修改表结构", esc_id(db), esc_id(table))
            } else {
                format!("{}.{} 的类型为 {}，不支持修改表结构", esc_id(db), esc_id(table), tt)
            });
        }
        let cols = read_col_defs(&pool, db, table).await?;
        let sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode").fetch_one(&pool).await.map_err(|e| e.to_string())?;
        let no_backslash = sql_mode.to_ascii_uppercase().contains("NO_BACKSLASH_ESCAPES");
        let full = format!("{}.{}", esc_id(db), esc_id(table));
        let sql = build_alter_sql(&full, &cols, ops, no_backslash)?;
        if dry_run {
            return Ok(AlterResult { sql, executed: false });
        }
        // prepared 单语句协议执行 DDL：天然拒绝多语句；所有标识符已 esc_id，类型/默认值已严格校验或编码
        sqlx::query(&sql).execute(&pool).await.map_err(|e| alter_exec_err(&e))?;
        Ok(AlterResult { sql, executed: true })
    }
    .await;
    pool.close().await;
    result
}

/// 表结构修改：dry_run=true 仅校验并返回 SQL 预览；dry_run=false 执行同一条单语句 ALTER TABLE
#[tauri::command]
async fn alter_table(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    ops: Vec<AlterOp>,
    dry_run: bool,
) -> Result<AlterResult, String> {
    alter_table_impl(&host, port, &user, &password, &db, &table, &ops, dry_run).await
}

/* ============ 全表导出（只读事务快照 + 分批读取，不受 ROW_CAP=500 限制） ============ */

const EXPORT_PAGE_MAX: u32 = 5000;
const EXPORT_GONE_MSG: &str = "导出会话已失效（连接已断开或事务已结束），请重新开始导出";
/// 空闲超过该时长的导出会话在下一次 open 时回收（回收只回滚只读事务并关连接，不碰数据）
const EXPORT_IDLE: Duration = Duration::from_secs(600);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TableExportOpen {
    session_id: String,
    columns: Vec<StmtCol>,
    total: u64,
    page_size: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TableExportBatch {
    rows: Vec<Vec<serde_json::Value>>,
    offset: u64,
    next_offset: u64,
    done: bool,
}

struct ExportSession {
    pool: MySqlPool,
    conn_id: u64,
    prefix: String,
    total: u64,
    offset: u64,
    page_size: u32,
    last_used: Instant,
}

struct ExportState(Mutex<HashMap<String, ExportSession>>);

static EXPORT_SEQ: AtomicU64 = AtomicU64::new(1);

async fn reap_exports(state: &ExportState) {
    let expired: Vec<ExportSession> = {
        let mut map = state.0.lock().unwrap();
        let keys: Vec<String> = map.iter().filter(|(_, s)| s.last_used.elapsed() > EXPORT_IDLE).map(|(k, _)| k.clone()).collect();
        keys.iter().filter_map(|k| map.remove(k)).collect()
    };
    for s in expired {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&s.pool).await;
        s.pool.close().await;
    }
}

/// 打开导出会话：固定一条连接，显式 REPEATABLE READ + READ ONLY 事务；
/// COUNT 与后续每一批 SELECT 都在同一快照内，期间其它连接的已提交修改不会影响本次导出。
async fn table_export_open_impl(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    page_size: u32,
    state: &ExportState,
) -> Result<TableExportOpen, String> {
    if !ident_ok(&db) || !ident_ok(&table) {
        return Err("非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64".into());
    }
    let where_frag = where_expr.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let order_frag = order_expr.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon) || order_frag.is_some_and(has_top_level_semicolon) {
        return Err("WHERE/ORDER BY 不能包含分号或多条语句".to_string());
    }
    let page = page_size.clamp(1, EXPORT_PAGE_MAX);
    reap_exports(state).await;
    // 事务专用单连接池：导出会话期间连接不会被池回收/替换，快照得以跨多次 fetch 保持
    let pool = pool_for_tx(&host, port, &user, &password, &db).await?;
    let built: Result<(TableExportOpen, ExportSession), String> = async {
        sqlx::raw_sql("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&pool)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::raw_sql("START TRANSACTION READ ONLY").execute(&pool).await.map_err(|e| e.to_string())?;
        let conn_id: u64 = sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&pool).await.map_err(|e| e.to_string())?;
        let meta = read_table_meta(&pool, &db, &table).await?;
        let table_type: Option<String> = sqlx::query_scalar(
            "SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
        )
        .bind(&db)
        .bind(&table)
        .fetch_optional(&pool)
        .await
        .map_err(|e| e.to_string())?;
        let is_view = table_type.as_deref().map(|t| t.to_ascii_uppercase().contains("VIEW")).unwrap_or(false);
        let from = format!("{}.{}", esc_id(&db), esc_id(&table));
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag.map(|w| format!(" WHERE (\n{}\n)", w)).unwrap_or_default();
        let pk_order = meta.pk.iter().map(|c| format!("{} ASC", esc_id(c))).collect::<Vec<_>>().join(", ");
        // 分页确定性：LIMIT/OFFSET 分批必须有稳定全序。普通表无显式 ORDER 时用主键 ASC；
        // 无主键普通表与视图没有可用的默认全序，必须要求用户显式填写 ORDER BY，避免跨批漏行/重行。
        if order_frag.is_none() {
            if is_view {
                return Err("视图导出必须填写 ORDER BY：视图没有主键，分批读取需要显式排序以保证行不重不漏".to_string());
            }
            if pk_order.is_empty() {
                return Err(format!(
                    "表 {}.{} 没有主键：请在 ORDER BY 中填写能唯一确定行顺序的列后再导出全表",
                    esc_id(&db),
                    esc_id(&table)
                ));
            }
        }
        // 无 order_expr 且有主键时默认按主键 ASC；有自定义 ORDER 时追加主键作为稳定次序（换行避免行注释吞掉追加项）
        let order_sql = if let Some(o) = order_frag {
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
        let prefix = format!("SELECT {} FROM {}{}{}\n", col_list, from, where_sql, order_sql);
        let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
        let row = sqlx::query(&count_sql).fetch_one(&pool).await.map_err(|e| e.to_string())?;
        let total = row
            .try_get::<i64, _>(0)
            .map(|v| v as u64)
            .or_else(|_| row.try_get::<u64, _>(0))
            .map_err(|e| e.to_string())?;
        // 零行时也能拿到列头：COM_STMT_PREPARE 探测列定义（与 table_rows 同一路径）
        let desc = pool.describe(&format!("{}LIMIT 0", prefix)).await.map_err(|e| e.to_string())?;
        let columns = desc
            .columns()
            .iter()
            .map(|c| StmtCol { name: c.name().to_string(), ty: c.type_info().name().to_string() })
            .collect();
        let session_id = format!("exp-{}", EXPORT_SEQ.fetch_add(1, Ordering::Relaxed));
        Ok((
            TableExportOpen { session_id: session_id.clone(), columns, total, page_size: page },
            ExportSession { pool: pool.clone(), conn_id, prefix, total, offset: 0, page_size: page, last_used: Instant::now() },
        ))
    }
    .await;
    match built {
        Ok((res, sess)) => {
            state.0.lock().unwrap().insert(res.session_id.clone(), sess);
            Ok(res)
        }
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&pool).await;
            pool.close().await;
            Err(e)
        }
    }
}

/// 读取下一批（最多 pageSize 行，LIMIT/OFFSET 在固定快照内执行，内存中只保留这一批）。
/// 取完（done=true）或出错时会话自动回滚并关闭；会话在 fetch 期间从 map 取出，天然串行。
/// ponytail: 快照内 OFFSET 分批，深分页代价 O(offset)；千万行级导出可升级为键集游标或服务端流式游标。
async fn table_export_fetch_impl(session_id: String, state: &ExportState) -> Result<TableExportBatch, String> {
    let mut sess = match state.0.lock().unwrap().remove(&session_id) {
        Some(s) => s,
        None => return Err("导出会话不存在或已结束".into()),
    };
    let run: Result<TableExportBatch, String> = async {
        let cur: Result<u64, _> = sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&sess.pool).await;
        if !matches!(cur, Ok(id) if id == sess.conn_id) {
            return Err(EXPORT_GONE_MSG.into());
        }
        let sql = format!("{}LIMIT {} OFFSET {}", sess.prefix, sess.page_size, sess.offset);
        let fetched = sqlx::query(&sql).fetch_all(&sess.pool).await.map_err(|e| e.to_string())?;
        let cols: Vec<StmtCol> = fetched
            .first()
            .map(|first| {
                first
                    .columns()
                    .iter()
                    .map(|c| StmtCol { name: c.name().to_string(), ty: c.type_info().name().to_string() })
                    .collect()
            })
            .unwrap_or_default();
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::with_capacity(fetched.len());
        if !cols.is_empty() {
            for r in fetched.iter() {
                rows.push((0..cols.len()).map(|i| cell_json(r, i, &cols[i].ty)).collect());
            }
        }
        bigint_strings(&cols, &mut rows);
        let start = sess.offset;
        sess.offset += rows.len() as u64;
        let done = rows.is_empty() || sess.offset >= sess.total;
        Ok(TableExportBatch { rows, offset: start, next_offset: sess.offset, done })
    }
    .await;
    match run {
        Ok(b) => {
            if b.done {
                let _ = sqlx::raw_sql("ROLLBACK").execute(&sess.pool).await;
                sess.pool.close().await;
            } else {
                sess.last_used = Instant::now();
                state.0.lock().unwrap().insert(session_id, sess);
            }
            Ok(b)
        }
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&sess.pool).await;
            sess.pool.close().await;
            Err(e)
        }
    }
}

async fn table_export_close_impl(session_id: String, state: &ExportState) -> Result<(), String> {
    let sess = state.0.lock().unwrap().remove(&session_id);
    if let Some(s) = sess {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&s.pool).await;
        s.pool.close().await;
    }
    Ok(())
}

#[tauri::command]
async fn table_export_open(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    page_size: u32,
    state: State<'_, ExportState>,
) -> Result<TableExportOpen, String> {
    table_export_open_impl(host, port, user, password, db, table, where_expr, order_expr, page_size, &state).await
}

#[tauri::command]
async fn table_export_fetch(session_id: String, state: State<'_, ExportState>) -> Result<TableExportBatch, String> {
    table_export_fetch_impl(session_id, &state).await
}

#[tauri::command]
async fn table_export_close(session_id: String, state: State<'_, ExportState>) -> Result<(), String> {
    table_export_close_impl(session_id, &state).await
}


fn main() {
    tauri::Builder::default()
        .manage(QueryState(Mutex::new(QueryCtl::default())))
        .manage(TxState(Mutex::new(HashMap::new())))
        .manage(ExportState(Mutex::new(HashMap::new())))
        .setup(|app| {
            /* 右键菜单修复：WebView2 默认英文菜单盖住自绘菜单（tauri 不透传 wry 的
               with_default_context_menus），经官方平台钩子 with_webview 直接关掉。 */
            #[cfg(windows)]
            {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.with_webview(|webview| unsafe {
                        let controller = webview.controller();
                        if let Ok(cw) = controller.CoreWebView2() {
                            if let Ok(settings) = cw.Settings() {
                                let _ = settings.SetAreDefaultContextMenusEnabled(false);
                            }
                        }
                    });
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_datasources,
            save_datasources,
            test_connection,
            list_databases,
            list_tables,
            list_columns,
            run_query,
            run_readonly_query,
            tx_open,
            tx_query,
            tx_commit,
            tx_rollback,
            tx_reset_all,
            cancel_query,
            table_meta,
            table_rows,
            table_values,
            table_apply_edits,
            alter_table,
            table_export_open,
            table_export_fetch,
            table_export_close
        ])
        .run(tauri::generate_context!())
        .expect("error while running Datum Design System");
}
