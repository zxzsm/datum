use crate::dto::{
    AlterOp, AlterResult, ConnArgs, CreateDatabaseSpec, CreateTableSpec,
};
use crate::error::AppError;
use crate::service;

#[tauri::command]
pub(crate) async fn alter_table(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    db: String,
    table: String,
    ops: Vec<AlterOp>,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let spec = args.resolve()?;
    service::alter::alter_table(&spec, &db, &table, ops, dry_run).await
}

/// 新建数据库：dryRun=true 只校验并返回 SQL；dryRun=false 执行后返回同一条 SQL
#[tauri::command]
pub(crate) async fn create_database(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    spec: CreateDatabaseSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let conn = args.resolve()?;
    service::alter::create_database(&conn, &spec, dry_run).await
}

/// 新建表：dryRun=true 只校验并返回 SQL；dryRun=false 执行后返回同一条 SQL
#[tauri::command]
pub(crate) async fn create_table(
    kind: Option<String>,
    options: Option<serde_json::Value>,
    host: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    password: Option<String>,
    default_db: Option<String>,
    spec: CreateTableSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let args = ConnArgs::new(kind, options, host, port, user, password, default_db);
    let conn = args.resolve()?;
    service::alter::create_table(&conn, &spec, dry_run).await
}
