use std::future::Future;

mod alter;
mod codec;
mod conn;
mod export;
mod lexer;
mod meta;
mod query;
mod sql;
mod table;

use crate::dto::{
    AlterReq, AlterResult, ApplyEditsReq, ColumnInfo, EditResult, ExportReq, StmtMode, StmtResult,
    StmtSpan, StmtVerdict, TableExportOpen, TableMeta, TableRows, TableRowsReq, TableValues,
    TableValuesReq,
};
use crate::error::AppError;
use conn::MySqlOptions;
pub(crate) use conn::MySqlSession;
pub(crate) use export::MySqlExportJob;
use super::{
    CancelHandle, Canceller, Driver, ExportHandle, ExportJob, Session, SessionHandle,
};

/// MySQL 驱动句柄（零状态）
#[derive(Clone)]
pub(crate) struct MySqlDriver;

impl Driver for MySqlDriver {
    fn connect(
        &self,
        options: &serde_json::Value,
        binding: Option<&str>,
    ) -> impl Future<Output = Result<SessionHandle, AppError>> + Send {
        let opts = MySqlOptions::from_json(options);
        let binding = binding.map(str::to_string);
        async move {
            let opts = opts?;
            Ok(SessionHandle::MySql(MySqlSession::new(
                opts,
                binding.as_deref(),
            )))
        }
    }

    fn split_script(&self, sql: &str) -> Result<Vec<StmtSpan>, AppError> {
        Ok(lexer::split_stmts(sql))
    }

    fn check_stmt(&self, stmt: &str, mode: StmtMode) -> StmtVerdict {
        lexer::check_stmt_mode(stmt, mode)
    }
}

impl Session for MySqlSession {
    async fn conn_token(&self) -> Result<String, AppError> {
        let pool = self.pool().await?;
        Ok(query::conn_id(&pool).await?.to_string())
    }

    async fn ping(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::ping(&pool).await
    }

    async fn close(&self) {
        MySqlSession::shutdown(self).await
    }

    async fn list_namespaces(&self) -> Result<Vec<String>, AppError> {
        let pool = self.pool().await?;
        meta::list_databases(&pool).await
    }

    async fn list_tables(&self, ns: &str) -> Result<Vec<String>, AppError> {
        let pool = self.pool().await?;
        meta::list_tables(&pool, ns).await
    }

    async fn list_columns(&self, ns: &str, table: &str) -> Result<Vec<ColumnInfo>, AppError> {
        let pool = self.pool().await?;
        meta::list_columns(&pool, ns, table).await
    }

    async fn table_meta(&self, ns: &str, table: &str) -> Result<TableMeta, AppError> {
        let pool = self.pool().await?;
        meta::read_table_meta(&pool, ns, table).await
    }

    async fn exec(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        let pool = self.pool().await?;
        query::exec(&pool, stmt, row_cap).await
    }

    async fn begin_manual(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::begin_manual(&pool).await
    }

    async fn begin_readonly(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::begin_readonly(&pool).await
    }

    async fn commit(&self) -> Result<(), AppError> {
        let pool = self.pool().await?;
        query::commit(&pool).await
    }

    async fn rollback(&self) -> Result<(), AppError> {
        // 清理路径：尚未建连时为空操作，不因回滚而重试建连
        match self.existing_pool() {
            Some(pool) => query::rollback(&pool).await,
            None => Ok(()),
        }
    }

    async fn canceller(&self) -> Result<CancelHandle, AppError> {
        let pool = self.pool().await?;
        let conn_id = query::conn_id(&pool).await?;
        let mut opts = self.opts().clone();
        // 取消连接与既有实现一致：不选默认库（凭据只留在内存）
        opts.default_db.clear();
        Ok(CancelHandle::MySql(MySqlCanceller { opts, conn_id }))
    }

    async fn table_rows(&self, req: &TableRowsReq) -> Result<TableRows, AppError> {
        table::table_rows(self, req).await
    }

    async fn table_values(&self, req: &TableValuesReq) -> Result<TableValues, AppError> {
        table::table_values(self, req).await
    }

    async fn apply_edits(&self, req: &ApplyEditsReq) -> Result<EditResult, AppError> {
        table::apply_edits(self, req).await
    }

    async fn alter(&self, req: &AlterReq) -> Result<AlterResult, AppError> {
        alter::alter(self, req).await
    }

    async fn export_start(
        self,
        req: &ExportReq,
    ) -> Result<(TableExportOpen, ExportHandle), AppError> {
        export::open(&self, req).await
    }
}

/// 取消句柄：持有建立取消连接所需的 options（含密码，仅在内存）与目标连接 id
#[derive(Clone)]
pub(crate) struct MySqlCanceller {
    opts: MySqlOptions,
    conn_id: u64,
}

impl Canceller for MySqlCanceller {
    async fn cancel(&self) -> Result<(), AppError> {
        let pool = conn::connect_pinned(&self.opts, None).await?;
        let r = sqlx::query(&format!("KILL QUERY {}", self.conn_id))
            .execute(&pool)
            .await;
        pool.close().await;
        match r {
            Ok(_) => Ok(()),
            Err(e) => {
                let msg = e.to_string();
                // 1094 = 线程已结束（查询刚好跑完），对用户来说等同已停止
                if msg.contains("1094") {
                    Ok(())
                } else {
                    Err(AppError::driver(msg))
                }
            }
        }
    }
}

// 让 ExportJob 的 trait 方法在转发处可用（编译期断言实现关系）
#[allow(dead_code)]
fn _assert_export_job<T: ExportJob>() {}
