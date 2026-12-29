use crate::driver::DriverHandle;
use crate::dto::{AlterCaps, AlterOp, AlterReq, AlterResult, ConnSpec, CreateDatabaseSpec, CreateTableSpec};
use crate::error::AppError;
use crate::registry;
use crate::service::{
    db_binding, open_session, require_capability, with_session,
};

/// 改表子能力预检（纯能力位判断，不产生副作用）：
/// alter.table=false 拒绝全部；add/drop 对应子位；modify 的 rename / type+params 可在共享层按 ops 明确判断。
/// 注意：changeNullable/changeDefault 不在共享层按“字段是否出现”判定——modify 的 nullable 是必填目标值，
/// default 为保持原值也必须回传（AlterOp 契约），仅看出现会把受限能力驱动上的 rename-only/type-only 误拒。
/// 这两个子位由驱动读取当前列定义后按实际差异判断，并在确有变化而能力为 false 时返回 Unsupported。
fn check_alter_caps_with(label: &str, caps: &AlterCaps, ops: &[AlterOp]) -> Result<(), AppError> {
    let require = |feature: &'static str, supported: bool| -> Result<(), AppError> {
        if supported {
            Ok(())
        } else {
            Err(AppError::unsupported(label.to_string(), feature))
        }
    };
    require("修改表结构", caps.table)?;
    for o in ops {
        match o.op.trim().to_ascii_lowercase().as_str() {
            "add" => require("新增列", caps.add)?,
            "drop" => require("删除列", caps.drop)?,
            "modify" => {
                if let Some(n) = o
                    .new_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if n != o.name.trim() {
                        require("重命名列", caps.rename)?;
                    }
                }
                let ty_touched = o.ty.as_deref().map(str::trim).is_some_and(|s| !s.is_empty())
                    || o.params.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                if ty_touched {
                    require("修改列类型", caps.change_type)?;
                }
                // nullable / default_value 仅表示目标状态（default: None=无默认值、Some("")=空串默认值），
                // 是否发生实际变化需对比当前列定义；共享层不预判，交给驱动（见函数注释）。
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_alter_caps(driver: &DriverHandle, ops: &[AlterOp]) -> Result<(), AppError> {
    let d = driver.descriptor();
    check_alter_caps_with(&d.label, &d.capabilities.alter, ops)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(table: bool, add: bool, drop: bool, rename: bool, change_type: bool) -> AlterCaps {
        AlterCaps {
            table,
            create_database: true,
            create_table: true,
            add,
            drop,
            rename,
            change_type,
            change_nullable: false,
            change_default: false,
        }
    }

    fn modify(name: &str, new_name: Option<&str>, ty: Option<&str>, params: Option<&str>) -> AlterOp {
        AlterOp {
            op: "modify".into(),
            name: name.into(),
            new_name: new_name.map(str::to_string),
            ty: ty.map(str::to_string),
            params: params.map(str::to_string),
            // modify 的 nullable/default 是必填目标值/保持原值的回传值：即使驱动未声明 changeNullable/changeDefault 也会出现
            nullable: Some(true),
            default_value: Some("keep".into()),
        }
    }

    #[test]
    fn restricted_driver_rename_only_and_type_only_modify_are_not_rejected() {
        // 受限能力驱动：仅 rename + changeType，未声明 changeNullable/changeDefault
        let c = caps(true, false, false, true, true);
        let rename_only = modify("a", Some("b"), None, None);
        assert!(check_alter_caps_with("PostgreSQL", &c, &[rename_only]).is_ok());
        // rename 回传原名（等价于不改名）也不应要求 rename
        let same_name = modify("a", Some("a"), None, None);
        assert!(check_alter_caps_with("PostgreSQL", &c, &[same_name]).is_ok());
        // 仅改类型（新类型名 + params），nullable/default 字段存在但未声明对应能力也不得误拒
        let type_only = modify("a", None, Some("INT UNSIGNED"), Some("10"));
        assert!(check_alter_caps_with("PostgreSQL", &c, &[type_only]).is_ok());
        // 省略 ty、仅 params 改长度同样属于 changeType
        let params_only = modify("a", None, None, Some("20"));
        assert!(check_alter_caps_with("PostgreSQL", &c, &[params_only]).is_ok());
        // target default 为 None（无默认值）/ Some("")（空串默认值）都可表达；共享层不据出现与否拒绝
        let mut clear_default = modify("a", Some("b"), None, None);
        clear_default.default_value = None;
        assert!(check_alter_caps_with("PostgreSQL", &c, &[clear_default]).is_ok());
        let mut empty_default = modify("a", Some("b"), None, None);
        empty_default.default_value = Some(String::new());
        assert!(check_alter_caps_with("PostgreSQL", &c, &[empty_default]).is_ok());
    }

    #[test]
    fn restricted_driver_still_rejects_unsupported_alter_subops() {
        let c = caps(true, false, false, true, true);
        let mut add = modify("c", None, Some("INT"), None);
        add.op = "add".into();
        assert_eq!(
            check_alter_caps_with("PostgreSQL", &c, &[add]).unwrap_err().user_message(),
            "PostgreSQL 不支持新增列"
        );
        let mut drop = modify("c", None, None, None);
        drop.op = "drop".into();
        assert_eq!(
            check_alter_caps_with("PostgreSQL", &c, &[drop]).unwrap_err().user_message(),
            "PostgreSQL 不支持删除列"
        );
        let no_rename = caps(true, false, false, false, true);
        assert_eq!(
            check_alter_caps_with("PostgreSQL", &no_rename, &[modify("a", Some("b"), None, None)]).unwrap_err().user_message(),
            "PostgreSQL 不支持重命名列"
        );
        // 仅改类型/仅 params 都需要 changeType；同类型名但未省略 ty 也按触碰类型字段处理
        let no_type = caps(true, false, false, true, false);
        for op in [
            modify("a", None, Some("INT"), None),
            modify("a", None, None, Some("20")),
        ] {
            assert_eq!(
                check_alter_caps_with("PostgreSQL", &no_type, &[op]).unwrap_err().user_message(),
                "PostgreSQL 不支持修改列类型"
            );
        }
        let no_table = caps(false, true, true, true, true);
        assert_eq!(
            check_alter_caps_with("PostgreSQL", &no_table, &[modify("a", None, None, None)]).unwrap_err().user_message(),
            "PostgreSQL 不支持修改表结构"
        );
    }
}
