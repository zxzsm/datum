use std::future::Future;
use std::collections::HashSet;

use crate::dto::{
    ColFilter, ColumnInfo, ConnArgs, ConnSpec, QuoteResult, SortSpec, SplitStmt, TableDdlResult,
};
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

/// 能力预检：驱动描述符未声明能力时返回 Unsupported（共享层统一文案，不产生任何副作用）
pub(crate) fn require_capability(
    driver: &DriverHandle,
    feature: &'static str,
    supported: bool,
) -> Result<(), AppError> {
    if supported {
        Ok(())
    } else {
        Err(AppError::unsupported(driver.descriptor().label, feature))
    }
}

/// colFilters 预检（不依赖连接）：values 非空、列名不重复
pub(crate) fn validate_col_filters(filters: &[ColFilter]) -> Result<(), AppError> {
    let mut seen: HashSet<&str> = HashSet::new();
    for f in filters {
        if f.values.is_empty() {
            return Err(AppError::invalid(format!("列 {} 的筛选值不能为空", f.column)));
        }
        if !seen.insert(f.column.as_str()) {
            return Err(AppError::invalid(format!("列筛选列名重复：{}", f.column)));
        }
    }
    Ok(())
}

/// sort 预检（不依赖连接）：与手写 orderExpr 互斥；方向仅 asc/desc
pub(crate) fn validate_sort_order(
    sort: Option<&SortSpec>,
    order_expr: Option<&str>,
) -> Result<(), AppError> {
    if let Some(s) = sort {
        if order_expr.map(str::trim).is_some_and(|o| !o.is_empty()) {
            return Err(AppError::invalid("排序方式 sort 与 orderExpr 不能同时指定"));
        }
        if s.dir != "asc" && s.dir != "desc" {
            return Err(AppError::invalid(format!(
                "排序方向不合法：{}（仅支持 asc / desc）",
                s.dir
            )));
        }
    }
    Ok(())
}

/// 纯函数命令 split_sql：与执行路径共用驱动词法 split_script/keyword；返回 UTF-16 半开区间与 trim 后文本
pub(crate) fn split_script(kind: &str, sql: &str) -> Result<Vec<SplitStmt>, AppError> {
    let driver = registry::driver(kind)?;
    let spans = driver.split_script(sql)?;
    Ok(spans
        .into_iter()
        .map(|span| {
            let text = &sql[span.start..span.end];
            SplitStmt {
                start: sql[..span.start].encode_utf16().count(),
                end: sql[..span.end].encode_utf16().count(),
                keyword: driver.keyword(text),
                text: text.to_string(),
            }
        })
        .collect())
}

/// 纯函数命令 quote_identifier：按驱动引用后以 . 连接（仅展示/复制，不回传执行）
pub(crate) fn quote_identifier(kind: &str, parts: &[String]) -> Result<QuoteResult, AppError> {
    let driver = registry::driver(kind)?;
    Ok(QuoteResult {
        text: driver.quote_identifier(parts)?,
    })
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

/// 原生建表/建视图 DDL（只读、仅展示/复制；能力 table.showCreate 在建连前预检）
pub(crate) async fn get_table_ddl(
    spec: &ConnSpec,
    db: &str,
    table: &str,
) -> Result<TableDdlResult, AppError> {
    let driver = registry::driver(&spec.kind)?;
    require_capability(
        &driver,
        "查看建表语句",
        driver.descriptor().capabilities.table.show_create,
    )?;
    with_session(spec, db_binding(db), |s| async move {
        let sql = s.table_ddl(db, table).await?;
        Ok(TableDdlResult { sql })
    })
    .await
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

    #[test]
    fn split_script_returns_utf16_trimmed_spans_with_keywords() {
        let sql = "  SELECT '中文😀';  -- note\nSELECT 2;  /*!50000 SELECT 3*/ ; /* only */ ;  ";
        let items = split_script("mysql", sql).unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        let units: Vec<u16> = sql.encode_utf16().collect();
        for it in &items {
            // text === sql.slice(start, end)（按 UTF-16 code unit）
            assert_eq!(String::from_utf16(&units[it.start..it.end]).unwrap(), it.text);
            assert_eq!(it.text.trim(), it.text);
        }
        assert_eq!(items[0].text, "SELECT '中文😀'");
        assert_eq!(items[0].start, 2);
        assert_eq!(items[0].end - items[0].start, "SELECT '中文😀'".encode_utf16().count());
        assert_eq!(items[0].keyword, "SELECT");
        assert_eq!(items[1].text, "-- note\nSELECT 2");
        assert_eq!(items[1].keyword, "SELECT");
        assert_eq!(items[2].text, "/*!50000 SELECT 3*/");
        // 可执行注释保留文本，展示用 keyword 为 ""
        assert_eq!(items[2].keyword, "");

        // 纯空白/纯注释/空串 → [] 不报错
        for empty in ["", "   \t\n", "-- only comment\n", "/* a; b */ ; ;", " ;; "] {
            assert_eq!(split_script("mysql", empty).unwrap(), Vec::new(), "{empty:?}");
        }
        // 与执行路径共用驱动词法：span 可直接切出同样语句
        let sql2 = "SELECT 1; SELECT 'a;b';";
        let items2 = split_script("mysql", sql2).unwrap();
        let texts: Vec<&str> = items2.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["SELECT 1", "SELECT 'a;b'"]);
        assert_eq!(items2.iter().map(|i| i.keyword.as_str()).collect::<Vec<_>>(), vec!["SELECT", "SELECT"]);
        assert!(matches!(split_script("unknown", "SELECT 1").unwrap_err(), AppError::InvalidInput(_)));
    }

    #[test]
    fn quote_identifier_escapes_each_part_and_rejects_empty() {
        let q = quote_identifier("mysql", &["db".to_string(), "t".to_string()]).unwrap();
        assert_eq!(q.text, "\x60db\x60.\x60t\x60");
        assert_eq!(
            serde_json::to_value(&q).unwrap(),
            json!({"text": "\x60db\x60.\x60t\x60"})
        );
        assert_eq!(
            quote_identifier("mysql", &["a\x60b".to_string(), "c".to_string()]).unwrap().text,
            "\x60a\x60\x60b\x60.\x60c\x60"
        );
        assert_eq!(quote_identifier("mysql", &["normal".to_string()]).unwrap().text, "\x60normal\x60");
        assert_eq!(quote_identifier("mysql", &["表 名".to_string()]).unwrap().text, "\x60表 名\x60");
        for bad in [vec![], vec!["a".to_string(), "".to_string()], vec!["   ".to_string()]] {
            let e = quote_identifier("mysql", &bad).unwrap_err();
            assert!(matches!(e, AppError::InvalidInput(_)), "{bad:?}");
        }
        assert!(matches!(quote_identifier("nope", &["a".to_string()]).unwrap_err(), AppError::InvalidInput(_)));
    }

    #[test]
    fn capability_precheck_returns_unsupported_with_descriptor_label() {
        let d = DriverHandle::MySql(crate::driver::MySqlDriver);
        assert!(require_capability(&d, "执行计划", true).is_ok());
        let e = require_capability(&d, "执行计划", false).unwrap_err();
        assert!(matches!(e, AppError::Unsupported { .. }));
        assert_eq!(e.user_message(), "MySQL 不支持执行计划");
        assert_eq!(serde_json::to_string(&e).unwrap(), "\"MySQL 不支持执行计划\"");
    }

    #[test]
    fn shared_filter_and_sort_prechecks_reject_before_connecting() {
        assert!(validate_col_filters(&[]).is_ok());
        assert!(validate_col_filters(&[ColFilter { column: "a".into(), values: vec![Some("1".into()), None] }]).is_ok());
        let e = validate_col_filters(&[ColFilter { column: "a".into(), values: vec![] }]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        let e = validate_col_filters(&[
            ColFilter { column: "a".into(), values: vec![Some("1".into())] },
            ColFilter { column: "a".into(), values: vec![None] },
        ])
        .unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("重复"), "{}", e.user_message());

        let s = |dir: &str| SortSpec { column: "a".into(), dir: dir.into() };
        assert!(validate_sort_order(None, Some("a ASC")).is_ok());
        assert!(validate_sort_order(Some(&s("asc")), Some("  ")).is_ok());
        assert!(validate_sort_order(Some(&s("desc")), None).is_ok());
        let e = validate_sort_order(Some(&s("asc")), Some(" a DESC ")).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("不能同时指定"), "{}", e.user_message());
        let e = validate_sort_order(Some(&s("up")), None).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("排序方向"), "{}", e.user_message());
    }
}
