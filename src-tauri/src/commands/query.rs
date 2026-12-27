use tauri::State;

use crate::dto::{ConnArgs, StmtResult};
use crate::error::AppError;
use crate::service;
use crate::service::query::QueryState;

#[tauri::command]
pub(crate) async fn run_query(
    sql: String,
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    state: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    // 顶层 defaultDb 仅作本次调用的命名空间 binding 覆盖，不写入 options
    service::query::run_auto(&spec, args.binding(), &sql, &state).await
}

#[tauri::command]
pub(crate) async fn run_readonly_query(
    sql: String,
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    state: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::query::run_readonly(&spec, args.binding(), &sql, &state).await
}

/// 执行计划：独立短会话（不触碰手动事务）；顶层 defaultDb 作 binding；能力 query.explain 预检
#[tauri::command]
pub(crate) async fn explain_query(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    sql: String,
) -> Result<StmtResult, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::query::explain(&spec, args.binding(), &sql).await
}

#[tauri::command]
pub(crate) async fn cancel_query(
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    state: State<'_, QueryState>,
) -> Result<(), AppError> {
    // 所有参数可选：旧平铺连接参数照样接收但忽略；实际取消使用会话登记时保存在内存里的活动取消句柄
    let _ = (host, port, user, password);
    service::query::cancel(&state).await
}
