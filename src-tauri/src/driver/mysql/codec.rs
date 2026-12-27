use serde_json::Value;
use sqlx::Row;

use crate::dto::{StmtCol, ValueKind};
use super::sql::esc_id;

/// MySQL 列类型显示串 → 归一化 ValueKind（按基础类型忽略大小写/显示宽度/unsigned/zerofill 修饰）。
/// 只用于前端对齐/输入控件/导出字面量判定；ty 原样保留供展示。MySQL 首版不产生 Bool。
pub(crate) fn value_kind(ty: &str) -> ValueKind {
    let base = ty
        .split('(')
        .next()
        .unwrap_or("")
        .trim()
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match base.as_str() {
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "boolean"
        | "bool" | "decimal" | "numeric" | "fixed" | "dec" | "float" | "double" | "real"
        | "year" => ValueKind::Num,
        "date" | "datetime" | "timestamp" | "time" => ValueKind::Date,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bit"
        | "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
        | "multipolygon" | "geometrycollection" | "geomcollection" => ValueKind::Binary,
        "json" => ValueKind::Json,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set" => {
            ValueKind::Text
        }
        _ => ValueKind::Other,
    }
}

/// 由 sqlx 列定义构造线协议列对象（name/ty/kind）
pub(crate) fn stmt_col(name: &str, ty: &str) -> StmtCol {
    StmtCol {
        name: name.to_string(),
        ty: ty.to_string(),
        kind: value_kind(ty),
    }
}

/// 按 Type 的基础类型（'(' 之前，忽略大小写）判断二进制类列；enum/set/json/char/varchar/text 等不算
pub(crate) fn is_binary_type(ty: &str) -> bool {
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

/// 单元格序列化：NULL→null；整数/浮点→数字；日期时间/DECIMAL/字符串等→字符串
pub(crate) fn cell_json(r: &sqlx::mysql::MySqlRow, i: usize, ty: &str) -> Value {
    use sqlx::types::chrono::{DateTime, Local, NaiveDate, NaiveDateTime, Utc};
    use sqlx::types::{Decimal, Json};
    let s = |v: String| Value::String(v);
    match ty {
        "NULL" => Value::Null,
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT" => r
            .try_get::<Option<i64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "TINYINT UNSIGNED" | "SMALLINT UNSIGNED" | "MEDIUMINT UNSIGNED" | "INT UNSIGNED"
        | "BIGINT UNSIGNED" => r
            .try_get::<Option<u64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        // TINYINT(1) 被 sqlx 命名为 BOOLEAN；先按有符号解，失败再按无符号解，避免非空被吞成 NULL
        "BOOLEAN" => r
            .try_get::<Option<i64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .or_else(|_| {
                r.try_get::<Option<u64>, _>(i)
                    .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            })
            .unwrap_or(Value::Null),
        "YEAR" => r
            .try_get::<Option<u16>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .or_else(|_| {
                r.try_get::<Option<i32>, _>(i)
                    .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            })
            .unwrap_or(Value::Null),
        "FLOAT" | "DOUBLE" => r
            .try_get::<Option<f64>, _>(i)
            .map(|o| o.map(Value::from).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "DATE" => r
            .try_get::<Option<NaiveDate>, _>(i)
            .map(|o| o.map(|d| s(d.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "DATETIME" => r
            .try_get::<Option<NaiveDateTime>, _>(i)
            .map(|o| o.map(|d| s(d.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        // TIMESTAMP：sqlx 的 NaiveDateTime 只兼容 DATETIME 列类型，对 TIMESTAMP 直接 try_get 会类型失配；
        // 连接不发送 time_zone（见 connect_options），MySQL 按会话时区返回墙钟文本；DateTime<Utc> 解码只是把
        // 该墙钟按 UTC 装填、不做换算，取 naive_utc() 即原样墙钟字符串（与 MySQL 客户端会话一致）；失败再退回 Local。
        "TIMESTAMP" => r
            .try_get::<Option<DateTime<Utc>>, _>(i)
            .map(|o| {
                o.map(|d| s(d.naive_utc().to_string()))
                    .unwrap_or(Value::Null)
            })
            .or_else(|_| {
                r.try_get::<Option<DateTime<Local>>, _>(i).map(|o| {
                    o.map(|d| s(d.naive_local().to_string()))
                        .unwrap_or(Value::Null)
                })
            })
            .unwrap_or(Value::Null),
        "TIME" => r
            .try_get::<Option<sqlx::mysql::types::MySqlTime>, _>(i)
            .map(|o| o.map(|t| s(t.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "DECIMAL" => r
            .try_get::<Option<Decimal>, _>(i)
            .map(|o| o.map(|d| s(d.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        "JSON" => r
            .try_get::<Option<Json<serde_json::Value>>, _>(i)
            .map(|o| o.map(|v| s(v.0.to_string())).unwrap_or(Value::Null))
            .unwrap_or(Value::Null),
        _ => r
            .try_get::<Option<String>, _>(i)
            .map(|o| o.map(Value::String).unwrap_or(Value::Null))
            .unwrap_or_else(|_| {
                // 二进制列（BLOB/VARBINARY 等）：按 UTF-8 有损展示
                r.try_get::<Option<Vec<u8>>, _>(i)
                    .map(|o| {
                        o.map(|b| Value::String(String::from_utf8_lossy(&b).into_owned()))
                            .unwrap_or(Value::Null)
                    })
                    .unwrap_or(Value::Null)
            }),
    }
}

/// BIGINT / BIGINT UNSIGNED 超出 JS Number 安全范围（2^53-1），统一转十进制字符串；NULL 保持 null
pub(crate) fn bigint_strings(cols: &[StmtCol], rows: &mut [Vec<serde_json::Value>]) {
    let bigint_cols: Vec<usize> = cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.ty == "BIGINT" || c.ty == "BIGINT UNSIGNED")
        .map(|(i, _)| i)
        .collect();
    for row in rows.iter_mut() {
        for &i in &bigint_cols {
            if let Some(cell) = row.get_mut(i) {
                if let serde_json::Value::Number(n) = cell {
                    *cell = serde_json::Value::String(n.to_string());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn col(name: &str, ty: &str) -> StmtCol {
        stmt_col(name, ty)
    }

    #[test]
    fn bigint_strings_only_converts_bigint_columns() {
        let cols = vec![
            col("a", "BIGINT"),
            col("b", "INT"),
            col("c", "BIGINT UNSIGNED"),
            col("d", "DECIMAL"),
            col("e", "VARCHAR"),
        ];
        let mut rows = vec![vec![
            json!(9223372036854775807i64),
            json!(42),
            json!(18446744073709551615u64),
            json!("1.25"),
            json!(true),
        ]];
        bigint_strings(&cols, &mut rows);
        assert_eq!(rows[0][0], json!("9223372036854775807"));
        assert_eq!(rows[0][1], json!(42));
        assert_eq!(rows[0][2], json!("18446744073709551615"));
        assert_eq!(rows[0][3], json!("1.25"));
        assert_eq!(rows[0][4], json!(true));
    }

    #[test]
    fn bigint_strings_keeps_null_strings_and_short_rows() {
        let cols = vec![col("a", "BIGINT"), col("b", "BIGINT UNSIGNED")];
        let mut rows = vec![
            vec![Value::Null, json!(7u64)],
            vec![json!(-5i64), json!("already")],
            vec![json!(1i64)],
        ];
        bigint_strings(&cols, &mut rows);
        assert_eq!(rows[0][0], Value::Null);
        assert_eq!(rows[0][1], json!("7"));
        assert_eq!(rows[1][0], json!("-5"));
        assert_eq!(rows[1][1], json!("already"));
        assert_eq!(rows[2][0], json!("1"));
        assert_eq!(rows[2].len(), 1);
    }

    #[test]
    fn bigint_strings_no_bigint_columns_is_noop() {
        let cols = vec![col("a", "INT"), col("b", "DECIMAL")];
        let mut rows = vec![vec![json!(1i64), json!("2.00")]];
        bigint_strings(&cols, &mut rows);
        assert_eq!(rows[0], vec![json!(1i64), json!("2.00")]);
    }

    #[test]
    fn binary_display_expr_families() {
        assert_eq!(
            binary_display_expr("c", "varbinary(16)"),
            Some("CONCAT('0x', HEX(`c`))".to_string())
        );
        assert_eq!(
            binary_display_expr("c", "BLOB"),
            Some("CONCAT('0x', HEX(`c`))".to_string())
        );
        assert_eq!(
            binary_display_expr("c", "binary(4)"),
            Some("CONCAT('0x', HEX(`c`))".to_string())
        );
        assert_eq!(
            binary_display_expr("c", "longblob"),
            Some("CONCAT('0x', HEX(`c`))".to_string())
        );
        assert_eq!(
            binary_display_expr("c", "bit(8)"),
            Some("CONCAT('0b', BIN(`c`))".to_string())
        );
        assert_eq!(
            binary_display_expr("c", "geometry"),
            Some("ST_AsText(`c`)".to_string())
        );
        assert_eq!(
            binary_display_expr("c", " Point "),
            Some("ST_AsText(`c`)".to_string())
        );
        assert_eq!(
            binary_display_expr("c", "multipolygon"),
            Some("ST_AsText(`c`)".to_string())
        );
        // 列名内的反引号双写
        assert_eq!(
            binary_display_expr("a`b", "tinyblob"),
            Some("CONCAT('0x', HEX(`a``b`))".to_string())
        );
        assert_eq!(binary_display_expr("c", "int(11)"), None);
        assert_eq!(binary_display_expr("c", "varchar(10)"), None);
        assert_eq!(binary_display_expr("c", "enum('a')"), None);
        assert_eq!(binary_display_expr("c", "json"), None);
        assert_eq!(binary_display_expr("c", "decimal(10,2)"), None);
    }

    #[test]
    fn is_binary_type_matches_display_families() {
        for ty in ["binary(4)", "varbinary(8)", "tinyblob", "blob", "mediumblob", "longblob", "bit(1)", "geometry", "point", "linestring", "polygon", "multipoint", "multilinestring", "multipolygon", "geometrycollection", "geomcollection"] {
            assert!(is_binary_type(ty), "{ty}");
        }
        for ty in ["int", "bigint unsigned", "varchar(10)", "char(1)", "text", "enum('a')", "set('a')", "json", "date", "datetime", "decimal(10,2)"] {
            assert!(!is_binary_type(ty), "{ty}");
        }
    }

    #[test]
    fn value_kind_maps_mysql_types_to_seven_kinds() {
        use ValueKind::*;
        let cases: &[(&str, ValueKind)] = &[
            ("BIGINT", Num),
            ("BIGINT UNSIGNED", Num),
            ("INT", Num),
            ("INTEGER", Num),
            ("INT(11) UNSIGNED ZEROFILL", Num),
            ("TINYINT", Num),
            ("SMALLINT", Num),
            ("MEDIUMINT", Num),
            ("TINYINT(1)", Num),
            ("BOOLEAN", Num),
            ("DECIMAL", Num),
            ("DECIMAL(10,2)", Num),
            ("DECIMAL(10,2) UNSIGNED", Num),
            ("NUMERIC(8,3)", Num),
            ("FIXED", Num),
            ("DEC", Num),
            ("FLOAT", Num),
            ("DOUBLE", Num),
            ("DOUBLE UNSIGNED", Num),
            ("REAL", Num),
            ("YEAR", Num),
            ("DATE", Date),
            ("DATETIME", Date),
            ("DATETIME(6)", Date),
            ("TIMESTAMP", Date),
            ("TIMESTAMP(3)", Date),
            ("TIME", Date),
            ("JSON", Json),
            ("BLOB", Binary),
            ("TINYBLOB", Binary),
            ("MEDIUMBLOB", Binary),
            ("LONGBLOB", Binary),
            ("BINARY(4)", Binary),
            ("VARBINARY(16)", Binary),
            ("BIT(8)", Binary),
            ("GEOMETRY", Binary),
            ("POINT", Binary),
            ("LINESTRING", Binary),
            ("POLYGON", Binary),
            ("MULTIPOINT", Binary),
            ("MULTILINESTRING", Binary),
            ("MULTIPOLYGON", Binary),
            ("GEOMETRYCOLLECTION", Binary),
            ("GEOMCOLLECTION", Binary),
            ("CHAR(1)", Text),
            ("VARCHAR(255)", Text),
            ("TINYTEXT", Text),
            ("TEXT", Text),
            ("MEDIUMTEXT", Text),
            ("LONGTEXT", Text),
            ("ENUM('a','b')", Text),
            ("SET('a','b')", Text),
            ("NULL", Other),
            ("SOME_NEW_TYPE", Other),
            ("", Other),
        ];
        for (ty, want) in cases {
            assert_eq!(value_kind(ty), *want, "{ty}");
        }
        // MySQL 首版不产生 bool
        assert!(cases.iter().all(|(_, k)| *k != Bool));
    }
}
