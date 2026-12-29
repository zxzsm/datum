use crate::dto::DriverDescriptor;
use crate::driver::{DriverHandle, MySqlDriver, PgDriver};
use crate::error::AppError;

/// 当前阶段唯一注册键（旧平铺参数缺省使用该键）
pub(crate) const DEFAULT_KIND: &str = "mysql";

/// 按注册键查找驱动句柄
pub(crate) fn driver(kind: &str) -> Result<DriverHandle, AppError> {
    match kind {
        "mysql" => Ok(DriverHandle::MySql(MySqlDriver)),
        "postgres" => Ok(DriverHandle::Postgres(PgDriver)),
        other => Err(AppError::invalid(format!("不支持的数据库类型：{}", other))),
    }
}

/// 已注册驱动的描述符列表（list_drivers 直接读这里；静态、不建连）
pub(crate) fn descriptors() -> Vec<DriverDescriptor> {
    [DEFAULT_KIND, "postgres"]
        .iter()
        .filter_map(|kind| driver(kind).ok())
        .map(|d| d.descriptor())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_registers_mysql_and_postgres() {
        let list = descriptors();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "mysql");
        assert_eq!(list[1].id, "postgres");
        assert!(driver("mysql").is_ok());
        let pg = driver("postgres").unwrap();
        assert_eq!(pg.descriptor().id, "postgres");
        assert_eq!(pg.descriptor().label, "PostgreSQL");
        for kind in ["postgresql", "sqlite", "mssql", "oracle", "", "unknown"] {
            let e = match driver(kind) {
                Err(e) => e,
                Ok(_) => panic!("expected error for kind {kind}"),
            };
            assert!(matches!(e, AppError::InvalidInput(_)), "{kind}");
            if !kind.is_empty() {
                assert!(e.user_message().contains(kind));
            }
        }
    }
}
