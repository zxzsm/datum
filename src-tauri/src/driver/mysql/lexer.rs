use crate::dto::{DenyReason, StmtMode, StmtSpan, StmtVerdict};

/// SQL 空白口径：UTF-8 BOM 与全部 Unicode 空白（含 \x0B），与前端 JS \s 覆盖范围对齐。
pub(crate) fn is_sql_ws(c: char) -> bool {
    c == '\u{FEFF}' || c.is_whitespace()
}

pub(crate) fn trim_sql(sql: &str) -> &str {
    sql.trim_matches(is_sql_ws)
}

/// `--` 行注释需后跟空白/控制字符或位于输入末尾（MySQL 规则）。
pub(crate) fn is_dash_comment(sql: &str, i: usize) -> bool {
    let b = sql.as_bytes();
    b.get(i) == Some(&b'-')
        && b.get(i + 1) == Some(&b'-')
        && match sql[i + 2..].chars().next() {
            None => true,
            Some(c) => is_sql_ws(c) || c.is_ascii_control(),
        }
}

/// 按分号切分脚本，返回各语句在原文中的字节区间（已 trim）。空脚本/纯注释返回空列表。
pub(crate) fn split_stmts(sql: &str) -> Vec<StmtSpan> {
    // 仅切分引号/反引号与注释之外的分号；保留语句原文（含前导注释与字符串内容，不含分隔符）。
    // 单/双引号支持双写与反斜杠转义；反引号仅双写与闭合（反斜杠是普通字符）；-- 注释规则见 is_dash_comment。
    #[derive(Clone, Copy, PartialEq)]
    enum Scan {
        Normal,
        Single,
        Double,
        Backtick,
        LineComment,
        BlockComment,
    }
    fn push_stmt(sql: &str, a: usize, b: usize, out: &mut Vec<StmtSpan>) {
        let raw = &sql[a..b];
        let stmt = trim_sql(raw);
        // first_keyword 为空：纯空白/注释（以及仅有括号），不执行；可执行注释返回 Err，保留交后续校验/执行。
        if !stmt.is_empty() && !matches!(first_keyword(stmt), Ok(kw) if kw.is_empty()) {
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
    let mut i = 0;
    let mut state = Scan::Normal;
    while i < b.len() {
        let c = b[i];
        if state == Scan::Normal && c == b';' {
            push_stmt(sql, start, i, &mut stmts);
            start = i + 1;
            i += 1;
            continue;
        }
        match state {
            Scan::Normal => match c {
                b'\'' => state = Scan::Single,
                b'"' => state = Scan::Double,
                b'`' => state = Scan::Backtick,
                b'#' => state = Scan::LineComment,
                b'-' if is_dash_comment(sql, i) => {
                    state = Scan::LineComment;
                    i += 1;
                }
                b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                    state = Scan::BlockComment;
                    i += 1;
                }
                _ => {}
            },
            Scan::Single | Scan::Double => {
                let quote = match state {
                    Scan::Single => b'\'',
                    Scan::Double => b'"',
                    _ => unreachable!(),
                };
                if c == b'\\' {
                    i += 1; // 反斜杠转义下一个字节（默认 MySQL 字符串转义）
                } else if c == quote {
                    if i + 1 < b.len() && b[i + 1] == quote {
                        i += 1; // 双写引号：仍在引号内
                    } else {
                        state = Scan::Normal;
                    }
                }
            }
            Scan::Backtick => {
                // 反引号内反斜杠不是转义符；仅双写反引号保留在标识符内，其余反引号闭合。
                if c == b'`' {
                    if i + 1 < b.len() && b[i + 1] == b'`' {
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
            Scan::BlockComment => {
                if c == b'*' && i + 1 < b.len() && b[i + 1] == b'/' {
                    state = Scan::Normal;
                    i += 1;
                }
            }
        }
        i += 1;
    }
    push_stmt(sql, start, b.len(), &mut stmts);
    stmts
}

/// 提取 SQL 首个关键字（大写），跳过空白、左括号与前导行注释、块注释；
/// 遇可执行注释（块注释紧跟感叹号）返回 Err（其内容会被服务器执行，不能当普通注释放过）。
pub(crate) fn first_keyword(sql: &str) -> Result<String, ()> {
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
            return Ok(String::new());
        }
        if b[i] == b'#' || is_dash_comment(sql, i) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            if i + 2 < b.len() && b[i + 2] == b'!' {
                return Err(());
            }
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = if i + 1 < b.len() { i + 2 } else { b.len() };
            continue;
        }
        break;
    }
    let start = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    Ok(sql[start..i].to_ascii_uppercase())
}

/// 按首词判断是否返回结果集（SHOW/DESC/EXPLAIN/WITH 等也返回行），其余按 DML 处理；
/// 复用 first_keyword 以正确跳过前导空白/注释（避免行注释后的 SELECT 被误判为 DML）；
/// 纯空/纯注释或可执行注释按 DML 处理（可执行注释在只读/手动事务模式已被拒绝）。
pub(crate) fn is_query_stmt(sql: &str) -> bool {
    match first_keyword(sql) {
        Ok(w) => matches!(
            w.as_str(),
            "SELECT"
                | "SHOW"
                | "DESC"
                | "DESCRIBE"
                | "EXPLAIN"
                | "WITH"
                | "TABLE"
                | "VALUES"
                | "CHECK"
                | "ANALYZE"
        ),
        Err(_) => false,
    }
}

/// 按执行模式做语句级防线：Auto 不限制；
/// ReadOnly 仅放行查询白名单（纯注释/纯空白视为无操作，返回 Skip 跳过不执行）；
/// Tx 拒绝会结束/隐式提交事务的语句、DDL 与 PREPARE/EXECUTE 一类绕过手段。
/// Allow=允许执行，Skip=无操作跳过，Deny=拒绝（具体中文文案由共享层映射）。
pub(crate) fn check_stmt_mode(sql: &str, mode: StmtMode) -> StmtVerdict {
    if mode == StmtMode::Auto {
        return StmtVerdict::Allow;
    }
    let kw = match first_keyword(sql) {
        Ok(k) => k,
        Err(_) => {
            return StmtVerdict::Deny(match mode {
                StmtMode::Tx => DenyReason::TxBlocked,
                _ => DenyReason::ReadOnly,
            })
        }
    };
    match mode {
        StmtMode::ReadOnly => {
            if kw.is_empty() {
                // 纯注释/纯空白：无操作，不送服务器
                StmtVerdict::Skip
            } else if matches!(
                kw.as_str(),
                "SELECT" | "SHOW" | "DESC" | "DESCRIBE" | "EXPLAIN" | "TABLE" | "VALUES" | "WITH"
                    | "CHECK"
            ) {
                StmtVerdict::Allow
            } else {
                StmtVerdict::Deny(DenyReason::ReadOnly)
            }
        }
        StmtMode::Tx => {
            if matches!(
                kw.as_str(),
                "COMMIT"
                    | "ROLLBACK"
                    | "BEGIN"
                    | "START"
                    | "SAVEPOINT"
                    | "RELEASE"
                    | "XA"
                    | "LOCK"
                    | "UNLOCK"
                    | "SET"
                    | "CREATE"
                    | "ALTER"
                    | "DROP"
                    | "RENAME"
                    | "TRUNCATE"
                    | "GRANT"
                    | "REVOKE"
                    | "ANALYZE"
                    | "OPTIMIZE"
                    | "REPAIR"
                    | "INSTALL"
                    | "UNINSTALL"
                    | "FLUSH"
                    | "RESET"
                    | "CALL"
                    | "LOAD"
                    | "HANDLER"
                    | "PREPARE"
                    | "EXECUTE"
                    | "DEALLOCATE"
                    | "IMPORT"
            ) {
                StmtVerdict::Deny(DenyReason::TxBlocked)
            } else {
                StmtVerdict::Allow
            }
        }
        StmtMode::Auto => StmtVerdict::Allow,
    }
}

/// 校验并改写 EXPLAIN 输入（纯函数，不执行 SQL）：仅接受单条语句；拒绝空/纯注释、第二句、尾随内容、
/// 已以 EXPLAIN 开头的语句与可执行注释开头；MySQL 生成 `EXPLAIN ` + 原语句（前缀 EXPLAIN 加一个空格）。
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
    // 只允许第一句之后有空白或分号；拒绝尾随内容（含尾随注释/未闭合片段）
    let tail = &trimmed[span.end..];
    if !tail.chars().all(|c| is_sql_ws(c) || c == ';') {
        return Err("解释执行计划一次只能执行一条语句，不能包含第二句或尾随内容".into());
    }
    let stmt = &trimmed[span.start..span.end];
    match first_keyword(stmt) {
        Err(()) => Err("不支持以可执行注释开头的语句".into()),
        Ok(kw) if kw.is_empty() => Err("没有可执行的 SQL：请输入要解释的语句".into()),
        Ok(kw) if kw == "EXPLAIN" => Err("该语句已是 EXPLAIN，不能重复解释".into()),
        // 通用红线：驱动永不生成 EXPLAIN ANALYZE（新版 MySQL 的 EXPLAIN ANALYZE <DML> 会真实执行写语句）
        Ok(kw) if kw == "ANALYZE" => Err("不支持 EXPLAIN ANALYZE：解释执行不会真实执行语句".into()),
        Ok(_) => Ok(format!("EXPLAIN {}", stmt)),
    }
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
    fn split_quotes_backticks_and_escapes() {
        assert_eq!(
            stmts("SELECT ';' AS a; SELECT 2;"),
            vec!["SELECT ';' AS a", "SELECT 2"]
        );
        assert_eq!(
            stmts("SELECT \";\"; SELECT 2"),
            vec!["SELECT \";\"", "SELECT 2"]
        );
        // 双写引号
        assert_eq!(
            stmts("SELECT 'it''s;ok'; SELECT 2"),
            vec!["SELECT 'it''s;ok'", "SELECT 2"]
        );
        assert_eq!(
            stmts("SELECT \"a\"\";b\"; SELECT 2"),
            vec!["SELECT \"a\"\";b\"", "SELECT 2"]
        );
        // 反斜杠转义引号：分号仍在字符串内
        assert_eq!(
            stmts("SELECT 'a\\';b'; SELECT 2"),
            vec!["SELECT 'a\\';b'", "SELECT 2"]
        );
        // 反引号内分号与双写反引号
        assert_eq!(
            stmts("SELECT `a;b`, `c``d;e` FROM t; SELECT 2"),
            vec!["SELECT `a;b`, `c``d;e` FROM t", "SELECT 2"]
        );
        // 反引号内反斜杠不是转义符
        assert_eq!(
            stmts("SELECT `a\\`; SELECT 2"),
            vec!["SELECT `a\\`", "SELECT 2"]
        );
    }

    #[test]
    fn split_comments() {
        // 行注释内的分号不切分；注释随下一句保留
        assert_eq!(
            stmts("SELECT 1; -- c;\nSELECT 2"),
            vec!["SELECT 1", "-- c;\nSELECT 2"]
        );
        assert_eq!(
            stmts("-- only; comment\n;"),
            Vec::<&str>::new()
        );
        assert_eq!(
            stmts("# hash; comment\nSELECT 1"),
            vec!["# hash; comment\nSELECT 1"]
        );
        assert_eq!(
            stmts("SELECT 1; /* a; b */ SELECT 2"),
            vec!["SELECT 1", "/* a; b */ SELECT 2"]
        );
        assert_eq!(
            stmts("/* only; comment */ ; -- tail"),
            Vec::<&str>::new()
        );
        // --x 不是注释（-- 后必须是空白/控制字符或输入末尾）
        assert_eq!(
            stmts("SELECT 1 --x; SELECT 2"),
            vec!["SELECT 1 --x", "SELECT 2"]
        );
        // 真正的 -- 注释跨行吞掉分号
        assert_eq!(
            stmts("-- real comment; still comment\nSELECT 2"),
            vec!["-- real comment; still comment\nSELECT 2"]
        );
        // 换行紧随 -- 也可开启行注释；仅含 "--" 的纯注释片段被丢弃，新行后的语句保留
        assert_eq!(
            stmts("SELECT 1; --\n;SELECT 2"),
            vec!["SELECT 1", "SELECT 2"]
        );
        assert_eq!(stmts("SELECT 1; -- note;\nSELECT 2"), vec!["SELECT 1", "-- note;\nSELECT 2"]);
    }

    #[test]
    fn split_executable_comment_retained_and_special_fragments_dropped() {
        assert_eq!(
            stmts("/*!50000 SELECT 1*/; SELECT 2"),
            vec!["/*!50000 SELECT 1*/", "SELECT 2"]
        );
        // 可执行注释在切分时仍按块注释扫描，内部署分号不切分
        assert_eq!(
            stmts("SELECT 1 /*!;*/; SELECT 2"),
            vec!["SELECT 1 /*!;*/", "SELECT 2"]
        );
        // 仅有括号的片段 first_keyword 为空 → 丢弃
        assert_eq!(stmts("(\n); SELECT 1"), vec!["SELECT 1"]);
    }

    #[test]
    fn split_bom_and_unicode_whitespace() {
        assert_eq!(stmts("\u{FEFF}SELECT 1\u{3000};"), vec!["SELECT 1"]);
        assert_eq!(stmts("SELECT 1;\u{FEFF}\u{00A0}"), vec!["SELECT 1"]);
        assert_eq!(stmts("\u{2003}SELECT 1;\u{2003}SELECT 2"), vec!["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn spans_slice_exact_and_utf16_offsets() {
        let sql = "  SELECT '中文😀';  SELECT 2  ";
        let spans = split_stmts(sql);
        assert_eq!(spans.len(), 2);
        for s in &spans {
            let text = &sql[s.start..s.end];
            assert_eq!(text, trim_sql(text));
            assert!(!text.chars().next().is_some_and(is_sql_ws));
            assert!(!text.chars().last().is_some_and(is_sql_ws));
        }
        assert_eq!(&sql[spans[0].start..spans[0].end], "SELECT '中文😀'");
        assert_eq!(&sql[spans[1].start..spans[1].end], "SELECT 2");
        // UTF-16 偏移换算：sql[..start].encode_utf16().count() 恰与 JS String.slice 对齐
        let units: Vec<u16> = sql.encode_utf16().collect();
        let u16_start = sql[..spans[0].start].encode_utf16().count();
        let u16_end = sql[..spans[0].end].encode_utf16().count();
        assert_eq!(u16_start, 2);
        assert_eq!(
            String::from_utf16(&units[u16_start..u16_end]).unwrap(),
            "SELECT '中文😀'"
        );
        assert_eq!(u16_end - u16_start, "SELECT '中文😀'".encode_utf16().count());
        let u16_start2 = sql[..spans[1].start].encode_utf16().count();
        let u16_end2 = sql[..spans[1].end].encode_utf16().count();
        assert_eq!(
            String::from_utf16(&units[u16_start2..u16_end2]).unwrap(),
            "SELECT 2"
        );
    }

    #[test]
    fn first_keyword_skips_ws_parens_and_comments() {
        assert_eq!(first_keyword("  select 1"), Ok("SELECT".to_string()));
        assert_eq!(first_keyword("((SELECT 1))"), Ok("SELECT".to_string()));
        assert_eq!(first_keyword("-- note\nSELECT 1"), Ok("SELECT".to_string()));
        assert_eq!(first_keyword("# note\nWITH x AS (SELECT 1) SELECT * FROM x"), Ok("WITH".to_string()));
        assert_eq!(first_keyword("/* c */ update t set a=1"), Ok("UPDATE".to_string()));
        assert_eq!(first_keyword("   "), Ok(String::new()));
        assert_eq!(first_keyword("/* only comment */"), Ok(String::new()));
        assert_eq!(first_keyword("/*!50000 SELECT 1*/"), Err(()));
        assert_eq!(first_keyword("/*!40101 SET NAMES utf8 */"), Err(()));
    }

    #[test]
    fn is_query_stmt_classification() {
        for q in ["SELECT 1", "SHOW TABLES", "DESC t", "DESCRIBE t", "EXPLAIN SELECT 1", "WITH x AS (SELECT 1) SELECT * FROM x", "TABLE t", "VALUES ROW(1)", "CHECK TABLE t", "ANALYZE TABLE t", "  -- c\nSELECT 1", "(SELECT 1)"] {
            assert!(is_query_stmt(q), "expected query: {q}");
        }
        for d in ["INSERT INTO t VALUES (1)", "UPDATE t SET a=1", "DELETE FROM t", "CREATE TABLE t (a INT)", "DROP TABLE t", "/*!50000 SELECT 1*/", "/* only */", ""] {
            assert!(!is_query_stmt(d), "expected non-query: {d}");
        }
    }

    #[test]
    fn readonly_whitelist_and_denials() {
        for q in [
            "SELECT 1",
            "SHOW TABLES",
            "DESC t",
            "DESCRIBE t",
            "EXPLAIN SELECT 1",
            "TABLE t",
            "VALUES ROW(1)",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "CHECK TABLE t",
            "  /* lead */ (select 1)",
        ] {
            assert_eq!(check_stmt_mode(q, StmtMode::ReadOnly), StmtVerdict::Allow, "{q}");
        }
        for q in [
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a=1",
            "DELETE FROM t",
            "REPLACE INTO t VALUES (1)",
            "CREATE TABLE t (a INT)",
            "DROP TABLE t",
            "ALTER TABLE t ADD c INT",
            "SET @a=1",
            "CALL p()",
            "ANALYZE TABLE t",
            "LOCK TABLES t READ",
            "START TRANSACTION",
            "COMMIT",
            "/*!50000 SELECT 1*/",
        ] {
            assert_eq!(
                check_stmt_mode(q, StmtMode::ReadOnly),
                StmtVerdict::Deny(DenyReason::ReadOnly),
                "{q}"
            );
        }
        assert_eq!(check_stmt_mode("/* only comment */", StmtMode::ReadOnly), StmtVerdict::Skip);
        assert_eq!(check_stmt_mode("  -- note\n", StmtMode::ReadOnly), StmtVerdict::Skip);
    }

    #[test]
    fn tx_blacklist_each_word_and_allowed_statements() {
        let blocked = [
            "COMMIT", "ROLLBACK", "BEGIN", "START", "SAVEPOINT", "RELEASE", "XA", "LOCK", "UNLOCK",
            "SET", "CREATE", "ALTER", "DROP", "RENAME", "TRUNCATE", "GRANT", "REVOKE", "ANALYZE",
            "OPTIMIZE", "REPAIR", "INSTALL", "UNINSTALL", "FLUSH", "RESET", "CALL", "LOAD",
            "HANDLER", "PREPARE", "EXECUTE", "DEALLOCATE", "IMPORT",
        ];
        assert_eq!(blocked.len(), 31);
        for w in blocked {
            let sql = format!("{} something", w);
            assert_eq!(
                check_stmt_mode(&sql, StmtMode::Tx),
                StmtVerdict::Deny(DenyReason::TxBlocked),
                "{w}"
            );
            // 关键词语句区分大小写不敏感
            let lower = format!("{} something", w.to_ascii_lowercase());
            assert_eq!(
                check_stmt_mode(&lower, StmtMode::Tx),
                StmtVerdict::Deny(DenyReason::TxBlocked),
                "{w}"
            );
        }
        for q in [
            "SELECT 1",
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a=1",
            "DELETE FROM t",
            "REPLACE INTO t VALUES (1)",
            "SHOW TABLES",
            "DESC t",
            "EXPLAIN SELECT 1",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "  -- note\nSELECT 1",
            "/* only comment */",
        ] {
            assert_eq!(check_stmt_mode(q, StmtMode::Tx), StmtVerdict::Allow, "{q}");
        }
        assert_eq!(
            check_stmt_mode("/*!50000 SELECT 1*/", StmtMode::Tx),
            StmtVerdict::Deny(DenyReason::TxBlocked)
        );
    }

    #[test]
    fn auto_mode_allows_everything() {
        for q in ["SELECT 1", "DROP TABLE t", "COMMIT", "SET @a=1", "/*!50000 SELECT 1*/", "/* c */"] {
            assert_eq!(check_stmt_mode(q, StmtMode::Auto), StmtVerdict::Allow, "{q}");
        }
    }

    #[test]
    fn explain_sql_accepts_single_statement_and_prefixes() {
        assert_eq!(explain_sql("SELECT 1").unwrap(), "EXPLAIN SELECT 1");
        assert_eq!(explain_sql("  select 1  ").unwrap(), "EXPLAIN select 1");
        assert_eq!(explain_sql("SELECT 1;").unwrap(), "EXPLAIN SELECT 1");
        assert_eq!(explain_sql("SELECT 1 ; ; ").unwrap(), "EXPLAIN SELECT 1");
        assert_eq!(
            explain_sql("SELECT '中文😀'").unwrap(),
            "EXPLAIN SELECT '中文😀'"
        );
        assert_eq!(explain_sql("-- note\nSELECT 1").unwrap(), "EXPLAIN -- note\nSELECT 1");
        assert_eq!(explain_sql("(SELECT 1)").unwrap(), "EXPLAIN (SELECT 1)");
        assert_eq!(
            explain_sql("UPDATE t SET a=1 WHERE id=1").unwrap(),
            "EXPLAIN UPDATE t SET a=1 WHERE id=1"
        );
        // 单条语句内的行注释随语句保留
        assert_eq!(explain_sql("SELECT 1 -- note").unwrap(), "EXPLAIN SELECT 1 -- note");
    }

    #[test]
    fn explain_sql_rejects_empty_multi_trailing_and_already_explain() {
        for bad in [
            "",
            "   \n\t ",
            "-- only comment\n",
            "/* only comment */",
            ";;;",
            "SELECT 1; SELECT 2",
            "SELECT 1; DROP TABLE t",
            "EXPLAIN SELECT 1",
            "  explain select 1",
            "ANALYZE DELETE FROM t",
            "  analyze delete from t",
            "/* lead */ ANALYZE DELETE FROM t",
            "/* lead */ EXPLAIN SELECT 1",
            "-- note\nEXPLAIN SELECT 1",
            "SELECT 1; -- trailing comment",
            "SELECT 1; /* trailing */",
            "SELECT 1; 'unterminated",
            "/*!50000 SELECT 1*/",
        ] {
            assert!(explain_sql(bad).is_err(), "expected error: {bad:?}");
        }
        assert_eq!(
            explain_sql("EXPLAIN SELECT 1").unwrap_err(),
            "该语句已是 EXPLAIN，不能重复解释"
        );
        assert_eq!(
            explain_sql("ANALYZE DELETE FROM t").unwrap_err(),
            "不支持 EXPLAIN ANALYZE：解释执行不会真实执行语句"
        );
        assert_eq!(
            explain_sql("SELECT 1; SELECT 2").unwrap_err(),
            "解释执行计划一次只能执行一条语句"
        );
    }
}
