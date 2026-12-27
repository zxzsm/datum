use std::collections::{HashMap, HashSet};

use sqlx::{Column, Executor, Row, TypeInfo};

use crate::dto::{
    ApplyEditsReq, CellVal, ColFilter, EditResult, SortSpec, StmtCol, TableColumnMeta, TableMeta,
    TableRows, TableRowsReq, TableValues, TableValuesReq,
};
use crate::error::AppError;
use super::codec::{bigint_strings, cell_json, stmt_col};
use super::conn::MySqlSession;
use super::meta::read_table_meta;
use super::sql::{esc_id, has_top_level_semicolon};

/// 有效 WHERE = 手写 whereExpr + 结构化列筛选（列间 AND；同列多值 OR；NULL 单独 IS NULL）。
/// 非 NULL 值全部用 ? 占位并按 SQL 出现顺序返回绑定参数；列名按 meta 白名单校验后引用。
pub(crate) fn build_where_clause(
    where_frag: Option<&str>,
    col_filters: &[ColFilter],
    meta: &TableMeta,
) -> Result<(String, Vec<String>), AppError> {
    let mut params: Vec<String> = Vec::new();
    let mut col_parts: Vec<String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for f in col_filters {
        if f.values.is_empty() {
            return Err(AppError::invalid(format!("列 {} 的筛选值不能为空", f.column)));
        }
        let col = meta
            .columns
            .iter()
            .find(|c| c.name == f.column)
            .ok_or_else(|| AppError::invalid(format!("列 {} 不存在", esc_id(&f.column))))?;
        if !seen.insert(col.name.as_str()) {
            return Err(AppError::invalid(format!("列筛选列名重复：{}", col.name)));
        }
        if col.binary {
            return Err(AppError::invalid("二进制列不支持按值筛选"));
        }
        let mut placeholders: Vec<&str> = Vec::new();
        let mut has_null = false;
        for v in &f.values {
            match v {
                Some(s) => {
                    placeholders.push("?");
                    params.push(s.clone());
                }
                None => has_null = true,
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if !placeholders.is_empty() {
            parts.push(format!(
                "CAST({} AS CHAR) COLLATE utf8mb4_bin IN ({})",
                esc_id(&col.name),
                placeholders.join(", ")
            ));
        }
        if has_null {
            parts.push(format!("{} IS NULL", esc_id(&col.name)));
        }
        let cond = if parts.len() == 1 {
            format!("({})", parts[0])
        } else {
            format!(
                "({})",
                parts
                    .iter()
                    .map(|p| format!("({})", p))
                    .collect::<Vec<_>>()
                    .join(" OR ")
            )
        };
        col_parts.push(cond);
    }
    let manual = where_frag.map(str::trim).filter(|s| !s.is_empty());
    // 多行包裹：手动片段以 -- / # 行注释结尾时，换行避免吞掉右括号与后续 AND/ORDER BY/LIMIT
    let effective = match (manual, col_parts.is_empty()) {
        (Some(m), true) => Some(m.to_string()),
        (Some(m), false) => Some(format!("({}\n) AND {}", m, col_parts.join(" AND "))),
        (None, false) => Some(col_parts.join(" AND ")),
        (None, true) => None,
    };
    let where_sql = effective
        .map(|w| format!(" WHERE (\n{}\n)", w))
        .unwrap_or_default();
    Ok((where_sql, params))
}

/// 结构化 sort → ORDER BY 片段：`ORDER BY col dir, <其余主键列 ASC>`；列按 meta 白名单校验（二进制列也可排序）
pub(crate) fn sort_order_clause(meta: &TableMeta, sort: &SortSpec) -> Result<String, AppError> {
    let col = meta
        .columns
        .iter()
        .find(|c| c.name == sort.column)
        .ok_or_else(|| AppError::invalid(format!("列 {} 不存在", esc_id(&sort.column))))?;
    let dir = match sort.dir.as_str() {
        "asc" => "ASC",
        "desc" => "DESC",
        other => {
            return Err(AppError::invalid(format!(
                "排序方向不合法：{}（仅支持 asc / desc）",
                other
            )))
        }
    };
    let mut items = vec![format!("{} {}", esc_id(&col.name), dir)];
    for p in &meta.pk {
        if !p.eq_ignore_ascii_case(&col.name) {
            items.push(format!("{} ASC", esc_id(p)));
        }
    }
    Ok(format!(" ORDER BY {}", items.join(", ")))
}

/// 默认主键升序（无主键返回空串）
pub(crate) fn pk_order_clause(meta: &TableMeta) -> String {
    if meta.pk.is_empty() {
        String::new()
    } else {
        format!(
            " ORDER BY {}",
            meta.pk
                .iter()
                .map(|c| format!("{} ASC", esc_id(c)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// where_expr / order_expr 是用户原始 SQL 片段（DataGrip 风格），空/纯空白忽略；limit 由共享层钳制。
/// 数据查询走 prepared 单语句（拒绝多语句）；显式列出 SHOW FULL COLUMNS 的全部列（含 INVISIBLE）；
/// 无 order_expr 且有主键时默认按主键 ASC 排序；count 与数据在同一只读事务中读取。
pub(crate) async fn table_rows(
    session: &MySqlSession,
    req: &TableRowsReq,
) -> Result<TableRows, AppError> {
    let lim = req.limit;
    let db = req.ns.as_str();
    let table = req.table.as_str();
    let where_frag = req
        .where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let order_frag = req
        .order_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if where_frag.is_some_and(has_top_level_semicolon)
        || order_frag.is_some_and(has_top_level_semicolon)
    {
        return Err(AppError::invalid("WHERE/ORDER BY 不能包含分号或多条语句"));
    }
    let from = format!("{}.{}", esc_id(db), esc_id(table));
    let pool = session.pool().await?;
    let meta = read_table_meta(&pool, db, table).await?;
    if req.sort.is_some() && order_frag.is_some() {
        return Err(AppError::invalid("排序方式 sort 与 orderExpr 不能同时指定"));
    }
    let (where_sql, params) = build_where_clause(where_frag, &req.col_filters, &meta)?;
    let order_sql = if let Some(s) = req.sort.as_ref() {
        sort_order_clause(&meta, s)?
    } else if let Some(o) = order_frag {
        format!(" ORDER BY {}", o)
    } else {
        // 分页顺序稳定：无 order_expr/sort 时默认按主键 ASC 排序
        pk_order_clause(&meta)
    };
    // 二进制类列只读展示：HEX/BIN/ST_AsText 表达式保留原列名 alias，其余列原样；WHERE/ORDER BY/COUNT 不受影响
    let col_list = meta
        .columns
        .iter()
        .map(|c| match super::codec::binary_display_expr(&c.name, &c.ty) {
            Some(expr) => format!("{} AS {}", expr, esc_id(&c.name)),
            None => esc_id(&c.name),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
    // LIMIT 独立成行：order_expr 以 -- / # 行注释结尾时不会吞掉 LIMIT
    let data_sql = format!(
        "SELECT {} FROM {}{}{}\nLIMIT {} OFFSET {}",
        col_list, from, where_sql, order_sql, lim, req.offset
    );
    // 单连接池上开启只读事务：COUNT 与数据 SELECT 看到同一个快照
    let mut tx = pool
        .begin_with("START TRANSACTION READ ONLY")
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    let run: Result<TableRows, AppError> = async {
        let mut count_q = sqlx::query(&count_sql);
        for p in &params {
            count_q = count_q.bind(p.as_str());
        }
        let row = count_q
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let total = row
            .try_get::<i64, _>(0)
            .map(|v| v as u64)
            .or_else(|_| row.try_get::<u64, _>(0))
            .map_err(|e| AppError::driver(e.to_string()))?;
        // prepared 单语句协议：天然拒绝分号后的第二条语句（raw_sql 带 CLIENT_MULTI_STATEMENTS，禁用）
        let mut data_q = sqlx::query(&data_sql);
        for p in &params {
            data_q = data_q.bind(p.as_str());
        }
        let fetched = data_q
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let mut cols: Vec<StmtCol> = Vec::new();
        if let Some(first) = fetched.first() {
            cols = first
                .columns()
                .iter()
                .map(|c| stmt_col(c.name(), c.type_info().name()))
                .collect();
        } else if let Ok(desc) = (&mut *tx).describe(&data_sql).await {
            // 0 行结果拿不到首行元数据 → 同 exec_stmt 用 COM_STMT_PREPARE 探测列定义
            cols = desc
                .columns()
                .iter()
                .map(|c| stmt_col(c.name(), c.type_info().name()))
                .collect();
        }
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
        if !cols.is_empty() {
            for r in fetched.iter() {
                if rows.len() >= lim as usize {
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
            offset: req.offset,
        })
    }
    .await;
    match run {
        Ok(r) => {
            tx.commit()
                .await
                .map_err(|e| AppError::driver(format!("提交只读事务失败：{}", e)))?;
            Ok(r)
        }
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    }
}

/// 列头按值筛选：返回该列 DISTINCT 值（JSON string 或 null；数字统一转十进制字符串，避免 JS 丢 BIGINT）。
/// where_expr 沿用 table_rows 的原始 SQL 片段约定；limit 由共享层钳制为 1..=200，多取 1 条判断 truncated。
pub(crate) async fn table_values(
    session: &MySqlSession,
    req: &TableValuesReq,
) -> Result<TableValues, AppError> {
    let lim = req.limit;
    let db = req.ns.as_str();
    let table = req.table.as_str();
    let column = req.column.as_str();
    let where_frag = req
        .where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pool = session.pool().await?;
    let meta = read_table_meta(&pool, db, table).await?;
    let col = meta
        .columns
        .iter()
        .find(|c| c.name == column)
        .ok_or_else(|| AppError::invalid(format!("列 {} 不存在", esc_id(column))))?;
    if col.binary {
        return Err(AppError::invalid("二进制列不支持按值筛选"));
    }
    if where_frag.is_some_and(has_top_level_semicolon) {
        return Err(AppError::invalid("WHERE 不能包含分号或多条语句"));
    }
    let (where_sql, params) = build_where_clause(where_frag, &req.col_filters, &meta)?;
    // 统一 CAST 成字符串再 DISTINCT/ORDER BY（别名 val）：BIGINT/日期/YEAR/BOOLEAN 等不丢不错，NULL 仍为 NULL；
    // WHERE 仍用原列。prepared 单语句：CAST 不被该列类型支持时数据库错误原样返回。
    // COLLATE utf8mb4_bin：按二进制排序规则去重/排序，避免连接默认 ci 排序规则把仅大小写/重音不同的值合并
    let cast_expr = format!("CAST({} AS CHAR) COLLATE utf8mb4_bin", esc_id(column));
    let sql = format!(
        "SELECT DISTINCT {} AS val FROM {}.{}{} ORDER BY val ASC LIMIT {}",
        cast_expr,
        esc_id(db),
        esc_id(table),
        where_sql,
        lim + 1
    );
    let mut q = sqlx::query(&sql);
    for p in &params {
        q = q.bind(p.as_str());
    }
    let fetched = q
        .fetch_all(&pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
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
                Err(e) => return Err(AppError::driver(e.to_string())),
            },
        }
    }
    Ok(TableValues {
        values,
        truncated: fetched.len() > lim as usize,
    })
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
pub(crate) async fn apply_edits(
    session: &MySqlSession,
    req: &ApplyEditsReq,
) -> Result<EditResult, AppError> {
    let db = req.ns.as_str();
    let table = req.table.as_str();
    let edits = &req.edits;
    let pool = session.pool().await?;
    let meta = read_table_meta(&pool, db, table).await?;
    if !meta.editable {
        return Err(AppError::invalid(if meta.reason.is_empty() {
            "表只读".to_string()
        } else {
            meta.reason.clone()
        }));
    }
    let cols: HashMap<&str, &TableColumnMeta> =
        meta.columns.iter().map(|c| (c.name.as_str(), c)).collect();
    let full = format!("{}.{}", esc_id(db), esc_id(table));
    let pk_where = meta
        .pk
        .iter()
        .map(|c| format!("{} = ?", esc_id(c)))
        .collect::<Vec<_>>()
        .join(" AND ");
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AppError::driver(format!("开启事务失败：{}", e)))?;
    let run: Result<EditResult, AppError> = async {
        let (mut updated, mut deleted, mut inserted) = (0u64, 0u64, 0u64);
        for (i, d) in edits.deletes.iter().enumerate() {
            let label = format!("第 {} 条删除", i + 1);
            let vals = pk_bindings(&label, &d.pk, &cols, &meta.pk).map_err(AppError::invalid)?;
            let sql = format!("DELETE FROM {} WHERE {}", full, pk_where);
            let mut q = sqlx::query(&sql);
            for c in &meta.pk {
                q = q.bind(vals[c.as_str()].clone());
            }
            let res = q
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::driver(format!("{}失败：{}", label, e)))?;
            if res.rows_affected() != 1 {
                return Err(AppError::driver(format!(
                    "{}失败：应删除 1 行，实际影响 {} 行（可能已被修改或删除）",
                    label,
                    res.rows_affected()
                )));
            }
            deleted += 1;
        }
        for (i, u) in edits.updates.iter().enumerate() {
            let label = format!("第 {} 条更新", i + 1);
            if u.set.is_empty() {
                return Err(AppError::driver(format!("{}失败：没有要修改的列", label)));
            }
            for c in &u.set {
                let m = cols
                    .get(c.col.as_str())
                    .ok_or_else(|| AppError::driver(format!("{}失败：列 {} 不存在", label, esc_id(&c.col))))?;
                if m.generated {
                    return Err(AppError::driver(format!(
                        "{}失败：列 {} 是生成列，不能写入",
                        label,
                        esc_id(&c.col)
                    )));
                }
                if m.binary {
                    return Err(AppError::driver(format!(
                        "{}失败：列 {} 为二进制类型，不能写入",
                        label,
                        esc_id(&c.col)
                    )));
                }
            }
            let vals = pk_bindings(&label, &u.pk, &cols, &meta.pk).map_err(AppError::invalid)?;
            // 先锁定并确认目标行存在（原主键值定位）
            let find_sql = format!("SELECT 1 FROM {} WHERE {} FOR UPDATE", full, pk_where);
            let mut q = sqlx::query(&find_sql);
            for c in &meta.pk {
                q = q.bind(vals[c.as_str()].clone());
            }
            let found = q
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| AppError::driver(format!("{}失败：{}", label, e)))?;
            if found.is_none() {
                return Err(AppError::driver(format!(
                    "{}要定位的行不存在（可能已被修改或删除）",
                    label
                )));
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
                .map_err(|e| AppError::driver(format!("{}失败：{}", label, e)))?;
            // MySQL 对“值未变化”的行报 rows_affected=0，但行已锁定存在，不算错；按成功更新 1 行计数
            updated += 1;
        }
        for (i, ins) in edits.inserts.iter().enumerate() {
            let label = format!("第 {} 条新增", i + 1);
            for c in &ins.values {
                let m = cols
                    .get(c.col.as_str())
                    .ok_or_else(|| AppError::driver(format!("{}失败：列 {} 不存在", label, esc_id(&c.col))))?;
                if m.generated {
                    return Err(AppError::driver(format!(
                        "{}失败：列 {} 是生成列，不能写入",
                        label,
                        esc_id(&c.col)
                    )));
                }
                if m.binary {
                    return Err(AppError::driver(format!(
                        "{}失败：列 {} 为二进制类型，不能写入",
                        label,
                        esc_id(&c.col)
                    )));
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
                .map_err(|e| AppError::driver(format!("{}失败：{}", label, e)))?;
            if res.rows_affected() != 1 {
                return Err(AppError::driver(format!(
                    "{}失败：应新增 1 行，实际影响 {} 行",
                    label,
                    res.rows_affected()
                )));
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
                .map_err(|e| AppError::driver(format!("提交事务失败：{}", e)))?;
            Ok(r)
        }
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ValueKind;

    fn meta(cols: &[(&str, &str, bool)], pk: &[&str]) -> TableMeta {
        TableMeta {
            columns: cols
                .iter()
                .map(|(n, t, binary)| TableColumnMeta {
                    name: n.to_string(),
                    ty: t.to_string(),
                    kind: ValueKind::Other,
                    nullable: true,
                    default_value: None,
                    extra: String::new(),
                    pk: pk.iter().any(|p| p.eq_ignore_ascii_case(n)),
                    auto: false,
                    generated: false,
                    binary: *binary,
                })
                .collect(),
            pk: pk.iter().map(|s| s.to_string()).collect(),
            editable: true,
            reason: String::new(),
        }
    }

    fn cf(column: &str, values: &[Option<&str>]) -> ColFilter {
        ColFilter {
            column: column.to_string(),
            values: values.iter().map(|v| v.map(str::to_string)).collect(),
        }
    }

    #[test]
    fn where_clause_manual_only_matches_existing_wrapping() {
        let m = meta(&[("a", "int", false)], &["id"]);
        let (sql, params) = build_where_clause(Some("  a = 1  "), &[], &m).unwrap();
        assert_eq!(sql, " WHERE (\na = 1\n)");
        assert!(params.is_empty());
        let (sql, params) = build_where_clause(None, &[], &m).unwrap();
        assert_eq!(sql, "");
        assert!(params.is_empty());
        let (sql, _) = build_where_clause(Some("   "), &[], &m).unwrap();
        assert_eq!(sql, "");
    }

    #[test]
    fn where_clause_col_filters_or_null_and_binding_order() {
        let m = meta(
            &[("id", "int", false), ("c", "varchar(10)", false), ("d", "varchar(10)", false), ("bin", "blob", true)],
            &["id"],
        );
        // 同列多值 OR + NULL：非 NULL 绑定、NULL 用 IS NULL，不占占位符
        let (sql, params) = build_where_clause(None, &[cf("c", &[Some("Gold"), None, Some("gold")])], &m).unwrap();
        assert_eq!(
            sql,
            " WHERE (\n((CAST(\x60c\x60 AS CHAR) COLLATE utf8mb4_bin IN (?, ?)) OR (\x60c\x60 IS NULL))\n)"
        );
        assert_eq!(params, vec!["Gold".to_string(), "gold".to_string()]);

        // 多列 AND + 手写片段（多行包裹防行注释吞并）；绑定顺序与 SQL 占位符一致
        let filters = vec![
            cf("c", &[Some("a"), None, Some("b")]),
            cf("d", &[Some("x'y\\z")]),
        ];
        let (sql, params) = build_where_clause(Some("id > 1 -- tail"), &filters, &m).unwrap();
        assert_eq!(
            sql,
            " WHERE (\n(id > 1 -- tail\n) AND ((CAST(\x60c\x60 AS CHAR) COLLATE utf8mb4_bin IN (?, ?)) OR (\x60c\x60 IS NULL)) AND (CAST(\x60d\x60 AS CHAR) COLLATE utf8mb4_bin IN (?))\n)"
        );
        assert_eq!(params, vec!["a".to_string(), "b".to_string(), "x'y\\z".to_string()]);

        // 仅 NULL → 只有 IS NULL，无绑定参数
        let (sql, params) = build_where_clause(None, &[cf("c", &[None])], &m).unwrap();
        assert_eq!(sql, " WHERE (\n(\x60c\x60 IS NULL)\n)");
        assert!(params.is_empty());
    }

    #[test]
    fn where_clause_rejects_bad_filters_without_leaking_values() {
        let m = meta(&[("id", "int", false), ("c", "varchar(10)", false), ("bin", "blob", true)], &["id"]);
        let e = build_where_clause(None, &[cf("nope", &[Some("v")])], &m).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("不存在"), "{}", e.user_message());
        let e = build_where_clause(None, &[cf("bin", &[Some("v")])], &m).unwrap_err();
        assert_eq!(e.user_message(), "二进制列不支持按值筛选");
        let e = build_where_clause(None, &[cf("c", &[])], &m).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        let e = build_where_clause(None, &[cf("c", &[Some("1")]), cf("c", &[Some("2")])], &m).unwrap_err();
        assert_eq!(e.user_message(), "列筛选列名重复：c");
    }

    #[test]
    fn sort_order_appends_other_primary_keys_and_allows_binary_columns() {
        let m = meta(
            &[("id", "int", false), ("created", "datetime", false), ("name", "varchar(10)", false), ("bin", "blob", true)],
            &["id", "created"],
        );
        let s = |c: &str, d: &str| SortSpec { column: c.to_string(), dir: d.to_string() };
        assert_eq!(
            sort_order_clause(&m, &s("name", "asc")).unwrap(),
            " ORDER BY \x60name\x60 ASC, \x60id\x60 ASC, \x60created\x60 ASC"
        );
        // 排序列本身是主键 → 其余主键列追加且不重复
        assert_eq!(
            sort_order_clause(&m, &s("created", "desc")).unwrap(),
            " ORDER BY \x60created\x60 DESC, \x60id\x60 ASC"
        );
        // 二进制列也可按原生值排序
        assert_eq!(
            sort_order_clause(&m, &s("bin", "desc")).unwrap(),
            " ORDER BY \x60bin\x60 DESC, \x60id\x60 ASC, \x60created\x60 ASC"
        );
        let no_pk = meta(&[("name", "varchar(10)", false)], &[]);
        assert_eq!(
            sort_order_clause(&no_pk, &s("name", "desc")).unwrap(),
            " ORDER BY \x60name\x60 DESC"
        );
        let e = sort_order_clause(&m, &s("nope", "asc")).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("不存在"), "{}", e.user_message());
        let e = sort_order_clause(&m, &s("name", "up")).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)));
        assert!(e.user_message().contains("排序方向"), "{}", e.user_message());
        assert!(sort_order_clause(&m, &s("name", "ASC")).is_err());
    }

    #[test]
    fn pk_order_clause_defaults_to_primary_key_asc() {
        let m = meta(&[("id", "int", false), ("created", "datetime", false)], &["id", "created"]);
        assert_eq!(pk_order_clause(&m), " ORDER BY \x60id\x60 ASC, \x60created\x60 ASC");
        let none = meta(&[("a", "int", false)], &[]);
        assert_eq!(pk_order_clause(&none), "");
    }
}
