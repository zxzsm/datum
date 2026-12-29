use std::collections::HashSet;

use crate::dto::{
    AlterOp, AlterReq, AlterResult, CreateColumn, CreateDatabaseSpec, CreateTableSpec,
};
use crate::error::AppError;
use super::conn::PgSession;
use super::meta::{read_table_info, PgCol};
use super::sql::{
    assemble_pg_type, encode_default_pg, esc_id, ident_ok, is_auto_increment_type,
    orig_with_params_pg, types_equal,
};

/* ============ PostgreSQL 表结构修改（列级 ALTER，dry-run / 单事务多语句执行） ============ */

fn ddl_exec_err(action: &str, e: &sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db) = e {
        if let Some(pg) = db.try_downcast_ref::<sqlx::postgres::PgDatabaseError>() {
            return match pg.code() {
                "42501" => AppError::driver(format!("无权限修改表结构：{}", e)),
                "25006" => AppError::driver(format!("数据库处于只读状态，无法修改表结构：{}", e)),
                _ => AppError::driver(format!("执行 {} 失败：{}", action, e)),
            };
        }
    }
    AppError::driver(format!("执行 {} 失败：{}", action, e))
}

/// 校验全部列级操作并生成 PostgreSQL DDL 语句列表（纯函数：不执行任何 SQL；全部校验通过才返回）。
/// 改名（RENAME COLUMN）不能与其它动作合并在同一条 ALTER TABLE，故按动作拆成多条语句，由执行层放进同一事务。
fn build_alter_statements(full: &str, cols: &[PgCol], ops: &[AlterOp]) -> Result<Vec<String>, String> {
    let mut final_names: Vec<String> = cols.iter().map(|c| c.name.clone()).collect();
    let mut touched: HashSet<usize> = HashSet::new();
    let mut stmts: Vec<String> = Vec::new();
    for (oi, o) in ops.iter().enumerate() {
        let label = format!("第 {} 项操作", oi + 1);
        let name = o.name.trim();
        if !ident_ok(name) {
            return Err(format!(
                "{}：非法列名 {:?}（不能为空、不能含控制字符、长度不超过 63 字节）",
                label, o.name
            ));
        }
        match o.op.trim().to_ascii_lowercase().as_str() {
            "add" => {
                if final_names.iter().any(|n| n == name) {
                    return Err(format!(
                        "{}：列 {} 已存在，不能重复新增",
                        label,
                        esc_id(name)
                    ));
                }
                let ty_in = o
                    .ty
                    .as_deref()
                    .ok_or_else(|| format!("{}：新增列 {} 缺少列类型", label, esc_id(name)))?;
                let ty = assemble_pg_type(ty_in, o.params.as_deref())
                    .map_err(|e| format!("{}：{}", label, e))?;
                let nullable = o
                    .nullable
                    .ok_or_else(|| format!("{}：新增列 {} 缺少 nullable", label, esc_id(name)))?;
                let mut def = format!("{} {}", esc_id(name), ty);
                def.push_str(if nullable { " NULL" } else { " NOT NULL" });
                if let Some(dv) = o.default_value.as_deref() {
                    let lit = encode_default_pg(&ty, dv).map_err(|e| format!("{}：{}", label, e))?;
                    def.push_str(" DEFAULT ");
                    def.push_str(&lit);
                }
                stmts.push(format!("ALTER TABLE {} ADD COLUMN {}", full, def));
                final_names.push(name.to_string());
            }
            "drop" => {
                let idx = cols
                    .iter()
                    .position(|c| c.name == name)
                    .ok_or_else(|| format!("{}：列 {} 不存在，无法删除", label, esc_id(name)))?;
                if !touched.insert(idx) {
                    return Err(format!(
                        "{}：列 {} 在同一次 ALTER 中被重复操作，请合并为一条",
                        label,
                        esc_id(&cols[idx].name)
                    ));
                }
                final_names.retain(|n| n != &cols[idx].name);
                stmts.push(format!("ALTER TABLE {} DROP COLUMN {}", full, esc_id(&cols[idx].name)));
            }
            "modify" => {
                let idx = cols
                    .iter()
                    .position(|c| c.name == name)
                    .ok_or_else(|| format!("{}：列 {} 不存在，无法修改", label, esc_id(name)))?;
                if !touched.insert(idx) {
                    return Err(format!(
                        "{}：列 {} 在同一次 ALTER 中被重复操作，请合并为一条",
                        label,
                        esc_id(&cols[idx].name)
                    ));
                }
                let cur = &cols[idx];
                let new_name = match o
                    .new_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(n) => {
                        if !ident_ok(n) {
                            return Err(format!(
                                "{}：非法新列名 {:?}（不能含控制字符、长度不超过 63 字节）",
                                label, n
                            ));
                        }
                        n
                    }
                    None => cur.name.as_str(),
                };
                if new_name != cur.name {
                    let pos = final_names
                        .iter()
                        .position(|n| n == &cur.name)
                        .ok_or_else(|| {
                            format!("{}：列 {} 不存在，无法修改", label, esc_id(&cur.name))
                        })?;
                    if final_names
                        .iter()
                        .enumerate()
                        .any(|(j, n)| j != pos && n == new_name)
                    {
                        return Err(format!("{}：目标列名 {} 已存在", label, esc_id(new_name)));
                    }
                    final_names[pos] = new_name.to_string();
                }
                let ty_in = o
                    .ty
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let params_in = o
                    .params
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let nullable = o.nullable.ok_or_else(|| {
                    format!("{}：修改列 {} 缺少 nullable", label, esc_id(&cur.name))
                })?;
                let candidate = match (ty_in, params_in) {
                    (Some(ty), Some(p)) => assemble_pg_type(ty, Some(p))
                        .map_err(|e| format!("{}：{}", label, e))?,
                    (Some(ty), None) => {
                        assemble_pg_type(ty, None).map_err(|e| format!("{}：{}", label, e))?
                    }
                    (None, Some(p)) => {
                        orig_with_params_pg(&cur.ty, p).map_err(|e| format!("{}：{}", label, e))?
                    }
                    (None, None) => cur.ty.clone(),
                };
                let type_same = types_equal(&candidate, &cur.ty);
                let new_ty = if type_same { cur.ty.clone() } else { candidate };
                let name_changed = new_name != cur.name;
                let nullable_changed = nullable != cur.nullable;
                let default_changed = o.default_value != cur.default_value;
                if cur.generated {
                    if !type_same || nullable_changed || o.default_value.is_some() {
                        return Err(format!(
                            "{}：列 {} 是生成列，仅支持重命名（类型/可空/默认值由生成表达式决定，不能修改）",
                            label,
                            esc_id(&cur.name)
                        ));
                    }
                    if !name_changed {
                        return Err(format!(
                            "{}：列 {} 未发生任何变更（空操作）",
                            label,
                            esc_id(&cur.name)
                        ));
                    }
                    stmts.push(format!(
                        "ALTER TABLE {} RENAME COLUMN {} TO {}",
                        full,
                        esc_id(&cur.name),
                        esc_id(new_name)
                    ));
                    continue;
                }
                if !name_changed && type_same && !nullable_changed && !default_changed {
                    return Err(format!(
                        "{}：列 {} 未发生任何变更（空操作）",
                        label,
                        esc_id(&cur.name)
                    ));
                }
                if cur.auto && (nullable_changed || default_changed) {
                    return Err(format!(
                        "{}：列 {} 是自增列，不支持修改可空性或默认值",
                        label,
                        esc_id(&cur.name)
                    ));
                }
                let target = esc_id(new_name);
                if name_changed {
                    stmts.push(format!(
                        "ALTER TABLE {} RENAME COLUMN {} TO {}",
                        full,
                        esc_id(&cur.name),
                        esc_id(new_name)
                    ));
                }
                // 改类型且同时改默认值：先移除旧默认值，避免 TYPE 时旧默认无法转换；再改类型，最后设新默认值
                let drop_old_default = type_same == false && default_changed && cur.default_value.is_some();
                if drop_old_default {
                    stmts.push(format!("ALTER TABLE {} ALTER COLUMN {} DROP DEFAULT", full, target));
                }
                if !type_same {
                    stmts.push(format!(
                        "ALTER TABLE {} ALTER COLUMN {} TYPE {} USING {}::{}",
                        full, target, new_ty, target, new_ty
                    ));
                }
                if nullable_changed {
                    stmts.push(format!(
                        "ALTER TABLE {} ALTER COLUMN {} {}",
                        full,
                        target,
                        if nullable { "DROP NOT NULL" } else { "SET NOT NULL" }
                    ));
                }
                if default_changed {
                    match o.default_value.as_deref() {
                        Some(v) => {
                            let lit = encode_default_pg(&new_ty, v)
                                .map_err(|e| format!("{}：{}", label, e))?;
                            stmts.push(format!(
                                "ALTER TABLE {} ALTER COLUMN {} SET DEFAULT {}",
                                full, target, lit
                            ));
                        }
                        None => {
                            if !drop_old_default {
                                stmts.push(format!(
                                    "ALTER TABLE {} ALTER COLUMN {} DROP DEFAULT",
                                    full, target
                                ));
                            }
                        }
                    }
                }
            }
            _ => unreachable!("op 已在 alter 入口预校验"),
        }
    }
    Ok(stmts)
}

/// 表结构修改：先做操作类型/标识符预校验（不连库即拒绝），再读元数据生成语句；执行时全部语句在同一事务内完成。
pub(crate) async fn alter(session: &PgSession, req: &AlterReq) -> Result<AlterResult, AppError> {
    let ops = &req.ops;
    let ns = req.ns.as_str();
    let table = req.table.as_str();
    if ops.is_empty() {
        return Err(AppError::invalid("没有要执行的表结构变更（ops 为空）"));
    }
    if !ident_ok(ns) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：Schema/表名不能为空、不能含控制字符、长度不超过 63 字节",
        ));
    }
    for o in ops {
        let k = o.op.trim().to_ascii_lowercase();
        if matches!(k.as_str(), "add" | "drop" | "modify") {
            continue;
        }
        if [
            "index", "key", "foreign", "primary", "unique", "constraint", "fulltext",
            "spatial", "partition",
        ]
        .iter()
        .any(|w| k.contains(w))
        {
            return Err(AppError::invalid(format!(
                "不支持索引/外键操作（{}）：仅支持列级操作 add / drop / modify",
                o.op
            )));
        }
        return Err(AppError::invalid(format!(
            "不支持的操作：{}（仅支持列级操作 add / drop / modify）",
            o.op
        )));
    }
    let pool = session.pool().await?;
    let info = read_table_info(&pool, ns, table).await?;
    if info.relkind != "r" {
        return Err(AppError::invalid(if info.is_view() {
            format!(
                "视图 {}.{} 是只读的，不支持修改表结构",
                esc_id(ns),
                esc_id(table)
            )
        } else {
            format!(
                "{}.{} 的类型为 {}，不支持修改表结构",
                esc_id(ns),
                esc_id(table),
                info.relkind
            )
        }));
    }
    let full = format!("{}.{}", esc_id(ns), esc_id(table));
    let stmts = build_alter_statements(&full, &info.columns, ops).map_err(AppError::invalid)?;
    let sql = stmts.join(";\n");
    if req.dry_run {
        return Ok(AlterResult {
            sql,
            executed: false,
        });
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| AppError::driver(format!("开启事务失败：{}", e)))?;
    for stmt in &stmts {
        if let Err(e) = sqlx::query(stmt).execute(&mut *tx).await {
            let _ = tx.rollback().await;
            return Err(ddl_exec_err("ALTER TABLE", &e));
        }
    }
    tx.commit()
        .await
        .map_err(|e| AppError::driver(format!("提交事务失败：{}", e)))?;
    Ok(AlterResult {
        sql,
        executed: true,
    })
}

/* ============ 新建 Schema（create_database 能力）/ 新建表（结构化 spec；dry-run 与执行返回同一条 SQL） ============ */

/// create_database 在 PostgreSQL 映射为 CREATE SCHEMA；不支持字符集/排序规则属性（非空即拒绝）
fn build_create_schema_sql(spec: &CreateDatabaseSpec) -> Result<String, String> {
    let name = spec.name.trim();
    if !ident_ok(name) {
        return Err("非法标识符：Schema 名不能为空、不能含控制字符、长度不超过 63 字节".into());
    }
    if spec.charset.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
        return Err("PostgreSQL 新建 Schema 不支持指定字符集".into());
    }
    if spec.collation.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
        return Err("PostgreSQL 新建 Schema 不支持指定排序规则".into());
    }
    Ok(format!("CREATE SCHEMA {}", esc_id(name)))
}

/// 校验并生成 PostgreSQL CREATE TABLE（纯函数：全部校验通过才返回 SQL；不执行任何 SQL）
fn build_create_table_sql(spec: &CreateTableSpec) -> Result<String, String> {
    let ns = spec.ns.trim();
    let table = spec.table.trim();
    if !ident_ok(ns) || !ident_ok(table) {
        return Err("非法标识符：Schema/表名不能为空、不能含控制字符、长度不超过 63 字节".into());
    }
    if spec.columns.is_empty() {
        return Err("至少需要定义 1 列".into());
    }
    let mut parsed: Vec<(String, String)> = Vec::with_capacity(spec.columns.len());
    let mut seen: HashSet<String> = HashSet::new();
    for (i, c) in spec.columns.iter().enumerate() {
        let label = format!("第 {} 列", i + 1);
        let name = c.name.trim();
        if !ident_ok(name) {
            return Err(format!(
                "{}：非法列名 {:?}（不能为空、不能含控制字符、长度不超过 63 字节）",
                label, c.name
            ));
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(format!("列名重复：{}", name));
        }
        let ty = assemble_pg_type(&c.ty, c.params.as_deref())
            .map_err(|e| format!("{}：{}", label, e))?;
        parsed.push((name.to_string(), ty));
    }
    let mut pk_cols: Vec<String> = Vec::new();
    let mut pk_seen: HashSet<String> = HashSet::new();
    for raw in spec.primary_key.as_deref().unwrap_or(&[]) {
        let n = raw.trim();
        if n.is_empty() {
            return Err("主键列名不能为空".into());
        }
        if !pk_seen.insert(n.to_ascii_lowercase()) {
            return Err(format!("主键列重复：{}", n));
        }
        let actual = parsed
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(n))
            .map(|(name, _)| name.clone())
            .ok_or_else(|| format!("主键列 {} 不存在", n))?;
        pk_cols.push(actual);
    }
    let mut defs: Vec<String> = Vec::with_capacity(parsed.len() + 1);
    let mut auto_count = 0usize;
    for (i, (name, ty)) in parsed.iter().enumerate() {
        let c: &CreateColumn = &spec.columns[i];
        let label = format!("第 {} 列", i + 1);
        let is_pk = pk_cols.iter().any(|p| p.eq_ignore_ascii_case(name));
        let auto = c.auto_increment;
        if auto {
            if !is_pk {
                return Err(format!("{}：自增列必须同时设为主键", label));
            }
            if !is_auto_increment_type(ty) {
                return Err(format!("{}：仅整数类型可设自增", label));
            }
            if c.default_value.is_some() {
                return Err(format!("{}：自增列不能设置默认值", label));
            }
            auto_count += 1;
        }
        let mut def = format!("{} {}", esc_id(name), ty);
        let not_null = c.not_null || is_pk || auto;
        def.push_str(if not_null { " NOT NULL" } else { " NULL" });
        if auto {
            // 自增通过 SQL 标准 identity 列实现；省略该列时由数据库生成值
            def.push_str(" GENERATED BY DEFAULT AS IDENTITY");
        }
        if let Some(v) = c.default_value.as_deref() {
            let lit = encode_default_pg(ty, v).map_err(|e| format!("{}：{}", label, e))?;
            def.push_str(" DEFAULT ");
            def.push_str(&lit);
        }
        defs.push(format!("  {}", def));
    }
    if auto_count > 1 {
        return Err("自增列只能有一个".into());
    }
    if !pk_cols.is_empty() {
        defs.push(format!(
            "  PRIMARY KEY ({})",
            pk_cols.iter().map(|n| esc_id(n)).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(format!(
        "CREATE TABLE {}.{} (\n{}\n)",
        esc_id(ns),
        esc_id(table),
        defs.join(",\n")
    ))
}

pub(crate) async fn create_database(
    session: &PgSession,
    spec: &CreateDatabaseSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    // 纯校验先于建连；dry-run 不执行任何 DDL
    let sql = build_create_schema_sql(spec).map_err(AppError::invalid)?;
    if dry_run {
        return Ok(AlterResult {
            sql,
            executed: false,
        });
    }
    let pool = session.pool().await?;
    sqlx::raw_sql(&sql)
        .execute(&pool)
        .await
        .map_err(|e| ddl_exec_err("CREATE SCHEMA", &e))?;
    Ok(AlterResult {
        sql,
        executed: true,
    })
}

pub(crate) async fn create_table(
    session: &PgSession,
    spec: &CreateTableSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    let sql = build_create_table_sql(spec).map_err(AppError::invalid)?;
    if dry_run {
        return Ok(AlterResult {
            sql,
            executed: false,
        });
    }
    let pool = session.pool().await?;
    sqlx::raw_sql(&sql)
        .execute(&pool)
        .await
        .map_err(|e| ddl_exec_err("CREATE TABLE", &e))?;
    Ok(AlterResult {
        sql,
        executed: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::AlterOp;
    use crate::driver::postgres::sql::parse_pg_type;

    fn col(name: &str, ty: &str, nullable: bool, default: Option<&str>) -> PgCol {
        let parts = parse_pg_type(ty);
        let base = parts.as_ref().map(|p| p.base.clone()).unwrap_or_else(|| "text".into());
        let kind = crate::driver::postgres::codec::value_kind(&base);
        PgCol {
            name: name.into(),
            ty: ty.into(),
            src_typname: base.clone(),
            typname: base,
            kind,
            nullable,
            default_value: default.map(str::to_string),
            extra: String::new(),
            pk: false,
            auto: false,
            generated: false,
            binary: false,
        }
    }

    fn op(op: &str, name: &str) -> AlterOp {
        AlterOp {
            op: op.into(),
            name: name.into(),
            new_name: None,
            ty: None,
            params: None,
            nullable: None,
            default_value: None,
        }
    }

    #[test]
    fn alter_add_drop_and_validation() {
        let cols = vec![col("id", "integer", false, None), col("name", "character varying(20)", true, None)];
        let full = "\"s\".\"t\"";
        let mut add = op("add", "score");
        add.ty = Some("INTEGER".into());
        add.nullable = Some(false);
        add.default_value = Some("0".into());
        let stmts = build_alter_statements(full, &cols, &[add]).unwrap();
        assert_eq!(stmts, vec!["ALTER TABLE \"s\".\"t\" ADD COLUMN \"score\" integer NOT NULL DEFAULT '0'".to_string()]);

        let drop = op("drop", "name");
        assert_eq!(build_alter_statements(full, &cols, &[drop]).unwrap(), vec!["ALTER TABLE \"s\".\"t\" DROP COLUMN \"name\"".to_string()]);

        let mut dup_add = op("add", "id");
        dup_add.ty = Some("integer".into());
        dup_add.nullable = Some(true);
        let e = build_alter_statements(full, &cols, &[dup_add]).unwrap_err();
        assert!(e.contains("已存在"), "{e}");

        let mut bad_type = op("add", "x");
        bad_type.ty = Some("INT UNSIGNED".into());
        bad_type.nullable = Some(true);
        assert!(build_alter_statements(full, &cols, &[bad_type]).is_err());

        let e = build_alter_statements(full, &cols, &[op("drop", "nope")]).unwrap_err();
        assert!(e.contains("不存在"), "{e}");
        let e = build_alter_statements(full, &cols, &[op("drop", "name"), op("modify", "name")]).unwrap_err();
        assert!(e.contains("重复操作"), "{e}");
        // 新增可在同一次请求中引用前一项新增的列名（重复新增被拒）
        let mut add2 = op("add", "name");
        add2.ty = Some("text".into());
        add2.nullable = Some(true);
        assert!(build_alter_statements(full, &cols, &[add2]).unwrap_err().contains("已存在"));
    }

    #[test]
    fn alter_modify_rename_type_nullable_default_splits_statements() {
        let cols = vec![col("name", "character varying(20)", true, None), col("age", "integer", false, Some("0"))];
        let full = "\"s\".\"t\"";

        // 仅改名
        let mut ren = op("modify", "name");
        ren.new_name = Some("full_name".into());
        ren.nullable = Some(true);
        assert_eq!(build_alter_statements(full, &cols, &[ren]).unwrap(), vec!["ALTER TABLE \"s\".\"t\" RENAME COLUMN \"name\" TO \"full_name\"".to_string()]);

        // 改名 + 改类型 + 可空 + 默认值：按顺序多条语句
        let mut multi = op("modify", "name");
        multi.new_name = Some("full_name".into());
        multi.ty = Some("VARCHAR".into());
        multi.params = Some("100".into());
        multi.nullable = Some(false);
        multi.default_value = Some("anon".into());
        let stmts = build_alter_statements(full, &cols, &[multi]).unwrap();
        assert_eq!(
            stmts,
            vec![
                "ALTER TABLE \"s\".\"t\" RENAME COLUMN \"name\" TO \"full_name\"".to_string(),
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"full_name\" TYPE character varying(100) USING \"full_name\"::character varying(100)".to_string(),
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"full_name\" SET NOT NULL".to_string(),
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"full_name\" SET DEFAULT 'anon'".to_string(),
            ]
        );

        // 省略 ty 仅给 params：保留基名改长度
        let mut plen = op("modify", "name");
        plen.params = Some("40".into());
        plen.nullable = Some(true);
        assert_eq!(
            build_alter_statements(full, &cols, &[plen]).unwrap(),
            vec!["ALTER TABLE \"s\".\"t\" ALTER COLUMN \"name\" TYPE character varying(40) USING \"name\"::character varying(40)".to_string()]
        );

        // 已有默认值且改类型+改默认：先 DROP DEFAULT 再 TYPE 再 SET DEFAULT
        let mut age = op("modify", "age");
        age.ty = Some("BIGINT".into());
        age.nullable = Some(false);
        age.default_value = Some("1".into());
        assert_eq!(
            build_alter_statements(full, &cols, &[age]).unwrap(),
            vec![
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"age\" DROP DEFAULT".to_string(),
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"age\" TYPE bigint USING \"age\"::bigint".to_string(),
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"age\" SET DEFAULT '1'".to_string(),
            ]
        );

        // 清除默认值 + 解除 NOT NULL
        let mut clear = op("modify", "age");
        clear.nullable = Some(true);
        clear.default_value = None;
        assert_eq!(
            build_alter_statements(full, &cols, &[clear]).unwrap(),
            vec![
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"age\" DROP NOT NULL".to_string(),
                "ALTER TABLE \"s\".\"t\" ALTER COLUMN \"age\" DROP DEFAULT".to_string(),
            ]
        );

        // 默认值字面值往返相等 → 不算变更；仅改可空时不触碰默认值
        let cols2 = vec![col("s", "text", true, Some("abc"))];
        let mut keep = op("modify", "s");
        keep.nullable = Some(false);
        keep.default_value = Some("abc".into());
        assert_eq!(
            build_alter_statements(full, &cols2, &[keep]).unwrap(),
            vec!["ALTER TABLE \"s\".\"t\" ALTER COLUMN \"s\" SET NOT NULL".to_string()]
        );
        let mut noop = op("modify", "s");
        noop.nullable = Some(true);
        noop.default_value = Some("abc".into());
        assert!(build_alter_statements(full, &cols2, &[noop]).unwrap_err().contains("空操作"));

        // 同类型别名不触发 TYPE
        let mut same = op("modify", "age");
        same.ty = Some("INT4".into());
        same.nullable = Some(false);
        same.default_value = Some("0".into());
        assert!(build_alter_statements(full, &cols, &[same]).unwrap_err().contains("空操作"));
    }

    #[test]
    fn alter_generated_and_identity_rules() {
        let full = "\"s\".\"t\"";
        let mut gen = col("g", "integer", true, None);
        gen.generated = true;
        let mut ren = op("modify", "g");
        ren.new_name = Some("g2".into());
        ren.nullable = Some(true);
        assert_eq!(build_alter_statements(full, &[gen.clone()], &[ren]).unwrap(), vec!["ALTER TABLE \"s\".\"t\" RENAME COLUMN \"g\" TO \"g2\"".to_string()]);
        let mut bad = op("modify", "g");
        bad.ty = Some("bigint".into());
        bad.nullable = Some(true);
        assert!(build_alter_statements(full, &[gen.clone()], &[bad]).unwrap_err().contains("生成列"));
        let mut noop = op("modify", "g");
        noop.nullable = Some(true);
        assert!(build_alter_statements(full, &[gen.clone()], &[noop]).unwrap_err().contains("空操作"));
        let mut def = op("modify", "g");
        def.new_name = Some("g2".into());
        def.nullable = Some(true);
        def.default_value = Some("1".into());
        assert!(build_alter_statements(full, &[gen], &[def]).unwrap_err().contains("生成列"));

        let mut auto = col("id", "integer", false, None);
        auto.auto = true;
        auto.pk = true;
        let mut nullable = op("modify", "id");
        nullable.nullable = Some(true);
        assert!(build_alter_statements(full, &[auto.clone()], &[nullable]).unwrap_err().contains("自增列"));
        let mut setdef = op("modify", "id");
        setdef.nullable = Some(false);
        setdef.default_value = Some("5".into());
        assert!(build_alter_statements(full, &[auto], &[setdef]).unwrap_err().contains("自增列"));
    }

    #[test]
    fn create_schema_and_table_sql_and_validation() {
        assert_eq!(build_create_schema_sql(&CreateDatabaseSpec { name: "app".into(), ..Default::default() }).unwrap(), "CREATE SCHEMA \"app\"");
        let e = build_create_schema_sql(&CreateDatabaseSpec { name: "app".into(), charset: Some("utf8".into()), ..Default::default() }).unwrap_err();
        assert!(e.contains("字符集"), "{e}");
        let e = build_create_schema_sql(&CreateDatabaseSpec { name: "app".into(), collation: Some("C".into()), ..Default::default() }).unwrap_err();
        assert!(e.contains("排序规则"), "{e}");
        assert!(build_create_schema_sql(&CreateDatabaseSpec { name: "a\"b".into(), ..Default::default() }).unwrap().contains("\"a\"\"b\""));
        assert!(build_create_schema_sql(&CreateDatabaseSpec { name: "".into(), ..Default::default() }).is_err());

        let mk = |name: &str, ty: &str, params: Option<&str>, auto: bool, not_null: bool, default: Option<&str>| CreateColumn {
            name: name.into(),
            ty: ty.into(),
            params: params.map(str::to_string),
            auto_increment: auto,
            not_null,
            default_value: default.map(str::to_string),
        };
        let spec = CreateTableSpec {
            ns: "app".into(),
            table: "users".into(),
            columns: vec![
                mk("id", "INTEGER", None, true, true, None),
                mk("name", "VARCHAR", Some("50"), false, true, None),
                mk("note", "TEXT", None, false, false, Some("")),
                mk("score", "NUMERIC", Some("10,2"), false, false, Some("0")),
                mk("active", "BOOLEAN", None, false, false, Some("true")),
                mk("created", "TIMESTAMP", None, false, false, Some("CURRENT_TIMESTAMP")),
            ],
            primary_key: Some(vec!["id".into()]),
        };
        let sql = build_create_table_sql(&spec).unwrap();
        assert_eq!(
            sql,
            concat!(
                "CREATE TABLE \"app\".\"users\" (\n",
                "  \"id\" integer NOT NULL GENERATED BY DEFAULT AS IDENTITY,\n",
                "  \"name\" character varying(50) NOT NULL,\n",
                "  \"note\" text NULL DEFAULT '',\n",
                "  \"score\" numeric(10,2) NULL DEFAULT '0',\n",
                "  \"active\" boolean NULL DEFAULT 'true',\n",
                "  \"created\" timestamp without time zone NULL DEFAULT CURRENT_TIMESTAMP,\n",
                "  PRIMARY KEY (\"id\")\n",
                ")"
            )
        );
        // 无主键/无自增的最小表
        let minimal = CreateTableSpec { ns: "s".into(), table: "t".into(), columns: vec![mk("a", "text", None, false, false, None)], primary_key: None };
        assert_eq!(build_create_table_sql(&minimal).unwrap(), "CREATE TABLE \"s\".\"t\" (\n  \"a\" text NULL\n)");

        // 非法输入在 dry-run 阶段拒绝
        let mut bad = spec.clone();
        bad.columns = vec![];
        assert!(build_create_table_sql(&bad).unwrap_err().contains("至少需要定义 1 列"));
        let mut bad = spec.clone();
        bad.columns[1].params = None;
        assert!(build_create_table_sql(&bad).unwrap_err().contains("必须带长度参数"));
        let mut bad = spec.clone();
        bad.columns.push(mk("id2", "integer", None, true, false, None));
        bad.primary_key = Some(vec!["id".into(), "id2".into()]);
        assert!(build_create_table_sql(&bad).unwrap_err().contains("只能有一个"));
        let mut bad = spec.clone();
        bad.columns[0].auto_increment = false;
        bad.columns[3].auto_increment = true; // numeric
        bad.primary_key = Some(vec!["score".into()]);
        assert!(build_create_table_sql(&bad).unwrap_err().contains("仅整数类型可设自增"));
        let mut bad = spec.clone();
        bad.columns[2].auto_increment = true; // text, not pk
        assert!(build_create_table_sql(&bad).unwrap_err().contains("自增列必须同时设为主键"));
        let mut bad = spec.clone();
        bad.primary_key = Some(vec!["missing".into()]);
        assert!(build_create_table_sql(&bad).unwrap_err().contains("主键列 missing 不存在"));
        let mut bad = spec.clone();
        bad.columns.push(mk("NAME", "text", None, false, false, None));
        assert!(build_create_table_sql(&bad).unwrap_err().contains("列名重复"));
        let mut bad = spec.clone();
        bad.columns[2].default_value = Some("a\0b".into());
        assert!(build_create_table_sql(&bad).unwrap_err().contains("NUL"));
    }
}
