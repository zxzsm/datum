use crate::config;
use crate::dto::{ColumnInfo, ConnArgs, Datasource, DriverDescriptor};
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
