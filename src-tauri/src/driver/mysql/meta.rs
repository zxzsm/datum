use sqlx::mysql::MySqlPool;
use sqlx::Row;

use crate::dto::{ColumnInfo, TableColumnMeta, TableMeta};
use crate::error::AppError;
use super::codec::{is_binary_type, value_kind};
use super::sql::{esc_id, ColDef};

pub(crate) async fn table_type(
    pool: &MySqlPool,
    db: &str,
    table: &str,
) -> Result<Option<String>, AppError> {
    sqlx::query_scalar(
        "SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(db)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))
}

/// MySQL 系统库由驱动剔除（命名空间列表只返回用户库；与旧前端树的过滤口径一致）
fn is_system_db(name: &str) -> bool {
    ["information_schema", "mysql", "performance_schema", "sys"]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

pub(crate) async fn list_databases(pool: &MySqlPool) -> Result<Vec<String>, AppError> {
    let rows: Vec<(String,)> = sqlx::query_as("SHOW DATABASES")
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|r| r.0)
        .filter(|name| !is_system_db(name))
        .collect())
}

pub(crate) async fn list_tables(pool: &MySqlPool, db: &str) -> Result<Vec<String>, AppError> {
    let sql = format!("SHOW TABLES FROM {}", esc_id(db));
    let rows: Vec<(String,)> = sqlx::query_as(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

pub(crate) async fn list_columns(
    pool: &MySqlPool,
    db: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>, AppError> {
    let sql = format!("SHOW COLUMNS FROM {}.{}", esc_id(db), esc_id(table));
    let rows = sqlx::query(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    Ok(rows
        .iter()
        .map(|r| ColumnInfo {
            name: r.try_get::<String, _>("Field").unwrap_or_default(),
            ty: r.try_get::<String, _>("Type").unwrap_or_default(),
            pk: r
                .try_get::<Option<String>, _>("Key")
                .ok()
                .flatten()
                .as_deref()
                == Some("PRI"),
            uq: r
                .try_get::<Option<String>, _>("Key")
                .ok()
                .flatten()
                .as_deref()
                == Some("UNI"),
        })
        .collect())
}

/// 返回原生建表/建视图 DDL 文本（SHOW CREATE TABLE 的第二列；视图返回 Create View 列）。只出不进，不执行。
pub(crate) async fn table_ddl(pool: &MySqlPool, db: &str, table: &str) -> Result<String, AppError> {
    let sql = format!("SHOW CREATE TABLE {}.{}", esc_id(db), esc_id(table));
    // SHOW CREATE TABLE/VIEW 在 MySQL 5.7 预处理协议下不可用（ER_UNSUPPORTED_PS），走文本协议；输入已引用/校验
    let rows = sqlx::raw_sql(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    let row = rows
        .first()
        .ok_or_else(|| AppError::driver("SHOW CREATE 返回空结果"))?;
    row.try_get::<String, _>(1)
        .map_err(|e| AppError::driver(e.to_string()))
}

/// SHOW FULL COLUMNS + information_schema.TABLES：仅 BASE TABLE 且有主键时可编辑
pub(crate) async fn read_table_meta(
    pool: &MySqlPool,
    db: &str,
    table: &str,
) -> Result<TableMeta, AppError> {
    let table_type = table_type(pool, db, table).await?;
    let table_type = match table_type {
        Some(t) => t,
        None => {
            return Err(AppError::invalid(format!(
                "表 {}.{} 不存在",
                esc_id(db),
                esc_id(table)
            )))
        }
    };
    let sql = format!("SHOW FULL COLUMNS FROM {}.{}", esc_id(db), esc_id(table));
    let rows = sqlx::query(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    let mut columns = Vec::with_capacity(rows.len());
    let mut pk = Vec::new();
    for r in rows.iter() {
        let name: String = r.try_get("Field").map_err(|e| AppError::driver(e.to_string()))?;
        let ty: String = r.try_get("Type").map_err(|e| AppError::driver(e.to_string()))?;
        let extra: String = r
            .try_get::<Option<String>, _>("Extra")
            .map(|o| o.unwrap_or_default())
            .unwrap_or_default();
        let default_value: Option<String> = r
            .try_get::<Option<String>, _>("Default")
            .map_err(|e| AppError::driver(e.to_string()))?;
        let is_pk = r
            .try_get::<Option<String>, _>("Key")
            .ok()
            .flatten()
            .as_deref()
            == Some("PRI");
        let nullable = r
            .try_get::<Option<String>, _>("Null")
            .ok()
            .flatten()
            .as_deref()
            == Some("YES");
        let up = extra.to_ascii_uppercase();
        // 只认 VIRTUAL/STORED GENERATED；DEFAULT_GENERATED（如 CURRENT_TIMESTAMP）仍可编辑
        let generated = up.contains("VIRTUAL GENERATED") || up.contains("STORED GENERATED");
        let auto = up.contains("AUTO_INCREMENT");
        let binary = is_binary_type(&ty);
        if is_pk {
            pk.push(name.clone());
        }
        columns.push(TableColumnMeta {
            name,
            kind: value_kind(&ty),
            ty,
            nullable,
            default_value,
            extra,
            pk: is_pk,
            auto,
            generated,
            binary,
        });
    }
    let is_base = table_type.eq_ignore_ascii_case("BASE TABLE");
    let binary_pk = columns.iter().any(|c| c.pk && c.binary);
    let editable = is_base && !pk.is_empty() && !binary_pk;
    let reason = if editable {
        String::new()
    } else if !is_base {
        if table_type.to_ascii_uppercase().contains("VIEW") {
            "视图只读".to_string()
        } else {
            format!("{} 只读", table_type)
        }
    } else if binary_pk {
        "主键为二进制类型，只读".to_string()
    } else {
        "无主键，只读".to_string()
    };
    Ok(TableMeta {
        columns,
        pk,
        editable,
        reason,
    })
}

/// information_schema.COLUMNS 读取完整列定义（按原始顺序；仅读取，不修改）
pub(crate) async fn read_col_defs(
    pool: &MySqlPool,
    db: &str,
    table: &str,
) -> Result<Vec<ColDef>, AppError> {
    let rows = sqlx::query(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT, CHARACTER_SET_NAME, COLLATION_NAME, GENERATION_EXPRESSION \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(db)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        let opt = |name: &str| -> Result<Option<String>, AppError> {
            r.try_get::<Option<String>, _>(name)
                .map_err(|e| AppError::driver(format!("读取列定义失败（{}）：{}", name, e)))
        };
        let name = opt("COLUMN_NAME")?
            .ok_or_else(|| AppError::driver("读取列定义失败：COLUMN_NAME 为空"))?;
        out.push(ColDef {
            name,
            column_type: opt("COLUMN_TYPE")?.unwrap_or_default(),
            nullable: opt("IS_NULLABLE")?.as_deref() == Some("YES"),
            default: opt("COLUMN_DEFAULT")?,
            extra: opt("EXTRA")?.unwrap_or_default(),
            comment: opt("COLUMN_COMMENT")?.unwrap_or_default(),
            charset: opt("CHARACTER_SET_NAME")?,
            collation: opt("COLLATION_NAME")?,
            generation_expression: opt("GENERATION_EXPRESSION")?.unwrap_or_default(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_databases_are_filtered_case_insensitively() {
        for name in ["information_schema", "mysql", "performance_schema", "sys", "MYSQL", "Sys"] {
            assert!(is_system_db(name), "{name}");
        }
        for name in ["shop", "mysql_app", "sys_log", "information_schema_copy", ""] {
            assert!(!is_system_db(name), "{name}");
        }
    }
}
