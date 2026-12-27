use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::dto::Datasource;
use crate::error::AppError;
use crate::registry;

const DEFAULT_PORT: u16 = 3306;

/// 反序列化中间结构：宽容读取旧 v1 平铺字段与 v2（id,name,kind,options），忽略未知字段
#[derive(Deserialize, Default)]
struct RawDatasource {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    options: Option<serde_json::Value>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default, alias = "defaultDb")]
    default_db: Option<String>,
}

impl RawDatasource {
    fn has_flat(&self) -> bool {
        self.host.is_some()
            || self.port.is_some()
            || self.user.is_some()
            || self.password.is_some()
            || self.default_db.is_some()
    }

    /// 旧 v1 平铺字段 → 默认驱动 options（缺省：port 3306、password ""、defaultDb ""）
    fn flat_legacy_options(&self, idx: usize) -> Result<serde_json::Value, AppError> {
        let host = self.host.clone().ok_or_else(|| {
            AppError::invalid(format!("数据源配置第 {idx} 项结构损坏：缺少 host"))
        })?;
        let user = self.user.clone().ok_or_else(|| {
            AppError::invalid(format!("数据源配置第 {idx} 项结构损坏：缺少 user"))
        })?;
        Ok(serde_json::json!({
            "host": host,
            "port": self.port.unwrap_or(DEFAULT_PORT),
            "user": user,
            "password": self.password.clone().unwrap_or_default(),
            "defaultDb": self.default_db.clone().unwrap_or_default(),
        }))
    }
}

pub(crate) fn config_path() -> PathBuf {
    // ponytail: 项目根 datasources.json —— exe 位于 <root>/src-tauri/target/release/，向上三层；
    // 目录结构不符时退回 exe 同目录。不放 target/ 内，避免 cargo clean 误删用户配置。
    let exe = std::env::current_exe().expect("no exe path");
    let dir = exe.parent().expect("no exe dir");
    let root = dir
        .ancestors()
        .nth(3)
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| dir.to_path_buf());
    root.join("datasources.json")
}

fn parse_entry(idx: usize, v: &serde_json::Value) -> Result<RawDatasource, AppError> {
    if !v.is_object() {
        return Err(AppError::invalid(format!(
            "数据源配置第 {idx} 项结构损坏：条目不是对象"
        )));
    }
    if let Some(opts) = v.get("options") {
        if !opts.is_null() && !opts.is_object() {
            return Err(AppError::invalid(format!(
                "数据源配置第 {idx} 项结构损坏：options 不是对象"
            )));
        }
    }
    serde_json::from_value::<RawDatasource>(v.clone()).map_err(|_| {
        AppError::invalid(format!(
            "数据源配置第 {idx} 项结构损坏：字段类型不正确"
        ))
    })
}

fn required_id_name(idx: usize, raw: &RawDatasource) -> Result<(String, String), AppError> {
    let id = raw
        .id
        .clone()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::invalid(format!("数据源配置第 {idx} 项结构损坏：缺少 id")))?;
    let name = raw
        .name
        .clone()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::invalid(format!("数据源配置第 {idx} 项结构损坏：缺少 name")))?;
    Ok((id, name))
}

/// 读取迁移（宽容，不 normalize、不写盘）：
/// - v1（无 kind 且无 options）→ 默认驱动 kind，options 由平铺字段迁移；
/// - 有 kind 但无 options 且带平铺字段：仅默认驱动 kind 迁移，其它 kind 报错指明条目；
/// - 未知 kind 有 options（或无平铺字段）→ 原样返回，options 缺省 {}；
/// - 结构损坏（非数组/条目非对象/缺 id,name/options 非对象/字段类型错误）→ 报错指明条目下标。
fn read_entry(idx: usize, raw: RawDatasource) -> Result<Datasource, AppError> {
    let (id, name) = required_id_name(idx, &raw)?;
    match (raw.kind.clone(), raw.options.clone()) {
        (None, None) => Ok(Datasource {
            id,
            name,
            kind: registry::DEFAULT_KIND.to_string(),
            options: raw.flat_legacy_options(idx)?,
        }),
        (Some(k), None) => {
            if k == registry::DEFAULT_KIND {
                Ok(Datasource {
                    id,
                    name,
                    kind: k,
                    options: raw.flat_legacy_options(idx)?,
                })
            } else if raw.has_flat() {
                Err(AppError::invalid(format!(
                    "数据源配置第 {idx} 项（{id}）kind 为 {k} 却带有旧平铺连接字段，无法迁移，请重新配置"
                )))
            } else {
                Ok(Datasource {
                    id,
                    name,
                    kind: k,
                    options: serde_json::json!({}),
                })
            }
        }
        (None, Some(opts)) => Ok(Datasource {
            id,
            name,
            kind: registry::DEFAULT_KIND.to_string(),
            options: opts,
        }),
        (Some(k), Some(opts)) => Ok(Datasource {
            id,
            name,
            kind: k,
            options: opts,
        }),
    }
}

pub(crate) fn parse_datasources_text(s: &str) -> Result<Vec<Datasource>, AppError> {
    if s.trim().is_empty() {
        return Ok(vec![]);
    }
    let root: serde_json::Value =
        serde_json::from_str(s).map_err(|e| AppError::driver(e.to_string()))?;
    let arr = root
        .as_array()
        .ok_or_else(|| AppError::invalid("数据源配置结构损坏：根节点必须是数组"))?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, v) in arr.iter().enumerate() {
        let raw = parse_entry(idx, v)?;
        out.push(read_entry(idx, raw)?);
    }
    Ok(out)
}

/// 保存前严格校验（逐条要求已注册 kind 且 normalize_options 通过），返回归一化后的 v2 列表；
/// 旧平铺条目也接受并转 v2。任何错误均不写盘，错误文案不回显密码或整段 options。
pub(crate) fn validate_for_save(list: Vec<serde_json::Value>) -> Result<Vec<Datasource>, AppError> {
    let mut out = Vec::with_capacity(list.len());
    for (idx, v) in list.iter().enumerate() {
        let raw = parse_entry(idx, v)?;
        let (id, name) = required_id_name(idx, &raw)?;
        let (kind, raw_options) = match (raw.kind.clone(), raw.options.clone()) {
            (None, None) => (
                registry::DEFAULT_KIND.to_string(),
                raw.flat_legacy_options(idx)?,
            ),
            (Some(k), None) => {
                if k == registry::DEFAULT_KIND {
                    (k, raw.flat_legacy_options(idx)?)
                } else if raw.has_flat() {
                    return Err(AppError::invalid(format!(
                        "第 {idx} 项数据源（{id}）kind 为 {k} 却带有旧平铺连接字段，请重新配置"
                    )));
                } else {
                    (k, serde_json::json!({}))
                }
            }
            (None, Some(opts)) => (registry::DEFAULT_KIND.to_string(), opts),
            (Some(k), Some(opts)) => (k, opts),
        };
        let prefix = format!("第 {idx} 项数据源（{id}）：");
        let driver = registry::driver(&kind).map_err(|e| e.with_prefix(&prefix))?;
        let options = driver
            .normalize_options(&raw_options)
            .map_err(|e| e.with_prefix(&prefix))?;
        out.push(Datasource {
            id,
            name,
            kind,
            options,
        });
    }
    Ok(out)
}

fn read_path(p: &Path) -> Result<Vec<Datasource>, AppError> {
    if !p.exists() {
        return Ok(vec![]);
    }
    let s = std::fs::read_to_string(p).map_err(|e| AppError::driver(e.to_string()))?;
    parse_datasources_text(&s)
}

fn save_path(p: &Path, list: Vec<serde_json::Value>) -> Result<(), AppError> {
    // 先完成全部校验与序列化，任何错误都不触碰磁盘
    let normalized = validate_for_save(list)?;
    let s = serde_json::to_string_pretty(&normalized).map_err(|e| AppError::driver(e.to_string()))?;
    std::fs::write(p, s).map_err(|e| AppError::driver(e.to_string()))
}

pub(crate) async fn load_datasources() -> Result<Vec<Datasource>, AppError> {
    read_path(&config_path())
}

pub(crate) async fn save_datasources(list: Vec<serde_json::Value>) -> Result<(), AppError> {
    save_path(&config_path(), list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_path(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // 配置读写测试只用 target 下的临时目录，不触碰真实 datasources.json
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("datum-config-test");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!(
            "datum-config-test-{}-{}-{}.json",
            std::process::id(),
            tag,
            n
        ))
    }

    #[test]
    fn v1_entries_migrate_to_v2_mysql() {
        let text = r#"[
            {"id":"ds-1","name":"本地","host":"127.0.0.1","port":3307,"user":"root","password":"pw","default_db":"shop"},
            {"id":"ds-2","name":"默认值","host":"h","user":"u"}
        ]"#;
        let list = parse_datasources_text(text).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0],
            Datasource {
                id: "ds-1".into(),
                name: "本地".into(),
                kind: "mysql".into(),
                options: json!({"host":"127.0.0.1","port":3307,"user":"root","password":"pw","defaultDb":"shop"}),
            }
        );
        // port 缺失按 3306；password/defaultDb 缺失补空串；不写 default_db 旧键
        assert_eq!(
            list[1],
            Datasource {
                id: "ds-2".into(),
                name: "默认值".into(),
                kind: "mysql".into(),
                options: json!({"host":"h","port":3306,"user":"u","password":"","defaultDb":""}),
            }
        );
        assert_eq!(serde_json::to_string(&list[0]).unwrap().contains("default_db"), false);
    }

    #[test]
    fn v2_and_unknown_kind_are_read_as_is() {
        let text = r#"[
            {"id":"m","name":"MySQL","kind":"mysql","options":{"host":"h","port":3307,"user":"u","password":"pw","defaultDb":"d"}},
            {"id":"pg","name":"PG","kind":"postgres","options":{"host":"ph","port":5432,"user":"pu","password":"pp","database":"app","sslMode":"prefer"}},
            {"id":"lite","name":"SQLite","kind":"sqlite"},
            {"id":"nokind","name":"NoKind","options":{"host":"h","user":"u"}}
        ]"#;
        let list = parse_datasources_text(text).unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].kind, "mysql");
        assert_eq!(
            list[0].options,
            json!({"host":"h","port":3307,"user":"u","password":"pw","defaultDb":"d"})
        );
        // 未知 kind 原样返回（不 normalize、不丢字段）
        assert_eq!(list[1].kind, "postgres");
        assert_eq!(
            list[1].options,
            json!({"host":"ph","port":5432,"user":"pu","password":"pp","database":"app","sslMode":"prefer"})
        );
        // 未知 kind 缺 options → 给 {}，其余原样
        assert_eq!(list[2].kind, "sqlite");
        assert_eq!(list[2].options, json!({}));
        // 无 kind 有 options → 缺省 mysql，options 原样（读取不 normalize）
        assert_eq!(list[3].kind, "mysql");
        assert_eq!(list[3].options, json!({"host":"h","user":"u"}));
    }

    #[test]
    fn unknown_kind_with_flat_fields_is_rejected_naming_entry() {
        let text = r#"[
            {"id":"ok","name":"ok","kind":"mysql","options":{"host":"h","user":"u"}},
            {"id":"bad","name":"bad","kind":"postgres","host":"ph","port":5432,"user":"pu","password":"secret"}
        ]"#;
        let e = parse_datasources_text(text).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        let msg = e.user_message();
        assert!(msg.contains("第 1 项"), "{msg}");
        assert!(msg.contains("postgres"), "{msg}");
        assert!(!msg.contains("secret"), "{msg}");
    }

    #[test]
    fn corrupt_entries_report_entry_index() {
        // 非数组
        let e = parse_datasources_text(r#"{"id":"x"}"#).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("数组"), "{}", e.user_message());

        // 条目不是对象
        let e = parse_datasources_text(r#"[{"id":"a","name":"A","host":"h","user":"u"}, "oops"]"#).unwrap_err();
        assert!(e.user_message().contains("第 1 项"), "{}", e.user_message());

        // 缺 id / 缺 name
        let e = parse_datasources_text(r#"[{"name":"A","host":"h","user":"u"},{"id":"b","host":"h","user":"u"}]"#).unwrap_err();
        assert!(e.user_message().contains("第 0 项") && e.user_message().contains("id"), "{}", e.user_message());
        let e = parse_datasources_text(r#"[{"id":"b","host":"h","user":"u"}]"#).unwrap_err();
        assert!(e.user_message().contains("第 0 项") && e.user_message().contains("name"), "{}", e.user_message());

        // options 非对象
        for bad in [json!([1, 2]), json!("secret"), json!(42)] {
            let text = serde_json::to_string(&json!([
                {"id":"ok","name":"ok","host":"h","user":"u"},
                {"id":"bad","name":"bad","kind":"mysql","options":bad}
            ]))
            .unwrap();
            let e = parse_datasources_text(&text).unwrap_err();
            assert!(matches!(e, AppError::InvalidInput(_)));
            let msg = e.user_message();
            assert!(msg.contains("第 1 项") && msg.contains("options"), "{msg}");
            assert!(!msg.contains("secret"), "{msg}");
        }

        // 字段类型错误
        let e = parse_datasources_text(r#"[{"id":"a","name":"A","host":"h","port":"abc","user":"u"}]"#).unwrap_err();
        assert!(e.user_message().contains("第 0 项"), "{}", e.user_message());
        assert!(!e.user_message().contains("abc"), "{}", e.user_message());
    }

    #[test]
    fn invalid_json_syntax_stays_driver_error() {
        let e = parse_datasources_text("[{").unwrap_err();
        assert!(matches!(e, AppError::Driver(_)));
    }

    #[test]
    fn save_accepts_v2_and_legacy_flat_then_writes_v2() {
        let list = vec![
            json!({"id":"ds-1","name":"本地","host":"127.0.0.1","user":"root","password":"pw","default_db":"shop"}),
            json!({"id":"ds-2","name":"v2","kind":"mysql","options":{"host":"h","user":"u","password":"p","defaultDb":"d"}}),
        ];
        let normalized = validate_for_save(list.clone()).unwrap();
        assert_eq!(normalized[0].kind, "mysql");
        assert_eq!(
            normalized[0].options,
            json!({"host":"127.0.0.1","port":3306,"user":"root","password":"pw","defaultDb":"shop"})
        );
        assert_eq!(
            normalized[1].options,
            json!({"host":"h","port":3306,"user":"u","password":"p","defaultDb":"d"})
        );

        let p = temp_path("save");
        save_path(&p, list).unwrap();
        let loaded = read_path(&p).unwrap();
        assert_eq!(loaded, normalized);
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(raw.contains(r#""kind": "mysql""#), "{raw}");
        assert!(raw.contains(r#""options""#), "{raw}");
        assert!(!raw.contains(r#""default_db""#), "{raw}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn save_is_strict_unknown_kind_and_bad_options_never_write_disk() {
        let p = temp_path("strict");
        let original = r#"[{"id":"pg","name":"PG","kind":"postgres","options":{"host":"ph"}}]"#;
        std::fs::write(&p, original).unwrap();
        // 宽容读：未知 kind 原样返回
        let loaded = read_path(&p).unwrap();
        assert_eq!(loaded[0].kind, "postgres");
        assert_eq!(loaded[0].options, json!({"host":"ph"}));

        // 严格写：未知 kind 被拒，且原文件字节不变
        let e = save_path(&p, vec![json!({"id":"pg","name":"PG","kind":"postgres","options":{"host":"ph"}})]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("第 0 项") && e.user_message().contains("postgres"), "{}", e.user_message());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), original);

        // 非法 options（缺必填/端口非法/未知键）被拒，不泄露密码、不落盘
        for bad in [
            json!({"host":"h","password":"s3cret"}),
            json!({"host":"h","user":"u","password":"s3cret","port":70000}),
            json!({"host":"h","user":"u","password":"s3cret","oops":"s3cret"}),
        ] {
            let e = save_path(&p, vec![json!({"id":"bad","name":"bad","kind":"mysql","options":bad})]).unwrap_err();
            assert!(matches!(e, AppError::InvalidInput(_)));
            let msg = e.user_message();
            assert!(msg.contains("第 0 项") && msg.contains("bad"), "{msg}");
            assert!(!msg.contains("s3cret"), "password leaked: {msg}");
            assert_eq!(std::fs::read_to_string(&p).unwrap(), original);
        }

        // 非 mysql + 平铺字段（即使带 kind 也不猜测）被拒且不落盘
        let e = save_path(&p, vec![json!({"id":"x","name":"X","kind":"postgres","host":"h","password":"s3cret","user":"u"})]).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(!e.user_message().contains("s3cret"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), original);
        let _ = std::fs::remove_file(&p);
    }

}
