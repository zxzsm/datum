use sqlx::postgres::{PgPool, PgRow};
use sqlx::{Column, Executor, Row, TypeInfo};

use serde_json::Value;

use crate::dto::{StmtCol, StmtResult};
use crate::error::AppError;
use super::codec::{cell_json, stmt_col};

fn driver_err(e: sqlx::Error) -> AppError {
    AppError::driver(e.to_string())
}

pub(crate) async fn ping(pool: &PgPool) -> Result<(), AppError> {
    sqlx::query("SELECT 1")
        .execute(pool)
        .await
        .map_err(driver_err)?;
    Ok(())
}

/// 会话连接身份：后端 backend pid（取消、事务存活校验用）
pub(crate) async fn conn_id(pool: &PgPool) -> Result<i32, AppError> {
    sqlx::query_scalar::<_, i32>("SELECT pg_backend_pid()")
        .fetch_one(pool)
        .await
        .map_err(driver_err)
}

pub(crate) async fn begin_manual(pool: &PgPool) -> Result<(), AppError> {
    sqlx::raw_sql("BEGIN")
        .execute(pool)
        .await
        .map_err(driver_err)?;
    Ok(())
}

/// 只读模式：服务器只读事务（硬保证）
pub(crate) async fn begin_readonly(pool: &PgPool) -> Result<(), AppError> {
    sqlx::raw_sql("BEGIN READ ONLY")
        .execute(pool)
        .await
        .map_err(driver_err)?;
    Ok(())
}

pub(crate) async fn commit(pool: &PgPool) -> Result<(), AppError> {
    sqlx::raw_sql("COMMIT")
        .execute(pool)
        .await
        .map_err(driver_err)?;
    Ok(())
}

pub(crate) async fn rollback(pool: &PgPool) -> Result<(), AppError> {
    sqlx::raw_sql("ROLLBACK")
        .execute(pool)
        .await
        .map_err(driver_err)?;
    Ok(())
}

/// 导出快照：REPEATABLE READ + READ ONLY 事务（单条 BEGIN 指定隔离级别与只读）
pub(crate) async fn begin_snapshot(pool: &PgPool) -> Result<(), AppError> {
    sqlx::raw_sql("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(pool)
        .await
        .map_err(driver_err)?;
    Ok(())
}

fn decode_rows_text(rows: &[PgRow], row_cap: usize) -> (Vec<Vec<Value>>, bool) {
    let mut out: Vec<Vec<Value>> = Vec::new();
    let mut truncated = false;
    for r in rows.iter() {
        if out.len() >= row_cap {
            truncated = true;
            break;
        }
        let n = r.columns().len();
        let mut row = Vec::with_capacity(n);
        for i in 0..n {
            row.push(cell_json(r, i));
        }
        out.push(row);
    }
    (out, truncated)
}

/// 单条语句执行：优先用扩展协议 describe 判定是否返回行（不执行），
/// 返回值用 raw_sql 简单查询（文本协议，保留服务器各类型文本格式：timestamptz 会话时区、numeric 精确等）；
/// 无返回列走 raw_sql execute 取 affected。describe 不可用的工具语句按首词回退。
pub(crate) async fn exec(pool: &PgPool, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
    let kw = super::lexer::first_keyword(stmt);
    let maybe_rows = matches!(
        kw.as_str(),
        "SELECT" | "WITH" | "SHOW" | "EXPLAIN" | "TABLE" | "VALUES" | "INSERT" | "UPDATE" | "DELETE" | "MERGE"
    );
    if maybe_rows {
        let described = pool.describe(stmt).await.ok();
        let desc_cols: Option<Vec<StmtCol>> = described.as_ref().and_then(|d| {
            if d.columns().is_empty() {
                None
            } else {
                Some(d.columns().iter().map(|c| stmt_col(c.name(), c.type_info().name())).collect())
            }
        });
        if let Some(cols) = desc_cols {
            let rows = sqlx::raw_sql(stmt).fetch_all(pool).await.map_err(driver_err)?;
            let (out, truncated) = decode_rows_text(&rows, row_cap);
            return Ok(StmtResult {
                kind: "select",
                columns: cols,
                rows: out,
                affected: None,
                truncated,
                ms: 0,
            });
        }
        if described.is_some() {
            // 可描述但无结果列：INSERT/UPDATE/DELETE（无 RETURNING）/ WITH ... DML 等
            let res = sqlx::raw_sql(stmt).execute(pool).await.map_err(driver_err)?;
            return Ok(StmtResult {
                kind: "dml",
                columns: vec![],
                rows: vec![],
                affected: Some(res.rows_affected()),
                truncated: false,
                ms: 0,
            });
        }
        // describe 不可用：查询类首词仍尝试取行，其余按 DML 执行
        if matches!(kw.as_str(), "SELECT" | "WITH" | "SHOW" | "EXPLAIN" | "TABLE" | "VALUES") {
            let rows = sqlx::raw_sql(stmt).fetch_all(pool).await.map_err(driver_err)?;
            let cols: Vec<StmtCol> = rows
                .first()
                .map(|r| r.columns().iter().map(|c| stmt_col(c.name(), c.type_info().name())).collect())
                .unwrap_or_default();
            let (out, truncated) = decode_rows_text(&rows, row_cap);
            return Ok(StmtResult {
                kind: "select",
                columns: cols,
                rows: out,
                affected: None,
                truncated,
                ms: 0,
            });
        }
    }
    let res = sqlx::raw_sql(stmt).execute(pool).await.map_err(driver_err)?;
    Ok(StmtResult {
        kind: "dml",
        columns: vec![],
        rows: vec![],
        affected: Some(res.rows_affected()),
        truncated: false,
        ms: 0,
    })
}

