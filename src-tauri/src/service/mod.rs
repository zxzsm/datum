use std::future::Future;

use crate::dto::{ColumnInfo, ConnSpec};
use crate::driver::{DriverHandle, SessionHandle};
use crate::error::AppError;
use crate::registry;

pub(crate) mod alter;
pub(crate) mod export;
pub(crate) mod query;
pub(crate) mod table;
pub(crate) mod tx;

/// 旧平铺连接参数 → ConnSpec：kind 取注册表默认键，options 键沿用数据源字段
pub(crate) fn spec(host: &str, port: u16, user: &str, password: &str, default_db: &str) -> ConnSpec {
    ConnSpec {
        kind: registry::DEFAULT_KIND.to_string(),
        options: serde_json::json!({
            "host": host,
            "port": port,
            "user": user,
            "password": password,
            "defaultDb": default_db,
        }),
    }
}

/// 打开固定单连接会话（binding 为表级命令的目标库；其余命令传 None）
pub(crate) async fn open_session(
    spec: &ConnSpec,
    binding: Option<&str>,
) -> Result<SessionHandle, AppError> {
    let driver: DriverHandle = registry::driver(&spec.kind)?;
    driver.connect(&spec.options, binding).await
}

/// 会话关闭保障：无论业务成功与否都 close 后返回原结果（不持锁跨 await）
pub(crate) async fn with_session<T, F, Fut>(
    spec: &ConnSpec,
    binding: Option<&str>,
    f: F,
) -> Result<T, AppError>
where
    F: FnOnce(SessionHandle) -> Fut,
    Fut: Future<Output = Result<T, AppError>>,
{
    let session = open_session(spec, binding).await?;
    let r = f(session.clone()).await;
    session.close().await;
    r
}

pub(crate) async fn test_connection(spec: &ConnSpec) -> Result<String, AppError> {
    let start = std::time::Instant::now();
    with_session(spec, None, |s| async move { s.ping().await }).await?;
    Ok(format!("已成功 · {} ms", start.elapsed().as_millis()))
}

pub(crate) async fn list_databases(spec: &ConnSpec) -> Result<Vec<String>, AppError> {
    with_session(spec, None, |s| async move { s.list_namespaces().await }).await
}

pub(crate) async fn list_tables(spec: &ConnSpec, db: &str) -> Result<Vec<String>, AppError> {
    with_session(spec, None, |s| async move { s.list_tables(db).await }).await
}

pub(crate) async fn list_columns(
    spec: &ConnSpec,
    db: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>, AppError> {
    with_session(spec, None, |s| async move { s.list_columns(db, table).await }).await
}
