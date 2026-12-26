use crate::config;
use crate::dto::{ColumnInfo, Datasource};
use crate::error::AppError;
use crate::service;

#[tauri::command]
pub(crate) async fn load_datasources() -> Result<Vec<Datasource>, AppError> {
    config::load_datasources().await
}

#[tauri::command]
pub(crate) async fn save_datasources(list: Vec<Datasource>) -> Result<(), AppError> {
    config::save_datasources(list).await
}

#[tauri::command]
pub(crate) async fn test_connection(
    host: String,
    port: u16,
    user: String,
    password: String,
) -> Result<String, AppError> {
    service::test_connection(&service::spec(&host, port, &user, &password, "")).await
}

#[tauri::command]
pub(crate) async fn list_databases(
    host: String,
    port: u16,
    user: String,
    password: String,
) -> Result<Vec<String>, AppError> {
    service::list_databases(&service::spec(&host, port, &user, &password, "")).await
}

#[tauri::command]
pub(crate) async fn list_tables(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
) -> Result<Vec<String>, AppError> {
    service::list_tables(&service::spec(&host, port, &user, &password, ""), &db).await
}

#[tauri::command]
pub(crate) async fn list_columns(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
) -> Result<Vec<ColumnInfo>, AppError> {
    service::list_columns(&service::spec(&host, port, &user, &password, ""), &db, &table).await
}
