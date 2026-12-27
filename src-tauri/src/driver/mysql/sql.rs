/* ============ MySQL SQL 生成/校验纯函数（标识符引用、类型、默认值、分号检测） ============ */

/// 反引号引用标识符（内部反引号双写）
pub(crate) fn esc_id(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

/// 标识符校验：非空、≤64 字符、无控制字符、首尾无空白；拼入 SQL 时一律再经 esc_id 转义
pub(crate) fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 64 && s.trim() == s && !s.chars().any(|c| c.is_control())
}

/// 引号感知的顶层分号检测：单引号/双引号/反引号内部（含 ''/""/`` 双写转义）的分号放行；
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

/// information_schema.COLUMNS 一行的完整列定义（仅读取；不修改任何列定义）
pub(crate) struct ColDef {
    pub(crate) name: String,
    pub(crate) column_type: String,
    pub(crate) nullable: bool,
    pub(crate) default: Option<String>,
    pub(crate) extra: String,
    pub(crate) comment: String,
    pub(crate) charset: Option<String>,
    pub(crate) collation: Option<String>,
    pub(crate) generation_expression: String,
}

/// 类型比较口径：引号外忽略大小写与空白，引号内（enum/set 值等）原样保留
pub(crate) fn norm_type(s: &str) -> String {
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

pub(crate) fn type_base(ty: &str) -> String {
    ty.trim()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase()
}

pub(crate) fn is_char_base(base: &str) -> bool {
    matches!(
        base,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set"
    )
}

pub(crate) fn is_binary_base(base: &str) -> bool {
    matches!(
        base,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob"
    )
}

pub(crate) fn is_word(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 严格校验用户可编辑的列类型：白名单基础类型 + 纯数字括号参数 + unsigned/signed/zerofill 修饰符；
/// 不接受引号/反引号/分号/注释/字符集子句，杜绝经由类型字段拼入任意 SQL
pub(crate) fn validate_type(input: &str) -> Result<String, String> {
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

/// 把完整类型串拆为 (基名, 括号内参数, 括号后修饰符)；仅做语法切分，合法性由 validate_type 判定
pub(crate) fn split_type_parts(ty: &str) -> (String, String, String) {
    let raw = ty.trim();
    let base_end = raw
        .bytes()
        .position(|b| !b.is_ascii_alphabetic())
        .unwrap_or(raw.len());
    let base = &raw[..base_end];
    let full_rest = &raw[base_end..];
    let mut rest = full_rest.trim_start();
    let mut params = String::new();
    if rest.starts_with('(') {
        if let Some(close) = rest.find(')') {
            params = rest[1..close].to_string();
            rest = rest[close + 1..].trim_start();
        }
    }
    (base.to_string(), params, rest.to_string())
}

/// 校验并规范化纯数字逗号参数列表（允许逗号/首尾空白，规范为无空格形式）；空串返回空串
pub(crate) fn normalize_params(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(String::new());
    }
    let mut parts = Vec::new();
    for seg in t.split(',') {
        let p = seg.trim();
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err("长度/参数只能包含数字、逗号和空白（如 100 或 10,2）".into());
        }
        parts.push(p);
    }
    Ok(parts.join(","))
}

/// 结构化类型组装：ty 为基名+修饰符（如 "INT UNSIGNED"）或旧式全串；params 非空时插在基名与修饰符之间。
/// ty 已带括号时不得再给 params（否则 InvalidInput）；组装后一律走 validate_type 严格校验。
pub(crate) fn assemble_type(ty: &str, params: Option<&str>) -> Result<String, String> {
    let raw = ty.trim();
    if raw.is_empty() {
        return Err("列类型不能为空".into());
    }
    let p = normalize_params(params.unwrap_or(""))?;
    if p.is_empty() {
        return validate_type(raw);
    }
    if raw.contains('(') {
        return Err(format!("列类型 {} 已包含括号参数，不能再指定长度/参数", raw));
    }
    let (base, _existing, mods) = split_type_parts(raw);
    if base.is_empty() {
        return validate_type(raw);
    }
    let assembled = if mods.is_empty() {
        format!("{}({})", base, p)
    } else {
        format!("{}({}) {}", base, p, mods)
    };
    validate_type(&assembled)
}

/// 保留原类型时是否允许修改长度参数：原类型已有纯数字括号，或基名属于可带可选长度参数的常见类型
pub(crate) fn orig_params_editable(ty: &str) -> bool {
    let (base, params, _mods) = split_type_parts(ty);
    if !params.trim().is_empty() {
        return normalize_params(&params).is_ok();
    }
    matches!(
        base.to_ascii_lowercase().as_str(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "integer"
            | "bigint"
            | "decimal"
            | "numeric"
            | "float"
            | "double"
            | "real"
            | "char"
            | "varchar"
            | "binary"
            | "varbinary"
            | "bit"
            | "year"
            | "datetime"
            | "timestamp"
            | "time"
    )
}

/// 保留原类型并替换/插入长度参数：保留基名与修饰符（如 unsigned/zerofill），随后走 validate_type
pub(crate) fn orig_with_params(ty: &str, params: &str) -> Result<String, String> {
    let p = normalize_params(params)?;
    if p.is_empty() {
        return Ok(ty.trim().to_string());
    }
    if !orig_params_editable(ty) {
        return Err(format!("列类型 {} 不支持修改长度/参数", ty));
    }
    let (base, _existing, mods) = split_type_parts(ty);
    if base.is_empty() {
        return Err(format!("列类型 {} 不支持修改长度/参数", ty));
    }
    let assembled = if mods.is_empty() {
        format!("{}({})", base, p)
    } else {
        format!("{}({}) {}", base, p, mods)
    };
    validate_type(&assembled)
}

/// 按会话 sql_mode 生成 MySQL 字符串字面量（单引号双写两种模式通用；反斜杠/控制字符仅在非 NO_BACKSLASH_ESCAPES 时转义）
pub(crate) fn sql_str_lit(s: &str, no_backslash: bool) -> String {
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
pub(crate) fn current_timestamp_expr(v: &str) -> Option<String> {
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
pub(crate) fn encode_default(ty: &str, value: &str, no_backslash: bool) -> Result<String, String> {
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
pub(crate) fn binary_default_unsafe(base: &str, cur_default: &str) -> bool {
    is_binary_base(base) && cur_default.bytes().any(|b| !(0x20..=0x7e).contains(&b))
}

/// 用新的类型/可空/默认值重建完整列定义；未修改属性（字符集、排序规则、ON UPDATE、AUTO_INCREMENT、注释）从当前定义原样保留
pub(crate) fn rebuild_col_def(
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
pub(crate) fn rebuild_generated_def(cur: &ColDef, no_backslash: bool) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_id_plain_backtick_and_unicode() {
        assert_eq!(esc_id("users"), "`users`");
        assert_eq!(esc_id("a`b"), "`a``b`");
        assert_eq!(esc_id("表 名"), "`表 名`");
        assert_eq!(esc_id("``"), "``````");
    }

    #[test]
    fn ident_ok_limits() {
        assert!(ident_ok("t"));
        assert!(ident_ok("表_1"));
        assert!(ident_ok(&"a".repeat(64)));
        assert!(!ident_ok(&"a".repeat(65)));
        assert!(!ident_ok(""));
        assert!(!ident_ok(" t"));
        assert!(!ident_ok("t "));
        assert!(!ident_ok("a\nb"));
        assert!(!ident_ok("a\0b"));
    }

    #[test]
    fn top_level_semicolon_rules() {
        assert!(!has_top_level_semicolon("a = 1"));
        assert!(has_top_level_semicolon("a = 1; b = 2"));
        assert!(has_top_level_semicolon("a = 1;"));
        assert!(!has_top_level_semicolon("a = ';'"));
        assert!(!has_top_level_semicolon("a = \";\""));
        assert!(!has_top_level_semicolon("a = `;`"));
        assert!(has_top_level_semicolon("a = 'x'; b = 2"));
        assert!(!has_top_level_semicolon("a = 'it''s;ok'"));
        assert!(!has_top_level_semicolon("a = \"a\"\";b\""));
        assert!(!has_top_level_semicolon("a = `c``;d`"));
        // 反斜杠不作为转义：'a\' 在第二个单引号处闭合，随后分号位于引号外
        assert!(has_top_level_semicolon("a = 'a\\'; b = 2"));
        // 未闭合引号内分号仍不命中
        assert!(!has_top_level_semicolon("a = ';"));
    }

    #[test]
    fn validate_type_whitelist_and_normalization() {
        assert_eq!(validate_type("int").unwrap(), "int");
        assert_eq!(validate_type("INT UNSIGNED").unwrap(), "int unsigned");
        assert_eq!(validate_type("  BigInt  zerofill  ").unwrap(), "bigint zerofill");
        assert_eq!(validate_type("INT(11) SIGNED").unwrap(), "int(11) signed");
        assert_eq!(validate_type("VARCHAR(64)").unwrap(), "varchar(64)");
        assert_eq!(validate_type("VARCHAR ( 64 )").unwrap(), "varchar(64)");
        assert_eq!(validate_type("varchar( 64 )").unwrap(), "varchar(64)");
        assert_eq!(validate_type("DECIMAL(10,2) UNSIGNED").unwrap(), "decimal(10,2) unsigned");
        assert_eq!(validate_type("decimal(10)").unwrap(), "decimal(10)");
        assert_eq!(validate_type("char(1)").unwrap(), "char(1)");
        assert_eq!(validate_type("datetime(3)").unwrap(), "datetime(3)");
        assert_eq!(validate_type("timestamp").unwrap(), "timestamp");
        assert_eq!(validate_type("bit(8)").unwrap(), "bit(8)");
        assert_eq!(validate_type("varbinary(16)").unwrap(), "varbinary(16)");
        assert_eq!(validate_type("json").unwrap(), "json");
        assert_eq!(validate_type("geometry").unwrap(), "geometry");
        assert_eq!(validate_type("float(10,2)").unwrap(), "float(10,2)");
        assert_eq!(validate_type("double").unwrap(), "double");
        // 重复修饰符沿用既有行为（交给服务器判定）
        assert_eq!(validate_type("int UNSIGNED UNSIGNED").unwrap(), "int unsigned unsigned");
        assert_eq!(validate_type("int(10) unsigned unsigned").unwrap(), "int(10) unsigned unsigned");
    }

    #[test]
    fn validate_type_rejections() {
        assert_eq!(validate_type("").unwrap_err(), "列类型不能为空");
        assert_eq!(validate_type("   ").unwrap_err(), "列类型不能为空");
        for bad in [
            "enum('a','b')",
            "set('a')",
            "int character set utf8mb4",
            "int charset utf8",
            "varchar(10) unsigned",
            "int; drop table t",
            "int -- x",
            "int /* x */",
            "varchar",
            "varbinary",
            "varchar(abc)",
            "varchar()",
            "int(10,2)",
            "text(10)",
            "json(1)",
            "decimal(10,2,3)",
            "int(10",
            "int\u{00A0}unsigned",
        ] {
            assert!(validate_type(bad).is_err(), "expected error: {bad}");
        }
        assert_eq!(
            validate_type("enum('a')").unwrap_err(),
            "不支持的列类型：enum('a')（仅支持常见 MySQL 列类型）"
        );
        assert_eq!(
            validate_type("varchar").unwrap_err(),
            "列类型 varchar 必须带长度参数（如 VARCHAR(64)）"
        );
        assert_eq!(
            validate_type("varchar(x)").unwrap_err(),
            "列类型 varchar(x) 的括号参数只能是数字（如 VARCHAR(64)、DECIMAL(10,2)）"
        );
        assert_eq!(validate_type("text(10)").unwrap_err(), "列类型 text(10) 的参数个数不合法");
        assert_eq!(
            validate_type("int charset utf8").unwrap_err(),
            "列类型 int charset utf8 含不支持的修饰符或内容；字符集/排序规则/注释等不支持通过类型字段修改"
        );
    }

    #[test]
    fn norm_type_ignores_case_and_space_outside_quotes() {
        assert_eq!(norm_type("VARCHAR(64)"), norm_type("varchar ( 64 )"));
        assert_eq!(norm_type("INT UNSIGNED"), "intunsigned");
        assert_eq!(norm_type("Decimal(10, 2)"), "decimal(10,2)");
        assert_eq!(norm_type("enum('A','b')"), "enum('A','b')");
        assert_ne!(norm_type("enum('A')"), norm_type("enum('a')"));
        assert_eq!(norm_type("enum('A B','x''y')"), "enum('A B','x''y')");
        assert_eq!(type_base("  Varchar(10)"), "varchar");
    }

    #[test]
    fn string_literal_escaping_both_modes() {
        assert_eq!(sql_str_lit("abc", false), "'abc'");
        assert_eq!(sql_str_lit("a'b", false), "'a''b'");
        assert_eq!(sql_str_lit("a\\b", false), "'a\\\\b'");
        assert_eq!(sql_str_lit("a\nb", false), "'a\\nb'");
        assert_eq!(sql_str_lit("a\rb", false), "'a\\rb'");
        assert_eq!(sql_str_lit("a\0b", false), "'a\\0b'");
        assert_eq!(sql_str_lit("a\u{1a}b", false), "'a\\Zb'");
        assert_eq!(sql_str_lit("", false), "''");
        assert_eq!(sql_str_lit("a'b", true), "'a''b'");
        assert_eq!(sql_str_lit("a\\b", true), "'a\\b'");
        assert_eq!(sql_str_lit("a\nb", true), "'a\nb'");
        assert_eq!(sql_str_lit("a\rb", true), "'a\rb'");
        assert_eq!(sql_str_lit("a\0b", true), "'a\0b'");
        assert_eq!(sql_str_lit("a\u{1a}b", true), "'a\u{1a}b'");
        // NO_BACKSLASH_ESCAPES 下引号仍双写
        assert_eq!(sql_str_lit("x'y\\z", true), "'x''y\\z'");
    }

    #[test]
    fn current_timestamp_forms() {
        assert_eq!(current_timestamp_expr("CURRENT_TIMESTAMP"), Some("CURRENT_TIMESTAMP".into()));
        assert_eq!(current_timestamp_expr(" current_timestamp "), Some("CURRENT_TIMESTAMP".into()));
        assert_eq!(current_timestamp_expr("Current_Timestamp(3)"), Some("CURRENT_TIMESTAMP(3)".into()));
        assert_eq!(current_timestamp_expr("current_timestamp( 3 )"), None);
        assert_eq!(current_timestamp_expr("CURRENT_TIMESTAMP()"), None);
        assert_eq!(current_timestamp_expr("CURRENT_TIMESTAMP(abc)"), None);
        assert_eq!(current_timestamp_expr("CURRENT_TIMESTAMP(3) x"), None);
        assert_eq!(current_timestamp_expr("now()"), None);
        assert_eq!(current_timestamp_expr(""), None);
        assert_eq!(current_timestamp_expr("CURRENT_TIMESTAM"), None);
    }

    #[test]
    fn encode_default_bit_temporal_binary_and_text() {
        assert_eq!(encode_default("bit(4)", "b'0101'", false).unwrap(), "b'0101'");
        assert_eq!(encode_default("bit(4)", "B'01'", false).unwrap(), "b'01'");
        assert_eq!(encode_default("bit(4)", "0b0101", false).unwrap(), "b'0101'");
        assert_eq!(encode_default("bit(4)", "0B11", false).unwrap(), "b'11'");
        assert_eq!(encode_default("bit(4)", " b'1' ", false).unwrap(), "b'1'");
        assert!(encode_default("bit(4)", "0101", false).is_err());
        assert!(encode_default("bit(4)", "b''", false).is_err());
        assert!(encode_default("bit(4)", "b'012'", false).is_err());
        assert_eq!(
            encode_default("bit(4)", "0101", false).unwrap_err(),
            "BIT 列默认值应写成 b'0101' 形式：0101"
        );
        assert_eq!(
            encode_default("bit(4)", "b'012'", false).unwrap_err(),
            "BIT 列默认值只能包含 0/1：b'012'"
        );

        assert_eq!(encode_default("timestamp", "CURRENT_TIMESTAMP", false).unwrap(), "CURRENT_TIMESTAMP");
        assert_eq!(encode_default("DATETIME(3)", " current_timestamp(3) ", false).unwrap(), "CURRENT_TIMESTAMP(3)");
        assert_eq!(encode_default("timestamp", "2024-01-02 03:04:05", false).unwrap(), "'2024-01-02 03:04:05'");
        assert_eq!(encode_default("date", "CURRENT_TIMESTAMP", false).unwrap(), "'CURRENT_TIMESTAMP'");
        assert_eq!(encode_default("varchar(10)", "CURRENT_TIMESTAMP", false).unwrap(), "'CURRENT_TIMESTAMP'");

        assert_eq!(encode_default("varbinary(4)", "0xAB", false).unwrap(), "0xAB");
        assert_eq!(encode_default("blob", " 0X00ff ", false).unwrap(), "0X00ff");
        assert_eq!(encode_default("binary(2)", "X'AB'", false).unwrap(), "X'AB'");
        assert_eq!(encode_default("tinyblob", "x'ab'", false).unwrap(), "x'ab'");
        assert_eq!(encode_default("varbinary(4)", "0xABC", false).unwrap(), "'0xABC'");
        assert_eq!(encode_default("varbinary(4)", "X'ABC'", false).unwrap(), "'X''ABC'''");
        assert_eq!(encode_default("blob", "hello", false).unwrap(), "'hello'");

        assert_eq!(encode_default("varchar(20)", "a'b", false).unwrap(), "'a''b'");
        assert_eq!(encode_default("varchar(20)", "a\\b", false).unwrap(), "'a\\\\b'");
        assert_eq!(encode_default("varchar(20)", "a\\b", true).unwrap(), "'a\\b'");
        assert_eq!(encode_default("int", "0", false).unwrap(), "'0'");
        assert_eq!(encode_default("varchar(20)", "", false).unwrap(), "''");
        // 字符串默认值保留首尾空白与原始大小写
        assert_eq!(encode_default("varchar(20)", " Ab ", false).unwrap(), "' Ab '");
    }

    #[test]
    fn binary_default_unsafe_only_non_text_binary() {
        assert!(!binary_default_unsafe("blob", "plain ascii"));
        assert!(!binary_default_unsafe("varbinary", ""));
        assert!(binary_default_unsafe("blob", "a\u{1}b"));
        assert!(binary_default_unsafe("varbinary", "\u{80}"));
        assert!(binary_default_unsafe("longblob", "\n"));
        assert!(!binary_default_unsafe("varchar", "a\u{1}b"));
        assert!(!binary_default_unsafe("text", "\u{1}"));
    }

    fn col(extra: &str, comment: &str) -> ColDef {
        ColDef {
            name: "c".into(),
            column_type: "varchar(10)".into(),
            nullable: true,
            default: None,
            extra: extra.into(),
            comment: comment.into(),
            charset: Some("utf8mb4".into()),
            collation: Some("utf8mb4_bin".into()),
            generation_expression: String::new(),
        }
    }

    #[test]
    fn rebuild_preserves_unmodified_attributes() {
        let cur = col("DEFAULT_GENERATED on update CURRENT_TIMESTAMP", "note's");
        let d = rebuild_col_def(&cur, "varchar(20)", false, Some("'x'"), false);
        assert_eq!(
            d,
            "varchar(20) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL DEFAULT 'x' ON UPDATE CURRENT_TIMESTAMP COMMENT 'note''s'"
        );
        let cur = col("auto_increment", "");
        let d = rebuild_col_def(&cur, "int", false, None, false);
        assert_eq!(d, "int NOT NULL AUTO_INCREMENT");
        // ON UPDATE 非法内容不保留；非法 charset/collation 不保留
        let mut cur = col("on update bad-value;", "");
        cur.charset = Some("utf8mb4;".into());
        cur.collation = None;
        assert_eq!(rebuild_col_def(&cur, "int", true, None, false), "int NULL");
        // 非字符类型不保留 charset/collation
        assert_eq!(rebuild_col_def(&col("", ""), "int", true, None, false), "int NULL");
    }

    #[test]
    fn rebuild_generated_keeps_expression_and_kind() {
        let mut cur = col("STORED GENERATED", "gen's");
        cur.column_type = "int".into();
        cur.generation_expression = "a + b".into();
        assert_eq!(
            rebuild_generated_def(&cur, false),
            "int GENERATED ALWAYS AS (a + b) STORED COMMENT 'gen''s'"
        );
        let mut cur = col("VIRTUAL GENERATED", "");
        cur.column_type = "varchar(20)".into();
        cur.generation_expression = "concat(a,'x')".into();
        assert_eq!(
            rebuild_generated_def(&cur, false),
            "varchar(20) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin GENERATED ALWAYS AS (concat(a,'x')) VIRTUAL"
        );
    }

    #[test]
    fn normalize_params_accepts_digit_lists_and_rejects_junk() {
        assert_eq!(normalize_params("").unwrap(), "");
        assert_eq!(normalize_params("   ").unwrap(), "");
        assert_eq!(normalize_params("100").unwrap(), "100");
        assert_eq!(normalize_params(" 10,2 ").unwrap(), "10,2");
        assert_eq!(normalize_params("10, 2").unwrap(), "10,2");
        assert_eq!(normalize_params("1, 2, 3").unwrap(), "1,2,3");
        for bad in ["a", "10,", ",2", "10,,2", "-1", "1.5", "10;2", "10 2", "10,2,3,4,x"] {
            assert!(normalize_params(bad).is_err(), "expected error: {bad:?}");
        }
        assert_eq!(
            normalize_params("abc").unwrap_err(),
            "长度/参数只能包含数字、逗号和空白（如 100 或 10,2）"
        );
    }

    #[test]
    fn assemble_type_inserts_params_before_modifiers_and_validates() {
        assert_eq!(assemble_type("INT", None).unwrap(), "int");
        assert_eq!(assemble_type("INT", Some("")).unwrap(), "int");
        assert_eq!(assemble_type("INT UNSIGNED", None).unwrap(), "int unsigned");
        assert_eq!(
            assemble_type("INT UNSIGNED", Some("10")).unwrap(),
            "int(10) unsigned"
        );
        assert_eq!(
            assemble_type("BIGINT UNSIGNED", Some("20")).unwrap(),
            "bigint(20) unsigned"
        );
        assert_eq!(
            assemble_type("VARCHAR", Some(" 100 ")).unwrap(),
            "varchar(100)"
        );
        assert_eq!(
            assemble_type("DECIMAL UNSIGNED", Some("10, 2")).unwrap(),
            "decimal(10,2) unsigned"
        );
        assert_eq!(assemble_type("DECIMAL", Some("10,2")).unwrap(), "decimal(10,2)");
        assert_eq!(assemble_type("CHAR", Some("1")).unwrap(), "char(1)");
        assert_eq!(assemble_type("DATETIME", Some("3")).unwrap(), "datetime(3)");
        // 旧式全串（已带括号）仍可用，但不得再给 params
        assert_eq!(assemble_type("varchar(64)", None).unwrap(), "varchar(64)");
        assert_eq!(
            assemble_type("varchar(64)", Some("20")).unwrap_err(),
            "列类型 varchar(64) 已包含括号参数，不能再指定长度/参数"
        );
        // 必填长度缺失 / 非法类型 / 非法修饰符
        assert_eq!(
            assemble_type("VARCHAR", None).unwrap_err(),
            "列类型 VARCHAR 必须带长度参数（如 VARCHAR(64)）"
        );
        assert_eq!(assemble_type("", None).unwrap_err(), "列类型不能为空");
        assert_eq!(assemble_type("  ", Some("10")).unwrap_err(), "列类型不能为空");
        assert!(assemble_type("enum('a')", None).is_err());
        assert!(assemble_type("BLOB", Some("10")).is_err());
        assert!(assemble_type("INT", Some("abc")).is_err());
        assert!(assemble_type("INT", Some("10; DROP")).is_err());
        assert!(assemble_type("INT UNSIGNED; DROP", Some("10")).is_err());
        assert!(assemble_type("INT", Some("10,2")).is_err());
        assert!(assemble_type("INT(11)", Some("10")).is_err());
    }

    #[test]
    fn orig_params_editable_and_replacement_preserve_modifiers() {
        for ty in [
            "int(11)",
            "int(11) unsigned",
            "decimal(10,2) unsigned",
            "varchar(64)",
            "char(1)",
            "float(10,2)",
            "datetime(3)",
            "bit(8)",
            "int",
            "varchar",
            "timestamp",
            "year",
        ] {
            assert!(orig_params_editable(ty), "{ty}");
        }
        for ty in [
            "enum('a','b')",
            "set('a')",
            "text",
            "json",
            "date",
            "blob",
            "tinytext",
            "bool",
            "geometry",
            "decimal(10,x)",
        ] {
            assert!(!orig_params_editable(ty), "{ty}");
        }
        assert_eq!(orig_with_params("int(11)", "20").unwrap(), "int(20)");
        assert_eq!(
            orig_with_params("int(11) unsigned zerofill", "10").unwrap(),
            "int(10) unsigned zerofill"
        );
        assert_eq!(orig_with_params("varchar(64)", "100").unwrap(), "varchar(100)");
        assert_eq!(
            orig_with_params("decimal(10,2) unsigned", "12,4").unwrap(),
            "decimal(12,4) unsigned"
        );
        assert_eq!(orig_with_params("int", "10").unwrap(), "int(10)");
        assert_eq!(orig_with_params("int(11)", "").unwrap(), "int(11)");
        assert!(orig_with_params("enum('a','b')", "10").is_err());
        assert!(orig_with_params("int unsigned", "abc").is_err());
        assert!(orig_with_params("varchar(10)", "10,2").is_err());
    }
}
