use sqlx::mysql::MySqlPool;
use sqlx::{Column, Executor, Row, TypeInfo};

use crate::dto::{StmtCol, StmtResult};
use crate::error::AppError;
use super::codec::{bigint_strings, cell_json, stmt_col};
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

/// SELECT 结果收尾：BIGINT/BIGINT UNSIGNED 统一转精确十进制字符串（与表页/导出共用 bigint_strings）
fn finalize_select(cols: &[StmtCol], rows: &mut [Vec<serde_json::Value>]) {
    bigint_strings(cols, rows);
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
        finalize_select(&cols, &mut out);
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn finalize_select_converts_bigint_and_keeps_null_and_other_kinds() {
        let cols = vec![
            stmt_col("a", "BIGINT"),
            stmt_col("b", "INT"),
            stmt_col("c", "BIGINT UNSIGNED"),
            stmt_col("d", "DECIMAL"),
            stmt_col("e", "VARCHAR"),
        ];
        let mut rows = vec![
            vec![
                json!(9223372036854775807i64),
                json!(42),
                json!(18446744073709551615u64),
                json!("1.25"),
                json!("x"),
            ],
            vec![Value::Null, Value::Null, Value::Null, Value::Null, Value::Null],
        ];
        finalize_select(&cols, &mut rows);
        assert_eq!(rows[0][0], json!("9223372036854775807"));
        assert_eq!(rows[0][1], json!(42));
        assert_eq!(rows[0][2], json!("18446744073709551615"));
        assert_eq!(rows[0][3], json!("1.25"));
        assert_eq!(rows[0][4], json!("x"));
        assert_eq!(rows[1], vec![Value::Null; 5]);
    }
}
