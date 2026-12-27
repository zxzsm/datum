use crate::dto::{AlterOp, AlterResult, ConnArgs};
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
