use std::sync::Mutex;

use crate::driver::{CancelHandle, DriverHandle, SessionHandle};
use crate::dto::{ConnSpec, DenyReason, StmtMode, StmtResult, StmtSpan, StmtVerdict};
use crate::error::AppError;
use crate::registry;

pub(crate) const ROW_CAP: usize = 500;
const EMPTY_SQL_MSG: &str = "没有可执行的 SQL：请输入以 ; 结尾的语句";
const CANCELLED_MSG: &str = "查询已取消";
const READONLY_DENIED_MSG: &str = "只读模式仅允许查询语句";
const TX_BLOCKED_MSG: &str =
    "手动事务中不支持该语句（会结束或隐式提交事务），请使用提交/回滚按钮；DDL 请切换到自动提交模式";

/// 当前活动查询的取消控制：cancel 标志 + 活动取消句柄（全进程同时只跟踪一个活动查询）
#[derive(Default)]
pub(crate) struct QueryCtl {
    pub(crate) cancel: bool,
    pub(crate) active: Option<CancelHandle>,
}

pub(crate) struct QueryState(pub(crate) Mutex<QueryCtl>);

impl QueryState {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(QueryCtl::default()))
    }

    /// 新一轮执行开始前重置（早于建连）：cancel=false、无活动句柄
    pub(crate) fn reset(&self) {
        let mut ctl = self.0.lock().unwrap();
        ctl.cancel = false;
        ctl.active = None;
    }

    /// 登记活动取消句柄：不改变 cancel（早到的取消请求不会被覆盖）
    pub(crate) fn set_active(&self, handle: CancelHandle) {
        self.0.lock().unwrap().active = Some(handle);
    }

    /// 本轮结束清理：无活动句柄、cancel=false
    pub(crate) fn clear(&self) {
        let mut ctl = self.0.lock().unwrap();
        ctl.cancel = false;
        ctl.active = None;
    }

    fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap().cancel
    }

    /// 置取消标记并取出活动句柄（同一临界区内完成）
    fn request_cancel(&self) -> Option<CancelHandle> {
        let mut ctl = self.0.lock().unwrap();
        ctl.cancel = true;
        ctl.active.clone()
    }
}

/// 切分脚本；空脚本/纯注释与既有错误文案一致
fn split(driver: &DriverHandle, sql: &str) -> Result<Vec<StmtSpan>, AppError> {
    let spans = driver.split_script(sql)?;
    if spans.is_empty() {
        return Err(AppError::invalid(EMPTY_SQL_MSG));
    }
    Ok(spans)
}

/// 逐条执行（run_auto / run_readonly / tx_query 共用）：
/// 每条前检查取消标志与模式守卫；错误文案前缀由共享层统一添加
pub(crate) async fn run_stmt_loop(
    driver: &DriverHandle,
    session: &SessionHandle,
    sql: &str,
    spans: &[StmtSpan],
    state: &QueryState,
    mode: StmtMode,
) -> Result<Vec<StmtResult>, AppError> {
    let mut out = Vec::new();
    for (idx, span) in spans.iter().enumerate() {
        if state.is_cancelled() {
            return Err(AppError::invalid(CANCELLED_MSG));
        }
        let stmt = &sql[span.start..span.end];
        match driver.check_stmt(stmt, mode) {
            StmtVerdict::Allow => {}
            StmtVerdict::Skip => continue, // 只读模式下的纯注释/空白片段：跳过不执行
            StmtVerdict::Deny(DenyReason::ReadOnly) => {
                return Err(AppError::invalid(READONLY_DENIED_MSG))
            }
            StmtVerdict::Deny(DenyReason::TxBlocked) => {
                return Err(AppError::invalid(TX_BLOCKED_MSG))
            }
        }
        let t0 = std::time::Instant::now();
        match session.exec(stmt, ROW_CAP).await {
            Ok(mut r) => {
                r.ms = t0.elapsed().as_millis() as u64;
                out.push(r);
            }
            Err(e) => {
                return Err(e.with_prefix(&format!("第 {} 条语句执行失败：", idx + 1)));
            }
        }
    }
    Ok(out)
}

/// 自动提交模式：固定单连接，登记取消句柄后逐句执行；任何路径都清理状态并关闭会话
pub(crate) async fn run_auto(
    spec: &ConnSpec,
    binding: Option<&str>,
    sql: &str,
    state: &QueryState,
) -> Result<Vec<StmtResult>, AppError> {
    let driver = registry::driver(&spec.kind)?;
    let spans = split(&driver, sql)?;
    state.reset();
    let session = crate::service::open_session(spec, binding).await?;
    let result: Result<Vec<StmtResult>, AppError> = async {
        let canceller = session.canceller().await?;
        state.set_active(canceller);
        run_stmt_loop(&driver, &session, sql, &spans, state, StmtMode::Auto).await
    }
    .await;
    state.clear();
    session.close().await;
    result
}

/// 只读模式：驱动开启只读事务并只放行查询关键字白名单；结束一律尽力回滚并关闭会话
pub(crate) async fn run_readonly(
    spec: &ConnSpec,
    binding: Option<&str>,
    sql: &str,
    state: &QueryState,
) -> Result<Vec<StmtResult>, AppError> {
    let driver = registry::driver(&spec.kind)?;
    crate::service::require_capability(
        &driver,
        "只读模式",
        matches!(
            driver.descriptor().capabilities.query.readonly.as_str(),
            "serverTx" | "sessionGuard" | "keywordOnly"
        ),
    )?;
    let spans = split(&driver, sql)?;
    state.reset();
    let session = crate::service::open_session(spec, binding).await?;
    let result: Result<Vec<StmtResult>, AppError> = async {
        session.begin_readonly().await?;
        let canceller = session.canceller().await?;
        state.set_active(canceller);
        run_stmt_loop(&driver, &session, sql, &spans, state, StmtMode::ReadOnly).await
    }
    .await;
    let _ = session.rollback().await;
    state.clear();
    session.close().await;
    result
}

/// 停止执行：置取消标记；若有活动句柄则经驱动取消正在执行的语句，无活动句柄直接成功
pub(crate) async fn cancel(state: &QueryState) -> Result<(), AppError> {
    match state.request_cancel() {
        Some(handle) => handle.cancel().await,
        None => Ok(()),
    }
}

/// 执行计划（EXPLAIN）：独立短会话，不读取/提交/回滚手动事务；单条校验与方言前缀由驱动完成；
/// 能力 query.explain 在建连前预检；ms 由共享层计时。
pub(crate) async fn explain(
    spec: &ConnSpec,
    binding: Option<&str>,
    sql: &str,
) -> Result<StmtResult, AppError> {
    let driver = registry::driver(&spec.kind)?;
    crate::service::require_capability(
        &driver,
        "执行计划",
        driver.descriptor().capabilities.query.explain,
    )?;
    let session = crate::service::open_session(spec, binding).await?;
    let result: Result<StmtResult, AppError> = async {
        let t0 = std::time::Instant::now();
        let mut r = session.explain(sql, ROW_CAP).await?;
        r.ms = t0.elapsed().as_millis() as u64;
        Ok(r)
    }
    .await;
    session.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_sets_inactive_and_clears_cancel_before_connect() {
        let state = QueryState::new();
        let _ = state.request_cancel();
        state.set_active(crate::driver::test_cancel_handle());
        assert!(state.is_cancelled());
        assert!(state.0.lock().unwrap().active.is_some());

        state.reset();
        assert!(!state.is_cancelled());
        assert!(state.0.lock().unwrap().active.is_none());
    }

    #[test]
    fn set_active_does_not_clear_cancel_flag() {
        let state = QueryState::new();
        state.reset();
        // 模拟建连期间到达的取消：此时还没有活动句柄，cancel 标记先置位
        let handle = state.request_cancel();
        assert!(handle.is_none());
        assert!(state.is_cancelled());
        // 建连完成后登记活动句柄：不得覆盖早到的取消标记（首句执行前会看到）
        state.set_active(crate::driver::test_cancel_handle());
        assert!(state.is_cancelled());
        assert!(state.0.lock().unwrap().active.is_some());

        state.clear();
        assert!(!state.is_cancelled());
        assert!(state.0.lock().unwrap().active.is_none());
    }

    #[test]
    fn request_cancel_returns_active_handle_clone() {
        let state = QueryState::new();
        state.reset();
        assert!(state.request_cancel().is_none());
        state.reset();
        state.set_active(crate::driver::test_cancel_handle());
        assert!(!state.is_cancelled());
        let handle = state.request_cancel();
        assert!(handle.is_some());
        assert!(state.is_cancelled());
        // 句柄仍是活动的，直到本轮结束 clear
        assert!(state.0.lock().unwrap().active.is_some());
    }
}
