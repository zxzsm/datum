use crate::dto::{ConnArgs, EditResult, TableEdits, TableMeta, TableRows, TableValues};
use crate::error::AppError;
use crate::service;

#[tauri::command]
pub(crate) async fn table_meta(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
    table: String,
) -> Result<TableMeta, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::table::table_meta(&spec, &db, &table).await
}

#[tauri::command]
pub(crate) async fn table_rows(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<TableRows, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::table::table_rows(&spec, &db, &table, where_expr, order_expr, limit, offset).await
}

#[tauri::command]
pub(crate) async fn table_values(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
    table: String,
    column: String,
    where_expr: Option<String>,
    limit: u32,
) -> Result<TableValues, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::table::table_values(&spec, &db, &table, &column, where_expr, limit).await
}

#[tauri::command]
pub(crate) async fn table_apply_edits(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
    table: String,
    edits: TableEdits,
) -> Result<EditResult, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::table::table_apply_edits(&spec, &db, &table, edits).await
}
