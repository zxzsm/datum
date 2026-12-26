use tauri::State;

use crate::dto::StmtResult;
use crate::error::AppError;
use crate::service;
use crate::service::query::QueryState;
use crate::service::tx::TxState;

#[tauri::command]
pub(crate) async fn tx_open(
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, TxState>,
) -> Result<String, AppError> {
    let spec = service::spec(&host, port, &user, &password, &default_db);
    service::tx::tx_open(&spec, &state).await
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
