use tauri::State;

use crate::dto::{
    ColFilter, ConnArgs, InsertColumn, InsertScriptReq, InsertScriptResult, InsertTarget,
    SortSpec, TableExportBatch, TableExportOpen,
};
use crate::error::AppError;
use crate::service;
use crate::service::export::ExportState;

#[tauri::command]
pub(crate) async fn table_export_open(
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
    page_size: u32,
    col_filters: Option<Vec<ColFilter>>,
    sort: Option<SortSpec>,
    state: State<'_, ExportState>,
) -> Result<TableExportOpen, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::export::table_export_open(
        &spec,
        &db,
        &table,
        where_expr,
        order_expr,
        page_size,
        col_filters.unwrap_or_default(),
        sort,
        &state,
    )
    .await
}

/// 同步纯函数：按列 ValueKind 生成整段插入脚本文本（仅文本输出，不执行）
#[tauri::command]
pub(crate) fn encode_sql_insert(
    kind: String,
    target: InsertTarget,
    columns: Vec<InsertColumn>,
    rows: Vec<Vec<serde_json::Value>>,
) -> Result<InsertScriptResult, AppError> {
    let req = InsertScriptReq {
        target,
        columns,
        rows,
    };
    let text = service::export::encode_sql_insert(&kind, &req)?;
    Ok(InsertScriptResult { text })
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
