use std::sync::{Arc, Mutex};

use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions};

use crate::error::AppError;

/// MySQL 连接参数（由共享层 options 解析；密码只留在内存，不进错误文案/日志）
#[derive(Clone)]
pub(crate) struct MySqlOptions {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) default_db: String,
}

impl MySqlOptions {
    /// 允许的 options 键（与 descriptor.connectionFields[].key 一致）
    const KEYS: [&'static str; 5] = ["host", "port", "user", "password", "defaultDb"];
    const DEFAULT_PORT: u16 = 3306;

    pub(crate) fn from_json(options: &serde_json::Value) -> Result<Self, AppError> {
        let obj = options
            .as_object()
            .ok_or_else(|| AppError::invalid("连接参数格式不正确"))?;
        // 错误文案只报键名/字段名，绝不回显字段值（密码）或整段 options
        if let Some(k) = obj.keys().find(|k| !Self::KEYS.contains(&k.as_str())) {
            return Err(AppError::invalid(format!("未知的连接参数：{}", k)));
        }
        let host = match obj.get("host") {
            Some(serde_json::Value::String(s)) => s.clone(),
            None | Some(serde_json::Value::Null) => {
                return Err(AppError::invalid("连接参数缺少 host"))
            }
            Some(_) => return Err(AppError::invalid("连接参数 host 不合法")),
        };
        let port = match obj.get("port") {
            None | Some(serde_json::Value::Null) => Self::DEFAULT_PORT,
            Some(v) => v
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .ok_or_else(|| AppError::invalid("连接参数 port 不合法"))?,
        };
        let user = match obj.get("user") {
            Some(serde_json::Value::String(s)) => s.clone(),
            None | Some(serde_json::Value::Null) => {
                return Err(AppError::invalid("连接参数缺少 user"))
            }
            Some(_) => return Err(AppError::invalid("连接参数 user 不合法")),
        };
        let password = match obj.get("password") {
            None | Some(serde_json::Value::Null) => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err(AppError::invalid("连接参数 password 不合法")),
        };
        let default_db = match obj.get("defaultDb") {
            None | Some(serde_json::Value::Null) => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err(AppError::invalid("连接参数 defaultDb 不合法")),
        };
        Ok(Self {
            host,
            port,
            user,
            password,
            default_db,
        })
    }

    /// 契约 v2 normalize_options：校验必填/类型/未知键、补默认值，返回规范化 options
    pub(crate) fn normalize(options: &serde_json::Value) -> Result<serde_json::Value, AppError> {
        let o = Self::from_json(options)?;
        Ok(serde_json::json!({
            "host": o.host,
            "port": o.port,
            "user": o.user,
            "password": o.password,
            "defaultDb": o.default_db,
        }))
    }
}

fn connect_options(o: &MySqlOptions, db: Option<&str>) -> MySqlConnectOptions {
    let mut c = MySqlConnectOptions::new()
        .host(&o.host)
        .port(o.port)
        .username(&o.user)
        .password(&o.password)
        // sqlx 默认 SET time_zone='+00:00'，会让 TIMESTAMP 读出/写入偏离 MySQL 客户端与服务器默认会话时区；
        // 显式不发送 time_zone，沿用服务器会话时区（与 mysql CLI/常规客户端一致），
        // 使 table_rows / 全表与单页导出 / table_apply_edits 的时间文本读写往返保持一致。
        .timezone(None::<String>);
    if let Some(d) = db {
        if !d.is_empty() {
            c = c.database(d);
        }
    }
    c
}

/// 固定单连接池（min=1、max=1、关闭 idle_timeout / max_lifetime）：
/// 一个会话永远落在同一条物理连接上，池 reaper 不会回收、换掉连接。
/// binding（表级命令的目标库）优先，否则用 options 的 defaultDb；空串表示不选库。
pub(crate) async fn connect_pinned(
    o: &MySqlOptions,
    binding: Option<&str>,
) -> Result<MySqlPool, AppError> {
    // 有效默认库：binding 非空则取 binding，否则取 options.defaultDb；空串表示不选库
    let db = binding.filter(|b| !b.is_empty()).or(Some(o.default_db.as_str()));
    MySqlPoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(connect_options(o, db))
        .await
        .map_err(|e| AppError::driver(e.to_string()))
}

struct MySqlSessionInner {
    opts: MySqlOptions,
    binding: Option<String>,
    pool: Mutex<Option<MySqlPool>>,
}

/// MySQL 会话：同一 inner 的克隆共享同一条 pinned 连接。
/// 物理连接在首次需要访问数据库时建立（惰性），使「参数/方言预检先于建连」的既有错误优先级保持不变；
/// 预检通过后只建立这一个池并缓存复用。
#[derive(Clone)]
pub(crate) struct MySqlSession {
    inner: Arc<MySqlSessionInner>,
}

impl MySqlSession {
    pub(crate) fn new(opts: MySqlOptions, binding: Option<&str>) -> Self {
        Self {
            inner: Arc::new(MySqlSessionInner {
                opts,
                binding: binding.map(str::to_string),
                pool: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn opts(&self) -> &MySqlOptions {
        &self.inner.opts
    }

    /// 取出已建立的连接池；尚未建立时建立固定单连接池并缓存
    pub(crate) async fn pool(&self) -> Result<MySqlPool, AppError> {
        if let Some(p) = self.inner.pool.lock().unwrap().clone() {
            return Ok(p);
        }
        let p = connect_pinned(&self.inner.opts, self.inner.binding.as_deref()).await?;
        let existing = {
            let mut slot = self.inner.pool.lock().unwrap();
            match slot.clone() {
                Some(existing) => Some(existing),
                None => {
                    *slot = Some(p.clone());
                    None
                }
            }
        };
        match existing {
            // 并发首次访问时复用先建立的池，丢弃多余连接
            Some(existing) => {
                p.close().await;
                Ok(existing)
            }
            None => Ok(p),
        }
    }

    /// 已建立的连接池（不触发建连）；用于回滚/关闭等清理路径
    pub(crate) fn existing_pool(&self) -> Option<MySqlPool> {
        self.inner.pool.lock().unwrap().clone()
    }

    /// 幂等关闭：尚未建连时为空操作
    pub(crate) async fn shutdown(&self) {
        let p = self.inner.pool.lock().unwrap().take();
        if let Some(p) = p {
            p.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_parse_and_errors_never_leak_password() {
        let v = serde_json::json!({"host":"h","port":3307,"user":"u","password":"s3cret","defaultDb":"d"});
        let o = MySqlOptions::from_json(&v).unwrap();
        assert_eq!((o.host.as_str(), o.port, o.user.as_str(), o.default_db.as_str()), ("h", 3307, "u", "d"));
        assert_eq!(o.password, "s3cret");

        fn expect_err(v: &serde_json::Value) -> AppError {
            match MySqlOptions::from_json(v) {
                Ok(_) => panic!("expected error"),
                Err(e) => e,
            }
        }
        let missing = serde_json::json!({"port":3306,"user":"u","password":"s3cret"});
        let e = expect_err(&missing);
        assert!(!e.user_message().contains("s3cret"));
        assert_eq!(e.user_message(), "连接参数缺少 host");

        let bad_port = serde_json::json!({"host":"h","port":70000,"user":"u","password":"s3cret"});
        let e = expect_err(&bad_port);
        assert!(!e.user_message().contains("s3cret"));
        assert_eq!(e.user_message(), "连接参数 port 不合法");

        let not_obj = serde_json::json!(["s3cret"]);
        let e = expect_err(&not_obj);
        assert!(!e.user_message().contains("s3cret"));
        assert_eq!(e.user_message(), "连接参数格式不正确");

        // password/defaultDb 可缺省
        let minimal = serde_json::json!({"host":"h","port":3306,"user":"u"});
        let o = MySqlOptions::from_json(&minimal).unwrap();
        assert_eq!(o.password, "");
        assert_eq!(o.default_db, "");

        // port 缺省补 3306；password/defaultDb 缺省补空串
        let no_port = serde_json::json!({"host":"h","user":"u"});
        let o = MySqlOptions::from_json(&no_port).unwrap();
        assert_eq!(o.port, 3306);
        assert_eq!(o.password, "");
        assert_eq!(o.default_db, "");

        // 字段类型错误不泄露密码值
        let bad_password_type = serde_json::json!({"host":"h","user":"u","password":123456});
        let e = expect_err(&bad_password_type);
        assert_eq!(e.user_message(), "连接参数 password 不合法");
        let bad_default_db = serde_json::json!({"host":"h","user":"u","password":"s3cret","defaultDb":7});
        let e = expect_err(&bad_default_db);
        assert!(!e.user_message().contains("s3cret"));

        // 未知键只报键名，不回显密码值或整段 options
        let unknown = serde_json::json!({"host":"h","port":3306,"user":"u","password":"s3cret","oops":"s3cret"});
        let e = expect_err(&unknown);
        assert_eq!(e.user_message(), "未知的连接参数：oops");
        assert!(!e.user_message().contains("s3cret"));
    }

    #[test]
    fn normalize_fills_defaults_and_keeps_only_schema_keys() {
        let raw = serde_json::json!({"host":"db.local","user":"app"});
        let norm = MySqlOptions::normalize(&raw).unwrap();
        assert_eq!(
            norm,
            serde_json::json!({"host":"db.local","port":3306,"user":"app","password":"","defaultDb":""})
        );
        let full = serde_json::json!({"host":"h","port":3307,"user":"u","password":"pw","defaultDb":"shop"});
        assert_eq!(MySqlOptions::normalize(&full).unwrap(), full);
        assert_eq!(MySqlOptions::from_json(&norm).unwrap().port, 3306);

        for bad in [
            serde_json::json!({"user":"u","password":"s3cret"}),
            serde_json::json!({"host":"h","password":"s3cret"}),
            serde_json::json!({"host":"h","user":"u","port":70000,"password":"s3cret"}),
            serde_json::json!({"host":"h","user":"u","password":"s3cret","extra":1}),
            serde_json::json!(["s3cret"]),
            serde_json::json!("s3cret"),
        ] {
            let e = MySqlOptions::normalize(&bad).unwrap_err();
            assert!(matches!(e, AppError::InvalidInput(_)), "{bad}");
            assert!(!e.user_message().contains("s3cret"), "{bad} -> {}", e.user_message());
        }
    }
}
