use std::collections::HashSet;

use crate::dto::{
    AlterOp, AlterReq, AlterResult, CreateColumn, CreateDatabaseSpec, CreateTableSpec,
};
use crate::error::AppError;
use super::conn::MySqlSession;
use super::meta::read_col_defs;
use super::sql::{
    assemble_type, binary_default_unsafe, encode_default, esc_id, ident_ok, is_word, norm_type,
    orig_params_editable, orig_with_params, rebuild_col_def, rebuild_generated_def, type_base,
    validate_type, ColDef,
};

/* ============ 表结构修改（alter_table：列级 ALTER，dry-run / 执行） ============ */

fn alter_exec_err(e: &sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db) = e {
        if let Some(m) = db.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>() {
            return AppError::driver(match m.number() {
                1044 | 1142 => format!("无权限修改表结构：{}", e),
                1290 => format!("数据库处于只读状态，无法修改表结构：{}", e),
                _ => format!("执行 ALTER TABLE 失败：{}", e),
            });
        }
    }
    AppError::driver(format!("执行 ALTER TABLE 失败：{}", e))
}

/// 校验全部列级操作并生成单条 ALTER TABLE 语句（纯函数：不执行任何 SQL；全部校验通过才返回 SQL）
fn build_alter_sql(
    full: &str,
    cols: &[ColDef],
    ops: &[AlterOp],
    no_backslash: bool,
) -> Result<String, String> {
    let mut final_names: Vec<String> = cols.iter().map(|c| c.name.clone()).collect();
    let mut touched: HashSet<usize> = HashSet::new();
    let mut clauses: Vec<String> = Vec::with_capacity(ops.len());
    for (oi, o) in ops.iter().enumerate() {
        let label = format!("第 {} 项操作", oi + 1);
        let name = o.name.trim();
        if !ident_ok(name) {
            return Err(format!(
                "{}：非法列名 {:?}（不能为空、不能含控制字符、长度不超过 64）",
                label, o.name
            ));
        }
        match o.op.trim().to_ascii_lowercase().as_str() {
            "add" => {
                if final_names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    return Err(format!(
                        "{}：列 {} 已存在，不能重复新增",
                        label,
                        esc_id(name)
                    ));
                }
                let ty_in =
                    o.ty.as_deref()
                        .ok_or_else(|| format!("{}：新增列 {} 缺少列类型", label, esc_id(name)))?;
                let ty = assemble_type(ty_in, o.params.as_deref())
                    .map_err(|e| format!("{}：{}", label, e))?;
                let nullable = o
                    .nullable
                    .ok_or_else(|| format!("{}：新增列 {} 缺少 nullable", label, esc_id(name)))?;
                let mut def = ty.clone();
                def.push_str(if nullable { " NULL" } else { " NOT NULL" });
                if let Some(dv) = o.default_value.as_deref() {
                    def.push_str(" DEFAULT ");
                    def.push_str(
                        &encode_default(&ty, dv, no_backslash)
                            .map_err(|e| format!("{}：{}", label, e))?,
                    );
                }
                clauses.push(format!("ADD COLUMN {} {}", esc_id(name), def));
                final_names.push(name.to_string());
            }
            "drop" => {
                let idx = cols
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(name))
                    .ok_or_else(|| format!("{}：列 {} 不存在，无法删除", label, esc_id(name)))?;
                if !touched.insert(idx) {
                    return Err(format!(
                        "{}：列 {} 在同一次 ALTER 中被重复操作，请合并为一条",
                        label,
                        esc_id(&cols[idx].name)
                    ));
                }
                final_names.retain(|n| !n.eq_ignore_ascii_case(&cols[idx].name));
                clauses.push(format!("DROP COLUMN {}", esc_id(&cols[idx].name)));
            }
            "modify" => {
                let idx = cols
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(name))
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
                                "{}：非法新列名 {:?}（不能含控制字符、长度不超过 64）",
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
                        .position(|n| n.eq_ignore_ascii_case(&cur.name))
                        .ok_or_else(|| {
                            format!("{}：列 {} 不存在，无法修改", label, esc_id(&cur.name))
                        })?;
                    if final_names
                        .iter()
                        .enumerate()
                        .any(|(j, n)| j != pos && n.eq_ignore_ascii_case(new_name))
                    {
                        return Err(format!("{}：目标列名 {} 已存在", label, esc_id(new_name)));
                    }
                    final_names[pos] = new_name.to_string();
                }
                // ty 省略/空 = 保留原类型的基名与修饰符；此时可单独给 params 修改长度参数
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
                let up = cur.extra.to_ascii_uppercase();
                let generated = up.contains("VIRTUAL GENERATED") || up.contains("STORED GENERATED");
                let auto_inc = up.contains("AUTO_INCREMENT");
                let candidate = match (ty_in, params_in) {
                    (Some(ty), Some(p)) => assemble_type(ty, Some(p))
                        .map_err(|e| format!("{}：{}", label, e))?,
                    (Some(ty), None) => ty.to_string(),
                    (None, Some(p)) => {
                        if !orig_params_editable(&cur.column_type) {
                            return Err(format!(
                                "{}：列 {} 的原类型 {} 不支持修改长度/参数",
                                label,
                                esc_id(&cur.name),
                                cur.column_type
                            ));
                        }
                        orig_with_params(&cur.column_type, p)
                            .map_err(|e| format!("{}：{}", label, e))?
                    }
                    (None, None) => cur.column_type.clone(),
                };
                let type_same = norm_type(&candidate) == norm_type(&cur.column_type);
                let new_ty = if type_same {
                    cur.column_type.clone()
                } else {
                    validate_type(&candidate).map_err(|e| format!("{}：{}", label, e))?
                };
                let name_changed = new_name != cur.name;
                let nullable_changed = nullable != cur.nullable;
                let default_changed = o.default_value != cur.default;
                if generated {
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
                    clauses.push(format!(
                        "CHANGE COLUMN {} {} {}",
                        esc_id(&cur.name),
                        esc_id(new_name),
                        rebuild_generated_def(cur, no_backslash)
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
                if auto_inc && (nullable_changed || default_changed) {
                    return Err(format!(
                        "{}：列 {} 是自增列，不支持修改可空性或默认值",
                        label,
                        esc_id(&cur.name)
                    ));
                }
                let default_lit: Option<String> = if default_changed {
                    match o.default_value.as_deref() {
                        Some(v) => Some(
                            encode_default(&new_ty, v, no_backslash)
                                .map_err(|e| format!("{}：{}", label, e))?,
                        ),
                        None => None,
                    }
                } else if let Some(d) = cur.default.as_deref() {
                    if binary_default_unsafe(&type_base(&new_ty), d) {
                        return Err(format!(
                            "{}：列 {} 为二进制类型且带非纯文本默认值，MySQL 5.7 元数据无法无损读取，暂不支持修改该列；如仅需改默认值可直接覆盖默认值",
                            label,
                            esc_id(&cur.name)
                        ));
                    }
                    Some(
                        encode_default(&new_ty, d, no_backslash)
                            .map_err(|e| format!("{}：{}", label, e))?,
                    )
                } else {
                    None
                };
                clauses.push(format!(
                    "CHANGE COLUMN {} {} {}",
                    esc_id(&cur.name),
                    esc_id(new_name),
                    rebuild_col_def(cur, &new_ty, nullable, default_lit.as_deref(), no_backslash)
                ));
            }
            _ => unreachable!("op 已在 alter 入口预校验"),
        }
    }
    Ok(format!("ALTER TABLE {} {}", full, clauses.join(", ")))
}

/// 表结构修改：先做操作类型/标识符预校验（不连库即拒绝），再读元数据、生成并执行同一条单语句 ALTER TABLE
pub(crate) async fn alter(session: &MySqlSession, req: &AlterReq) -> Result<AlterResult, AppError> {
    let ops = &req.ops;
    let db = req.ns.as_str();
    let table = req.table.as_str();
    if ops.is_empty() {
        return Err(AppError::invalid("没有要执行的表结构变更（ops 为空）"));
    }
    if !ident_ok(db) || !ident_ok(table) {
        return Err(AppError::invalid(
            "非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64",
        ));
    }
    // 操作类型预校验：索引/外键等一律明确拒绝，且不连接数据库、不执行任何 DDL
    for o in ops {
        let k = o.op.trim().to_ascii_lowercase();
        if matches!(k.as_str(), "add" | "drop" | "modify") {
            continue;
        }
        if [
            "index",
            "key",
            "foreign",
            "primary",
            "unique",
            "constraint",
            "fulltext",
            "spatial",
            "partition",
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
    let table_type = super::meta::table_type(&pool, db, table).await?;
    let tt = match table_type {
        Some(t) => t,
        None => {
            return Err(AppError::invalid(format!(
                "表 {}.{} 不存在",
                esc_id(db),
                esc_id(table)
            )))
        }
    };
    if !tt.eq_ignore_ascii_case("BASE TABLE") {
        return Err(AppError::invalid(if tt.to_ascii_uppercase().contains("VIEW") {
            format!(
                "视图 {}.{} 是只读的，不支持修改表结构",
                esc_id(db),
                esc_id(table)
            )
        } else {
            format!(
                "{}.{} 的类型为 {}，不支持修改表结构",
                esc_id(db),
                esc_id(table),
                tt
            )
        }));
    }
    let cols = read_col_defs(&pool, db, table).await?;
    let sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    let no_backslash = sql_mode.to_ascii_uppercase().contains("NO_BACKSLASH_ESCAPES");
    let full = format!("{}.{}", esc_id(db), esc_id(table));
    let sql = build_alter_sql(&full, &cols, ops, no_backslash).map_err(AppError::invalid)?;
    if req.dry_run {
        return Ok(AlterResult {
            sql,
            executed: false,
        });
    }
    // prepared 单语句协议执行 DDL：天然拒绝多语句；所有标识符已 esc_id，类型/默认值已严格校验或编码
    sqlx::query(&sql)
        .execute(&pool)
        .await
        .map_err(|e| alter_exec_err(&e))?;
    Ok(AlterResult {
        sql,
        executed: true,
    })
}

/* ============ 新建数据库 / 新建表（结构化 spec；dry-run 与执行返回同一条 SQL） ============ */

/// 校验并生成 CREATE DATABASE 语句（纯函数）：`CREATE DATABASE `name` [CHARACTER SET cs] [COLLATE coll]`
fn build_create_database_sql(spec: &CreateDatabaseSpec) -> Result<String, String> {
    let name = spec.name.trim();
    if !ident_ok(name) {
        return Err("非法标识符：数据库名不能为空、不能含控制字符、长度不超过 64".into());
    }
    let cs = spec.charset.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let coll = spec.collation.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(cs) = cs {
        if !is_word(cs) {
            return Err(format!("字符集不合法：{}（只能包含字母、数字和下划线）", cs));
        }
    }
    if let Some(c) = coll {
        if !is_word(c) {
            return Err(format!("排序规则不合法：{}（只能包含字母、数字和下划线）", c));
        }
    }
    let mut sql = format!("CREATE DATABASE {}", esc_id(name));
    if let Some(cs) = cs {
        sql.push_str(&format!(" CHARACTER SET {}", cs));
    }
    if let Some(c) = coll {
        sql.push_str(&format!(" COLLATE {}", c));
    }
    Ok(sql)
}

/// 校验并生成 CREATE TABLE 语句（纯函数：全部校验通过才返回 SQL；不执行任何 SQL）
fn build_create_table_sql(spec: &CreateTableSpec, no_backslash: bool) -> Result<String, String> {
    let ns = spec.ns.trim();
    let table = spec.table.trim();
    if !ident_ok(ns) || !ident_ok(table) {
        return Err("非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64".into());
    }
    if spec.columns.is_empty() {
        return Err("至少需要定义 1 列".into());
    }
    // 第一遍：列名校验（大小写不敏感查重）+ 结构化类型组装/白名单校验
    let mut parsed: Vec<(String, String)> = Vec::with_capacity(spec.columns.len());
    let mut seen: HashSet<String> = HashSet::new();
    for (i, c) in spec.columns.iter().enumerate() {
        let label = format!("第 {} 列", i + 1);
        let name = c.name.trim();
        if !ident_ok(name) {
            return Err(format!(
                "{}：非法列名 {:?}（不能为空、不能含控制字符、长度不超过 64）",
                label, c.name
            ));
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(format!("列名重复：{}", name));
        }
        let ty = assemble_type(&c.ty, c.params.as_deref())
            .map_err(|e| format!("{}：{}", label, e))?;
        parsed.push((name.to_string(), ty));
    }
    // 主键列必须存在于列定义，不重不漏；保留列定义中的原始大小写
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
    // 第二遍：可空/默认值/自增校验并生成列定义与主键
    let mut defs: Vec<String> = Vec::with_capacity(parsed.len() + 1);
    let mut auto_count = 0usize;
    for (i, (name, ty)) in parsed.iter().enumerate() {
        let c: &CreateColumn = &spec.columns[i];
        let label = format!("第 {} 列", i + 1);
        let is_pk = pk_cols.iter().any(|p| p.eq_ignore_ascii_case(name));
        if c.auto_increment {
            if !is_pk {
                return Err(format!("{}：自增列必须同时设为主键", label));
            }
            if !matches!(
                type_base(ty).as_str(),
                "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint"
            ) {
                return Err(format!("{}：仅整数类型可设自增", label));
            }
            if c.default_value.is_some() {
                return Err(format!("{}：自增列不能设置默认值", label));
            }
            auto_count += 1;
        }
        let mut def = format!("{} {}", esc_id(name), ty);
        let not_null = c.not_null || is_pk || c.auto_increment;
        def.push_str(if not_null { " NOT NULL" } else { " NULL" });
        if let Some(v) = c.default_value.as_deref() {
            let lit = encode_default(ty, v, no_backslash)
                .map_err(|e| format!("{}：{}", label, e))?;
            def.push_str(" DEFAULT ");
            def.push_str(&lit);
        }
        if c.auto_increment {
            def.push_str(" AUTO_INCREMENT");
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
        "CREATE TABLE {}.{} (\n{}\n) ENGINE=InnoDB",
        esc_id(ns),
        esc_id(table),
        defs.join(",\n")
    ))
}

pub(crate) async fn create_database(
    session: &MySqlSession,
    spec: &CreateDatabaseSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    // 纯校验先于建连；dry-run 不执行任何 DDL
    let sql = build_create_database_sql(spec).map_err(AppError::invalid)?;
    if dry_run {
        return Ok(AlterResult {
            sql,
            executed: false,
        });
    }
    let pool = session.pool().await?;
    // MySQL 5.7 的预处理协议不支持 CREATE DATABASE，走文本协议执行我们生成的单条语句（所有输入已严格校验/引用）
    sqlx::raw_sql(&sql)
        .execute(&pool)
        .await
        .map_err(|e| alter_exec_err(&e))?;
    Ok(AlterResult {
        sql,
        executed: true,
    })
}

pub(crate) async fn create_table(
    session: &MySqlSession,
    spec: &CreateTableSpec,
    dry_run: bool,
) -> Result<AlterResult, AppError> {
    // 先在默认转义口径下纯校验/构建，任何非法输入在连库前拒绝
    let mut sql = build_create_table_sql(spec, false).map_err(AppError::invalid)?;
    let pool = session.pool().await?;
    let sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
        .fetch_one(&pool)
        .await
        .map_err(|e| AppError::driver(e.to_string()))?;
    let no_backslash = sql_mode.to_ascii_uppercase().contains("NO_BACKSLASH_ESCAPES");
    if no_backslash {
        sql = build_create_table_sql(spec, true).map_err(AppError::invalid)?;
    }
    if dry_run {
        return Ok(AlterResult {
            sql,
            executed: false,
        });
    }
    sqlx::query(&sql)
        .execute(&pool)
        .await
        .map_err(|e| alter_exec_err(&e))?;
    Ok(AlterResult {
        sql,
        executed: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::AlterOp;

    fn col(name: &str, column_type: &str, nullable: bool, default: Option<&str>, extra: &str) -> ColDef {
        ColDef {
            name: name.into(),
            column_type: column_type.into(),
            nullable,
            default: default.map(str::to_string),
            extra: extra.into(),
            comment: String::new(),
            charset: if column_type.starts_with("int") { None } else { Some("utf8mb4".into()) },
            collation: if column_type.starts_with("int") { None } else { Some("utf8mb4_general_ci".into()) },
            generation_expression: String::new(),
        }
    }

    fn op(o: &str, name: &str) -> AlterOp {
        AlterOp {
            op: o.into(),
            name: name.into(),
            new_name: None,
            ty: None,
            params: None,
            nullable: None,
            default_value: None,
        }
    }

    #[test]
    fn add_column_preview_and_defaults() {
        let mut o = op("add", "c");
        o.ty = Some("int".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` int NOT NULL"
        );
        o.nullable = Some(true);
        o.default_value = Some("0".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` int NULL DEFAULT '0'"
        );
        o.ty = Some("varchar(10)".into());
        o.default_value = Some("a'b".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` varchar(10) NOT NULL DEFAULT 'a''b'"
        );
        o.default_value = Some("a\\b".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], true).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` varchar(10) NOT NULL DEFAULT 'a\\b'"
        );
        o.ty = Some("bit(4)".into());
        o.default_value = Some("b'0101'".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` bit(4) NOT NULL DEFAULT b'0101'"
        );
        o.ty = Some("datetime".into());
        o.default_value = Some("CURRENT_TIMESTAMP".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP"
        );
        o.ty = Some("varbinary(4)".into());
        o.default_value = Some("0xAB".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` varbinary(4) NOT NULL DEFAULT 0xAB"
        );
    }

    #[test]
    fn add_validation_errors() {
        let cols = vec![col("a", "int(11)", false, None, "")];
        let mut o = op("add", "A");
        o.ty = Some("int".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o.clone()], false).unwrap_err(),
            "第 1 项操作：列 `A` 已存在，不能重复新增"
        );
        let mut o = op("add", "b");
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o.clone()], false).unwrap_err(),
            "第 1 项操作：新增列 `b` 缺少列类型"
        );
        let mut o = op("add", "b");
        o.ty = Some("int".into());
        assert_eq!(
            build_alter_sql("f", &cols, &[o.clone()], false).unwrap_err(),
            "第 1 项操作：新增列 `b` 缺少 nullable"
        );
        let mut o = op("add", "b");
        o.ty = Some("varchar".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o.clone()], false).unwrap_err(),
            "第 1 项操作：列类型 varchar 必须带长度参数（如 VARCHAR(64)）"
        );
        // 内部空格允许（标识符会被引用）；控制字符拒绝
        let mut o = op("add", "bad name");
        o.ty = Some("int".into());
        o.nullable = Some(true);
        assert!(build_alter_sql("f", &cols, &[o], false).is_ok());
        let mut o = op("add", "bad\u{1}name");
        o.ty = Some("int".into());
        o.nullable = Some(true);
        assert!(build_alter_sql("f", &cols, &[o], false).unwrap_err().contains("非法列名"));
    }

    #[test]
    fn drop_and_duplicate_operation_errors() {
        let cols = vec![col("a", "int(11)", false, None, ""), col("b", "varchar(10)", true, None, "")];
        let mut o = op("drop", "a");
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` DROP COLUMN `a`"
        );
        // 大小写不敏感定位，但输出保留原始列名
        o.name = "A".into();
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` DROP COLUMN `a`"
        );
        let mut missing = op("drop", "c");
        missing.name = "c".into();
        assert_eq!(
            build_alter_sql("f", &cols, &[missing], false).unwrap_err(),
            "第 1 项操作：列 `c` 不存在，无法删除"
        );
        let dup = vec![op("drop", "a"), op("drop", "a")];
        assert_eq!(
            build_alter_sql("f", &cols, &dup, false).unwrap_err(),
            "第 2 项操作：列 `a` 在同一次 ALTER 中被重复操作，请合并为一条"
        );
        // 先删再新增同名：新增阶段已不在 final_names 中，允许
        let mut add = op("add", "a");
        add.ty = Some("int".into());
        add.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[op("drop", "a"), add], false).unwrap(),
            "ALTER TABLE `db`.`t` DROP COLUMN `a`, ADD COLUMN `a` int NULL"
        );
    }

    #[test]
    fn modify_rename_type_nullable_default() {
        let cols = vec![col("a", "int(11)", false, None, "")];
        let mut o = op("modify", "a");
        o.new_name = Some("b".into());
        o.ty = Some("bigint".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `a` `b` bigint NOT NULL"
        );
        // 类型归一化相同 → 保留原 column_type
        let mut o = op("modify", "a");
        o.ty = Some("INT(11)".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `a` `a` int(11) NULL"
        );
        // 改默认值：字面值编码
        let mut o = op("modify", "a");
        o.ty = Some("int(11)".into());
        o.nullable = Some(false);
        o.default_value = Some("0".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `a` `a` int(11) NOT NULL DEFAULT '0'"
        );
        // 空操作拒绝
        let mut o = op("modify", "a");
        o.ty = Some("int(11)".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("f", &cols, &[o.clone()], false).unwrap_err(),
            "第 1 项操作：列 `a` 未发生任何变更（空操作）"
        );
        // 目标列名冲突
        let cols2 = vec![col("a", "int(11)", false, None, ""), col("b", "varchar(10)", true, None, "")];
        let mut o = op("modify", "a");
        o.new_name = Some("b".into());
        o.ty = Some("int(11)".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("f", &cols2, &[o], false).unwrap_err(),
            "第 1 项操作：目标列名 `b` 已存在"
        );
        // Phase 1：ty 可省略（保留原类型与修饰符）；缺 nullable 仍拒绝
        let mut o = op("modify", "a");
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap(),
            "ALTER TABLE f CHANGE COLUMN `a` `a` int(11) NULL"
        );
        let mut o = op("modify", "a");
        o.ty = Some("int(11)".into());
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：修改列 `a` 缺少 nullable"
        );
        // 修改不存在列
        let mut o = op("modify", "zzz");
        o.ty = Some("int".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `zzz` 不存在，无法修改"
        );
    }

    #[test]
    fn modify_preserves_attributes_and_renames() {
        let mut cur = col("name", "varchar(10)", true, Some("x"), "DEFAULT_GENERATED");
        cur.comment = "who's".into();
        let cols = vec![cur];
        let mut o = op("modify", "name");
        o.new_name = Some("title".into());
        o.ty = Some("varchar(20)".into());
        o.nullable = Some(false);
        o.default_value = Some("x".into());
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `name` `title` varchar(20) CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci NOT NULL DEFAULT 'x' COMMENT 'who''s'"
        );
    }

    #[test]
    fn generated_column_rename_only() {
        let mut g = col("g", "int", true, None, "VIRTUAL GENERATED");
        g.generation_expression = "a + 1".into();
        let cols = vec![col("a", "int(11)", false, None, ""), g];
        let mut o = op("modify", "g");
        o.new_name = Some("g2".into());
        o.ty = Some("int".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o.clone()], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `g` `g2` int GENERATED ALWAYS AS (a + 1) VIRTUAL"
        );
        let mut o = op("modify", "g");
        o.new_name = Some("g2".into());
        o.ty = Some("int".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `g` 是生成列，仅支持重命名（类型/可空/默认值由生成表达式决定，不能修改）"
        );
        // 类型/可空均未变化且未改名：先命中空操作校验（与既有顺序一致）
        let mut o = op("modify", "g");
        o.ty = Some("int".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `g` 未发生任何变更（空操作）"
        );
        // 生成列带默认值：拒绝
        let mut o = op("modify", "g");
        o.new_name = Some("g2".into());
        o.ty = Some("int".into());
        o.nullable = Some(true);
        o.default_value = Some("1".into());
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `g` 是生成列，仅支持重命名（类型/可空/默认值由生成表达式决定，不能修改）"
        );
        let mut o = op("modify", "g");
        o.new_name = Some("g2".into());
        o.ty = Some("bigint".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `g` 是生成列，仅支持重命名（类型/可空/默认值由生成表达式决定，不能修改）"
        );
    }

    #[test]
    fn auto_increment_restrictions_and_binary_default_guard() {
        let cols = vec![col("id", "int(11)", false, None, "auto_increment")];
        let mut o = op("modify", "id");
        o.ty = Some("int(11)".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `id` 是自增列，不支持修改可空性或默认值"
        );
        let mut o = op("modify", "id");
        o.ty = Some("int(11)".into());
        o.nullable = Some(false);
        o.default_value = Some("0".into());
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `id` 是自增列，不支持修改可空性或默认值"
        );
        // 仅改类型/重命名自增列仍允许，并保留 AUTO_INCREMENT
        let mut o = op("modify", "id");
        o.new_name = Some("uid".into());
        o.ty = Some("bigint".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `id` `uid` bigint NOT NULL AUTO_INCREMENT"
        );

        let mut b = col("payload", "blob", true, Some("a\u{1}b"), "");
        b.charset = None;
        b.collation = None;
        let cols = vec![b];
        let mut o = op("modify", "payload");
        o.ty = Some("longblob".into());
        o.nullable = Some(true);
        // 默认值未变化（仍为当前含控制字符的二进制默认值）且只改类型：拒绝
        o.default_value = Some("a\u{1}b".into());
        let err = build_alter_sql("f", &cols, &[o.clone()], false).unwrap_err();
        assert!(err.contains("二进制类型且带非纯文本默认值"), "{err}");
        // 显式覆盖默认值时不走该保护分支
        o.default_value = Some("hello".into());
        let sql = build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap();
        assert_eq!(sql, "ALTER TABLE `db`.`t` CHANGE COLUMN `payload` `payload` longblob NULL DEFAULT 'hello'");
    }

    #[test]
    fn multiple_ops_join_with_comma() {
        let cols = vec![col("a", "int(11)", false, None, ""), col("b", "varchar(10)", true, None, "")];
        let mut add = op("add", "c");
        add.ty = Some("decimal(10,2)".into());
        add.nullable = Some(true);
        let mut modify = op("modify", "a");
        modify.ty = Some("int(11)".into());
        modify.nullable = Some(true);
        let sql = build_alter_sql("`db`.`t`", &cols, &[op("drop", "b"), modify, add], false).unwrap();
        assert_eq!(
            sql,
            "ALTER TABLE `db`.`t` DROP COLUMN `b`, CHANGE COLUMN `a` `a` int(11) NULL, ADD COLUMN `c` decimal(10,2) NULL"
        );
    }

    #[test]
    fn alter_params_structured_and_old_full_string_compatible() {
        let mut add = op("add", "c");
        add.ty = Some("INT UNSIGNED".into());
        add.params = Some("10".into());
        add.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[add], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` int(10) unsigned NOT NULL"
        );
        // 旧式完整 ty 字符串（无 params）继续兼容
        let mut old = op("add", "c");
        old.ty = Some("int unsigned".into());
        old.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[old], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `c` int unsigned NULL"
        );
        let mut v = op("add", "v");
        v.ty = Some("VARCHAR".into());
        v.params = Some("100".into());
        v.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[v], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `v` varchar(100) NULL"
        );
        let mut d = op("add", "d");
        d.ty = Some("DECIMAL UNSIGNED".into());
        d.params = Some("10, 2".into());
        d.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &[], &[d], false).unwrap(),
            "ALTER TABLE `db`.`t` ADD COLUMN `d` decimal(10,2) unsigned NULL"
        );
        // 旧全串 ty 已带括号时不得再给 params
        let mut bad = op("add", "c");
        bad.ty = Some("varchar(10)".into());
        bad.params = Some("20".into());
        bad.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &[], &[bad], false).unwrap_err(),
            "第 1 项操作：列类型 varchar(10) 已包含括号参数，不能再指定长度/参数"
        );
        // params 省略或 "" 视为未给：VARCHAR 仍缺必填长度
        let mut v2 = op("add", "v");
        v2.ty = Some("VARCHAR".into());
        v2.params = Some("".into());
        v2.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &[], &[v2], false).unwrap_err(),
            "第 1 项操作：列类型 VARCHAR 必须带长度参数（如 VARCHAR(64)）"
        );
        let mut v3 = op("add", "v");
        v3.ty = Some("VARCHAR".into());
        v3.params = Some("abc".into());
        v3.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &[], &[v3], false).unwrap_err(),
            "第 1 项操作：长度/参数只能包含数字、逗号和空白（如 100 或 10,2）"
        );
    }

    #[test]
    fn modify_omitted_ty_preserves_original_and_params_changes_length() {
        let cols = vec![
            col("n", "int(11) unsigned", false, None, ""),
            col("id", "int(11) unsigned", false, None, "auto_increment"),
            col("name", "varchar(10)", true, None, ""),
            col("e", "enum('a','b')", true, None, ""),
        ];
        // 省略 ty 且无 params：保留原类型/修饰符，只改可空性
        let mut o = op("modify", "n");
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `n` `n` int(11) unsigned NULL"
        );
        // 省略 ty + params：替换括号参数并保留修饰符
        let mut o = op("modify", "n");
        o.params = Some("20".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `n` `n` int(20) unsigned NOT NULL"
        );
        // 自增列：省略 ty + params + 改名，保留 AUTO_INCREMENT
        let mut o = op("modify", "id");
        o.new_name = Some("uid".into());
        o.params = Some("20".into());
        o.nullable = Some(false);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `id` `uid` int(20) unsigned NOT NULL AUTO_INCREMENT"
        );
        // varchar 只改长度，保留字符集/排序规则属性
        let mut o = op("modify", "name");
        o.params = Some("50".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `name` `name` varchar(50) CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci NULL"
        );
        // 新结构化 ty + params（+ 改名）
        let mut o = op("modify", "name");
        o.new_name = Some("title".into());
        o.ty = Some("VARCHAR".into());
        o.params = Some("32".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `name` `title` varchar(32) CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci NULL"
        );
        // 旧式完整 ty 仍兼容
        let mut o = op("modify", "name");
        o.ty = Some("varchar(20)".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("`db`.`t`", &cols, &[o], false).unwrap(),
            "ALTER TABLE `db`.`t` CHANGE COLUMN `name` `name` varchar(20) CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci NULL"
        );
        // 旧全串 ty 已带括号 + params → 拒绝
        let mut o = op("modify", "name");
        o.ty = Some("varchar(10)".into());
        o.params = Some("20".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列类型 varchar(10) 已包含括号参数，不能再指定长度/参数"
        );
        // 省略 ty + params，但原类型不可改参数（enum）→ 拒绝
        let mut o = op("modify", "e");
        o.params = Some("10".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `e` 的原类型 enum('a','b') 不支持修改长度/参数"
        );
        // params 与原参数相同且无其他变更 → 空操作
        let mut o = op("modify", "name");
        o.params = Some("10".into());
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：列 `name` 未发生任何变更（空操作）"
        );
    }

    fn ccol(
        name: &str,
        ty: &str,
        params: Option<&str>,
        auto_increment: bool,
        not_null: bool,
        default: Option<&str>,
    ) -> CreateColumn {
        CreateColumn {
            name: name.into(),
            ty: ty.into(),
            params: params.map(str::to_string),
            auto_increment,
            not_null,
            default_value: default.map(str::to_string),
        }
    }

    fn ctable(ns: &str, table: &str, columns: Vec<CreateColumn>, pk: Option<&[&str]>) -> CreateTableSpec {
        CreateTableSpec {
            ns: ns.into(),
            table: table.into(),
            columns,
            primary_key: pk.map(|p| p.iter().map(|s| s.to_string()).collect()),
        }
    }

    #[test]
    fn create_database_sql_and_validation() {
        assert_eq!(
            build_create_database_sql(&CreateDatabaseSpec { name: "shop".into(), charset: None, collation: None }).unwrap(),
            "CREATE DATABASE `shop`"
        );
        assert_eq!(
            build_create_database_sql(&CreateDatabaseSpec { name: "shop".into(), charset: Some("utf8mb4".into()), collation: None }).unwrap(),
            "CREATE DATABASE `shop` CHARACTER SET utf8mb4"
        );
        assert_eq!(
            build_create_database_sql(&CreateDatabaseSpec { name: "shop".into(), charset: Some("".into()), collation: Some("utf8mb4_bin".into()) }).unwrap(),
            "CREATE DATABASE `shop` COLLATE utf8mb4_bin"
        );
        assert_eq!(
            build_create_database_sql(&CreateDatabaseSpec { name: " shop ".into(), charset: Some("utf8mb4".into()), collation: Some("utf8mb4_general_ci".into()) }).unwrap(),
            "CREATE DATABASE `shop` CHARACTER SET utf8mb4 COLLATE utf8mb4_general_ci"
        );
        assert_eq!(
            build_create_database_sql(&CreateDatabaseSpec { name: "a`b".into(), charset: None, collation: None }).unwrap(),
            "CREATE DATABASE `a``b`"
        );
        let long_name = "x".repeat(65);
        for bad in ["", "   ", "a\u{1}b", long_name.as_str()] {
            assert!(build_create_database_sql(&CreateDatabaseSpec { name: bad.into(), charset: None, collation: None }).is_err(), "{bad:?}");
        }
        for cs in ["utf8mb4; DROP DATABASE x", "utf-8", "utf 8", "`x`"] {
            assert!(build_create_database_sql(&CreateDatabaseSpec { name: "shop".into(), charset: Some(cs.into()), collation: None }).is_err(), "{cs:?}");
        }
        for coll in ["utf8mb4_bin; --", "utf8mb4-bin", "a b"] {
            assert!(build_create_database_sql(&CreateDatabaseSpec { name: "shop".into(), charset: Some("utf8mb4".into()), collation: Some(coll.into()) }).is_err(), "{coll:?}");
        }
    }

    #[test]
    fn create_table_sql_snapshot_and_literal_defaults() {
        let spec = ctable(
            "shop",
            "users",
            vec![
                ccol("id", "INT UNSIGNED", Some("10"), true, false, None),
                ccol("name", "VARCHAR", Some("64"), false, true, None),
                ccol("age", "INT", None, false, false, Some("0")),
                ccol("note", "VARCHAR", Some("20"), false, false, Some("x")),
                ccol("created_at", "DATETIME", None, false, false, Some("CURRENT_TIMESTAMP")),
                ccol("bits", "BIT", Some("4"), false, true, Some("0b0101")),
                ccol("bin", "VARBINARY", Some("4"), false, true, Some("0xAB")),
                ccol("empty", "VARCHAR", Some("10"), false, false, Some("")),
            ],
            Some(&["id"]),
        );
        let want = r#"CREATE TABLE `shop`.`users` (
  `id` int(10) unsigned NOT NULL AUTO_INCREMENT,
  `name` varchar(64) NOT NULL,
  `age` int NULL DEFAULT '0',
  `note` varchar(20) NULL DEFAULT 'x',
  `created_at` datetime NULL DEFAULT CURRENT_TIMESTAMP,
  `bits` bit(4) NOT NULL DEFAULT b'0101',
  `bin` varbinary(4) NOT NULL DEFAULT 0xAB,
  `empty` varchar(10) NULL DEFAULT '',
  PRIMARY KEY (`id`)
) ENGINE=InnoDB"#;
        assert_eq!(build_create_table_sql(&spec, false).unwrap(), want);

        // 复合主键按给定顺序；非自增主键列即使 notNull=false 也复核为 NOT NULL
        let spec2 = ctable(
            "d",
            "t",
            vec![
                ccol("b", "VARCHAR", Some("10"), false, false, None),
                ccol("a", "INT", None, false, false, None),
                ccol("c", "TEXT", None, false, false, None),
            ],
            Some(&["b", "a"]),
        );
        assert_eq!(
            build_create_table_sql(&spec2, false).unwrap(),
            "CREATE TABLE `d`.`t` (\n  `b` varchar(10) NOT NULL,\n  `a` int NOT NULL,\n  `c` text NULL,\n  PRIMARY KEY (`b`, `a`)\n) ENGINE=InnoDB"
        );

        // 反斜杠默认值按 sql_mode 的两种转义口径编码；dry-run 与执行使用同一函数
        let spec3 = ctable(
            "d",
            "t",
            vec![ccol("a", "VARCHAR", Some("10"), false, false, Some("a\\b"))],
            None,
        );
        assert!(build_create_table_sql(&spec3, false).unwrap().contains(r"DEFAULT 'a\\b'"));
        assert!(build_create_table_sql(&spec3, true).unwrap().contains(r"DEFAULT 'a\b'"));

        // 主键缺省/空数组 = 不建主键
        let spec4 = ctable("d", "t", vec![ccol("a", "INT", None, false, false, None)], Some(&[]));
        assert_eq!(
            build_create_table_sql(&spec4, false).unwrap(),
            "CREATE TABLE `d`.`t` (\n  `a` int NULL\n) ENGINE=InnoDB"
        );
    }

    #[test]
    fn create_table_rejects_invalid_specs() {
        let base_col = || ccol("a", "INT", None, false, false, None);
        assert_eq!(
            build_create_table_sql(&ctable("d", "t", vec![], None), false).unwrap_err(),
            "至少需要定义 1 列"
        );
        let long_table = "x".repeat(65);
        for (ns, table) in [("", "t"), ("d", ""), ("d;x", ""), ("d", "t\u{1}"), ("d", long_table.as_str())] {
            assert!(build_create_table_sql(&ctable(ns, table, vec![base_col()], None), false).is_err(), "{ns:?}.{table:?}");
        }
        let empty_name = build_create_table_sql(&ctable("d", "t", vec![ccol("", "INT", None, false, false, None)], None), false).unwrap_err();
        assert!(empty_name.contains("第 1 列：非法列名"), "{empty_name}");
        let dup = build_create_table_sql(
            &ctable("d", "t", vec![ccol("a", "INT", None, false, false, None), ccol("A", "INT", None, false, false, None)], None),
            false,
        )
        .unwrap_err();
        assert_eq!(dup, "列名重复：A");
        let bad_ty = build_create_table_sql(&ctable("d", "t", vec![ccol("a", "ENUM", None, false, false, None)], None), false).unwrap_err();
        assert!(bad_ty.starts_with("第 1 列：") && bad_ty.contains("列类型不能为空") == false, "{bad_ty}");
        assert!(bad_ty.contains("不支持的列类型"), "{bad_ty}");
        let varchar_missing = build_create_table_sql(&ctable("d", "t", vec![ccol("a", "VARCHAR", None, false, false, None)], None), false).unwrap_err();
        assert!(varchar_missing.contains("必须带长度参数"), "{varchar_missing}");
        let bad_params = build_create_table_sql(&ctable("d", "t", vec![ccol("a", "VARCHAR", Some("x"), false, false, None)], None), false).unwrap_err();
        assert!(bad_params.contains("长度/参数只能包含数字"), "{bad_params}");

        // 自增：必须在主键、仅整数、不能带默认值、最多一个
        let auto_no_pk = build_create_table_sql(&ctable("d", "t", vec![ccol("id", "INT", None, true, false, None)], None), false).unwrap_err();
        assert_eq!(auto_no_pk, "第 1 列：自增列必须同时设为主键");
        let auto_not_int = build_create_table_sql(
            &ctable("d", "t", vec![ccol("id", "DECIMAL", Some("10,2"), true, false, None)], Some(&["id"])),
            false,
        )
        .unwrap_err();
        assert_eq!(auto_not_int, "第 1 列：仅整数类型可设自增");
        let auto_default = build_create_table_sql(
            &ctable("d", "t", vec![ccol("id", "INT", None, true, false, Some("1"))], Some(&["id"])),
            false,
        )
        .unwrap_err();
        assert_eq!(auto_default, "第 1 列：自增列不能设置默认值");
        let two_auto = build_create_table_sql(
            &ctable(
                "d",
                "t",
                vec![ccol("a", "INT", None, true, false, None), ccol("b", "BIGINT", None, true, false, None)],
                Some(&["a", "b"]),
            ),
            false,
        )
        .unwrap_err();
        assert_eq!(two_auto, "自增列只能有一个");

        // 主键：不存在/空名/重复
        let pk_missing = build_create_table_sql(&ctable("d", "t", vec![base_col()], Some(&["zzz"])), false).unwrap_err();
        assert_eq!(pk_missing, "主键列 zzz 不存在");
        let pk_empty = build_create_table_sql(&ctable("d", "t", vec![base_col()], Some(&[""])), false).unwrap_err();
        assert_eq!(pk_empty, "主键列名不能为空");
        let pk_dup = build_create_table_sql(&ctable("d", "t", vec![base_col()], Some(&["a", "A"])), false).unwrap_err();
        assert_eq!(pk_dup, "主键列重复：A");

        // 默认值非法（BIT 字面值）
        let bad_default = build_create_table_sql(
            &ctable("d", "t", vec![ccol("bits", "BIT", Some("4"), false, true, Some("0101"))], None),
            false,
        )
        .unwrap_err();
        assert!(bad_default.contains("BIT 列默认值应写成"), "{bad_default}");
    }
}
