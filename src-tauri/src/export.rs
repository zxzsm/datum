use serde::Serialize;
use sqlx::mysql::MySqlPool;
use sqlx::Column;
use sqlx::Executor;
use sqlx::Row;
use sqlx::TypeInfo;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::State;

use crate::alter::ident_ok;
use crate::db::{esc_id, pool_for_tx};
use crate::query::{bigint_strings, cell_json, StmtCol};
use crate::table::{binary_display_expr, has_top_level_semicolon, read_table_meta};

/* ============ 全表导出（只读事务快照 + 分批读取，不受 ROW_CAP=500 限制） ============ */

const EXPORT_PAGE_MAX: u32 = 5000;
const EXPORT_GONE_MSG: &str = "导出会话已失效（连接已断开或事务已结束），请重新开始导出";
/// 空闲超过该时长的导出会话在下一次 open 时回收（回收只回滚只读事务并关连接，不碰数据）
const EXPORT_IDLE: Duration = Duration::from_secs(600);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableExportOpen {
    session_id: String,
    columns: Vec<StmtCol>,
    total: u64,
    page_size: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableExportBatch {
    rows: Vec<Vec<serde_json::Value>>,
    offset: u64,
    next_offset: u64,
    done: bool,
}

pub(crate) struct ExportSession {
    pool: MySqlPool,
    conn_id: u64,
    prefix: String,
    total: u64,
    offset: u64,
    page_size: u32,
    last_used: Instant,
}

pub(crate) struct ExportState(pub(crate) Mutex<HashMap<String, ExportSession>>);

static EXPORT_SEQ: AtomicU64 = AtomicU64::new(1);

async fn reap_exports(state: &ExportState) {
    let expired: Vec<ExportSession> = {
        let mut map = state.0.lock().unwrap();
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, s)| s.last_used.elapsed() > EXPORT_IDLE)
            .map(|(k, _)| k.clone())
            .collect();
        keys.iter().filter_map(|k| map.remove(k)).collect()
    };
    for s in expired {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&s.pool).await;
        s.pool.close().await;
    }
}

/// 打开导出会话：固定一条连接，显式 REPEATABLE READ + READ ONLY 事务；
/// COUNT 与后续每一批 SELECT 都在同一快照内，期间其它连接的已提交修改不会影响本次导出。
async fn table_export_open_impl(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    page_size: u32,
    state: &ExportState,
) -> Result<TableExportOpen, String> {
    if !ident_ok(&db) || !ident_ok(&table) {
        return Err("非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64".into());
    }
    let where_frag = where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let order_frag = order_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon)
        || order_frag.is_some_and(has_top_level_semicolon)
    {
        return Err("WHERE/ORDER BY 不能包含分号或多条语句".to_string());
    }
    let page = page_size.clamp(1, EXPORT_PAGE_MAX);
    reap_exports(state).await;
    // 事务专用单连接池：导出会话期间连接不会被池回收/替换，快照得以跨多次 fetch 保持
    let pool = pool_for_tx(&host, port, &user, &password, &db).await?;
    let built: Result<(TableExportOpen, ExportSession), String> = async {
        sqlx::raw_sql("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&pool)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::raw_sql("START TRANSACTION READ ONLY").execute(&pool).await.map_err(|e| e.to_string())?;
        let conn_id: u64 = sqlx::query_scalar("SELECT CONNECTION_ID()").fetch_one(&pool).await.map_err(|e| e.to_string())?;
        let meta = read_table_meta(&pool, &db, &table).await?;
        let table_type: Option<String> = sqlx::query_scalar(
            "SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
        )
        .bind(&db)
        .bind(&table)
        .fetch_optional(&pool)
        .await
        .map_err(|e| e.to_string())?;
        let is_view = table_type.as_deref().map(|t| t.to_ascii_uppercase().contains("VIEW")).unwrap_or(false);
        let from = format!("{}.{}", esc_id(&db), esc_id(&table));
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag.map(|w| format!(" WHERE (\n{}\n)", w)).unwrap_or_default();
        let pk_order = meta.pk.iter().map(|c| format!("{} ASC", esc_id(c))).collect::<Vec<_>>().join(", ");
        // 分页确定性：LIMIT/OFFSET 分批必须有稳定全序。普通表无显式 ORDER 时用主键 ASC；
        // 无主键普通表与视图没有可用的默认全序，必须要求用户显式填写 ORDER BY，避免跨批漏行/重行。
        if order_frag.is_none() {
            if is_view {
                return Err("视图导出必须填写 ORDER BY：视图没有主键，分批读取需要显式排序以保证行不重不漏".to_string());
            }
            if pk_order.is_empty() {
                return Err(format!(
                    "表 {}.{} 没有主键：请在 ORDER BY 中填写能唯一确定行顺序的列后再导出全表",
                    esc_id(&db),
                    esc_id(&table)
                ));
            }
        }
        // 无 order_expr 且有主键时默认按主键 ASC；有自定义 ORDER 时追加主键作为稳定次序（换行避免行注释吞掉追加项）
        let order_sql = if let Some(o) = order_frag {
            if pk_order.is_empty() {
                format!(" ORDER BY {}\n", o)
            } else {
                format!(" ORDER BY {}\n, {}\n", o, pk_order)
            }
        } else if !pk_order.is_empty() {
            format!(" ORDER BY {}\n", pk_order)
        } else {
            String::new()
        };
        // 与 table_rows 相同的列投影：BLOB/BINARY/BIT/空间列只读展示（HEX/BIN/WKT），保留原列名
        let col_list = meta
            .columns
            .iter()
            .map(|c| match binary_display_expr(&c.name, &c.ty) {
                Some(expr) => format!("{} AS {}", expr, esc_id(&c.name)),
                None => esc_id(&c.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let prefix = format!("SELECT {} FROM {}{}{}\n", col_list, from, where_sql, order_sql);
        let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
        let row = sqlx::query(&count_sql).fetch_one(&pool).await.map_err(|e| e.to_string())?;
        let total = row
            .try_get::<i64, _>(0)
            .map(|v| v as u64)
            .or_else(|_| row.try_get::<u64, _>(0))
            .map_err(|e| e.to_string())?;
        // 零行时也能拿到列头：COM_STMT_PREPARE 探测列定义（与 table_rows 同一路径）
        let desc = pool.describe(&format!("{}LIMIT 0", prefix)).await.map_err(|e| e.to_string())?;
        let columns = desc
            .columns()
            .iter()
            .map(|c| StmtCol { name: c.name().to_string(), ty: c.type_info().name().to_string() })
            .collect();
        let session_id = format!("exp-{}", EXPORT_SEQ.fetch_add(1, Ordering::Relaxed));
        Ok((
            TableExportOpen { session_id: session_id.clone(), columns, total, page_size: page },
            ExportSession { pool: pool.clone(), conn_id, prefix, total, offset: 0, page_size: page, last_used: Instant::now() },
        ))
    }
    .await;
    match built {
        Ok((res, sess)) => {
            state.0.lock().unwrap().insert(res.session_id.clone(), sess);
            Ok(res)
        }
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&pool).await;
            pool.close().await;
            Err(e)
        }
    }
}

/// 读取下一批（最多 pageSize 行，LIMIT/OFFSET 在固定快照内执行，内存中只保留这一批）。
/// 取完（done=true）或出错时会话自动回滚并关闭；会话在 fetch 期间从 map 取出，天然串行。
/// ponytail: 快照内 OFFSET 分批，深分页代价 O(offset)；千万行级导出可升级为键集游标或服务端流式游标。
async fn table_export_fetch_impl(
    session_id: String,
    state: &ExportState,
) -> Result<TableExportBatch, String> {
    let mut sess = match state.0.lock().unwrap().remove(&session_id) {
        Some(s) => s,
        None => return Err("导出会话不存在或已结束".into()),
    };
    let run: Result<TableExportBatch, String> = async {
        let cur: Result<u64, _> = sqlx::query_scalar("SELECT CONNECTION_ID()")
            .fetch_one(&sess.pool)
            .await;
        if !matches!(cur, Ok(id) if id == sess.conn_id) {
            return Err(EXPORT_GONE_MSG.into());
        }
        let sql = format!(
            "{}LIMIT {} OFFSET {}",
            sess.prefix, sess.page_size, sess.offset
        );
        let fetched = sqlx::query(&sql)
            .fetch_all(&sess.pool)
            .await
            .map_err(|e| e.to_string())?;
        let cols: Vec<StmtCol> = fetched
            .first()
            .map(|first| {
                first
                    .columns()
                    .iter()
                    .map(|c| StmtCol {
                        name: c.name().to_string(),
                        ty: c.type_info().name().to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::with_capacity(fetched.len());
        if !cols.is_empty() {
            for r in fetched.iter() {
                rows.push(
                    (0..cols.len())
                        .map(|i| cell_json(r, i, &cols[i].ty))
                        .collect(),
                );
            }
        }
        bigint_strings(&cols, &mut rows);
        let start = sess.offset;
        sess.offset += rows.len() as u64;
        let done = rows.is_empty() || sess.offset >= sess.total;
        Ok(TableExportBatch {
            rows,
            offset: start,
            next_offset: sess.offset,
            done,
        })
    }
    .await;
    match run {
        Ok(b) => {
            if b.done {
                let _ = sqlx::raw_sql("ROLLBACK").execute(&sess.pool).await;
                sess.pool.close().await;
            } else {
                sess.last_used = Instant::now();
                state.0.lock().unwrap().insert(session_id, sess);
            }
            Ok(b)
        }
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&sess.pool).await;
            sess.pool.close().await;
            Err(e)
        }
    }
}

async fn table_export_close_impl(session_id: String, state: &ExportState) -> Result<(), String> {
    let sess = state.0.lock().unwrap().remove(&session_id);
    if let Some(s) = sess {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&s.pool).await;
        s.pool.close().await;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn table_export_open(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    page_size: u32,
    state: State<'_, ExportState>,
) -> Result<TableExportOpen, String> {
    table_export_open_impl(
        host, port, user, password, db, table, where_expr, order_expr, page_size, &state,
    )
    .await
}

#[tauri::command]
pub(crate) async fn table_export_fetch(
    session_id: String,
    state: State<'_, ExportState>,
) -> Result<TableExportBatch, String> {
    table_export_fetch_impl(session_id, &state).await
}

#[tauri::command]
pub(crate) async fn table_export_close(
    session_id: String,
    state: State<'_, ExportState>,
) -> Result<(), String> {
    table_export_close_impl(session_id, &state).await
}
