use crate::driver::DriverHandle;
use crate::dto::{AlterOp, AlterReq, AlterResult, ConnSpec, CreateDatabaseSpec, CreateTableSpec};
use crate::error::AppError;
use crate::registry;
use crate::service::{
    db_binding, open_session, require_capability, with_session,
};

/// 改表子能力预检（纯能力位判断，不产生副作用）：
/// alter.table=false 拒绝全部；add/drop 对应子位；modify 按触碰的字段检查 rename/changeType/changeNullable/changeDefault。
fn check_alter_caps(driver: &DriverHandle, ops: &[AlterOp]) -> Result<(), AppError> {
    let caps = driver.descriptor().capabilities.alter;
    require_capability(driver, "修改表结构", caps.table)?;
    for o in ops {
        match o.op.trim().to_ascii_lowercase().as_str() {
            "add" => require_capability(driver, "新增列", caps.add)?,
            "drop" => require_capability(driver, "删除列", caps.drop)?,
            "modify" => {
                if let Some(n) = o
                    .new_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if n != o.name.trim() {
                        require_capability(driver, "重命名列", caps.rename)?;
                    }
                }
                let ty_touched = o.ty.as_deref().map(str::trim).is_some_and(|s| !s.is_empty())
                    || o.params.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                if ty_touched {
                    require_capability(driver, "修改列类型", caps.change_type)?;
                }
                if o.nullable.is_some() {
                    require_capability(driver, "修改列可空性", caps.change_nullable)?;
                }
                if o.default_value.is_some() {
                    require_capability(driver, "修改列默认值", caps.change_default)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) async fn alter_table(
    spec: &ConnSpec,
    db: &str,
    table: &str,
    ops: Vec<AlterOp>,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let driver = registry::driver(&spec.kind)?;
    check_alter_caps(&driver, &ops)?;
    let req = AlterReq {
        ns: db.to_string(),
        table: table.to_string(),
        ops,
        dry_run,
    };
    with_session(spec, db_binding(db), |s| async move { s.alter(&req).await }).await
}

/// 新建数据库：能力 alter.createDatabase 在建连前预检；dry-run 只校验+返回整段 SQL
pub(crate) async fn create_database(
    conn: &ConnSpec,
    spec: &CreateDatabaseSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let driver = registry::driver(&conn.kind)?;
    require_capability(
        &driver,
        "新建数据库",
        driver.descriptor().capabilities.alter.create_database,
    )?;
    let session = open_session(conn, None).await?;
    let r = session.create_database(spec, dry_run).await;
    session.close().await;
    r
}

/// 新建表：能力 alter.createTable 在建连前预检；binding 用 spec.ns（目标命名空间，非空）；
/// dry-run 与执行由驱动返回同一条 SQL。
pub(crate) async fn create_table(
    conn: &ConnSpec,
    spec: &CreateTableSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let driver = registry::driver(&conn.kind)?;
    require_capability(
        &driver,
        "新建表",
        driver.descriptor().capabilities.alter.create_table,
    )?;
    let session = open_session(conn, db_binding(spec.ns.trim())).await?;
    let r = session.create_table(spec, dry_run).await;
    session.close().await;
    r
}
