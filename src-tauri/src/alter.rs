use serde::{Deserialize, Serialize};
use sqlx::mysql::MySqlPool;
use sqlx::Row;
use std::collections::HashSet;

use crate::db::{esc_id, pool_of_single};

/* ============ 表结构修改（alter_table：列级 ALTER，dry-run / 执行） ============ */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AlterOp {
    op: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    new_name: Option<String>,
    #[serde(default)]
    ty: Option<String>,
    #[serde(default)]
    nullable: Option<bool>,
    /// None（缺省或 null）= 无默认值；Some("") = 空字符串默认值
    #[serde(default, rename = "default")]
    default_value: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct AlterResult {
    sql: String,
    executed: bool,
}

/// information_schema.COLUMNS 一行的完整列定义（仅读取；不修改任何列定义）
struct ColDef {
    name: String,
    column_type: String,
    nullable: bool,
    default: Option<String>,
    extra: String,
    comment: String,
    charset: Option<String>,
    collation: Option<String>,
    generation_expression: String,
}

/// 标识符校验：非空、≤64 字符、无控制字符、首尾无空白；拼入 SQL 时一律再经 esc_id 转义
pub(crate) fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 64 && s.trim() == s && !s.chars().any(|c| c.is_control())
}

/// 类型比较口径：引号外忽略大小写与空白，引号内（enum/set 值等）原样保留
fn norm_type(s: &str) -> String {
    let mut out = String::new();
    let mut quote = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if quote {
            out.push(c);
            if c == '\'' {
                if it.peek() == Some(&'\'') {
                    out.push(it.next().unwrap());
                } else {
                    quote = false;
                }
            }
        } else if c == '\'' {
            quote = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn type_base(ty: &str) -> String {
    ty.trim()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn is_char_base(base: &str) -> bool {
    matches!(
        base,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set"
    )
}

fn is_binary_base(base: &str) -> bool {
    matches!(
        base,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob"
    )
}

fn is_word(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 严格校验用户可编辑的列类型：白名单基础类型 + 纯数字括号参数 + unsigned/signed/zerofill 修饰符；
/// 不接受引号/反引号/分号/注释/字符集子句，杜绝经由类型字段拼入任意 SQL
fn validate_type(input: &str) -> Result<String, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("列类型不能为空".into());
    }
    let base: String = raw
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase();
    let int_family = matches!(
        base.as_str(),
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint"
    );
    let num_family = int_family
        || matches!(
            base.as_str(),
            "decimal" | "numeric" | "dec" | "fixed" | "float" | "double" | "real"
        );
    let simple = [
        "bit",
        "bool",
        "boolean",
        "char",
        "varchar",
        "tinytext",
        "text",
        "mediumtext",
        "longtext",
        "binary",
        "varbinary",
        "tinyblob",
        "blob",
        "mediumblob",
        "longblob",
        "date",
        "datetime",
        "timestamp",
        "time",
        "year",
        "json",
        "geometry",
        "point",
        "linestring",
        "polygon",
        "multipoint",
        "multilinestring",
        "multipolygon",
        "geometrycollection",
        "geomcollection",
    ];
    if !num_family && !simple.contains(&base.as_str()) {
        return Err(format!(
            "不支持的列类型：{}（仅支持常见 MySQL 列类型）",
            raw
        ));
    }
    let b = raw.as_bytes();
    let mut i = base.len();
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut params = String::new();
    if i < b.len() && b[i] == b'(' {
        let close = raw[i + 1..]
            .find(')')
            .ok_or_else(|| format!("列类型 {} 的括号未闭合", raw))?
            + i
            + 1;
        let mut nums = Vec::new();
        for part in raw[i + 1..close].split(',') {
            let p = part.trim();
            if p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()) {
                return Err(format!(
                    "列类型 {} 的括号参数只能是数字（如 VARCHAR(64)、DECIMAL(10,2)）",
                    raw
                ));
            }
            nums.push(p.to_string());
        }
        let param_ok = match base.as_str() {
            "tinytext" | "text" | "mediumtext" | "longtext" | "tinyblob" | "blob"
            | "mediumblob" | "longblob" | "date" | "json" | "bool" | "boolean" | "geometry"
            | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
            | "multipolygon" | "geometrycollection" | "geomcollection" => false,
            "decimal" | "numeric" | "dec" | "fixed" | "float" | "double" | "real" => {
                nums.len() == 1 || nums.len() == 2
            }
            _ => nums.len() == 1,
        };
        if !param_ok {
            return Err(format!("列类型 {} 的参数个数不合法", raw));
        }
        params = format!("({})", nums.join(","));
        i = close + 1;
    }
    // MySQL 的 VARCHAR / VARBINARY 必须带长度；dry-run 阶段就拒绝裸类型，避免"预览通过、执行才报错"
    if matches!(base.as_str(), "varchar" | "varbinary") && params.is_empty() {
        return Err(format!(
            "列类型 {} 必须带长度参数（如 {}(64)）",
            raw,
            base.to_ascii_uppercase()
        ));
    }
    let mut mods: Vec<&str> = Vec::new();
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        let word = raw[start..i].to_ascii_lowercase();
        let m = match word.as_str() {
            "unsigned" if num_family => "unsigned",
            "signed" if num_family => "signed",
            "zerofill" if num_family => "zerofill",
            _ => return Err(format!(
                "列类型 {} 含不支持的修饰符或内容；字符集/排序规则/注释等不支持通过类型字段修改",
                raw
            )),
        };
        mods.push(m);
    }
    let mut out = format!("{}{}", base, params);
    for m in mods {
        out.push(' ');
        out.push_str(m);
    }
    Ok(out)
}

/// 按会话 sql_mode 生成 MySQL 字符串字面量（单引号双写两种模式通用；反斜杠/控制字符仅在非 NO_BACKSLASH_ESCAPES 时转义）
fn sql_str_lit(s: &str, no_backslash: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' if !no_backslash => out.push_str("\\\\"),
            '\0' if !no_backslash => out.push_str("\\0"),
            '\n' if !no_backslash => out.push_str("\\n"),
            '\r' if !no_backslash => out.push_str("\\r"),
            '\u{1a}' if !no_backslash => out.push_str("\\Z"),
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// CURRENT_TIMESTAMP[([n])]（忽略大小写/首尾空白）→ 规范化表达式；其余返回 None
fn current_timestamp_expr(v: &str) -> Option<String> {
    let t = v.trim();
    if !t
        .as_bytes()
        .get(..17)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"CURRENT_TIMESTAMP"))
    {
        return None;
    }
    let rest = &t[17..];
    if rest.is_empty() {
        return Some("CURRENT_TIMESTAMP".into());
    }
    let r = rest.strip_prefix('(')?.strip_suffix(')')?;
    if r.is_empty() || !r.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("CURRENT_TIMESTAMP({})", r))
}

/// 把请求里的默认值（字面值，非原始 SQL）按列类型编码为 DEFAULT 子句右侧的 SQL 片段
fn encode_default(ty: &str, value: &str, no_backslash: bool) -> Result<String, String> {
    let base = type_base(ty);
    if base == "bit" {
        let t = value.trim();
        let tb = t.as_bytes();
        let bits: &str = if tb.len() >= 3
            && (tb[0] == b'b' || tb[0] == b'B')
            && tb[1] == b'\''
            && t.ends_with('\'')
        {
            &t[2..t.len() - 1]
        } else if t.len() > 2 && (t.starts_with("0b") || t.starts_with("0B")) {
            &t[2..]
        } else {
            return Err(format!("BIT 列默认值应写成 b'0101' 形式：{}", value));
        };
        if bits.is_empty() || !bits.bytes().all(|c| c == b'0' || c == b'1') {
            return Err(format!("BIT 列默认值只能包含 0/1：{}", value));
        }
        return Ok(format!("b'{}'", bits));
    }
    if matches!(base.as_str(), "timestamp" | "datetime") {
        if let Some(e) = current_timestamp_expr(value) {
            return Ok(e);
        }
    }
    if is_binary_base(&base) {
        let t = value.trim();
        let hex_ok = (t.starts_with("0x") || t.starts_with("0X"))
            && t.len() > 2
            && (t.len() - 2) % 2 == 0
            && t[2..].bytes().all(|c| c.is_ascii_hexdigit());
        let x_ok = t.len() >= 3
            && (t.starts_with("X'") || t.starts_with("x'"))
            && t.ends_with('\'')
            && (t.len() - 3) % 2 == 0
            && t[2..t.len() - 1].bytes().all(|c| c.is_ascii_hexdigit());
        if hex_ok || x_ok {
            return Ok(t.to_string());
        }
    }
    Ok(sql_str_lit(value, no_backslash))
}

/// MySQL 5.7 的 information_schema / SHOW CREATE 对含非法 UTF-8 字节的二进制默认值会截断/替换为 '?'；
/// 这类默认值原样保留会悄悄改坏，宁可拒绝修改该列。
/// ponytail: 仅拦二进制类型的非纯文本默认值；升级路径是要求用户显式重填默认值（覆盖默认值时不走此分支）。
fn binary_default_unsafe(base: &str, cur_default: &str) -> bool {
    is_binary_base(base) && cur_default.bytes().any(|b| !(0x20..=0x7e).contains(&b))
}

/// 用新的类型/可空/默认值重建完整列定义；未修改属性（字符集、排序规则、ON UPDATE、AUTO_INCREMENT、注释）从当前定义原样保留
fn rebuild_col_def(
    cur: &ColDef,
    new_ty: &str,
    nullable: bool,
    default_lit: Option<&str>,
    no_backslash: bool,
) -> String {
    let mut d = new_ty.to_string();
    if is_char_base(&type_base(new_ty)) {
        if let Some(cs) = cur.charset.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" CHARACTER SET {}", cs));
        }
        if let Some(coll) = cur.collation.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" COLLATE {}", coll));
        }
    }
    d.push_str(if nullable { " NULL" } else { " NOT NULL" });
    if let Some(lit) = default_lit {
        d.push_str(" DEFAULT ");
        d.push_str(lit);
    }
    let up = cur.extra.to_ascii_uppercase();
    if let Some(p) = up.find("ON UPDATE ") {
        let rest = cur.extra[p + 10..].trim();
        if !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'(' || b == b')')
        {
            d.push_str(" ON UPDATE ");
            d.push_str(rest);
        }
    }
    if up.contains("AUTO_INCREMENT") {
        d.push_str(" AUTO_INCREMENT");
    }
    if !cur.comment.is_empty() {
        d.push_str(" COMMENT ");
        d.push_str(&sql_str_lit(&cur.comment, no_backslash));
    }
    d
}

/// 生成列定义重建（用于仅重命名生成列）：保留生成表达式、VIRTUAL/STORED、字符集/排序规则、注释
fn rebuild_generated_def(cur: &ColDef, no_backslash: bool) -> String {
    let mut d = cur.column_type.clone();
    if is_char_base(&type_base(&cur.column_type)) {
        if let Some(cs) = cur.charset.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" CHARACTER SET {}", cs));
        }
        if let Some(coll) = cur.collation.as_deref().filter(|s| is_word(s)) {
            d.push_str(&format!(" COLLATE {}", coll));
        }
    }
    let up = cur.extra.to_ascii_uppercase();
    let kind = if up.contains("STORED GENERATED") {
        "STORED"
    } else {
        "VIRTUAL"
    };
    d.push_str(&format!(
        " GENERATED ALWAYS AS ({}) {}",
        cur.generation_expression, kind
    ));
    if !cur.comment.is_empty() {
        d.push_str(" COMMENT ");
        d.push_str(&sql_str_lit(&cur.comment, no_backslash));
    }
    d
}

async fn read_col_defs(pool: &MySqlPool, db: &str, table: &str) -> Result<Vec<ColDef>, String> {
    let rows = sqlx::query(
        "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT, CHARACTER_SET_NAME, COLLATION_NAME, GENERATION_EXPRESSION \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(db)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        let opt = |name: &str| -> Result<Option<String>, String> {
            r.try_get::<Option<String>, _>(name)
                .map_err(|e| format!("读取列定义失败（{}）：{}", name, e))
        };
        let name =
            opt("COLUMN_NAME")?.ok_or_else(|| "读取列定义失败：COLUMN_NAME 为空".to_string())?;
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

fn alter_exec_err(e: &sqlx::Error) -> String {
    if let sqlx::Error::Database(db) = e {
        if let Some(m) = db.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>() {
            return match m.number() {
                1044 | 1142 => format!("无权限修改表结构：{}", e),
                1290 => format!("数据库处于只读状态，无法修改表结构：{}", e),
                _ => format!("执行 ALTER TABLE 失败：{}", e),
            };
        }
    }
    format!("执行 ALTER TABLE 失败：{}", e)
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
            _ => unreachable!("op 已在 alter_table_impl 预校验"),
        }
    }
    Ok(format!("ALTER TABLE {} {}", full, clauses.join(", ")))
}

async fn alter_table_impl(
    host: &str,
    port: u16,
    user: &str,
    password: &str,
    db: &str,
    table: &str,
    ops: &[AlterOp],
    dry_run: bool,
) -> Result<AlterResult, String> {
    if ops.is_empty() {
        return Err("没有要执行的表结构变更（ops 为空）".into());
    }
    if !ident_ok(db) || !ident_ok(table) {
        return Err("非法标识符：库名/表名不能为空、不能含控制字符、长度不超过 64".into());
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
            return Err(format!(
                "不支持索引/外键操作（{}）：仅支持列级操作 add / drop / modify",
                o.op
            ));
        }
        return Err(format!(
            "不支持的操作：{}（仅支持列级操作 add / drop / modify）",
            o.op
        ));
    }
    let pool = pool_of_single(host, port, user, password, Some(db)).await?;
    let result: Result<AlterResult, String> = async {
        let table_type: Option<String> =
            sqlx::query_scalar("SELECT TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?")
                .bind(db)
                .bind(table)
                .fetch_optional(&pool)
                .await
                .map_err(|e| e.to_string())?;
        let tt = match table_type {
            Some(t) => t,
            None => return Err(format!("表 {}.{} 不存在", esc_id(db), esc_id(table))),
        };
        if !tt.eq_ignore_ascii_case("BASE TABLE") {
            return Err(if tt.to_ascii_uppercase().contains("VIEW") {
                format!("视图 {}.{} 是只读的，不支持修改表结构", esc_id(db), esc_id(table))
            } else {
                format!("{}.{} 的类型为 {}，不支持修改表结构", esc_id(db), esc_id(table), tt)
            });
        }
        let cols = read_col_defs(&pool, db, table).await?;
        let sql_mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode").fetch_one(&pool).await.map_err(|e| e.to_string())?;
        let no_backslash = sql_mode.to_ascii_uppercase().contains("NO_BACKSLASH_ESCAPES");
        let full = format!("{}.{}", esc_id(db), esc_id(table));
        let sql = build_alter_sql(&full, &cols, ops, no_backslash)?;
        if dry_run {
            return Ok(AlterResult { sql, executed: false });
        }
        // prepared 单语句协议执行 DDL：天然拒绝多语句；所有标识符已 esc_id，类型/默认值已严格校验或编码
        sqlx::query(&sql).execute(&pool).await.map_err(|e| alter_exec_err(&e))?;
        Ok(AlterResult { sql, executed: true })
    }
    .await;
    pool.close().await;
    result
}

/// 表结构修改：dry_run=true 仅校验并返回 SQL 预览；dry_run=false 执行同一条单语句 ALTER TABLE
#[tauri::command]
pub(crate) async fn alter_table(
    host: String,
    port: u16,
    user: String,
    password: String,
    db: String,
    table: String,
    ops: Vec<AlterOp>,
    dry_run: bool,
) -> Result<AlterResult, String> {
    alter_table_impl(&host, port, &user, &password, &db, &table, &ops, dry_run).await
}
