use serde::{Deserialize, Serialize};
use sqlx::mysql::MySqlPool;
use sqlx::Column;
use sqlx::Executor;
use sqlx::Row;
use sqlx::TypeInfo;
use std::collections::{HashMap, HashSet};

use crate::db::{esc_id, pool_of_single};
use crate::query::{bigint_strings, cell_json, StmtCol, ROW_CAP};

/* ============ 表数据编辑（table_meta / table_rows / table_apply_edits） ============ */

#[derive(Serialize)]
pub(crate) struct TableColumnMeta {
    pub(crate) name: String,
    pub(crate) ty: String,
    pub(crate) nullable: bool,
    #[serde(rename = "default")]
    pub(crate) default_value: Option<String>,
    pub(crate) extra: String,
    pub(crate) pk: bool,
    pub(crate) auto: bool,
    pub(crate) generated: bool,
    pub(crate) binary: bool,
}

/// 按 Type 的基础类型（'(' 之前，忽略大小写）判断二进制类列；enum/set/json/char/varchar/text 等不算
fn is_binary_type(ty: &str) -> bool {
    binary_display_expr("", ty).is_some()
}

/// 二进制类列的只读展示表达式（按 Type 基础类型，'(' 之前忽略大小写）；非二进制列返回 None。
/// NULL 经 CONCAT/HEX/BIN/ST_AsText 自然保持 NULL；仅用于 SELECT 展示，WHERE/ORDER BY 仍用原列。
pub(crate) fn binary_display_expr(col: &str, ty: &str) -> Option<String> {
    let c = esc_id(col);
    let base = ty
        .split('(')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => {
            Some(format!("CONCAT('0x', HEX({}))", c))
        }
        "bit" => Some(format!("CONCAT('0b', BIN({}))", c)),
        "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
        | "multipolygon" | "geometrycollection" | "geomcollection" => {
            Some(format!("ST_AsText({})", c))
        }
        _ => None,
    }
}

#[derive(Serialize)]
pub(crate) struct TableMeta {
    pub(crate) columns: Vec<TableColumnMeta>,
    pub(crate) pk: Vec<String>,
    pub(crate) editable: bool,
    pub(crate) reason: String,
}

/// SHOW FULL COLUMNS + information_schema.TABLES：仅 BASE TABLE 且有主键时可编辑
pub(crate) async fn read_table_meta(
    pool: &MySqlPool,
    db: &str,
    table: &str,
) -> Result<TableMeta, String> {
    let table_type: Option<String> = sqlx::query_scalar(
        "SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(db)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    let table_type = match table_type {
        Some(t) => t,
        None => return Err(format!("表 {}.{} 不存在", esc_id(db), esc_id(table))),
    };
    let sql = format!("SHOW FULL COLUMNS FROM {}.{}", esc_id(db), esc_id(table));
    let rows = sqlx::query(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;
    let mut columns = Vec::with_capacity(rows.len());
    let mut pk = Vec::new();
    for r in rows.iter() {
        let name: String = r.try_get("Field").map_err(|e| e.to_string())?;
        let ty: String = r.try_get("Type").map_err(|e| e.to_string())?;
        let extra: String = r
            .try_get::<Option<String>, _>("Extra")
            .map(|o| o.unwrap_or_default())
            .unwrap_or_default();
        let default_value: Option<String> = r
            .try_get::<Option<String>, _>("Default")
            .map_err(|e| e.to_string())?;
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

#[tauri::command]
pub(crate) async fn table_meta(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
) -> Result<TableMeta, String> {
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result = read_table_meta(&pool, &db, &table).await;
    pool.close().await;
    result
}

#[derive(Serialize)]
pub(crate) struct TableRows {
    columns: Vec<StmtCol>,
    rows: Vec<Vec<serde_json::Value>>,
    total: u64,
    limit: u32,
    offset: u32,
}

/// 引号感知的顶层分号检测：单引号/双引号/反引号内部（含 ''/""/`` 双写转义）的 `;` 放行；
/// 不把反斜杠当转义（避免与 NO_BACKSLASH_ESCAPES 误判）；prepared 单语句协议是最终安全兜底
pub(crate) fn has_top_level_semicolon(s: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match quote {
            Some(q) if c == q => {
                if it.peek() == Some(&q) {
                    it.next();
                } else {
                    quote = None;
                }
            }
            Some(_) => {}
            None => match c {
                '\'' | '"' | '`' => quote = Some(c),
                ';' => return true,
                _ => {}
            },
        }
    }
    false
}

/// where_expr / order_expr 是用户原始 SQL 片段（DataGrip 风格），空/纯空白忽略；limit 钳制 1..=ROW_CAP。
/// 数据查询走 prepared 单语句（拒绝多语句）；显式列出 SHOW FULL COLUMNS 的全部列（含 INVISIBLE）；
/// 无 order_expr 且有主键时默认按主键 ASC 排序；count 与数据在同一只读事务中读取。
#[tauri::command]
pub(crate) async fn table_rows(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    where_expr: Option<String>,
    order_expr: Option<String>,
    limit: u32,
    offset: u32,
) -> Result<TableRows, String> {
    let lim = limit.clamp(1, ROW_CAP as u32);
    let where_frag = where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let order_frag = order_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon)
        || order_frag.is_some_and(has_top_level_semicolon)
    {
        return Err("WHERE/ORDER BY 不能包含分号或多条语句".to_string());
    }
    let from = format!("{}.{}", esc_id(&db), esc_id(&table));
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result: Result<TableRows, String> = async {
        let meta = read_table_meta(&pool, &db, &table).await?;
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag
            .map(|w| format!(" WHERE (\n{}\n)", w))
            .unwrap_or_default();
        let order_sql = if let Some(o) = order_frag {
            format!(" ORDER BY {}", o)
        } else if !meta.pk.is_empty() {
            // 分页顺序稳定：无 order_expr 时默认按主键 ASC 排序
            format!(
                " ORDER BY {}",
                meta.pk
                    .iter()
                    .map(|c| format!("{} ASC", esc_id(c)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        };
        // 二进制类列只读展示：HEX/BIN/ST_AsText 表达式保留原列名 alias，其余列原样；WHERE/ORDER BY/COUNT 不受影响
        let col_list = meta
            .columns
            .iter()
            .map(|c| match binary_display_expr(&c.name, &c.ty) {
                Some(expr) => format!("{} AS {}", expr, esc_id(&c.name)),
                None => esc_id(&c.name),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
        // LIMIT 独立成行：order_expr 以 -- / # 行注释结尾时不会吞掉 LIMIT
        let data_sql = format!(
            "SELECT {} FROM {}{}{}\nLIMIT {} OFFSET {}",
            col_list, from, where_sql, order_sql, lim, offset
        );
        // 单连接池上开启只读事务：COUNT 与数据 SELECT 看到同一个快照
        let mut tx = pool
            .begin_with("START TRANSACTION READ ONLY")
            .await
            .map_err(|e| e.to_string())?;
        let run: Result<TableRows, String> = async {
            let row = sqlx::query(&count_sql)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            let total = row
                .try_get::<i64, _>(0)
                .map(|v| v as u64)
                .or_else(|_| row.try_get::<u64, _>(0))
                .map_err(|e| e.to_string())?;
            // prepared 单语句协议：天然拒绝分号后的第二条语句（raw_sql 带 CLIENT_MULTI_STATEMENTS，禁用）
            let fetched = sqlx::query(&data_sql)
                .fetch_all(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            let mut cols: Vec<StmtCol> = Vec::new();
            if let Some(first) = fetched.first() {
                cols = first
                    .columns()
                    .iter()
                    .map(|c| StmtCol {
                        name: c.name().to_string(),
                        ty: c.type_info().name().to_string(),
                    })
                    .collect();
            } else if let Ok(desc) = (&mut *tx).describe(&data_sql).await {
                // 0 行结果拿不到首行元数据 → 同 exec_stmt 用 COM_STMT_PREPARE 探测列定义
                cols = desc
                    .columns()
                    .iter()
                    .map(|c| StmtCol {
                        name: c.name().to_string(),
                        ty: c.type_info().name().to_string(),
                    })
                    .collect();
            }
            let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
            if !cols.is_empty() {
                for r in fetched.iter() {
                    if rows.len() >= ROW_CAP {
                        break;
                    }
                    rows.push(
                        (0..cols.len())
                            .map(|i| cell_json(r, i, &cols[i].ty))
                            .collect(),
                    );
                }
            }
            // B1：BIGINT / BIGINT UNSIGNED 超出 JS Number 安全范围（2^53-1），只在 table_rows 结果转十进制字符串；NULL 保持 null
            bigint_strings(&cols, &mut rows);
            Ok(TableRows {
                columns: cols,
                rows,
                total,
                limit: lim,
                offset,
            })
        }
        .await;
        match run {
            Ok(r) => {
                tx.commit()
                    .await
                    .map_err(|e| format!("提交只读事务失败：{}", e))?;
                Ok(r)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }
    .await;
    pool.close().await;
    result
}

#[derive(Serialize)]
pub(crate) struct TableValues {
    values: Vec<Option<String>>,
    truncated: bool,
}

/// 列头按值筛选：返回该列 DISTINCT 值（JSON string 或 null；数字统一转十进制字符串，避免 JS 丢 BIGINT）。
/// where_expr 沿用 table_rows 的原始 SQL 片段约定；limit 钳制 1..=200，多取 1 条判断 truncated。
#[tauri::command]
pub(crate) async fn table_values(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    column: String,
    where_expr: Option<String>,
    limit: u32,
) -> Result<TableValues, String> {
    let lim = limit.clamp(1, 200);
    let where_frag = where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result: Result<TableValues, String> = async {
        let meta = read_table_meta(&pool, &db, &table).await?;
        let col = meta
            .columns
            .iter()
            .find(|c| c.name == column)
            .ok_or_else(|| format!("列 {} 不存在", esc_id(&column)))?;
        if col.binary {
            return Err("二进制列不支持按值筛选".to_string());
        }
        if where_frag.is_some_and(has_top_level_semicolon) {
            return Err("WHERE 不能包含分号或多条语句".to_string());
        }
        // 多行包裹：where_expr 以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 ORDER BY/LIMIT
        let where_sql = where_frag
            .map(|w| format!(" WHERE (\n{}\n)", w))
            .unwrap_or_default();
        // 统一 CAST 成字符串再 DISTINCT/ORDER BY（别名 val）：BIGINT/日期/YEAR/BOOLEAN 等不丢不错，NULL 仍为 NULL；
        // WHERE 仍用原列。prepared 单语句：CAST 不被该列类型支持时数据库错误原样返回。
        // COLLATE utf8mb4_bin：按二进制排序规则去重/排序，避免连接默认 ci 排序规则把仅大小写/重音不同的值合并
        let cast_expr = format!("CAST({} AS CHAR) COLLATE utf8mb4_bin", esc_id(&column));
        let sql = format!(
            "SELECT DISTINCT {} AS val FROM {}.{}{} ORDER BY val ASC LIMIT {}",
            cast_expr,
            esc_id(&db),
            esc_id(&table),
            where_sql,
            lim + 1
        );
        let fetched = sqlx::query(&sql)
            .fetch_all(&pool)
            .await
            .map_err(|e| e.to_string())?;
        let mut values = Vec::with_capacity(fetched.len().min(lim as usize));
        for r in fetched.iter() {
            if values.len() >= lim as usize {
                break;
            }
            // CAST AS CHAR 结果：NULL→None，其余按字符串原样取出。
            // MySQL 5.7 对 CAST(... AS CHAR) COLLATE utf8mb4_bin 返回 VARBINARY：先按 String 解，失败按字节解再转 UTF-8；
            // 两种解码都失败时返回解码错误，不吞成 NULL。
            match r.try_get::<Option<String>, _>(0) {
                Ok(v) => values.push(v),
                Err(_) => match r.try_get::<Option<Vec<u8>>, _>(0) {
                    Ok(v) => values.push(v.map(|b| String::from_utf8_lossy(&b).into_owned())),
                    Err(e) => return Err(e.to_string()),
                },
            }
        }
        Ok(TableValues {
            values,
            truncated: fetched.len() > lim as usize,
        })
    }
    .await;
    pool.close().await;
    result
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CellVal {
    col: String,
    val: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowUpdate {
    #[serde(default)]
    pk: Vec<CellVal>,
    #[serde(default)]
    set: Vec<CellVal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowDelete {
    #[serde(default)]
    pk: Vec<CellVal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RowInsert {
    #[serde(default)]
    values: Vec<CellVal>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TableEdits {
    #[serde(default)]
    updates: Vec<RowUpdate>,
    #[serde(default)]
    deletes: Vec<RowDelete>,
    #[serde(default)]
    inserts: Vec<RowInsert>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditResult {
    updated: u64,
    deleted: u64,
    inserted: u64,
}

/// 校验 pk 恰好覆盖全部主键列（顺序不限、不重不漏），返回 列名→绑定值
fn pk_bindings(
    label: &str,
    pk: &[CellVal],
    cols: &HashMap<&str, &TableColumnMeta>,
    pk_cols: &[String],
) -> Result<HashMap<String, Option<String>>, String> {
    let pk_set: HashSet<&str> = pk_cols.iter().map(|s| s.as_str()).collect();
    let mut map: HashMap<String, Option<String>> = HashMap::new();
    for c in pk {
        if !cols.contains_key(c.col.as_str()) {
            return Err(format!("{}失败：列 {} 不存在", label, esc_id(&c.col)));
        }
        if !pk_set.contains(c.col.as_str()) {
            return Err(format!(
                "{}失败：{} 不是主键列，主键必须恰好包含全部主键列（{}）",
                label,
                esc_id(&c.col),
                pk_cols.join(", ")
            ));
        }
        if map.insert(c.col.clone(), c.val.clone()).is_some() {
            return Err(format!("{}失败：主键列 {} 重复", label, esc_id(&c.col)));
        }
    }
    if map.len() != pk_cols.len() {
        let missing: Vec<&str> = pk_cols
            .iter()
            .filter(|c| !map.contains_key(c.as_str()))
            .map(|c| c.as_str())
            .collect();
        return Err(format!(
            "{}失败：主键缺少列（{}），主键必须恰好包含全部主键列",
            label,
            missing.join(", ")
        ));
    }
    Ok(map)
}

/// 整批编辑在单个 MySQL 事务中按 deletes → updates → inserts 执行；任一失败整体回滚
#[tauri::command]
pub(crate) async fn table_apply_edits(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    edits: TableEdits,
) -> Result<EditResult, String> {
    let pool = pool_of_single(&host, port, &user, &password, Some(&db)).await?;
    let result: Result<EditResult, String> = async {
        let meta = read_table_meta(&pool, &db, &table).await?;
        if !meta.editable {
            return Err(if meta.reason.is_empty() {
                "表只读".to_string()
            } else {
                meta.reason.clone()
            });
        }
        let cols: HashMap<&str, &TableColumnMeta> =
            meta.columns.iter().map(|c| (c.name.as_str(), c)).collect();
        let full = format!("{}.{}", esc_id(&db), esc_id(&table));
        let pk_where = meta
            .pk
            .iter()
            .map(|c| format!("{} = ?", esc_id(c)))
            .collect::<Vec<_>>()
            .join(" AND ");
        let mut tx = pool
            .begin()
            .await
            .map_err(|e| format!("开启事务失败：{}", e))?;
        let run: Result<EditResult, String> = async {
            let (mut updated, mut deleted, mut inserted) = (0u64, 0u64, 0u64);
            for (i, d) in edits.deletes.iter().enumerate() {
                let label = format!("第 {} 条删除", i + 1);
                let vals = pk_bindings(&label, &d.pk, &cols, &meta.pk)?;
                let sql = format!("DELETE FROM {} WHERE {}", full, pk_where);
                let mut q = sqlx::query(&sql);
                for c in &meta.pk {
                    q = q.bind(vals[c.as_str()].clone());
                }
                let res = q
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("{}失败：{}", label, e))?;
                if res.rows_affected() != 1 {
                    return Err(format!(
                        "{}失败：应删除 1 行，实际影响 {} 行（可能已被修改或删除）",
                        label,
                        res.rows_affected()
                    ));
                }
                deleted += 1;
            }
            for (i, u) in edits.updates.iter().enumerate() {
                let label = format!("第 {} 条更新", i + 1);
                if u.set.is_empty() {
                    return Err(format!("{}失败：没有要修改的列", label));
                }
                for c in &u.set {
                    let m = cols
                        .get(c.col.as_str())
                        .ok_or_else(|| format!("{}失败：列 {} 不存在", label, esc_id(&c.col)))?;
                    if m.generated {
                        return Err(format!(
                            "{}失败：列 {} 是生成列，不能写入",
                            label,
                            esc_id(&c.col)
                        ));
                    }
                    if m.binary {
                        return Err(format!(
                            "{}失败：列 {} 为二进制类型，不能写入",
                            label,
                            esc_id(&c.col)
                        ));
                    }
                }
                let vals = pk_bindings(&label, &u.pk, &cols, &meta.pk)?;
                // 先锁定并确认目标行存在（原主键值定位）
                let find_sql = format!("SELECT 1 FROM {} WHERE {} FOR UPDATE", full, pk_where);
                let mut q = sqlx::query(&find_sql);
                for c in &meta.pk {
                    q = q.bind(vals[c.as_str()].clone());
                }
                let found = q
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| format!("{}失败：{}", label, e))?;
                if found.is_none() {
                    return Err(format!("{}要定位的行不存在（可能已被修改或删除）", label));
                }
                let set_sql = u
                    .set
                    .iter()
                    .map(|c| format!("{} = ?", esc_id(&c.col)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!("UPDATE {} SET {} WHERE {}", full, set_sql, pk_where);
                let mut q = sqlx::query(&sql);
                for c in &u.set {
                    q = q.bind(c.val.clone());
                }
                for c in &meta.pk {
                    q = q.bind(vals[c.as_str()].clone());
                }
                q.execute(&mut *tx)
                    .await
                    .map_err(|e| format!("{}失败：{}", label, e))?;
                // MySQL 对“值未变化”的行报 rows_affected=0，但行已锁定存在，不算错；按成功更新 1 行计数
                updated += 1;
            }
            for (i, ins) in edits.inserts.iter().enumerate() {
                let label = format!("第 {} 条新增", i + 1);
                for c in &ins.values {
                    let m = cols
                        .get(c.col.as_str())
                        .ok_or_else(|| format!("{}失败：列 {} 不存在", label, esc_id(&c.col)))?;
                    if m.generated {
                        return Err(format!(
                            "{}失败：列 {} 是生成列，不能写入",
                            label,
                            esc_id(&c.col)
                        ));
                    }
                    if m.binary {
                        return Err(format!(
                            "{}失败：列 {} 为二进制类型，不能写入",
                            label,
                            esc_id(&c.col)
                        ));
                    }
                }
                let sql = if ins.values.is_empty() {
                    format!("INSERT INTO {} () VALUES ()", full)
                } else {
                    let cs = ins
                        .values
                        .iter()
                        .map(|c| esc_id(&c.col))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let ph = vec!["?"; ins.values.len()].join(", ");
                    format!("INSERT INTO {} ({}) VALUES ({})", full, cs, ph)
                };
                let mut q = sqlx::query(&sql);
                for c in &ins.values {
                    q = q.bind(c.val.clone());
                }
                let res = q
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("{}失败：{}", label, e))?;
                if res.rows_affected() != 1 {
                    return Err(format!(
                        "{}失败：应新增 1 行，实际影响 {} 行",
                        label,
                        res.rows_affected()
                    ));
                }
                inserted += 1;
            }
            Ok(EditResult {
                updated,
                deleted,
                inserted,
            })
        }
        .await;
        match run {
            Ok(r) => {
                tx.commit()
                    .await
                    .map_err(|e| format!("提交事务失败：{}", e))?;
                Ok(r)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }
    .await;
    pool.close().await;
    result
}
