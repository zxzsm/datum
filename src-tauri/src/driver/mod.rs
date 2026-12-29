use std::future::Future;

use crate::dto::{
    AlterReq, AlterResult, ApplyEditsReq, ColumnInfo, CreateDatabaseSpec, CreateTableSpec,
    DriverDescriptor, EditResult, ExportReq, InsertScriptReq, StmtMode, StmtResult, StmtSpan,
    StmtVerdict, TableExportBatch, TableExportOpen, TableMeta, TableRows, TableRowsReq, TableValues,
    TableValuesReq,
};
use crate::error::AppError;

mod mysql;
mod postgres;
pub(crate) use mysql::{MySqlDriver, MySqlSession};
pub(crate) use postgres::{PgDriver, PgSession};
#[cfg(test)]
pub(crate) use mysql::test_cancel_handle;

/// 将一个枚举句柄的方法调用转发给当前唯一的驱动变体（新增驱动时在对应枚举加变体即可）
macro_rules! forward_async {
    ($self:ident, $method:ident ( $($arg:expr),* )) => {
        match $self {
            Self::MySql(x) => x.$method($($arg),*).await,
            Self::Postgres(x) => x.$method($($arg),*).await,
        }
    };
}

/// 驱动：会话创建与纯函数词法/守卫入口
pub(crate) trait Driver: Send + Sync {
    /// 驱动描述符（表单 schema/能力/ddl/editor 词表）
    fn descriptor(&self) -> DriverDescriptor;

    /// 校验并规范化 options：缺省补默认值、未知键/类型错误报 InvalidInput（不回显密码或整段 options）
    fn normalize_options(&self, raw: &serde_json::Value) -> Result<serde_json::Value, AppError>;

    /// 新建一个逻辑会话（固定一条物理连接；不缓存不共享）。
    /// binding：本次调用的命名空间覆盖（非空则优先于 options.defaultDb）。
    fn connect(
        &self,
        options: &serde_json::Value,
        binding: Option<&str>,
    ) -> impl Future<Output = Result<SessionHandle, AppError>> + Send;

    /// 方言切分（纯函数，不需要连接）。返回已 trim 的语句在原文中的 UTF-8 字节区间 [start,end)；
    /// 纯空白/纯注释片段丢弃；空脚本返回空列表（错误文案由共享层给出）。
    fn split_script(&self, sql: &str) -> Result<Vec<StmtSpan>, AppError>;

    /// 逐句守卫（纯函数）
    fn check_stmt(&self, stmt: &str, mode: StmtMode) -> StmtVerdict;

    /// 展示用首个关键字（大写；纯注释/空白或可执行注释等返回 ""）
    fn keyword(&self, stmt: &str) -> String;

    /// 驱动引用标识符（各段以 . 连接；空 parts 或空段报 InvalidInput）；仅展示/复制
    fn quote_identifier(&self, parts: &[String]) -> Result<String, AppError>;

    /// 生成完整 SQL INSERT 脚本（纯函数，无连接）
    fn encode_sql_insert(&self, req: &InsertScriptReq) -> Result<String, AppError>;
}

/// 会话：一条固定物理连接上的全部数据库操作
pub(crate) trait Session: Send + Sync {
    fn conn_token(&self) -> impl Future<Output = Result<String, AppError>> + Send;
    fn ping(&self) -> impl Future<Output = Result<(), AppError>> + Send;
    /// 幂等关闭（丢弃连接）
    fn close(&self) -> impl Future<Output = ()> + Send;

    fn list_namespaces(&self) -> impl Future<Output = Result<Vec<String>, AppError>> + Send;
    fn list_tables(&self, ns: &str) -> impl Future<Output = Result<Vec<String>, AppError>> + Send;
    fn list_columns(
        &self,
        ns: &str,
        table: &str,
    ) -> impl Future<Output = Result<Vec<ColumnInfo>, AppError>> + Send;
    fn table_meta(
        &self,
        ns: &str,
        table: &str,
    ) -> impl Future<Output = Result<TableMeta, AppError>> + Send;
    /// 原生建表/建视图 DDL 文本（只出不进）
    fn table_ddl(&self, ns: &str, table: &str) -> impl Future<Output = Result<String, AppError>> + Send;

    fn exec(
        &self,
        stmt: &str,
        row_cap: usize,
    ) -> impl Future<Output = Result<StmtResult, AppError>> + Send;
    /// 对单条语句生成并执行执行计划（不执行被解释语句；校验/前缀由驱动完成）
    fn explain(
        &self,
        stmt: &str,
        row_cap: usize,
    ) -> impl Future<Output = Result<StmtResult, AppError>> + Send;

    fn begin_manual(&self) -> impl Future<Output = Result<(), AppError>> + Send;
    fn begin_readonly(&self) -> impl Future<Output = Result<(), AppError>> + Send;
    /// 开启导出快照事务（隔离级别 + 只读事务由驱动决定）
    fn begin_snapshot(&self) -> impl Future<Output = Result<(), AppError>> + Send;
    fn commit(&self) -> impl Future<Output = Result<(), AppError>> + Send;
    fn rollback(&self) -> impl Future<Output = Result<(), AppError>> + Send;

    fn canceller(&self) -> impl Future<Output = Result<CancelHandle, AppError>> + Send;

    fn table_rows(
        &self,
        req: &TableRowsReq,
    ) -> impl Future<Output = Result<TableRows, AppError>> + Send;
    fn table_values(
        &self,
        req: &TableValuesReq,
    ) -> impl Future<Output = Result<TableValues, AppError>> + Send;
    fn apply_edits(
        &self,
        req: &ApplyEditsReq,
    ) -> impl Future<Output = Result<EditResult, AppError>> + Send;
    fn alter(&self, req: &AlterReq) -> impl Future<Output = Result<AlterResult, AppError>> + Send;
    fn create_database(
        &self,
        spec: &CreateDatabaseSpec,
        dry_run: bool,
    ) -> impl Future<Output = Result<AlterResult, AppError>> + Send;
    fn create_table(
        &self,
        spec: &CreateTableSpec,
        dry_run: bool,
    ) -> impl Future<Output = Result<AlterResult, AppError>> + Send;

    /// 打开导出游标（消费会话）；失败时驱动自行回滚并关闭连接
    fn export_start(
        self,
        req: &ExportReq,
    ) -> impl Future<Output = Result<(TableExportOpen, ExportHandle), AppError>> + Send
    where
        Self: Sized;
}

/// 取消句柄（与具体会话同驱动；内存中持有建立取消连接所需信息）
pub(crate) trait Canceller: Send + Sync {
    fn cancel(&self) -> impl Future<Output = Result<(), AppError>> + Send;
}

/// 导出游标
pub(crate) trait ExportJob: Send {
    fn next_batch(&mut self) -> impl Future<Output = Result<TableExportBatch, AppError>> + Send;
    /// 回滚只读事务并关连接；幂等
    fn close(&mut self) -> impl Future<Output = ()> + Send;
}

#[derive(Clone)]
pub(crate) enum DriverHandle {
    MySql(MySqlDriver),
    Postgres(PgDriver),
}

impl DriverHandle {
    pub(crate) fn descriptor(&self) -> DriverDescriptor {
        match self {
            Self::MySql(x) => x.descriptor(),
            Self::Postgres(x) => x.descriptor(),
        }
    }

    pub(crate) fn normalize_options(
        &self,
        raw: &serde_json::Value,
    ) -> Result<serde_json::Value, AppError> {
        match self {
            Self::MySql(x) => x.normalize_options(raw),
            Self::Postgres(x) => x.normalize_options(raw),
        }
    }

    pub(crate) async fn connect(
        &self,
        options: &serde_json::Value,
        binding: Option<&str>,
    ) -> Result<SessionHandle, AppError> {
        forward_async!(self, connect(options, binding))
    }

    pub(crate) fn split_script(&self, sql: &str) -> Result<Vec<StmtSpan>, AppError> {
        match self {
            Self::MySql(x) => x.split_script(sql),
            Self::Postgres(x) => x.split_script(sql),
        }
    }

    pub(crate) fn check_stmt(&self, stmt: &str, mode: StmtMode) -> StmtVerdict {
        match self {
            Self::MySql(x) => x.check_stmt(stmt, mode),
            Self::Postgres(x) => x.check_stmt(stmt, mode),
        }
    }

    pub(crate) fn keyword(&self, stmt: &str) -> String {
        match self {
            Self::MySql(x) => x.keyword(stmt),
            Self::Postgres(x) => x.keyword(stmt),
        }
    }

    pub(crate) fn quote_identifier(&self, parts: &[String]) -> Result<String, AppError> {
        match self {
            Self::MySql(x) => x.quote_identifier(parts),
            Self::Postgres(x) => x.quote_identifier(parts),
        }
    }

    pub(crate) fn encode_sql_insert(&self, req: &InsertScriptReq) -> Result<String, AppError> {
        match self {
            Self::MySql(x) => x.encode_sql_insert(req),
            Self::Postgres(x) => x.encode_sql_insert(req),
        }
    }
}

#[derive(Clone)]
pub(crate) enum SessionHandle {
    MySql(MySqlSession),
    Postgres(PgSession),
}

impl SessionHandle {
    pub(crate) async fn conn_token(&self) -> Result<String, AppError> {
        forward_async!(self, conn_token())
    }
    pub(crate) async fn ping(&self) -> Result<(), AppError> {
        forward_async!(self, ping())
    }
    pub(crate) async fn close(&self) {
        forward_async!(self, close())
    }
    pub(crate) async fn list_namespaces(&self) -> Result<Vec<String>, AppError> {
        forward_async!(self, list_namespaces())
    }
    pub(crate) async fn list_tables(&self, ns: &str) -> Result<Vec<String>, AppError> {
        forward_async!(self, list_tables(ns))
    }
    pub(crate) async fn list_columns(&self, ns: &str, table: &str) -> Result<Vec<ColumnInfo>, AppError> {
        forward_async!(self, list_columns(ns, table))
    }
    pub(crate) async fn table_meta(&self, ns: &str, table: &str) -> Result<TableMeta, AppError> {
        forward_async!(self, table_meta(ns, table))
    }
    pub(crate) async fn table_ddl(&self, ns: &str, table: &str) -> Result<String, AppError> {
        forward_async!(self, table_ddl(ns, table))
    }
    pub(crate) async fn exec(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        forward_async!(self, exec(stmt, row_cap))
    }
    pub(crate) async fn explain(&self, stmt: &str, row_cap: usize) -> Result<StmtResult, AppError> {
        forward_async!(self, explain(stmt, row_cap))
    }
    pub(crate) async fn begin_manual(&self) -> Result<(), AppError> {
        forward_async!(self, begin_manual())
    }
    pub(crate) async fn begin_readonly(&self) -> Result<(), AppError> {
        forward_async!(self, begin_readonly())
    }
    pub(crate) async fn commit(&self) -> Result<(), AppError> {
        forward_async!(self, commit())
    }
    pub(crate) async fn rollback(&self) -> Result<(), AppError> {
        forward_async!(self, rollback())
    }
    pub(crate) async fn canceller(&self) -> Result<CancelHandle, AppError> {
        forward_async!(self, canceller())
    }
    pub(crate) async fn table_rows(&self, req: &TableRowsReq) -> Result<TableRows, AppError> {
        forward_async!(self, table_rows(req))
    }
    pub(crate) async fn table_values(&self, req: &TableValuesReq) -> Result<TableValues, AppError> {
        forward_async!(self, table_values(req))
    }
    pub(crate) async fn apply_edits(&self, req: &ApplyEditsReq) -> Result<EditResult, AppError> {
        forward_async!(self, apply_edits(req))
    }
    pub(crate) async fn alter(&self, req: &AlterReq) -> Result<AlterResult, AppError> {
        forward_async!(self, alter(req))
    }
    pub(crate) async fn create_database(
        &self,
        spec: &CreateDatabaseSpec,
        dry_run: bool,
    ) -> Result<AlterResult, AppError> {
        forward_async!(self, create_database(spec, dry_run))
    }
    pub(crate) async fn create_table(
        &self,
        spec: &CreateTableSpec,
        dry_run: bool,
    ) -> Result<AlterResult, AppError> {
        forward_async!(self, create_table(spec, dry_run))
    }
    pub(crate) async fn export_start(
        self,
        req: &ExportReq,
    ) -> Result<(TableExportOpen, ExportHandle), AppError> {
        forward_async!(self, export_start(req))
    }
}

#[derive(Clone)]
pub(crate) enum CancelHandle {
    MySql(mysql::MySqlCanceller),
    Postgres(postgres::PgCanceller),
}

impl CancelHandle {
    pub(crate) async fn cancel(&self) -> Result<(), AppError> {
        forward_async!(self, cancel())
    }
}

pub(crate) enum ExportHandle {
    MySql(mysql::MySqlExportJob),
    Postgres(postgres::PgExportJob),
}

impl ExportHandle {
    pub(crate) async fn next_batch(&mut self) -> Result<TableExportBatch, AppError> {
        forward_async!(self, next_batch())
    }
    pub(crate) async fn close(&mut self) {
        forward_async!(self, close())
    }
}
