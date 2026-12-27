use std::future::Future;

use crate::dto::{ColumnInfo, ConnArgs, ConnSpec};
use crate::driver::{DriverHandle, SessionHandle};
use crate::error::AppError;
use crate::registry;

pub(crate) mod alter;
pub(crate) mod export;
pub(crate) mod query;
pub(crate) mod table;
pub(crate) mod tx;

impl ConnArgs {
    /// 契约 v2 归一化（共享层唯一实现，驱动不接触平铺字段）：
    /// kind 缺省用注册表默认键；options 为非 null 对象时以 options 为准；否则默认驱动用旧平铺字段构造 raw options；
    /// 顶层 defaultDb 仅是本次调用的 binding 覆盖，不写入 options。未知 kind / 非法 options → InvalidInput。
    pub(crate) fn resolve(&self) -> Result<ConnSpec, AppError> {
        let kind = self
            .kind
            .clone()
            .unwrap_or_else(|| registry::DEFAULT_KIND.to_string());
        let driver = registry::driver(&kind)?;
        let raw = match &self.options {
            Some(serde_json::Value::Object(_)) => self.options.clone().unwrap(),
            Some(serde_json::Value::Null) | None => {
                if kind != registry::DEFAULT_KIND {
                    return Err(AppError::invalid(format!("{} 缺少连接参数 options", kind)));
                }
                // 只收集本次调用实际给出的平铺字段，缺省由驱动 normalize_options 补（port 3306、password/defaultDb 空串）
                let mut map = serde_json::Map::new();
                if let Some(h) = &self.host {
                    map.insert("host".to_string(), serde_json::Value::String(h.clone()));
                }
                if let Some(p) = self.port {
                    map.insert("port".to_string(), serde_json::Value::from(p));
                }
                if let Some(u) = &self.user {
                    map.insert("user".to_string(), serde_json::Value::String(u.clone()));
                }
                if let Some(pw) = &self.password {
                    map.insert("password".to_string(), serde_json::Value::String(pw.clone()));
                }
                serde_json::Value::Object(map)
            }
            Some(_) => return Err(AppError::invalid("连接参数格式不正确")),
        };
        let normalized = driver.normalize_options(&raw)?;
        Ok(ConnSpec {
            kind,
            options: normalized,
        })
    }

    /// 查询类命令的 binding：顶层 defaultDb 非空时作为本次调用的命名空间覆盖
    pub(crate) fn binding(&self) -> Option<&str> {
        self.default_db.as_deref().filter(|s| !s.is_empty())
    }
}

/// 表/改表/导出/DDL 类命令：各自的 db 参数非空时作为命名空间 binding
pub(crate) fn db_binding(db: &str) -> Option<&str> {
    if db.is_empty() {
        None
    } else {
        Some(db)
    }
}

/// 打开固定单连接会话（binding 为表级命令的目标库；其余命令传 None）
pub(crate) async fn open_session(
    spec: &ConnSpec,
    binding: Option<&str>,
) -> Result<SessionHandle, AppError> {
    let driver: DriverHandle = registry::driver(&spec.kind)?;
    driver.connect(&spec.options, binding).await
}

/// 会话关闭保障：无论业务成功与否都 close 后返回原结果（不持锁跨 await）
pub(crate) async fn with_session<T, F, Fut>(
    spec: &ConnSpec,
    binding: Option<&str>,
    f: F,
) -> Result<T, AppError>
where
    F: FnOnce(SessionHandle) -> Fut,
    Fut: Future<Output = Result<T, AppError>>,
{
    let session = open_session(spec, binding).await?;
    let r = f(session.clone()).await;
    session.close().await;
    r
}

pub(crate) async fn test_connection(spec: &ConnSpec) -> Result<String, AppError> {
    let start = std::time::Instant::now();
    with_session(spec, None, |s| async move { s.ping().await }).await?;
    Ok(format!("已成功 · {} ms", start.elapsed().as_millis()))
}

pub(crate) async fn list_databases(spec: &ConnSpec) -> Result<Vec<String>, AppError> {
    with_session(spec, None, |s| async move { s.list_namespaces().await }).await
}

pub(crate) async fn list_tables(spec: &ConnSpec, db: &str) -> Result<Vec<String>, AppError> {
    with_session(spec, None, |s| async move { s.list_tables(db).await }).await
}

pub(crate) async fn list_columns(
    spec: &ConnSpec,
    db: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>, AppError> {
    with_session(spec, None, |s| async move { s.list_columns(db, table).await }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flat(host: &str, port: Option<u16>, user: &str, password: &str, default_db: Option<&str>) -> ConnArgs {
        ConnArgs {
            kind: None,
            options: None,
            host: Some(host.to_string()),
            port,
            user: Some(user.to_string()),
            password: Some(password.to_string()),
            default_db: default_db.map(str::to_string),
        }
    }

    #[test]
    fn legacy_flat_payload_fills_defaults_and_default_db_is_binding_only() {
        let args: ConnArgs = serde_json::from_value(json!({
            "host":"h", "user":"u", "password":"s3cret", "defaultDb":"shop"
        }))
        .unwrap();
        let spec = args.resolve().unwrap();
        assert_eq!(spec.kind, "mysql");
        // port 缺省补 3306；password 保留；顶层 defaultDb 不进 options（options.defaultDb 仍为空）
        assert_eq!(
            spec.options,
            json!({"host":"h","port":3306,"user":"u","password":"s3cret","defaultDb":""})
        );
        assert_eq!(args.binding(), Some("shop"));

        let no_db = flat("h", Some(3307), "u", "", Some(""));
        let spec = no_db.resolve().unwrap();
        assert_eq!(spec.options["port"], json!(3307));
        assert_eq!(spec.options["defaultDb"], json!(""));
        assert_eq!(no_db.binding(), None);

        let absent = ConnArgs {
            kind: None,
            options: None,
            host: Some("h".into()),
            port: None,
            user: Some("u".into()),
            password: None,
            default_db: None,
        };
        let spec = absent.resolve().unwrap();
        assert_eq!(spec.options, json!({"host":"h","port":3306,"user":"u","password":"","defaultDb":""}));
        assert_eq!(absent.binding(), None);
    }

    #[test]
    fn options_take_precedence_and_are_normalized() {
        let args: ConnArgs = serde_json::from_value(json!({
            "kind":"mysql",
            "options":{"host":"opt-host","user":"opt-user","defaultDb":"fromOptions"},
            "host":"flat-host", "user":"flat-user", "port":1,
            "defaultDb":"override"
        }))
        .unwrap();
        let spec = args.resolve().unwrap();
        assert_eq!(
            spec.options,
            json!({"host":"opt-host","port":3306,"user":"opt-user","password":"","defaultDb":"fromOptions"})
        );
        // 顶层 defaultDb 只作为 binding；options 里的 defaultDb 原样保留
        assert_eq!(args.binding(), Some("override"));

        let args: ConnArgs = serde_json::from_value(json!({"options":{"host":"h","user":"u"}})).unwrap();
        let spec = args.resolve().unwrap();
        assert_eq!(spec.kind, "mysql");
        assert_eq!(spec.options["port"], json!(3306));
        assert_eq!(args.binding(), None);

        // options=null 视同未给出，回退旧平铺
        let args: ConnArgs = serde_json::from_value(json!({
            "options":null,"host":"h","port":3306,"user":"u","password":"p","defaultDb":"d"
        }))
        .unwrap();
        let spec = args.resolve().unwrap();
        assert_eq!(spec.options["host"], json!("h"));
        assert_eq!(spec.options["defaultDb"], json!(""));
        assert_eq!(args.binding(), Some("d"));
    }

    #[test]
    fn unknown_kind_and_invalid_options_are_invalid_input_without_password_leak() {
        let secret = "s3cret-pw";
        let cases = [
            json!({"kind":"postgres","options":{"host":"h","password":secret}}),
            json!({"kind":"oracle","password":secret,"host":"h","user":"u"}),
            json!({"kind":"","options":{"password":secret}}),
            json!({"options":{"host":"h","password":secret}}),
            json!({"options":{"host":"h","user":"u","password":secret,"port":70000}}),
            json!({"options":{"host":"h","user":"u","password":secret,"bogus":secret}}),
            json!({"options":"not-an-object"}),
            json!({"kind":"mysql","options":[secret]}),
            json!({"user":"u","password":secret}),
            json!({"password":secret}),
        ];
        for raw in cases {
            let args: ConnArgs = serde_json::from_value(raw.clone()).unwrap();
            let e = args.resolve().expect_err(&format!("expected error for {raw}"));
            assert!(matches!(e, AppError::InvalidInput(_)), "{raw}");
            let msg = e.user_message();
            assert!(!msg.contains(secret), "password leaked for {raw}: {msg}");
            assert!(!msg.contains("not-an-object"), "options echoed for {raw}: {msg}");
        }
        // 未知 kind 文案指明 kind
        let args: ConnArgs = serde_json::from_value(json!({"kind":"postgres","options":{}})).unwrap();
        let msg = args.resolve().unwrap_err().user_message();
        assert!(msg.contains("postgres"), "{msg}");
        let msg = AppError::invalid(format!("不支持的数据库类型：{}", "x")).user_message();
        assert_eq!(msg, "不支持的数据库类型：x");
        assert_eq!(db_binding("shop"), Some("shop"));
        assert_eq!(db_binding(""), None);
    }
}
