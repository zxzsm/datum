use crate::dto::{AlterOp, AlterResult};
use crate::error::AppError;
use crate::service;

#[tauri::command]
pub(crate) async fn alter_table(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    ops: Vec<AlterOp>,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let spec = service::spec(&host, port, &user, &password, "");
    service::alter::alter_table(&spec, &db, &table, ops, dry_run).await
}
