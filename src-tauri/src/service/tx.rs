use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::driver::{CancelHandle, DriverHandle, SessionHandle};
use crate::dto::{ConnSpec, StmtMode, StmtResult, StmtSpan};
use crate::error::AppError;
use crate::registry;
use crate::service::query::{run_stmt_loop, QueryState};
use crate::service::open_session;

/* ============ 手动事务会话（每个会话独占一条永不自动回收的连接） ============ */

#[derive(Clone)]
pub(crate) struct TxSession {
    driver: DriverHandle,
    session: SessionHandle,
    token: String,
    canceller: CancelHandle,
}

pub(crate) struct TxState(pub(crate) Mutex<HashMap<String, TxSession>>);

pub(crate) const TX_GONE_MSG: &str = "事务会话已失效（连接已断开或事务已结束），请重新执行";

static TX_SEQ: AtomicU64 = AtomicU64::new(1);

impl TxState {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

pub(crate) async fn tx_open(
    spec: &ConnSpec,
    binding: Option<&str>,
    state: &TxState,
) -> Result<String, AppError> {
    let driver = registry::driver(&spec.kind)?;
    crate::service::require_capability(
        &driver,
        "手动事务",
        driver.descriptor().capabilities.transaction.manual,
    )?;
    let session = open_session(spec, binding).await?;
    let built: Result<(String, CancelHandle), AppError> = async {
        session.begin_manual().await?;
        // 记下事务所在连接身份；以后每次操作前校验，连接一旦换过就作废会话（绝不能在新连接上继续）
        let token = session.conn_token().await?;
        let canceller = session.canceller().await?;
        Ok((token, canceller))
    }
    .await;
    match built {
        Ok((token, canceller)) => {
            let id = format!("tx-{}", TX_SEQ.fetch_add(1, Ordering::Relaxed));
            {
                let mut map = state.0.lock().unwrap();
                map.insert(
                    id.clone(),
                    TxSession {
                        driver,
                        session,
                        token,
                        canceller,
                    },
                );
            }
            Ok(id)
        }
        Err(e) => {
            session.close().await;
            Err(e)
        }
    }
}

/// 校验会话仍绑在 tx_open 时那条连接上；失效则移除、关闭会话并返回 false
async fn tx_alive(state: &TxState, session_id: &str, session: &TxSession) -> bool {
    let cur = session.session.conn_token().await;
    if matches!(cur, Ok(ref token) if *token == session.token) {
        return true;
    }
    state.0.lock().unwrap().remove(session_id);
    session.session.close().await;
    false
}

pub(crate) async fn tx_query(
    session_id: &str,
    sql: &str,
    state: &TxState,
    qstate: &QueryState,
) -> Result<Vec<StmtResult>, AppError> {
    // 先按方言切分（空脚本报错优先于会话查找，与原行为一致）：会话存在时用其所属驱动，
    // 不存在时用默认驱动切分后再报会话不存在（保持旧错误优先级）
    let split_driver = {
        let map = state.0.lock().unwrap();
        match map.get(session_id) {
            Some(s) => s.driver.clone(),
            None => registry::driver(registry::DEFAULT_KIND)?,
        }
    };
    let spans: Vec<StmtSpan> = split_driver.split_script(sql)?;
    if spans.is_empty() {
        return Err(AppError::invalid("没有可执行的 SQL：请输入以 ; 结尾的语句"));
    }
    let session = {
        let map = state.0.lock().unwrap();
        match map.get(session_id) {
            Some(s) => s.clone(),
            None => return Err(AppError::invalid("事务会话不存在或已关闭")),
        }
    };
    qstate.reset();
    let result: Result<Vec<StmtResult>, AppError> = async {
        if !tx_alive(state, session_id, &session).await {
            return Err(AppError::invalid(TX_GONE_MSG));
        }
        // 登记取消句柄（不改变 cancel 标记）
        qstate.set_active(session.canceller.clone());
        // 手动事务模式：禁止事务控制/隐式提交语句，逐条执行且失败不关会话
        run_stmt_loop(
            &session.driver,
            &session.session,
            sql,
            &spans,
            qstate,
            StmtMode::Tx,
        )
        .await
    }
    .await;
    qstate.clear();
    result
}

pub(crate) async fn tx_commit(session_id: &str, state: &TxState) -> Result<(), AppError> {
    let session = { state.0.lock().unwrap().remove(session_id) };
    let session = match session {
        Some(s) => s,
        None => return Err(AppError::invalid("没有进行中的事务")),
    };
    // 已从 map 移除；连接失效时不能假装提交成功，直接报错并关连接
    if !tx_alive(state, session_id, &session).await {
        return Err(AppError::invalid(TX_GONE_MSG));
    }
    let r = session.session.commit().await;
    // 无论 COMMIT 成败都关连接：失败时连接被丢弃，服务器回滚未提交事务，不悬挂
    session.session.close().await;
    r
}

pub(crate) async fn tx_rollback(session_id: &str, state: &TxState) -> Result<(), AppError> {
    let session = { state.0.lock().unwrap().remove(session_id) };
    let session = match session {
        Some(s) => s,
        None => return Ok(()),
    };
    let r = session.session.rollback().await;
    session.session.close().await;
    r
}

/// 整体取出全部遗留会话（不持锁跨 await），逐个尽力回滚并关连接以释放行锁；
/// 单个回滚失败也继续清其余会话。返回关闭数量。
pub(crate) async fn tx_reset_all(state: &TxState) -> u64 {
    let sessions: Vec<TxSession> = {
        let mut map = state.0.lock().unwrap();
        map.drain().map(|(_, s)| s).collect()
    };
    let count = sessions.len() as u64;
    for s in sessions {
        // 失败也继续：close 会丢弃连接，服务器随连接关闭自动回滚未提交事务
        let _ = s.session.rollback().await;
        s.session.close().await;
    }
    count
}
