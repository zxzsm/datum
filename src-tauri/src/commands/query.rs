use tauri::State;

use crate::dto::StmtResult;
use crate::error::AppError;
use crate::service;
use crate::service::query::QueryState;

#[tauri::command]
pub(crate) async fn run_query(
    sql: String,
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, AppError> {
    let spec = service::spec(&host, port, &user, &password, &default_db);
    service::query::run_auto(&spec, &sql, &state).await
}

#[tauri::command]
pub(crate) async fn run_readonly_query(
    sql: String,
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, AppError> {
    let spec = service::spec(&host, port, &user, &password, &default_db);
    service::query::run_readonly(&spec, &sql, &state).await
}

#[tauri::command]
pub(crate) async fn cancel_query(
    host: String,
    port: u16,
    user: String,
    password: String,
    state: State<'_, QueryState>,
) -> Result<(), AppError> {
    // 旧平铺连接参数继续接收；实际取消使用会话登记时保存在内存里的取消句柄
    let _ = (host, port, user, password);
    service::query::cancel(&state).await
}
