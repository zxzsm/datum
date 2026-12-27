use crate::config;
use crate::dto::{ColumnInfo, ConnArgs, Datasource, DriverDescriptor, QuoteResult, SplitStmt};
use crate::error::AppError;
use crate::registry;
use crate::service;

#[tauri::command]
pub(crate) async fn load_datasources() -> Result<Vec<Datasource>, AppError> {
    config::load_datasources().await
}

/// 严格保存：接受 v2 条目或旧平铺条目（转 v2）；未知 kind / 非法 options 拒绝且不写盘
#[tauri::command]
pub(crate) async fn save_datasources(list: Vec<serde_json::Value>) -> Result<(), AppError> {
    config::save_datasources(list).await
}

/// 静态描述符列表（不建连、不需要任何参数）
#[tauri::command]
pub(crate) fn list_drivers() -> Vec<DriverDescriptor> {
    registry::descriptors()
}

/// 同步纯函数：切分 SQL（UTF-16 code unit 半开区间，trim 后语句 + 展示用 keyword）；空/纯注释返回 []
#[tauri::command]
pub(crate) fn split_sql(kind: String, sql: String) -> Result<Vec<SplitStmt>, AppError> {
    service::split_script(&kind, &sql)
}

/// 同步纯函数：按驱动引用标识符并用 . 连接（仅展示/复制，不回传作为其它命令入参）
#[tauri::command]
pub(crate) fn quote_identifier(kind: String, parts: Vec<String>) -> Result<QuoteResult, AppError> {
    service::quote_identifier(&kind, &parts)
}

#[tauri::command]
pub(crate) async fn test_connection(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
) -> Result<String, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::test_connection(&spec).await
}

#[tauri::command]
pub(crate) async fn list_databases(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
) -> Result<Vec<String>, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::list_databases(&spec).await
}

#[tauri::command]
pub(crate) async fn list_tables(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
) -> Result<Vec<String>, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::list_tables(&spec, &db).await
}

#[tauri::command]
pub(crate) async fn list_columns(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
    table: String,
) -> Result<Vec<ColumnInfo>, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::list_columns(&spec, &db, &table).await
}
