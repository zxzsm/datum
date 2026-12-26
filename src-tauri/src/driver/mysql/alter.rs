use std::collections::HashSet;

use crate::dto::{AlterOp, AlterReq, AlterResult};
use crate::error::AppError;
use super::conn::MySqlSession;
use super::meta::read_col_defs;
use super::sql::{
    binary_default_unsafe, encode_default, esc_id, ident_ok, norm_type, rebuild_col_def,
    rebuild_generated_def, type_base, validate_type, ColDef,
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
                let ty = validate_type(ty_in).map_err(|e| format!("{}：{}", label, e))?;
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
                let ty_in = o
                    .ty
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("{}：修改列 {} 缺少列类型", label, esc_id(&cur.name)))?;
                let nullable = o.nullable.ok_or_else(|| {
                    format!("{}：修改列 {} 缺少 nullable", label, esc_id(&cur.name))
                })?;
                let up = cur.extra.to_ascii_uppercase();
                let generated = up.contains("VIRTUAL GENERATED") || up.contains("STORED GENERATED");
                let auto_inc = up.contains("AUTO_INCREMENT");
                let type_same = norm_type(ty_in) == norm_type(&cur.column_type);
                let new_ty = if type_same {
                    cur.column_type.clone()
                } else {
                    validate_type(ty_in).map_err(|e| format!("{}：{}", label, e))?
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
        // 缺 ty / 缺 nullable
        let mut o = op("modify", "a");
        o.nullable = Some(true);
        assert_eq!(
            build_alter_sql("f", &cols, &[o], false).unwrap_err(),
            "第 1 项操作：修改列 `a` 缺少列类型"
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
}
