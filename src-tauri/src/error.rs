use std::fmt;

/// 统一错误类型：线上仍序列化为 JSON 字符串（兼容前端对错误值的字符串处理）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AppError {
    /// 参数/配置/方言预检失败；文案原样给用户
    InvalidInput(String),
    /// 驱动不支持的能力（driver 为描述符展示名 label）
    Unsupported { driver: String, feature: &'static str },
    /// 查询被取消
    #[allow(dead_code)]
    Cancelled,
    /// 会话令牌不符或连接已断开；共享层按场景映射会话失效文案
    SessionGone,
    /// 数据库/连接原生错误文本
    Driver(String),
}

impl AppError {
    pub(crate) fn invalid(msg: impl Into<String>) -> Self {
        Self::InvalidInput(msg.into())
    }

    pub(crate) fn driver(msg: impl Into<String>) -> Self {
        Self::Driver(msg.into())
    }

    pub(crate) fn unsupported(driver: impl Into<String>, feature: &'static str) -> Self {
        Self::Unsupported {
            driver: driver.into(),
            feature,
        }
    }

    pub(crate) fn user_message(&self) -> String {
        match self {
            Self::InvalidInput(m) | Self::Driver(m) => m.clone(),
            Self::Unsupported { driver, feature } => format!("{driver} 不支持{feature}"),
            Self::Cancelled => "查询已取消".to_string(),
            Self::SessionGone => "会话已失效（连接已断开或事务已结束），请重新开始".to_string(),
        }
    }

    /// 在错误文案前加语境前缀（如逐句执行的「第 N 条语句执行失败：」）
    pub(crate) fn with_prefix(self, prefix: &str) -> Self {
        match self {
            Self::InvalidInput(m) => Self::InvalidInput(format!("{prefix}{m}")),
            Self::Driver(m) => Self::Driver(format!("{prefix}{m}")),
            other => Self::Driver(format!("{prefix}{}", other.user_message())),
        }
    }

    /// 把会话失效映射为该调用场景的既有文案；其他错误原样返回
    pub(crate) fn map_session_gone(self, msg: &str) -> Self {
        match self {
            Self::SessionGone => Self::InvalidInput(msg.to_string()),
            other => other,
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.user_message())
    }
}

impl std::error::Error for AppError {}

impl serde::Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.user_message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_as_json_string() {
        let e = AppError::InvalidInput("只读模式仅允许查询语句".into());
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            "\"只读模式仅允许查询语句\""
        );
        let e = AppError::Driver("boom".into());
        assert_eq!(serde_json::to_string(&e).unwrap(), "\"boom\"");
        let e = AppError::Cancelled;
        assert_eq!(serde_json::to_string(&e).unwrap(), "\"查询已取消\"");
        let e = AppError::SessionGone;
        assert!(serde_json::to_string(&e).unwrap().starts_with('"'));
        let e = AppError::Unsupported { driver: "PostgreSQL".to_string(), feature: "查询取消" };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            "\"PostgreSQL 不支持查询取消\""
        );
    }

    #[test]
    fn user_message_is_plain_text() {
        assert_eq!(AppError::Driver("x".into()).user_message(), "x");
        assert_eq!(AppError::InvalidInput("y".into()).user_message(), "y");
        assert_eq!(AppError::Cancelled.to_string(), "查询已取消");
    }

    #[test]
    fn with_prefix_wraps_existing_text() {
        let e = AppError::Driver("Unknown column".into()).with_prefix("第 2 条语句执行失败：");
        assert_eq!(e.user_message(), "第 2 条语句执行失败：Unknown column");
        assert_eq!(e, AppError::Driver("第 2 条语句执行失败：Unknown column".into()));
        let e = AppError::InvalidInput("bad".into()).with_prefix("第 1 条语句执行失败：");
        assert_eq!(e.user_message(), "第 1 条语句执行失败：bad");
    }

    #[test]
    fn map_session_gone_only_rewrites_session_gone() {
        assert_eq!(
            AppError::SessionGone.map_session_gone("导出会话已失效").user_message(),
            "导出会话已失效"
        );
        assert_eq!(
            AppError::Driver("other".into()).map_session_gone("x"),
            AppError::Driver("other".into())
        );
    }
}
