use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::driver::ExportHandle;
use crate::dto::{ConnSpec, ExportReq, TableExportBatch, TableExportOpen};
use crate::error::AppError;
use crate::service::{db_binding, open_session};

/* ============ 全表导出会话注册表（只读快照、分批读取） ============ */

const EXPORT_PAGE_MAX: u32 = 5000;
const EXPORT_GONE_MSG: &str = "导出会话已失效（连接已断开或事务已结束），请重新开始导出";
const EXPORT_NOT_FOUND_MSG: &str = "导出会话不存在或已结束";
/// 空闲超过该时长的导出会话在下一次 open 时回收（回收只回滚只读事务并关连接，不碰数据）
const EXPORT_IDLE: Duration = Duration::from_secs(600);

pub(crate) struct ExportEntry {
    job: ExportHandle,
    last_used: Instant,
}

pub(crate) struct ExportState(pub(crate) Mutex<HashMap<String, ExportEntry>>);

static EXPORT_SEQ: AtomicU64 = AtomicU64::new(1);

impl ExportState {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

async fn reap_exports(state: &ExportState) {
    let expired: Vec<ExportEntry> = {
        let mut map = state.0.lock().unwrap();
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, e)| e.last_used.elapsed() > EXPORT_IDLE)
            .map(|(k, _)| k.clone())
            .collect();
        keys.iter().filter_map(|k| map.remove(k)).collect()
    };
    for mut e in expired {
        e.job.close().await;
    }
}

pub(crate) async fn table_export_open(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    where_expr: Option<String>,
    order_expr: Option<String>,
    page_size: u32,
    state: &ExportState,
) -> Result<TableExportOpen, AppError> {
    let page = page_size.clamp(1, EXPORT_PAGE_MAX);
    let req = ExportReq {
        ns: db.to_string(),
        table: table.to_string(),
        where_expr,
        order_expr,
        page_size: page,
    };
    reap_exports(state).await;
    // 导出游标由驱动建立并拥有自己的固定连接；失败时驱动已回滚并关闭连接
    let session = open_session(spec, db_binding(db)).await?;
    let (mut open, job) = session.export_start(&req).await?;
    open.session_id = format!("exp-{}", EXPORT_SEQ.fetch_add(1, Ordering::Relaxed));
    let id = open.session_id.clone();
    state.0.lock().unwrap().insert(
        id,
        ExportEntry {
            job,
            last_used: Instant::now(),
        },
    );
    Ok(open)
}

pub(crate) async fn table_export_fetch(
    session_id: &str,
    state: &ExportState,
) -> Result<TableExportBatch, AppError> {
    let mut entry = match state.0.lock().unwrap().remove(session_id) {
        Some(e) => e,
        None => return Err(AppError::invalid(EXPORT_NOT_FOUND_MSG)),
    };
    let run = entry.job.next_batch().await;
    match run {
        Ok(b) => {
            if b.done {
                entry.job.close().await;
            } else {
                entry.last_used = Instant::now();
                state.0.lock().unwrap().insert(session_id.to_string(), entry);
            }
            Ok(b)
        }
        Err(e) => {
            entry.job.close().await;
            Err(e.map_session_gone(EXPORT_GONE_MSG))
        }
    }
}

pub(crate) async fn table_export_close(
    session_id: &str,
    state: &ExportState,
) -> Result<(), AppError> {
    let entry = state.0.lock().unwrap().remove(session_id);
    if let Some(mut e) = entry {
        e.job.close().await;
    }
    Ok(())
}
