use crate::driver::{DriverHandle, MySqlDriver};
use crate::error::AppError;

/// 当前阶段唯一注册键（旧平铺参数缺省使用该键）
pub(crate) const DEFAULT_KIND: &str = "mysql";

/// 按注册键查找驱动句柄
pub(crate) fn driver(kind: &str) -> Result<DriverHandle, AppError> {
    match kind {
        "mysql" => Ok(DriverHandle::MySql(MySqlDriver)),
        other => Err(AppError::invalid(format!("不支持的数据库类型：{}", other))),
    }
}
