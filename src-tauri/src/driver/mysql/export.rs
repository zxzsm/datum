use sqlx::mysql::MySqlPool;
use sqlx::{Column, Executor, Row, TypeInfo};

use crate::driver::{ExportHandle, ExportJob};
use crate::dto::{ExportReq, StmtCol, TableExportBatch, TableExportOpen};
use crate::error::AppError;
use super::codec::{bigint_strings, binary_display_expr, cell_json};
use super::conn::MySqlSession;
use super::meta::read_table_meta;
use super::sql::{esc_id, has_top_level_semicolon, ident_ok};

/// 全表导出游标：固定一条连接，显式 REPEATABLE READ + READ ONLY 事务；
/// COUNT 与后续每一批 SELECT 都在同一快照内，期间其它连接的已提交修改不会影响本次导出。
pub(crate) struct MySqlExportJob {
    pool: MySqlPool,
    conn_id: u64,
    prefix: String,
    total: u64,
    offset: u64,
    page_size: u32,
}

pub(crate) async fn open(
    session: &MySqlSession,
    req: &ExportReq,
) -> Result<(TableExportOpen, ExportHandle), AppError> {
    let db = req.ns.as_str();
    let table = req.table.as_str();
    if !ident_ok(db) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64",
        ));
    }
    let where_frag = req
        .where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let order_frag = req
        .order_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon)
        || order_frag.is_some_and(has_top_level_semicolon)
    {
        return Err(AppError::invalid("WHERE/ORDER BY 不能包含分号或多条语句"));
    }
    let page = req.page_size;
    // 事务专用单连接池：导出会话期间连接不会被池回收/替换，快照得以跨多次 fetch 保持
    let pool = session.pool().await?;
    let built: Result<(TableExportOpen, MySqlExportJob), AppError> = async {
        sqlx::raw_sql("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        sqlx::raw_sql("START TRANSACTION READ ONLY")
            .execute(&pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let conn_id = super::query::conn_id(&pool).await?;
        let meta = read_table_meta(&pool, db, table).await?;
        let table_type = super::meta::table_type(&pool, db, table).await?;
        let is_view = table_type
            .as_deref()
            .map(|t| t.to_ascii_uppercase().contains("VIEW"))
            .unwrap_or(false);
        let from = format!("{}.{}", esc_id(db), esc_id(table));
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag
            .map(|w| format!(" WHERE (\n{}\n)", w))
            .unwrap_or_default();
        let pk_order = meta
            .pk
            .iter()
            .map(|c| format!("{} ASC", esc_id(c)))
            .collect::<Vec<_>>()
            .join(", ");
        // 分页确定性：LIMIT/OFFSET 分批必须有稳定全序。普通表无显式 ORDER 时用主键 ASC；
        // 无主键普通表与视图没有可用的默认全序，必须要求用户显式填写 ORDER BY，避免跨批漏行/重行。
        if order_frag.is_none() {
            if is_view {
                return Err(AppError::invalid(
                    "视图导出必须填写 ORDER BY：视图没有主键，分批读取需要显式排序以保证行不重不漏",
                ));
            }
            if pk_order.is_empty() {
                return Err(AppError::invalid(format!(
                    "表 {}.{} 没有主键：请在 ORDER BY 中填写能唯一确定行顺序的列后再导出全表",
                    esc_id(db),
                    esc_id(table)
                )));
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
        let prefix = format!(
            "SELECT {} FROM {}{}{}\n",
            col_list, from, where_sql, order_sql
        );
        let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
        let row = sqlx::query(&count_sql)
            .fetch_one(&pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let total = row
            .try_get::<i64, _>(0)
            .map(|v| v as u64)
            .or_else(|_| row.try_get::<u64, _>(0))
            .map_err(|e| AppError::driver(e.to_string()))?;
        // 零行时也能拿到列头：COM_STMT_PREPARE 探测列定义（与 table_rows 同一路径）
        let desc = pool
            .describe(&format!("{}LIMIT 0", prefix))
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let columns = desc
            .columns()
            .iter()
            .map(|c| StmtCol {
                name: c.name().to_string(),
                ty: c.type_info().name().to_string(),
            })
            .collect();
        Ok((
            TableExportOpen {
                session_id: String::new(), // 由共享层生成导出会话序号并回填
                columns,
                total,
                page_size: page,
            },
            MySqlExportJob {
                pool: pool.clone(),
                conn_id,
                prefix,
                total,
                offset: 0,
                page_size: page,
            },
        ))
    }
    .await;
    match built {
        Ok((open, job)) => Ok((open, ExportHandle::MySql(job))),
        Err(e) => {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&pool).await;
            pool.close().await;
            Err(e)
        }
    }
}

impl ExportJob for MySqlExportJob {
    async fn next_batch(&mut self) -> Result<TableExportBatch, AppError> {
        // 读下一批（最多 pageSize 行，LIMIT/OFFSET 在固定快照内执行，内存中只保留这一批）。
        // 取完（done=true）或出错时会话由共享层回滚并关闭；会话在 fetch 期间从 map 取出，天然串行。
        // ponytail: 快照内 OFFSET 分批，深分页代价 O(offset)；千万行级导出可升级为键集游标或服务端流式游标。
        let cur = super::query::conn_id(&self.pool).await;
        if !matches!(cur, Ok(id) if id == self.conn_id) {
            return Err(AppError::SessionGone);
        }
        let sql = format!(
            "{}LIMIT {} OFFSET {}",
            self.prefix, self.page_size, self.offset
        );
        let fetched = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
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
        let start = self.offset;
        self.offset += rows.len() as u64;
        let done = rows.is_empty() || self.offset >= self.total;
        Ok(TableExportBatch {
            rows,
            offset: start,
            next_offset: self.offset,
            done,
        })
    }

    async fn close(&mut self) {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&self.pool).await;
        self.pool.close().await;
    }
}
