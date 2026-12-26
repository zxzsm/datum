use std::path::PathBuf;

use crate::dto::Datasource;
use crate::error::AppError;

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

pub(crate) async fn load_datasources() -> Result<Vec<Datasource>, AppError> {
    let p = config_path();
    if !p.exists() {
        return Ok(vec![]);
    }
    let s = std::fs::read_to_string(&p).map_err(|e| AppError::driver(e.to_string()))?;
    if s.trim().is_empty() {
        return Ok(vec![]);
    }
    serde_json::from_str(&s).map_err(|e| AppError::driver(e.to_string()))
}

pub(crate) async fn save_datasources(list: Vec<Datasource>) -> Result<(), AppError> {
    let s = serde_json::to_string_pretty(&list).map_err(|e| AppError::driver(e.to_string()))?;
    std::fs::write(config_path(), s).map_err(|e| AppError::driver(e.to_string()))
}
