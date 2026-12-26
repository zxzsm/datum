use crate::dto::{AlterOp, AlterReq, AlterResult, ConnSpec};
use crate::error::AppError;
use crate::service::with_session;

pub(crate) async fn alter_table(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    ops: Vec<AlterOp>,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let req = AlterReq {
        ns: db.to_string(),
        table: table.to_string(),
        ops,
        dry_run,
    };
    with_session(spec, Some(db), |s| async move { s.alter(&req).await }).await
}
