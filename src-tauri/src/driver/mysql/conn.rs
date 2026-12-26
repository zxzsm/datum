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
    pub(crate) fn from_json(options: &serde_json::Value) -> Result<Self, AppError> {
        let obj = options
            .as_object()
            .ok_or_else(|| AppError::invalid("连接参数格式不正确"))?;
        let host = obj
            .get("host")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::invalid("连接参数缺少 host"))?
            .to_string();
        let port = obj
            .get("port")
            .and_then(|v| v.as_u64())
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(|| AppError::invalid("连接参数 port 不合法"))?;
        let user = obj
            .get("user")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::invalid("连接参数缺少 user"))?
            .to_string();
        let password = obj
            .get("password")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let default_db = obj
            .get("defaultDb")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(Self {
            host,
            port,
            user,
            password,
            default_db,
        })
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
    let db = binding.or(Some(o.default_db.as_str()));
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
    }
}
