use std::sync::{Arc, Mutex};

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgSslMode};
use sqlx::Executor;

use crate::error::AppError;

/// 所有连接参数错误均带驱动标识 `postgres`，不回显字段值（密码）或整段 options
fn opt_err(msg: impl AsRef<str>) -> AppError {
    AppError::invalid(format!("postgres {}", msg.as_ref()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SslMode {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl SslMode {
    pub(crate) fn parse(s: &str) -> Result<Self, AppError> {
        match s.trim().to_ascii_lowercase().as_str() {
            "disable" => Ok(Self::Disable),
            "prefer" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            "verify-ca" => Ok(Self::VerifyCa),
            "verify-full" => Ok(Self::VerifyFull),
            _ => Err(opt_err("连接参数 sslMode 不合法")),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    fn to_pg(self) -> PgSslMode {
        match self {
            Self::Disable => PgSslMode::Disable,
            Self::Prefer => PgSslMode::Prefer,
            Self::Require => PgSslMode::Require,
            Self::VerifyCa => PgSslMode::VerifyCa,
            Self::VerifyFull => PgSslMode::VerifyFull,
        }
    }
}

/// PostgreSQL 连接参数（由共享层 options 解析；密码只留在内存，不进错误文案/日志）
#[derive(Clone)]
pub(crate) struct PgOptions {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) database: String,
    pub(crate) ssl_mode: SslMode,
}

impl PgOptions {
    /// 允许的 options 键（与 descriptor.connectionFields[].key 一致）
    const KEYS: [&'static str; 6] = ["host", "port", "user", "password", "database", "sslMode"];
    const DEFAULT_PORT: u16 = 5432;

    pub(crate) fn from_json(options: &serde_json::Value) -> Result<Self, AppError> {
        let obj = options
            .as_object()
            .ok_or_else(|| opt_err("连接参数格式不正确"))?;
        if let Some(k) = obj.keys().find(|k| !Self::KEYS.contains(&k.as_str())) {
            return Err(opt_err(&format!("未知的连接参数：{}", k)));
        }
        // host 可缺省为 localhost；给空串/非字符串仍视为非法
        let host = match obj.get("host") {
            None | Some(serde_json::Value::Null) => "localhost".to_string(),
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(serde_json::Value::String(_)) => return Err(opt_err("连接参数 host 不合法")),
            Some(_) => return Err(opt_err("连接参数 host 不合法")),
        };
        let port = match obj.get("port") {
            None | Some(serde_json::Value::Null) => Self::DEFAULT_PORT,
            Some(v) => v
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .filter(|p| *p > 0)
                .ok_or_else(|| opt_err("连接参数 port 不合法"))?,
        };
        let user = match obj.get("user") {
            None | Some(serde_json::Value::Null) => return Err(opt_err("连接参数缺少 user")),
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(_) => return Err(opt_err("连接参数 user 不合法")),
        };
        let password = match obj.get("password") {
            None | Some(serde_json::Value::Null) => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err(opt_err("连接参数 password 不合法")),
        };
        let database = match obj.get("database") {
            None | Some(serde_json::Value::Null) => return Err(opt_err("连接参数缺少 database")),
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(_) => return Err(opt_err("连接参数 database 不合法")),
        };
        let ssl_mode = match obj.get("sslMode") {
            None | Some(serde_json::Value::Null) => SslMode::Prefer,
            Some(serde_json::Value::String(s)) => SslMode::parse(s)?,
            Some(_) => return Err(opt_err("连接参数 sslMode 不合法")),
        };
        Ok(Self {
            host,
            port,
            user,
            password,
            database,
            ssl_mode,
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
            "database": o.database,
            "sslMode": o.ssl_mode.as_str(),
        }))
    }
}

fn connect_options(o: &PgOptions) -> PgConnectOptions {
    // 显式覆盖 host/port/user/password/database/sslMode，不经 pgpass/环境变量决定连接目标
    PgConnectOptions::new_without_pgpass()
        .host(&o.host)
        .port(o.port)
        .username(&o.user)
        .password(&o.password)
        .database(&o.database)
        .ssl_mode(o.ssl_mode.to_pg())
}

/// 固定单连接池（min=1、max=1、关闭 idle_timeout / max_lifetime）：一个会话永远落在同一条物理连接上。
/// binding 对 PostgreSQL 无语义（database 来自 options.database；db 参数表示 schema），故不参与建连。
pub(crate) async fn connect_pinned(o: &PgOptions) -> Result<PgPool, AppError> {
    PgPoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .after_connect(|conn, _meta| {
            Box::pin(async move {
                // sqlx-postgres 启动参数固定发送 TimeZone=UTC，且该 client 来源会成为 RESET 的回退值。
                // 服务器配置的 timezone 在会话里被覆盖后无法经 pg_settings 读取；标准安装（initdb/发行版包）
                // 将 log_timezone 与 timezone 成对设为相同值，故以未受客户端覆盖的 log_timezone 恢复会话时区，
                // 使 timestamptz 文本输出与 psql 默认会话一致。
                // shortcut: 假设服务器 timezone 跟随 log_timezone；若二者被分别配置成不同值，需要改用 pg_file_settings（仅超级用户可读）探测。
                conn.execute("SELECT set_config('TimeZone', current_setting('log_timezone'), false)")
                    .await?;
                Ok(())
            })
        })
        .connect_with(connect_options(o))
        .await
        .map_err(|e| AppError::driver(e.to_string()))
}

struct PgSessionInner {
    opts: PgOptions,
    pool: Mutex<Option<PgPool>>,
}

/// PostgreSQL 会话：同一 inner 的克隆共享同一条 pinned 连接。
/// 物理连接在首次需要访问数据库时建立（惰性），保持「参数/方言预检先于建连」的错误优先级。
#[derive(Clone)]
pub(crate) struct PgSession {
    inner: Arc<PgSessionInner>,
}

impl PgSession {
    pub(crate) fn new(opts: PgOptions) -> Self {
        Self {
            inner: Arc::new(PgSessionInner {
                opts,
                pool: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn opts(&self) -> &PgOptions {
        &self.inner.opts
    }

    /// 取出已建立的连接池；尚未建立时建立固定单连接池并缓存
    pub(crate) async fn pool(&self) -> Result<PgPool, AppError> {
        if let Some(p) = self.inner.pool.lock().unwrap().clone() {
            return Ok(p);
        }
        let p = connect_pinned(&self.inner.opts).await?;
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
            Some(existing) => {
                p.close().await;
                Ok(existing)
            }
            None => Ok(p),
        }
    }

    /// 已建立的连接池（不触发建连）；用于回滚/关闭等清理路径
    pub(crate) fn existing_pool(&self) -> Option<PgPool> {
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

    fn msg_of(v: &serde_json::Value) -> String {
        match PgOptions::from_json(v) {
            Ok(_) => panic!("expected error for {v}"),
            Err(e) => {
                assert!(matches!(e, AppError::InvalidInput(_)));
                e.user_message()
            }
        }
    }

    #[test]
    fn options_parse_defaults_and_ssl_modes() {
        let minimal = serde_json::json!({"user":"pgadmin","database":"postgres"});
        let o = PgOptions::from_json(&minimal).unwrap();
        assert_eq!(o.host, "localhost");
        assert_eq!(o.port, 5432);
        assert_eq!(o.user, "pgadmin");
        assert_eq!(o.password, "");
        assert_eq!(o.database, "postgres");
        assert_eq!(o.ssl_mode, SslMode::Prefer);
        assert_eq!(
            PgOptions::normalize(&minimal).unwrap(),
            serde_json::json!({"host":"localhost","port":5432,"user":"pgadmin","password":"","database":"postgres","sslMode":"prefer"})
        );
        for mode in ["disable", "prefer", "require", "verify-ca", "verify-full"] {
            let v = serde_json::json!({"host":"h","port":5433,"user":"u","password":"pw","database":"d","sslMode":mode});
            let o = PgOptions::from_json(&v).unwrap();
            assert_eq!(o.ssl_mode.as_str(), mode);
            assert_eq!(o.port, 5433);
            assert_eq!(o.password, "pw");
            assert_eq!(PgOptions::normalize(&v).unwrap(), v);
        }
        // 大小写宽容但规范化为小写
        let norm = PgOptions::normalize(&serde_json::json!({"user":"u","database":"d","sslMode":"DISABLE"})).unwrap();
        assert_eq!(norm["sslMode"], serde_json::json!("disable"));
    }

    #[test]
    fn options_errors_name_postgres_and_never_leak_password() {
        let secret = "s3cret-pw";
        let cases = [
            (serde_json::json!({"password":secret}), "缺少 user"),
            (serde_json::json!({"user":"u","password":secret}), "缺少 database"),
            (serde_json::json!({"password":secret,"user":"u","database":"d","port":70000}), "port 不合法"),
            (serde_json::json!({"password":secret,"user":"u","database":"d","port":0}), "port 不合法"),
            (serde_json::json!({"password":secret,"user":"u","database":"d","sslMode":"allow"}), "sslMode 不合法"),
            (serde_json::json!({"password":secret,"user":"u","database":"d","sslMode":"bogus"}), "sslMode 不合法"),
            (serde_json::json!({"password":secret,"user":"u","database":"d","host":""}), "host 不合法"),
            (serde_json::json!({"password":123456,"user":"u","database":"d"}), "password 不合法"),
            (serde_json::json!({"password":secret,"user":"u","database":"d","oops":secret}), "未知的连接参数：oops"),
            (serde_json::json!([secret]), "格式不正确"),
        ];
        for (v, want) in cases {
            let e = PgOptions::normalize(&v).unwrap_err();
            assert!(matches!(e, AppError::InvalidInput(_)));
            let msg = e.user_message();
            assert!(msg.starts_with("postgres "), "{msg}");
            assert!(msg.contains(want), "{msg} should contain {want}");
            assert!(!msg.contains(secret), "{msg}");
            assert!(!msg.contains("s3cret"), "{msg}");
            assert!(!msg.contains("123456"), "{msg}");
        }
        // 空 options / 非字符串用户、库名同样报错且含 postgres（旧共享测试断言）
        let e = PgOptions::normalize(&serde_json::json!({})).unwrap_err();
        assert!(e.user_message().contains("postgres"), "{}", e.user_message());
        let e = msg_of(&serde_json::json!({"user":"","database":"d"}));
        assert!(e.contains("user 不合法"));
        let e = msg_of(&serde_json::json!({"user":"u","database":" "}));
        assert!(e.contains("database 不合法"));
    }
}
