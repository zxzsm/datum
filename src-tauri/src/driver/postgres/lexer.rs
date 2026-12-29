use crate::dto::{DenyReason, StmtMode, StmtSpan, StmtVerdict};

/// SQL 空白口径：UTF-8 BOM 与全部 Unicode 空白（含 \x0B），与前端 JS \s 覆盖范围对齐。
pub(crate) fn is_sql_ws(c: char) -> bool {
    c == '\u{FEFF}' || c.is_whitespace()
}

pub(crate) fn trim_sql(sql: &str) -> &str {
    sql.trim_matches(is_sql_ws)
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// 规范化 `$tag$` / `$$` 美元引号定界符，返回定界符结束位置（不含）
fn dollar_delim_end(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'$') {
        return None;
    }
    let mut j = i + 1;
    if b.get(j) == Some(&b'$') {
        return Some(j + 1);
    }
    match b.get(j) {
        Some(c) if c.is_ascii_alphabetic() || *c == b'_' || *c >= 0x80 => {}
        _ => return None,
    }
    j += 1;
    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] >= 0x80) {
        j += 1;
    }
    if b.get(j) == Some(&b'$') {
        Some(j + 1)
    } else {
        None
    }
}

/// `'` 前是否紧跟独立的 E/e 前缀（PostgreSQL 转义字符串 E'...'：反斜杠转义下一字节）
fn is_escape_string_quote(b: &[u8], quote_pos: usize) -> bool {
    if quote_pos == 0 {
        return false;
    }
    let p = b[quote_pos - 1];
    if p != b'e' && p != b'E' {
        return false;
    }
    if quote_pos >= 2 && is_ident_byte(b[quote_pos - 2]) {
        return false;
    }
    true
}

#[derive(Clone, Copy, PartialEq)]
enum Scan {
    Normal,
    Single,
    SingleEscape,
    Double,
    LineComment,
    BlockComment(usize),
    Dollar(usize, usize),
}

/// 找出所有顶层分号字节位置：跳过单引号（标准/E 转义）、双引号标识符、
/// 美元引号字符串、`--` 行注释与可嵌套的 `/* */` 块注释。
fn top_level_semicolons(b: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut state = Scan::Normal;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match state {
            Scan::Normal => match c {
                b';' => {
                    out.push(i);
                }
                b'\'' => {
                    state = if is_escape_string_quote(b, i) { Scan::SingleEscape } else { Scan::Single };
                }
                b'"' => state = Scan::Double,
                b'-' if b.get(i + 1) == Some(&b'-') => {
                    state = Scan::LineComment;
                    i += 1;
                }
                b'/' if b.get(i + 1) == Some(&b'*') => {
                    state = Scan::BlockComment(1);
                    i += 1;
                }
                b'$' if i == 0 || !is_ident_byte(b[i - 1]) => {
                    // 美元引号定界符前不能紧跟标识符字符（a$b$c 是一个标识符，不是美元引号）
                    if let Some(end) = dollar_delim_end(b, i) {
                        state = Scan::Dollar(i, end);
                        i = end - 1;
                    }
                }
                _ => {}
            },
            Scan::Single => {
                if c == b'\'' {
                    if b.get(i + 1) == Some(&b'\'') {
                        i += 1;
                    } else {
                        state = Scan::Normal;
                    }
                }
            }
            Scan::SingleEscape => {
                if c == b'\\' {
                    i += 1;
                } else if c == b'\'' {
                    if b.get(i + 1) == Some(&b'\'') {
                        i += 1;
                    } else {
                        state = Scan::Normal;
                    }
                }
            }
            Scan::Double => {
                if c == b'"' {
                    if b.get(i + 1) == Some(&b'"') {
                        i += 1;
                    } else {
                        state = Scan::Normal;
                    }
                }
            }
            Scan::LineComment => {
                if c == b'\n' {
                    state = Scan::Normal;
                }
            }
            Scan::BlockComment(depth) => {
                if c == b'/' && b.get(i + 1) == Some(&b'*') {
                    state = Scan::BlockComment(depth + 1);
                    i += 1;
                } else if c == b'*' && b.get(i + 1) == Some(&b'/') {
                    i += 1;
                    state = if depth <= 1 { Scan::Normal } else { Scan::BlockComment(depth - 1) };
                }
            }
            Scan::Dollar(s, e) => {
                let delim = &b[s..e];
                if i + delim.len() <= b.len() && &b[i..i + delim.len()] == delim {
                    state = Scan::Normal;
                    i += delim.len() - 1;
                }
            }
        }
        i += 1;
    }
    out
}

/// 引号/美元引号/注释感知的顶层分号检测（where_expr/order_expr 预检用）
pub(crate) fn has_top_level_semicolon(s: &str) -> bool {
    !top_level_semicolons(s.as_bytes()).is_empty()
}

/// 按分号切分脚本，返回各语句在原文中的字节区间（已 trim）。空脚本/纯注释返回空列表。
pub(crate) fn split_stmts(sql: &str) -> Vec<StmtSpan> {
    fn push_stmt(sql: &str, a: usize, b: usize, out: &mut Vec<StmtSpan>) {
        let raw = &sql[a..b];
        let stmt = trim_sql(raw);
        if !stmt.is_empty() && !first_keyword(stmt).is_empty() {
            let start = a + (stmt.as_ptr() as usize - raw.as_ptr() as usize);
            out.push(StmtSpan {
                start,
                end: start + stmt.len(),
            });
        }
    }
    let b = sql.as_bytes();
    let mut stmts = Vec::new();
    let mut start = 0;
    for pos in top_level_semicolons(b) {
        push_stmt(sql, start, pos, &mut stmts);
        start = pos + 1;
    }
    push_stmt(sql, start, b.len(), &mut stmts);
    stmts
}

/// 提取 SQL 首个关键字（大写），跳过空白、左括号、`--` 行注释与可嵌套块注释。
pub(crate) fn first_keyword(sql: &str) -> String {
    let b = sql.as_bytes();
    let mut i = 0;
    loop {
        while i < b.len() {
            let c = sql[i..].chars().next().unwrap();
            if !is_sql_ws(c) && c != '(' {
                break;
            }
            i += c.len_utf8();
        }
        if i >= b.len() {
            return String::new();
        }
        if b[i] == b'-' && b.get(i + 1) == Some(&b'-') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i < b.len() && depth > 0 {
                if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        break;
    }
    let start = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    sql[start..i].to_ascii_uppercase()
}

/// 产品统一手动事务黑名单（沿用 MySQL 列表；另含 PostgreSQL 的 END/ABORT 两个事务结束别名）
const TX_BLOCKED: [&str; 33] = [
    "COMMIT", "ROLLBACK", "BEGIN", "START", "SAVEPOINT", "RELEASE", "XA", "LOCK", "UNLOCK",
    "SET", "CREATE", "ALTER", "DROP", "RENAME", "TRUNCATE", "GRANT", "REVOKE", "ANALYZE",
    "OPTIMIZE", "REPAIR", "INSTALL", "UNINSTALL", "FLUSH", "RESET", "CALL", "LOAD",
    "HANDLER", "PREPARE", "EXECUTE", "DEALLOCATE", "IMPORT", "END", "ABORT",
];

/// 按执行模式做语句级防线：Auto 不限制；ReadOnly 仅放行查询白名单（纯注释 Skip）；
/// Tx 拒绝会结束/隐式提交事务的语句、DDL 与绕过手段（具体中文文案由共享层映射）。
pub(crate) fn check_stmt_mode(sql: &str, mode: StmtMode) -> StmtVerdict {
    match mode {
        StmtMode::Auto => StmtVerdict::Allow,
        StmtMode::ReadOnly => {
            let kw = first_keyword(sql);
            if kw.is_empty() {
                StmtVerdict::Skip
            } else if matches!(kw.as_str(), "SELECT" | "SHOW" | "EXPLAIN" | "TABLE" | "VALUES" | "WITH") {
                StmtVerdict::Allow
            } else {
                StmtVerdict::Deny(DenyReason::ReadOnly)
            }
        }
        StmtMode::Tx => {
            let kw = first_keyword(sql);
            if TX_BLOCKED.contains(&kw.as_str()) {
                StmtVerdict::Deny(DenyReason::TxBlocked)
            } else {
                StmtVerdict::Allow
            }
        }
    }
}

/// 校验并改写 EXPLAIN 输入（纯函数，不执行 SQL）：仅接受单条语句；拒绝空/纯注释、第二句、尾随内容、
/// 已以 EXPLAIN 开头与 ANALYZE/ANALYSE（PostgreSQL 的 EXPLAIN ANALYZE <DML> 会真实执行写语句）。
/// 生成 `EXPLAIN ` + 原语句（永不生成 EXPLAIN ANALYZE）。
pub(crate) fn explain_sql(input: &str) -> Result<String, String> {
    let trimmed = trim_sql(input);
    if trimmed.is_empty() {
        return Err("没有可执行的 SQL：请输入要解释的语句".into());
    }
    let spans = split_stmts(trimmed);
    if spans.is_empty() {
        return Err("没有可执行的 SQL：请输入要解释的语句".into());
    }
    if spans.len() > 1 {
        return Err("解释执行计划一次只能执行一条语句".into());
    }
    let span = spans[0];
    let tail = &trimmed[span.end..];
    if !tail.chars().all(|c| is_sql_ws(c) || c == ';') {
        return Err("解释执行计划一次只能执行一条语句，不能包含第二句或尾随内容".into());
    }
    let stmt = &trimmed[span.start..span.end];
    let kw = first_keyword(stmt);
    if kw.is_empty() {
        return Err("没有可执行的 SQL：请输入要解释的语句".into());
    }
    if kw == "EXPLAIN" {
        return Err("该语句已是 EXPLAIN，不能重复解释".into());
    }
    if kw == "ANALYZE" || kw == "ANALYSE" {
        return Err("不支持 EXPLAIN ANALYZE：解释执行不会真实执行语句".into());
    }
    Ok(format!("EXPLAIN {}", stmt))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stmts(sql: &str) -> Vec<&str> {
        split_stmts(sql)
            .into_iter()
            .map(|s| &sql[s.start..s.end])
            .collect()
    }

    #[test]
    fn split_basic_and_trailing_semicolon() {
        assert_eq!(stmts("SELECT 1; SELECT 2;"), vec!["SELECT 1", "SELECT 2"]);
        assert_eq!(stmts("  SELECT 1  "), vec!["SELECT 1"]);
        assert_eq!(stmts(";;"), Vec::<&str>::new());
        assert_eq!(stmts(""), Vec::<&str>::new());
        assert_eq!(stmts("   \n\t "), Vec::<&str>::new());
        assert_eq!(stmts("; SELECT 1;; SELECT 2 ;"), vec!["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn split_pg_quotes_dollar_quotes_and_escape_strings() {
        // 标准单引号内反斜杠不是转义符：'a\' 已闭合，分号是顶层分隔符
        assert_eq!(stmts("SELECT 'a\\'; SELECT 2"), vec!["SELECT 'a\\'", "SELECT 2"]);
        // E'...' 内反斜杠转义引号：分号仍在字符串内
        assert_eq!(stmts("SELECT E'a\\';b'; SELECT 2"), vec!["SELECT E'a\\';b'", "SELECT 2"]);
        assert_eq!(stmts("SELECT 'it''s;ok'; SELECT 2"), vec!["SELECT 'it''s;ok'", "SELECT 2"]);
        // 双引号标识符：分号与双写引号
        assert_eq!(stmts("SELECT \"a;b\", \"c\"\";d\" FROM t; SELECT 2"), vec!["SELECT \"a;b\", \"c\"\";d\" FROM t", "SELECT 2"]);
        // 反引号在 PostgreSQL 不是标识符引号，不保护分号
        assert_eq!(stmts("SELECT `a;b`; SELECT 2"), vec!["SELECT `a", "b`", "SELECT 2"]);
        // 美元引号：$$...$$ 与 $tag$...$tag$ 内分号/引号不切分
        assert_eq!(stmts("SELECT $$a;b'c$$; SELECT 2"), vec!["SELECT $$a;b'c$$", "SELECT 2"]);
        assert_eq!(stmts("DO $body$ BEGIN RAISE NOTICE 'x;y'; END $body$; SELECT 2"), vec!["DO $body$ BEGIN RAISE NOTICE 'x;y'; END $body$", "SELECT 2"]);
        // 未闭合的美元引号定界符按普通 $ 处理（$1 位置参数不是美元引号）
        assert_eq!(stmts("SELECT $1; SELECT 2"), vec!["SELECT $1", "SELECT 2"]);
        assert_eq!(stmts("SELECT a$b$c; SELECT 2"), vec!["SELECT a$b$c", "SELECT 2"]);
    }

    #[test]
    fn split_pg_comments_nested_and_hash_not_comment() {
        assert_eq!(stmts("SELECT 1; -- c;\nSELECT 2"), vec!["SELECT 1", "-- c;\nSELECT 2"]);
        // PostgreSQL 中 -- 后无需空白即开始行注释：整行被吞掉
        assert_eq!(stmts("--x; SELECT 2"), Vec::<&str>::new());
        assert_eq!(stmts("SELECT 1; --x; SELECT 2\nSELECT 3"), vec!["SELECT 1", "--x; SELECT 2\nSELECT 3"]);
        assert_eq!(stmts("SELECT 1; /* a; /* nested; */ b; */ SELECT 2"), vec!["SELECT 1", "/* a; /* nested; */ b; */ SELECT 2"]);
        assert_eq!(stmts("/* only; comment */ ; -- tail"), Vec::<&str>::new());
        // # 在 PostgreSQL 不是注释符
        assert_eq!(stmts("SELECT 1 # c; SELECT 2"), vec!["SELECT 1 # c", "SELECT 2"]);
        // 注释内的 /* 不开启嵌套之外的新状态，尾随分号保留给下一句
        assert_eq!(stmts("SELECT 1 /*!;*/; SELECT 2"), vec!["SELECT 1 /*!;*/", "SELECT 2"]);
    }

    #[test]
    fn split_bom_unicode_whitespace_and_utf16_spans() {
        assert_eq!(stmts("\u{FEFF}SELECT 1\u{3000};"), vec!["SELECT 1"]);
        assert_eq!(stmts("\u{2003}SELECT 1;\u{2003}SELECT 2"), vec!["SELECT 1", "SELECT 2"]);
        let sql = "  SELECT '中文😀';  SELECT 2  ";
        let spans = split_stmts(sql);
        assert_eq!(spans.len(), 2);
        assert_eq!(&sql[spans[0].start..spans[0].end], "SELECT '中文😀'");
        assert_eq!(&sql[spans[1].start..spans[1].end], "SELECT 2");
        let units: Vec<u16> = sql.encode_utf16().collect();
        let s0 = sql[..spans[0].start].encode_utf16().count();
        let e0 = sql[..spans[0].end].encode_utf16().count();
        assert_eq!(String::from_utf16(&units[s0..e0]).unwrap(), "SELECT '中文😀'");
    }

    #[test]
    fn first_keyword_skips_ws_parens_and_comments() {
        assert_eq!(first_keyword("  select 1"), "SELECT");
        assert_eq!(first_keyword("((SELECT 1))"), "SELECT");
        assert_eq!(first_keyword("-- note\nSELECT 1"), "SELECT");
        assert_eq!(first_keyword("/* c /* nested */ */ update t set a=1"), "UPDATE");
        assert_eq!(first_keyword("   "), "");
        assert_eq!(first_keyword("/* only comment */"), "");
        assert_eq!(first_keyword("/*!50000 SELECT 1*/"), "");
        assert_eq!(first_keyword("DO $$ BEGIN END $$"), "DO");
    }

    #[test]
    fn readonly_whitelist_and_denials() {
        for q in [
            "SELECT 1", "SHOW server_version", "EXPLAIN SELECT 1", "TABLE t", "VALUES (1)",
            "WITH x AS (SELECT 1) SELECT * FROM x", "  /* lead */ (select 1)",
        ] {
            assert_eq!(check_stmt_mode(q, StmtMode::ReadOnly), StmtVerdict::Allow, "{q}");
        }
        for q in [
            "INSERT INTO t VALUES (1)", "UPDATE t SET a=1", "DELETE FROM t", "CREATE TABLE t (a INT)",
            "DROP TABLE t", "ALTER TABLE t ADD c INT", "SET search_path TO public", "CALL p()",
            "ANALYZE t", "VACUUM t", "BEGIN", "COMMIT", "TRUNCATE t", "DO $$ BEGIN END $$",
        ] {
            assert_eq!(check_stmt_mode(q, StmtMode::ReadOnly), StmtVerdict::Deny(DenyReason::ReadOnly), "{q}");
        }
        assert_eq!(check_stmt_mode("/* only comment */", StmtMode::ReadOnly), StmtVerdict::Skip);
        assert_eq!(check_stmt_mode("  -- note\n", StmtMode::ReadOnly), StmtVerdict::Skip);
    }

    #[test]
    fn tx_blacklist_and_allowed_statements() {
        for w in TX_BLOCKED {
            let sql = format!("{} something", w);
            assert_eq!(check_stmt_mode(&sql, StmtMode::Tx), StmtVerdict::Deny(DenyReason::TxBlocked), "{w}");
            let lower = format!("{} something", w.to_ascii_lowercase());
            assert_eq!(check_stmt_mode(&lower, StmtMode::Tx), StmtVerdict::Deny(DenyReason::TxBlocked), "{w}");
        }
        // 原产品统一黑名单 31 词全部保留
        for w in ["COMMIT", "ROLLBACK", "BEGIN", "START", "SAVEPOINT", "RELEASE", "XA", "LOCK", "UNLOCK", "SET", "CREATE", "ALTER", "DROP", "RENAME", "TRUNCATE", "GRANT", "REVOKE", "ANALYZE", "OPTIMIZE", "REPAIR", "INSTALL", "UNINSTALL", "FLUSH", "RESET", "CALL", "LOAD", "HANDLER", "PREPARE", "EXECUTE", "DEALLOCATE", "IMPORT"] {
            assert!(TX_BLOCKED.contains(&w));
        }
        for q in [
            "SELECT 1", "INSERT INTO t VALUES (1)", "UPDATE t SET a=1", "DELETE FROM t",
            "SHOW server_version", "EXPLAIN SELECT 1", "WITH x AS (SELECT 1) SELECT * FROM x",
            "  -- note\nSELECT 1", "/* only comment */", "SELECT CASE WHEN true THEN 1 ELSE 2 END",
        ] {
            assert_eq!(check_stmt_mode(q, StmtMode::Tx), StmtVerdict::Allow, "{q}");
        }
    }

    #[test]
    fn auto_mode_allows_everything() {
        for q in ["SELECT 1", "DROP TABLE t", "COMMIT", "SET search_path TO public", "/* c */"] {
            assert_eq!(check_stmt_mode(q, StmtMode::Auto), StmtVerdict::Allow, "{q}");
        }
    }

    #[test]
    fn explain_accepts_single_and_never_generates_analyze() {
        assert_eq!(explain_sql("SELECT 1").unwrap(), "EXPLAIN SELECT 1");
        assert_eq!(explain_sql("  select 1  ").unwrap(), "EXPLAIN select 1");
        assert_eq!(explain_sql("SELECT 1;").unwrap(), "EXPLAIN SELECT 1");
        assert_eq!(explain_sql("SELECT 1 ; ; ").unwrap(), "EXPLAIN SELECT 1");
        assert_eq!(explain_sql("SELECT '中文😀'").unwrap(), "EXPLAIN SELECT '中文😀'");
        assert_eq!(explain_sql("-- note\nSELECT 1").unwrap(), "EXPLAIN -- note\nSELECT 1");
        assert_eq!(explain_sql("(SELECT 1)").unwrap(), "EXPLAIN (SELECT 1)");
        assert_eq!(explain_sql("UPDATE t SET a=1 WHERE id=1").unwrap(), "EXPLAIN UPDATE t SET a=1 WHERE id=1");
        assert_eq!(explain_sql("SELECT 1 -- note").unwrap(), "EXPLAIN SELECT 1 -- note");
        assert_eq!(explain_sql("WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d").unwrap(), "EXPLAIN WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d");
        // 生成的任何计划语句都不包含 ANALYZE 选项
        assert!(!explain_sql("SELECT 1").unwrap().to_ascii_uppercase().contains("ANALYZE"));
    }

    #[test]
    fn explain_rejects_analyze_multi_trailing_explain_and_empty() {
        for bad in [
            "", "   \n\t ", "-- only comment\n", "/* only comment */", ";;;",
            "SELECT 1; SELECT 2", "SELECT 1; DROP TABLE t",
            "EXPLAIN SELECT 1", "  explain select 1", "EXPLAIN (ANALYZE) SELECT 1",
            "ANALYZE DELETE FROM t", "  analyze delete from t", "ANALYSE DELETE FROM t",
            "/* lead */ ANALYZE DELETE FROM t", "/* lead */ EXPLAIN SELECT 1", "-- note\nEXPLAIN SELECT 1",
            "SELECT 1; -- trailing comment", "SELECT 1; /* trailing */", "SELECT 1; 'unterminated",
            "/*!50000 SELECT 1*/",
        ] {
            assert!(explain_sql(bad).is_err(), "expected error: {bad:?}");
        }
        assert_eq!(explain_sql("EXPLAIN SELECT 1").unwrap_err(), "该语句已是 EXPLAIN，不能重复解释");
        assert_eq!(explain_sql("ANALYZE DELETE FROM t").unwrap_err(), "不支持 EXPLAIN ANALYZE：解释执行不会真实执行语句");
        assert_eq!(explain_sql("ANALYSE DELETE FROM t").unwrap_err(), "不支持 EXPLAIN ANALYZE：解释执行不会真实执行语句");
        assert_eq!(explain_sql("SELECT 1; SELECT 2").unwrap_err(), "解释执行计划一次只能执行一条语句");
        // 解释输入中出现的 ANALYZE 不是首词（例如列名）时仅作为原语句一部分，前缀仍是纯 EXPLAIN
        let ok = explain_sql("SELECT analyze FROM t").unwrap();
        assert_eq!(ok, "EXPLAIN SELECT analyze FROM t");
    }

    #[test]
    fn top_level_semicolon_detection_is_pg_aware() {
        assert!(has_top_level_semicolon("a = 1; DROP TABLE t"));
        assert!(!has_top_level_semicolon("a = 'x;y'"));
        assert!(!has_top_level_semicolon("a = $$x;y$$"));
        assert!(!has_top_level_semicolon("a = 1 -- x;\n AND b = 2"));
        assert!(!has_top_level_semicolon("\"weird;col\" = 1"));
    }
}
