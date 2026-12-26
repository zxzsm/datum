use crate::dto::{EditResult, TableEdits, TableMeta, TableRows, TableValues};
use crate::error::AppError;
use crate::service;

#[tauri::command]
pub(crate) async fn table_meta(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
) -> Result<TableMeta, AppError> {
    let spec = service::spec(&host, port, &user, &password, "");
    service::table::table_meta(&spec, &db, &table).await
}

#[tauri::command]
pub(crate) async fn table_rows(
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
) -> Result<TableRows, AppError> {
    let spec = service::spec(&host, port, &user, &password, "");
    service::table::table_rows(&spec, &db, &table, where_expr, order_expr, limit, offset).await
}

#[tauri::command]
pub(crate) async fn table_values(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    column: String,
    where_expr: Option<String>,
    limit: u32,
) -> Result<TableValues, AppError> {
    let spec = service::spec(&host, port, &user, &password, "");
    service::table::table_values(&spec, &db, &table, &column, where_expr, limit).await
}

#[tauri::command]
pub(crate) async fn table_apply_edits(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    edits: TableEdits,
) -> Result<EditResult, AppError> {
    let spec = service::spec(&host, port, &user, &password, "");
    service::table::table_apply_edits(&spec, &db, &table, edits).await
}
