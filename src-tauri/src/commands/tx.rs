use tauri::State;

use crate::dto::{ConnArgs, StmtResult};
use crate::error::AppError;
use crate::service;
use crate::service::query::QueryState;
use crate::service::tx::TxState;

#[tauri::command]
pub(crate) async fn tx_open(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    state: State<'_, TxState>,
) -> Result<String, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    // 顶层 defaultDb 作本次调用的命名空间 binding 覆盖
    service::tx::tx_open(&spec, args.binding(), &state).await
}

#[tauri::command]
pub(crate) async fn tx_query(
    session_id: String,
    sql: String,
    state: State<'_, TxState>,
    qstate: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, AppError> {
    service::tx::tx_query(&session_id, &sql, &state, &qstate).await
}

#[tauri::command]
pub(crate) async fn tx_commit(session_id: String, state: State<'_, TxState>) -> Result<(), AppError> {
    service::tx::tx_commit(&session_id, &state).await
}

#[tauri::command]
pub(crate) async fn tx_rollback(
    session_id: String,
    state: State<'_, TxState>,
) -> Result<(), AppError> {
    service::tx::tx_rollback(&session_id, &state).await
}

#[tauri::command]
pub(crate) async fn tx_reset_all(state: State<'_, TxState>) -> Result<u64, AppError> {
    Ok(service::tx::tx_reset_all(&state).await)
}
