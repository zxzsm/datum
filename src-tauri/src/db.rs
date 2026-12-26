use serde::{Deserialize, Serialize};
use sqlx::mysql::MySqlPool;
use sqlx::Row;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Datasource {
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
pub(crate) struct ColumnInfo {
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

pub(crate) fn esc_id(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

fn connect_options(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    db: Option<&str>,
) -> sqlx::mysql::MySqlConnectOptions {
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

pub(crate) async fn pool_of(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    db: Option<&str>,
) -> Result<MySqlPool, String> {
    MySqlPool::connect_with(connect_options(host, port, user, password, db))
        .await
        .map_err(|e| e.to_string())
}

/// 单连接池：CONNECTION_ID() 与随后语句必须落在同一条 MySQL 连接上，KILL QUERY 才能命中
pub(crate) async fn pool_of_single(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    db: Option<&str>,
) -> Result<MySqlPool, String> {
    sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(1)
        .connect_with(connect_options(host, port, user, password, db))
        .await
        .map_err(|e| e.to_string())
}

/// 手动事务专用单连接池：min=1 且关闭 idle_timeout / max_lifetime，池 reaper 不会回收、换掉事务连接
pub(crate) async fn pool_for_tx(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    db: &str,
) -> Result<MySqlPool, String> {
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
pub(crate) async fn load_datasources() -> Result<Vec<Datasource>, String> {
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
pub(crate) async fn save_datasources(list: Vec<Datasource>) -> Result<(), String> {
    let s = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    std::fs::write(config_path(), s).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn test_connection(
    host: String,
    port: u16,
    user: String,
    password: String,
) -> Result<String, String> {
    let start = std::time::Instant::now();
    let pool = pool_of(&host, port, &user, &password, None).await?;
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(format!("已成功 · {} ms", start.elapsed().as_millis()))
}

#[tauri::command]
pub(crate) async fn list_databases(
    host: String,
    port: u16,
    user: String,
    password: String,
) -> Result<Vec<String>, String> {
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let rows: Vec<(String,)> = sqlx::query_as("SHOW DATABASES")
        .fetch_all(&pool)
        .await
        .map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

#[tauri::command]
pub(crate) async fn list_tables(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
) -> Result<Vec<String>, String> {
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let sql = format!("SHOW TABLES FROM {}", esc_id(&db));
    let rows: Vec<(String,)> = sqlx::query_as(&sql)
        .fetch_all(&pool)
        .await
        .map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

#[tauri::command]
pub(crate) async fn list_columns(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
) -> Result<Vec<ColumnInfo>, String> {
    let pool = pool_of(&host, port, &user, &password, None).await?;
    let sql = format!("SHOW COLUMNS FROM {}.{}", esc_id(&db), esc_id(&table));
    let rows = sqlx::query(&sql)
        .fetch_all(&pool)
        .await
        .map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows
        .iter()
        .map(|r| ColumnInfo {
            name: r.try_get::<String, _>("Field").unwrap_or_default(),
            ty: r.try_get::<String, _>("Type").unwrap_or_default(),
            pk: r
                .try_get::<Option<String>, _>("Key")
                .ok()
                .flatten()
                .as_deref()
                == Some("PRI"),
            uq: r
                .try_get::<Option<String>, _>("Key")
                .ok()
                .flatten()
                .as_deref()
                == Some("UNI"),
        })
        .collect())
}
