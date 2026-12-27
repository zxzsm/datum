use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::driver::ExportHandle;
use crate::dto::{
    ColFilter, ConnSpec, ExportReq, InsertScriptReq, SortSpec, TableExportBatch, TableExportOpen,
};
use crate::error::AppError;
use crate::registry;
use crate::service::{
    db_binding, open_session, require_capability, validate_col_filters, validate_sort_order,
};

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
    col_filters: Vec<ColFilter>,
    sort: Option<SortSpec>,
    state: &ExportState,
) -> Result<TableExportOpen, AppError> {
    let driver = registry::driver(&spec.kind)?;
    require_capability(
        &driver,
        "导出全表",
        driver.descriptor().capabilities.export.full_table,
    )?;
    validate_sort_order(sort.as_ref(), order_expr.as_deref())?;
    validate_col_filters(&col_filters)?;
    let page = page_size.clamp(1, EXPORT_PAGE_MAX);
    let req = ExportReq {
        ns: db.to_string(),
        table: table.to_string(),
        where_expr,
        order_expr,
        page_size: page,
        col_filters,
        sort,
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

/// 插入脚本文本生成（纯函数、无连接）；能力 export.sqlInsert 预检，Binary 列/空 columns 由驱动拒绝
pub(crate) fn encode_sql_insert(kind: &str, req: &InsertScriptReq) -> Result<String, AppError> {
    let driver = registry::driver(kind)?;
    require_capability(
        &driver,
        "生成插入脚本",
        driver.descriptor().capabilities.export.sql_insert,
    )?;
    driver.encode_sql_insert(req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{InsertColumn, InsertTarget, ValueKind};
    use serde_json::json;

    #[test]
    fn encode_sql_insert_service_routes_to_registered_driver() {
        let req = InsertScriptReq {
            target: InsertTarget { db: "d".into(), table: "t".into() },
            columns: vec![InsertColumn { name: "a".into(), kind: ValueKind::Num }],
            rows: vec![vec![json!(1)]],
        };
        assert_eq!(
            encode_sql_insert("mysql", &req).unwrap(),
            "INSERT INTO \x60d\x60.\x60t\x60 (\x60a\x60) VALUES (1);\n"
        );
        let e = encode_sql_insert("postgres", &req).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("postgres"));
    }
}
