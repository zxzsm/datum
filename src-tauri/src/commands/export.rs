use tauri::State;

use crate::dto::{TableExportBatch, TableExportOpen};
use crate::error::AppError;
use crate::service;
use crate::service::export::ExportState;

#[tauri::command]
pub(crate) async fn table_export_open(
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
) -> Result<TableExportOpen, AppError> {
    let spec = service::spec(&host, port, &user, &password, "");
    service::export::table_export_open(
        &spec, &db, &table, where_expr, order_expr, page_size, &state,
    )
    .await
}

#[tauri::command]
pub(crate) async fn table_export_fetch(
    session_id: String,
    state: State<'_, ExportState>,
) -> Result<TableExportBatch, AppError> {
    service::export::table_export_fetch(&session_id, &state).await
}

#[tauri::command]
pub(crate) async fn table_export_close(
    session_id: String,
    state: State<'_, ExportState>,
) -> Result<(), AppError> {
    service::export::table_export_close(&session_id, &state).await
}
