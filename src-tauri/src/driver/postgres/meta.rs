use sqlx::postgres::{PgPool, PgRow};
use sqlx::Row;

use crate::dto::{ColumnInfo, TableColumnMeta, TableMeta, ValueKind};
use crate::error::AppError;
use super::codec;
use super::sql::{esc_id, normalize_pg_default};

/// PostgreSQL 列元数据（内部形态，含解码/投影/ALTER 所需的基础类型名）
#[derive(Clone)]
pub(crate) struct PgCol {
    pub(crate) name: String,
    /// pg_catalog.format_type 展示串（如 `integer`、`character varying(20)`）
    pub(crate) ty: String,
    /// 基础类型 typname（域取基类型；数组为 `_xxx`）
    pub(crate) typname: String,
    /// 列自身的 typname（域/枚举为自定义类型名，决定投影是否可直接走二进制解码）
    pub(crate) src_typname: String,
    pub(crate) kind: ValueKind,
    pub(crate) nullable: bool,
    /// 字面值语义的归一默认值（table_meta.default 与 alter.modify.default 可往返）
    pub(crate) default_value: Option<String>,
    pub(crate) extra: String,
    pub(crate) pk: bool,
    pub(crate) auto: bool,
    pub(crate) generated: bool,
    pub(crate) binary: bool,
}

/// 表/视图的完整元数据与可编辑性判定
#[derive(Clone)]
pub(crate) struct PgTableInfo {
    pub(crate) relkind: String,
    pub(crate) columns: Vec<PgCol>,
    pub(crate) pk: Vec<String>,
    pub(crate) editable: bool,
    pub(crate) reason: String,
}

impl PgTableInfo {
    pub(crate) fn is_view(&self) -> bool {
        matches!(self.relkind.as_str(), "v" | "m")
    }

    pub(crate) fn to_meta(&self) -> TableMeta {
        TableMeta {
            columns: self
                .columns
                .iter()
                .map(|c| TableColumnMeta {
                    name: c.name.clone(),
                    ty: c.ty.clone(),
                    kind: c.kind,
                    nullable: c.nullable,
                    default_value: c.default_value.clone(),
                    extra: c.extra.clone(),
                    pk: c.pk,
                    auto: c.auto,
                    generated: c.generated,
                    binary: c.binary,
                })
                .collect(),
            pk: self.pk.clone(),
            editable: self.editable,
            reason: self.reason.clone(),
        }
    }
}

/// 当前库非系统 schema：排除 pg_ 前缀（pg_catalog/pg_toast/pg_temp_*/pg_toast_temp_* 等）与 information_schema
pub(crate) async fn list_namespaces(pool: &PgPool) -> Result<Vec<String>, AppError> {
    sqlx::query_scalar(
        "SELECT nspname::text FROM pg_catalog.pg_namespace WHERE left(nspname, 3) <> 'pg_' AND nspname <> 'information_schema' ORDER BY nspname",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))
}

/// 当前 schema 下的表/分区表/视图/物化视图/外部表（按名称排序）
pub(crate) async fn list_tables(pool: &PgPool, ns: &str) -> Result<Vec<String>, AppError> {
    sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind IN ('r','p','v','m','f') ORDER BY c.relname",
    )
    .bind(ns)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))
}

/// 列清单（树节点用）：name/ty/pk/uq；uq 仅单列唯一索引/约束
pub(crate) async fn list_columns(
    pool: &PgPool,
    ns: &str,
    table: &str,
) -> Result<Vec<ColumnInfo>, AppError> {
    let rows = sqlx::query(
        "SELECT a.attname::text AS name, \
                pg_catalog.format_type(a.atttypid, a.atttypmod) AS ty, \
                EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY(i.indkey)) AS pk, \
                EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = c.oid AND i.indisunique AND NOT i.indisprimary AND i.indnkeyatts = 1 AND a.attnum = ANY(i.indkey)) AS uq \
         FROM pg_catalog.pg_attribute a \
         JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
           AND c.relkind IN ('r','p','v','m','f') \
         ORDER BY a.attnum",
    )
    .bind(ns)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        out.push(ColumnInfo {
            name: r.try_get::<String, _>("name").map_err(|e| AppError::driver(e.to_string()))?,
            ty: r.try_get::<String, _>("ty").map_err(|e| AppError::driver(e.to_string()))?,
            pk: r.try_get::<bool, _>("pk").map_err(|e| AppError::driver(e.to_string()))?,
            uq: r.try_get::<bool, _>("uq").map_err(|e| AppError::driver(e.to_string()))?,
        });
    }
    Ok(out)
}

fn col_kind(base_typname: &str, typtype: &str, typcategory: &str) -> ValueKind {
    let kind = codec::value_kind(base_typname);
    if kind == ValueKind::Other && (typtype == "e" || typcategory == "S") {
        ValueKind::Text
    } else {
        kind
    }
}

fn row_to_col(r: &PgRow) -> Result<PgCol, AppError> {
    let err = |e: sqlx::Error| AppError::driver(e.to_string());
    let name: String = r.try_get("name").map_err(err)?;
    let ty: String = r.try_get("ty").map_err(err)?;
    let typname: String = r.try_get("typname").map_err(err)?;
    let src_typname: String = r.try_get("src_typname").map_err(err)?;
    let typtype: String = r.try_get("typtype").map_err(err)?;
    let typcategory: String = r.try_get("typcategory").map_err(err)?;
    let notnull: bool = r.try_get("notnull").map_err(err)?;
    let default_expr: Option<String> = r.try_get("default_expr").map_err(err)?;
    let attidentity: String = r.try_get("attidentity").map_err(err)?;
    let attgenerated: String = r.try_get("attgenerated").map_err(err)?;
    let kind = col_kind(&typname, &typtype, &typcategory);
    let identity = attidentity == "a" || attidentity == "d";
    let nextval = !identity
        && default_expr
            .as_deref()
            .map(|s| s.trim_start().to_ascii_lowercase().starts_with("nextval("))
            .unwrap_or(false);
    let auto = identity || nextval;
    let generated = !attgenerated.is_empty();
    let binary = codec::is_binary_type(&typname);
    let default_value = if auto || generated {
        None
    } else {
        normalize_pg_default(default_expr.as_deref(), &ty)
    };
    let extra = if identity {
        "IDENTITY"
    } else if nextval {
        "SERIAL"
    } else if generated {
        "GENERATED"
    } else {
        ""
    };
    Ok(PgCol {
        name,
        ty,
        typname,
        src_typname,
        kind,
        nullable: !notnull,
        default_value,
        extra: extra.to_string(),
        pk: false,
        auto,
        generated,
        binary,
    })
}

/// 读取表/视图全部列（按 attnum 原始顺序；不修改任何定义）
pub(crate) async fn read_table_columns(
    pool: &PgPool,
    ns: &str,
    table: &str,
) -> Result<Vec<PgCol>, AppError> {
    let rows = sqlx::query(
        "SELECT a.attname::text AS name, \
                pg_catalog.format_type(a.atttypid, a.atttypmod) AS ty, \
                COALESCE(bt.typname, t.typname)::text AS typname, \
                t.typname::text AS src_typname, \
                COALESCE(bt.typtype, t.typtype)::text AS typtype, \
                COALESCE(bt.typcategory, t.typcategory)::text AS typcategory, \
                a.attnotnull AS notnull, \
                pg_catalog.pg_get_expr(d.adbin, d.adrelid) AS default_expr, \
                a.attidentity::text AS attidentity, \
                a.attgenerated::text AS attgenerated \
         FROM pg_catalog.pg_attribute a \
         JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_catalog.pg_type t ON t.oid = a.atttypid \
         LEFT JOIN pg_catalog.pg_type bt ON bt.oid = t.typbasetype \
         LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum",
    )
    .bind(ns)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))?;
    rows.iter().map(row_to_col).collect()
}

/// 读取表/视图元数据 + 主键 + 可编辑性（仅普通表 relkind='r' 且主键非空且主键非二进制才可编辑）
pub(crate) async fn read_table_info(
    pool: &PgPool,
    ns: &str,
    table: &str,
) -> Result<PgTableInfo, AppError> {
    let relkind: Option<String> = sqlx::query_scalar(
        "SELECT c.relkind::text FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r','p','v','m','f') LIMIT 1",
    )
    .bind(ns)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))?;
    let relkind = relkind.ok_or_else(|| {
        AppError::invalid(format!("表 {}.{} 不存在", esc_id(ns), esc_id(table)))
    })?;
    let mut columns = read_table_columns(pool, ns, table).await?;
    let pk: Vec<String> = sqlx::query_scalar(
        "SELECT a.attname::text \
         FROM pg_catalog.pg_class c \
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND i.indisprimary \
         CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
         JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum \
         WHERE n.nspname = $1 AND c.relname = $2 \
         ORDER BY k.ord",
    )
    .bind(ns)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(|e| AppError::driver(e.to_string()))?;
    for c in columns.iter_mut() {
        c.pk = pk.iter().any(|p| p == &c.name);
    }
    let is_base = relkind == "r";
    let binary_pk = columns.iter().any(|c| c.pk && c.binary);
    let editable = is_base && !pk.is_empty() && !binary_pk;
    let reason = if editable {
        String::new()
    } else if !is_base {
        match relkind.as_str() {
            "v" | "m" => "视图只读".to_string(),
            "p" => "分区表只读".to_string(),
            "f" => "外部表只读".to_string(),
            other => format!("{} 只读", other),
        }
    } else if binary_pk {
        "主键为二进制类型，只读".to_string()
    } else {
        "无主键，只读".to_string()
    };
    Ok(PgTableInfo {
        relkind,
        columns,
        pk,
        editable,
        reason,
    })
}

pub(crate) async fn read_table_meta(
    pool: &PgPool,
    ns: &str,
    table: &str,
) -> Result<TableMeta, AppError> {
    Ok(read_table_info(pool, ns, table).await?.to_meta())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_kind_handles_enums_strings_arrays_and_domains() {
        assert_eq!(col_kind("int4", "b", "N"), ValueKind::Num);
        assert_eq!(col_kind("bool", "b", "B"), ValueKind::Bool);
        assert_eq!(col_kind("bytea", "b", "U"), ValueKind::Binary);
        assert_eq!(col_kind("timestamptz", "b", "D"), ValueKind::Date);
        assert_eq!(col_kind("text", "b", "S"), ValueKind::Text);
        assert_eq!(col_kind("mood", "e", "E"), ValueKind::Text);
        assert_eq!(col_kind("_int4", "b", "A"), ValueKind::Other);
        assert_eq!(col_kind("citext", "b", "S"), ValueKind::Text);
        assert_eq!(col_kind("geometry", "b", "U"), ValueKind::Other);
    }

    #[test]
    fn table_info_view_and_editability_flags() {
        let col = |name: &str, pk: bool, binary: bool| PgCol {
            name: name.into(),
            ty: "text".into(),
            typname: "text".into(),
            src_typname: "text".into(),
            kind: ValueKind::Text,
            nullable: true,
            default_value: None,
            extra: String::new(),
            pk,
            auto: false,
            generated: false,
            binary,
        };
        let info = PgTableInfo {
            relkind: "v".into(),
            columns: vec![col("a", false, false)],
            pk: vec![],
            editable: false,
            reason: "视图只读".into(),
        };
        assert!(info.is_view());
        let meta = info.to_meta();
        assert!(!meta.editable);
        assert_eq!(meta.reason, "视图只读");
        assert_eq!(meta.columns.len(), 1);
        assert_eq!(meta.columns[0].kind, ValueKind::Text);
        let m = PgTableInfo { relkind: "m".into(), ..info.clone() };
        assert!(m.is_view());
        let t = PgTableInfo { relkind: "r".into(), ..info };
        assert!(!t.is_view());
    }
}
