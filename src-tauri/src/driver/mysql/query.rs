use sqlx::mysql::MySqlPool;
use sqlx::{Column, Executor, Row, TypeInfo};

use crate::dto::StmtResult;
use crate::error::AppError;
use super::codec::{cell_json, stmt_col};
use super::lexer::is_query_stmt;

pub(crate) async fn ping(pool: &MySqlPool) -> Result<(), AppError> {
    sqlx::query("SELECT 1")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(())
}

pub(crate) async fn conn_id(pool: &MySqlPool) -> Result<u64, AppError> {
    sqlx::query_scalar("SELECT CONNECTION_ID()")
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))
}

pub(crate) async fn begin_manual(pool: &MySqlPool) -> Result<(), AppError> {
    sqlx::raw_sql("START TRANSACTION")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(())
}

pub(crate) async fn begin_readonly(pool: &MySqlPool) -> Result<(), AppError> {
    sqlx::raw_sql("START TRANSACTION READ ONLY")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(())
}

pub(crate) async fn commit(pool: &MySqlPool) -> Result<(), AppError> {
    sqlx::raw_sql("COMMIT")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(())
}

pub(crate) async fn rollback(pool: &MySqlPool) -> Result<(), AppError> {
    sqlx::raw_sql("ROLLBACK")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(())
}

/// 导出快照：先设置 REPEATABLE READ 会话隔离级别，再开启只读事务（顺序与现状一致）
pub(crate) async fn begin_snapshot(pool: &MySqlPool) -> Result<(), AppError> {
    sqlx::raw_sql("SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    sqlx::raw_sql("START TRANSACTION READ ONLY")
        .execute(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(())
}

/// 单条语句执行：按首词分流结果集（raw_sql 文本协议）或 DML（affected）；
/// row_cap 为共享层传入的行数上限；0 行结果用 describe 探测列定义，失败退回空列。
pub(crate) async fn exec(pool: &MySqlPool, sql: &str, row_cap: usize) -> Result<StmtResult, AppError> {
    if is_query_stmt(sql) {
        // raw_sql 走文本协议（COM_QUERY）：DATETIME/DECIMAL/JSON 等按服务器文本原样返回
        let rows = sqlx::raw_sql(sql)
            .fetch_all(pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let mut cols = Vec::new();
        if let Some(first) = rows.first() {
            cols = first
                .columns()
                .iter()
                .map(|c| stmt_col(c.name(), c.type_info().name()))
                .collect();
        } else if let Ok(desc) = pool.describe(sql).await {
            // 0 行结果拿不到首行元数据 → 走 COM_STMT_PREPARE 探测列定义（SHOW CREATE 等不可 prepare 的语句退回空列）
            cols = desc
                .columns()
                .iter()
                .map(|c| stmt_col(c.name(), c.type_info().name()))
                .collect();
        }
        let mut out = Vec::new();
        let mut truncated = false;
        if !cols.is_empty() {
            for r in rows.iter() {
                if out.len() >= row_cap {
                    truncated = true;
                    break;
                }
                out.push(
                    (0..cols.len())
                        .map(|i| cell_json(r, i, &cols[i].ty))
                        .collect(),
                );
            }
        }
        Ok(StmtResult {
            kind: "select",
            columns: cols,
            rows: out,
            affected: None,
            truncated,
            ms: 0,
        })
    } else {
        let res = sqlx::raw_sql(sql)
            .execute(pool)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        Ok(StmtResult {
            kind: "dml",
            columns: vec![],
            rows: vec![],
            affected: Some(res.rows_affected()),
            truncated: false,
            ms: 0,
        })
    }
}
