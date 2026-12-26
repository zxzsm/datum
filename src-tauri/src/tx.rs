use sqlx::mysql::MySqlPool;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::State;

use crate::db::pool_for_tx;
use crate::query::{run_stmt_loop, split_stmts, QueryState, StmtMode, StmtResult, TX_GONE_MSG};

/* ============ 手动事务会话（每个会话独占一条永不自动回收的连接） ============ */

#[derive(Clone)]
pub(crate) struct TxSession {
    pool: MySqlPool,
    conn_id: u64,
}

pub(crate) struct TxState(pub(crate) Mutex<HashMap<String, TxSession>>);

static TX_SEQ: AtomicU64 = AtomicU64::new(1);

#[tauri::command]
pub(crate) async fn tx_open(
    host: String,
    port: u16,
    user: String,
    password: String,
    default_db: String,
    state: State<'_, TxState>,
) -> Result<String, String> {
    // 事务专用池：min=1、无 idle_timeout / max_lifetime，连接不会被池 reaper 回收换成新连接
    let pool = pool_for_tx(&host, port, &user, &password, &default_db).await?;
    if let Err(e) = sqlx::raw_sql("START TRANSACTION").execute(&pool).await {
        pool.close().await;
        return Err(e.to_string());
    }
    // 记下事务所在连接；以后每次操作前校验，连接一旦换过就作废会话（绝不能在新连接上继续）
    let conn_id: u64 = match sqlx::query_scalar("SELECT CONNECTION_ID()")
        .fetch_one(&pool)
        .await
    {
        Ok(id) => id,
        Err(e) => {
            pool.close().await;
            return Err(e.to_string());
        }
    };
    let id = format!("tx-{}", TX_SEQ.fetch_add(1, Ordering::Relaxed));
    {
        let mut map = state.0.lock().unwrap();
        map.insert(id.clone(), TxSession { pool, conn_id });
    }
    Ok(id)
}

/// 校验会话仍绑在 tx_open 时那条连接上；失效则移除、关池并返回 false
async fn tx_alive(state: &TxState, session_id: &str, session: &TxSession) -> bool {
    let cur: Result<u64, _> = sqlx::query_scalar("SELECT CONNECTION_ID()")
        .fetch_one(&session.pool)
        .await;
    if matches!(cur, Ok(id) if id == session.conn_id) {
        return true;
    }
    state.0.lock().unwrap().remove(session_id);
    session.pool.close().await;
    false
}

#[tauri::command]
pub(crate) async fn tx_query(
    session_id: String,
    sql: String,
    state: State<'_, TxState>,
    qstate: State<'_, QueryState>,
) -> Result<Vec<StmtResult>, String> {
    let stmts = split_stmts(&sql)?;
    let session = {
        let map = state.0.lock().unwrap();
        match map.get(&session_id) {
            Some(s) => s.clone(),
            None => return Err("事务会话不存在或已关闭".into()),
        }
    };
    {
        let mut ctl = qstate.0.lock().unwrap();
        ctl.cancel = false;
        ctl.thread_id = None;
    }
    let result: Result<Vec<StmtResult>, String> = async {
        if !tx_alive(&state, &session_id, &session).await {
            return Err(TX_GONE_MSG.into());
        }
        {
            let mut ctl = qstate.0.lock().unwrap();
            ctl.thread_id = Some(session.conn_id);
        }
        // 手动事务模式：禁止事务控制/隐式提交语句，逐条执行且失败不关会话
        run_stmt_loop(&session.pool, &stmts, &qstate, StmtMode::Tx).await
    }
    .await;
    {
        let mut ctl = qstate.0.lock().unwrap();
        ctl.thread_id = None;
        ctl.cancel = false;
    }
    result
}

#[tauri::command]
pub(crate) async fn tx_commit(session_id: String, state: State<'_, TxState>) -> Result<(), String> {
    let session = { state.0.lock().unwrap().remove(&session_id) };
    let session = match session {
        Some(p) => p,
        None => return Err("没有进行中的事务".into()),
    };
    // 已从 map 移除；连接失效时不能假装提交成功，直接报错并关池
    if !tx_alive(&state, &session_id, &session).await {
        return Err(TX_GONE_MSG.into());
    }
    let r = sqlx::raw_sql("COMMIT")
        .execute(&session.pool)
        .await
        .map_err(|e| e.to_string());
    // 无论 COMMIT 成败都关池：失败时连接被丢弃，服务器回滚未提交事务，不悬挂
    session.pool.close().await;
    r.map(|_| ())
}

#[tauri::command]
pub(crate) async fn tx_rollback(
    session_id: String,
    state: State<'_, TxState>,
) -> Result<(), String> {
    let session = { state.0.lock().unwrap().remove(&session_id) };
    let session = match session {
        Some(p) => p,
        None => return Ok(()),
    };
    let r = sqlx::raw_sql("ROLLBACK")
        .execute(&session.pool)
        .await
        .map_err(|e| e.to_string());
    session.pool.close().await;
    r.map(|_| ())
}

/// 页面刷新/重载后前端丢失旧手动事务会话 id（O-1）：整体取出全部遗留会话（不持锁跨 await），
/// 逐个尽力 ROLLBACK 并关连接以释放行锁；单个 ROLLBACK 失败也继续清其余会话。返回关闭数量。
async fn tx_reset_all_impl(state: &TxState) -> u64 {
    let sessions: Vec<TxSession> = {
        let mut map = state.0.lock().unwrap();
        map.drain().map(|(_, s)| s).collect()
    };
    let count = sessions.len() as u64;
    for s in sessions {
        // 失败也继续：close 会丢弃连接，服务器随连接关闭自动回滚未提交事务
        let _ = sqlx::raw_sql("ROLLBACK").execute(&s.pool).await;
        s.pool.close().await;
    }
    count
}

/// 清空全部后端手动事务会话（应用启动恢复前调用一次，清理页面重载遗留的未提交事务/行锁）
#[tauri::command]
pub(crate) async fn tx_reset_all(state: State<'_, TxState>) -> Result<u64, String> {
    Ok(tx_reset_all_impl(&state).await)
}
