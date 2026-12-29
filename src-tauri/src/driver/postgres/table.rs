use std::collections::{HashMap, HashSet};

use sqlx::postgres::PgPool;
use sqlx::Row;

use crate::dto::{
    ApplyEditsReq, CellVal, ColFilter, EditResult, SortSpec, StmtCol, TableRows,
    TableRowsReq, TableValues, TableValuesReq,
};
use crate::error::AppError;
use super::codec::cell_json;
use super::conn::PgSession;
use super::lexer::has_top_level_semicolon;
use super::meta::{read_table_info, PgCol, PgTableInfo};
use super::sql::{canonical_text_expr, esc_id, projection_expr};

/// 有效 WHERE = 手写 whereExpr + 结构化列筛选（列间 AND；同列多值 OR；NULL 单独 IS NULL）。
/// 非 NULL 值全部用 $n 占位并按 SQL 出现顺序返回绑定参数（按统一文本口径比较，服务端不推断参数类型）；
/// 列名按 meta 白名单校验后引用。
pub(crate) fn build_where_clause(
    where_frag: Option<&str>,
    col_filters: &[ColFilter],
    info: &PgTableInfo,
) -> Result<(String, Vec<String>), AppError> {
    let mut params: Vec<String> = Vec::new();
    let mut col_parts: Vec<String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for f in col_filters {
        if f.values.is_empty() {
            return Err(AppError::invalid(format!("列 {} 的筛选值不能为空", f.column)));
        }
        let col = info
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
        let mut placeholders: Vec<String> = Vec::new();
        let mut has_null = false;
        for v in &f.values {
            match v {
                Some(s) => {
                    params.push(s.clone());
                    placeholders.push(format!("${}", params.len()));
                }
                None => has_null = true,
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if !placeholders.is_empty() {
            parts.push(format!(
                "{} IN ({})",
                canonical_text_expr(&col.name, col.kind),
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
    // 多行包裹：手动片段以 -- 行注释结尾时，换行避免吞掉右括号与后续 AND/ORDER BY/LIMIT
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
pub(crate) fn sort_order_clause(info: &PgTableInfo, sort: &SortSpec) -> Result<String, AppError> {
    let col = info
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
    for p in &info.pk {
        if p != &col.name {
            items.push(format!("{} ASC", esc_id(p)));
        }
    }
    Ok(format!(" ORDER BY {}", items.join(", ")))
}

/// 默认主键升序（无主键返回空串）
pub(crate) fn pk_order_clause(info: &PgTableInfo) -> String {
    if info.pk.is_empty() {
        String::new()
    } else {
        format!(
            " ORDER BY {}",
            info.pk
                .iter()
                .map(|c| format!("{} ASC", esc_id(c)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// 列投影列表（只读展示：bytea → \\xHEX，时间/uuid/网络/数组等 → 服务端 ::text，其余原生）
pub(crate) fn col_list(info: &PgTableInfo) -> String {
    info.columns
        .iter()
        .map(|c| projection_expr(&c.name, &c.typname, &c.src_typname))
        .collect::<Vec<_>>()
        .join(", ")
}

/// 表数据分页：where_expr / order_expr 是用户原始 SQL 片段；limit 由共享层钳制。
/// COUNT 与数据在同一只读事务中读取；数据查询走 prepared 单语句（拒绝多语句）；
/// 列元数据用原始表 meta（投影里被 ::text 的列仍保留列名与 ValueKind）。
pub(crate) async fn table_rows(
    session: &PgSession,
    req: &TableRowsReq,
) -> Result<TableRows, AppError> {
    let lim = req.limit;
    let ns = req.ns.as_str();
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
    let pool = session.pool().await?;
    let info = read_table_info(&pool, ns, table).await?;
    if req.sort.is_some() && order_frag.is_some() {
        return Err(AppError::invalid("排序方式 sort 与 orderExpr 不能同时指定"));
    }
    let (where_sql, params) = build_where_clause(where_frag, &req.col_filters, &info)?;
    let order_sql = if let Some(s) = req.sort.as_ref() {
        sort_order_clause(&info, s)?
    } else if let Some(o) = order_frag {
        format!(" ORDER BY {}", o)
    } else {
        pk_order_clause(&info)
    };
    let from = format!("{}.{}", esc_id(ns), esc_id(table));
    let cols_sql = col_list(&info);
    let count_sql = format!("SELECT COUNT(*) FROM {}{}", from, where_sql);
    let data_sql = format!(
        "SELECT {} FROM {}{}{}\nLIMIT {} OFFSET {}",
        cols_sql, from, where_sql, order_sql, lim, req.offset
    );
    let mut tx = pool
        .begin_with("BEGIN READ ONLY")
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
            .map_err(|e| AppError::driver(e.to_string()))?;
        // prepared 单语句协议：天然拒绝分号后的第二条语句
        let mut data_q = sqlx::query(&data_sql);
        for p in &params {
            data_q = data_q.bind(p.as_str());
        }
        let fetched = data_q
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| AppError::driver(e.to_string()))?;
        let cols: Vec<StmtCol> = info
            .columns
            .iter()
            .map(|c| StmtCol {
                name: c.name.clone(),
                ty: c.ty.clone(),
                kind: c.kind,
            })
            .collect();
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
        for r in fetched.iter() {
            if rows.len() >= lim as usize {
                break;
            }
            let mut row = Vec::with_capacity(cols.len());
            for i in 0..cols.len() {
                row.push(cell_json(r, i));
            }
            rows.push(row);
        }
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

/// 列头按值筛选：返回该列 DISTINCT 文本值（与过滤条件同一 canonical_text_expr 口径，选中的值可命中过滤）。
/// 非 NULL 值按文本规范展示为字符串；NULL 保持 null；limit 由共享层钳制为 1..=200，多取 1 条判断 truncated。
pub(crate) async fn table_values(
    session: &PgSession,
    req: &TableValuesReq,
) -> Result<TableValues, AppError> {
    let lim = req.limit;
    let ns = req.ns.as_str();
    let table = req.table.as_str();
    let where_frag = req
        .where_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pool = session.pool().await?;
    let info = read_table_info(&pool, ns, table).await?;
    let col = info
        .columns
        .iter()
        .find(|c| c.name == req.column)
        .ok_or_else(|| AppError::invalid(format!("列 {} 不存在", esc_id(&req.column))))?;
    if col.binary {
        return Err(AppError::invalid("二进制列不支持按值筛选"));
    }
    if where_frag.is_some_and(has_top_level_semicolon) {
        return Err(AppError::invalid("WHERE 不能包含分号或多条语句"));
    }
    let (where_sql, params) = build_where_clause(where_frag, &req.col_filters, &info)?;
    let sql = format!(
        "SELECT DISTINCT {} AS val FROM {}.{}{} ORDER BY val ASC LIMIT {}",
        canonical_text_expr(&col.name, col.kind),
        esc_id(ns),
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
        let v: Option<String> = r
            .try_get::<Option<String>, _>(0)
            .map_err(|e| AppError::driver(e.to_string()))?;
        values.push(v);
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
    cols: &HashMap<&str, &PgCol>,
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

fn col_cast_ty<'a>(cols: &'a HashMap<&str, &PgCol>, name: &str) -> &'a str {
    cols.get(name).map(|c| c.ty.as_str()).unwrap_or("text")
}

fn pk_where(info: &PgTableInfo, cols: &HashMap<&str, &PgCol>, start: usize) -> String {
    info.pk
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                "{} = ${}::{}",
                esc_id(c),
                start + i,
                col_cast_ty(cols, c.as_str())
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// 整批编辑在单个 PostgreSQL 事务中按 deletes → updates → inserts 执行；任一失败整体回滚。
/// 单元格文本按目标列类型显式 ::type 转换（$n 以 TEXT 传输），由 PostgreSQL 做精确输入解析。
pub(crate) async fn apply_edits(
    session: &PgSession,
    req: &ApplyEditsReq,
) -> Result<EditResult, AppError> {
    let ns = req.ns.as_str();
    let table = req.table.as_str();
    let edits = &req.edits;
    let pool: PgPool = session.pool().await?;
    let info = read_table_info(&pool, ns, table).await?;
    if !info.editable {
        return Err(AppError::invalid(if info.reason.is_empty() {
            "表只读".to_string()
        } else {
            info.reason.clone()
        }));
    }
    let cols: HashMap<&str, &PgCol> = info.columns.iter().map(|c| (c.name.as_str(), c)).collect();
    let full = format!("{}.{}", esc_id(ns), esc_id(table));
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AppError::driver(format!("开启事务失败：{}", e)))?;
    let run: Result<EditResult, AppError> = async {
        let (mut updated, mut deleted, mut inserted) = (0u64, 0u64, 0u64);
        for (i, d) in edits.deletes.iter().enumerate() {
            let label = format!("第 {} 条删除", i + 1);
            let vals = pk_bindings(&label, &d.pk, &cols, &info.pk).map_err(AppError::invalid)?;
            let where_sql = pk_where(&info, &cols, 1);
            let sql = format!("DELETE FROM {} WHERE {}", full, where_sql);
            let mut q = sqlx::query(&sql);
            for c in &info.pk {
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
                let m = cols.get(c.col.as_str()).ok_or_else(|| {
                    AppError::driver(format!("{}失败：列 {} 不存在", label, esc_id(&c.col)))
                })?;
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
            let vals = pk_bindings(&label, &u.pk, &cols, &info.pk).map_err(AppError::invalid)?;
            // 先锁定并确认目标行存在（原主键值定位）
            let find_sql = format!(
                "SELECT 1 FROM {} WHERE {} FOR UPDATE",
                full,
                pk_where(&info, &cols, 1)
            );
            let mut q = sqlx::query(&find_sql);
            for c in &info.pk {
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
                .enumerate()
                .map(|(j, c)| {
                    format!(
                        "{} = ${}::{}",
                        esc_id(&c.col),
                        j + 1,
                        col_cast_ty(&cols, c.col.as_str())
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "UPDATE {} SET {} WHERE {}",
                full,
                set_sql,
                pk_where(&info, &cols, u.set.len() + 1)
            );
            let mut q = sqlx::query(&sql);
            for c in &u.set {
                q = q.bind(c.val.clone());
            }
            for c in &info.pk {
                q = q.bind(vals[c.as_str()].clone());
            }
            q.execute(&mut *tx)
                .await
                .map_err(|e| AppError::driver(format!("{}失败：{}", label, e)))?;
            updated += 1;
        }
        for (i, ins) in edits.inserts.iter().enumerate() {
            let label = format!("第 {} 条新增", i + 1);
            for c in &ins.values {
                let m = cols.get(c.col.as_str()).ok_or_else(|| {
                    AppError::driver(format!("{}失败：列 {} 不存在", label, esc_id(&c.col)))
                })?;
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
                format!("INSERT INTO {} DEFAULT VALUES", full)
            } else {
                let cs = ins
                    .values
                    .iter()
                    .map(|c| esc_id(&c.col))
                    .collect::<Vec<_>>()
                    .join(", ");
                let ph = ins
                    .values
                    .iter()
                    .enumerate()
                    .map(|(j, c)| {
                        format!("${}::{}", j + 1, col_cast_ty(&cols, c.col.as_str()))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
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

    fn col(name: &str, kind: ValueKind, binary: bool) -> PgCol {
        PgCol {
            name: name.to_string(),
            ty: "text".to_string(),
            typname: "text".to_string(),
            src_typname: "text".to_string(),
            kind,
            nullable: true,
            default_value: None,
            extra: String::new(),
            pk: false,
            auto: false,
            generated: false,
            binary,
        }
    }

    fn info(cols: Vec<PgCol>, pk: &[&str]) -> PgTableInfo {
        let mut cols = cols;
        for c in cols.iter_mut() {
            c.pk = pk.contains(&c.name.as_str());
        }
        PgTableInfo {
            relkind: "r".to_string(),
            columns: cols,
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
    fn where_clause_uses_bound_text_params_and_pg_quoting() {
        let m = info(
            vec![
                col("id", ValueKind::Num, false),
                col("c", ValueKind::Text, false),
                col("flag", ValueKind::Bool, false),
                col("bin", ValueKind::Binary, true),
            ],
            &["id"],
        );
        let (sql, params) = build_where_clause(None, &[cf("c", &[Some("Gold"), None, Some("gold")])], &m).unwrap();
        assert_eq!(
            sql,
            " WHERE (\n(((\"c\")::text IN ($1, $2)) OR (\"c\" IS NULL))\n)"
        );
        assert_eq!(params, vec!["Gold".to_string(), "gold".to_string()]);
        let (sql, params) = build_where_clause(None, &[cf("flag", &[Some("true"), None])], &m).unwrap();
        assert_eq!(
            sql,
            " WHERE (\n(((CASE WHEN \"flag\" IS NULL THEN NULL WHEN \"flag\" THEN 'true' ELSE 'false' END) IN ($1)) OR (\"flag\" IS NULL))\n)"
        );
        assert_eq!(params, vec!["true".to_string()]);
        let filters = vec![
            cf("c", &[Some("a"), None, Some("b")]),
            cf("flag", &[Some("x'y\\z")]),
        ];
        let (sql, params) = build_where_clause(Some("id > 1 -- tail"), &filters, &m).unwrap();
        assert_eq!(
            sql,
            " WHERE (\n(id > 1 -- tail\n) AND (((\"c\")::text IN ($1, $2)) OR (\"c\" IS NULL)) AND ((CASE WHEN \"flag\" IS NULL THEN NULL WHEN \"flag\" THEN 'true' ELSE 'false' END) IN ($3))\n)"
        );
        assert_eq!(params, vec!["a".to_string(), "b".to_string(), "x'y\\z".to_string()]);
        let (sql, params) = build_where_clause(Some("  a = 1  "), &[], &m).unwrap();
        assert_eq!(sql, " WHERE (\na = 1\n)");
        assert!(params.is_empty());
        let (sql, _) = build_where_clause(None, &[], &m).unwrap();
        assert_eq!(sql, "");
        let (sql, _) = build_where_clause(Some("   "), &[], &m).unwrap();
        assert_eq!(sql, "");
    }

    #[test]
    fn where_clause_rejects_bad_filters_without_leaking_values() {
        let m = info(
            vec![col("id", ValueKind::Num, false), col("c", ValueKind::Text, false), col("bin", ValueKind::Binary, true)],
            &["id"],
        );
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
    fn sort_and_pk_order_use_pg_quotes_and_exact_column_names() {
        let m = info(
            vec![
                col("id", ValueKind::Num, false),
                col("created", ValueKind::Date, false),
                col("name", ValueKind::Text, false),
                col("bin", ValueKind::Binary, true),
            ],
            &["id", "created"],
        );
        let s = |c: &str, d: &str| SortSpec { column: c.to_string(), dir: d.to_string() };
        assert_eq!(
            sort_order_clause(&m, &s("name", "asc")).unwrap(),
            " ORDER BY \"name\" ASC, \"id\" ASC, \"created\" ASC"
        );
        assert_eq!(
            sort_order_clause(&m, &s("created", "desc")).unwrap(),
            " ORDER BY \"created\" DESC, \"id\" ASC"
        );
        assert_eq!(
            sort_order_clause(&m, &s("bin", "desc")).unwrap(),
            " ORDER BY \"bin\" DESC, \"id\" ASC, \"created\" ASC"
        );
        let no_pk = info(vec![col("name", ValueKind::Text, false)], &[]);
        assert_eq!(sort_order_clause(&no_pk, &s("name", "desc")).unwrap(), " ORDER BY \"name\" DESC");
        assert!(sort_order_clause(&m, &s("nope", "asc")).is_err());
        let e = sort_order_clause(&m, &s("name", "up")).unwrap_err();
        assert!(e.user_message().contains("排序方向"));
        assert!(sort_order_clause(&m, &s("name", "ASC")).is_err());
        assert_eq!(pk_order_clause(&m), " ORDER BY \"id\" ASC, \"created\" ASC");
        assert_eq!(pk_order_clause(&no_pk), "");
        // 双引号列名的引用转义
        let weird = info(vec![col("a\"b", ValueKind::Text, false)], &[]);
        assert_eq!(sort_order_clause(&weird, &s("a\"b", "asc")).unwrap(), " ORDER BY \"a\"\"b\" ASC");
    }

    #[test]
    fn pk_where_and_cast_types_are_positional_and_quoted() {
        let m = info(
            vec![col("id", ValueKind::Num, false), col("code", ValueKind::Text, false)],
            &["id", "code"],
        );
        let cols: HashMap<&str, &PgCol> = m.columns.iter().map(|c| (c.name.as_str(), c)).collect();
        assert_eq!(pk_where(&m, &cols, 1), "\"id\" = $1::text AND \"code\" = $2::text");
        assert_eq!(pk_where(&m, &cols, 3), "\"id\" = $3::text AND \"code\" = $4::text");
    }
}
