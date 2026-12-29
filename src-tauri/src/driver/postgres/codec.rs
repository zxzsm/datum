use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::{Number, Value};
use sqlx::postgres::{PgRow, PgValueFormat, PgValueRef};
use sqlx::{Column, Row, TypeInfo, ValueRef};

use crate::dto::{StmtCol, ValueKind};

/// PostgreSQL 类型显示串 / typname → 归一化 ValueKind（契约见 architecture-plan §5 Phase 2）。
/// 只用于前端对齐/输入控件/导出字面量判定；ty 原样保留供展示。
pub(crate) fn value_kind(ty: &str) -> ValueKind {
    let raw = ty.trim().to_ascii_lowercase();
    if raw.is_empty() || raw.starts_with('_') || raw.contains("[]") {
        return ValueKind::Other;
    }
    let base = raw.split('(').next().unwrap_or("").trim();
    if base.starts_with("timestamp")
        || base.starts_with("time")
        || base == "date"
        || base.starts_with("interval")
    {
        return ValueKind::Date;
    }
    match base {
        "int2" | "int4" | "int8" | "smallint" | "integer" | "int" | "bigint"
        | "smallserial" | "serial" | "bigserial" | "numeric" | "decimal" | "real"
        | "float4" | "float8" | "double precision" | "money" | "oid" => ValueKind::Num,
        "bool" | "boolean" => ValueKind::Bool,
        "bytea" => ValueKind::Binary,
        "json" | "jsonb" => ValueKind::Json,
        "text" | "character varying" | "character" | "varchar" | "char" | "bpchar"
        | "name" | "uuid" | "inet" | "cidr" | "macaddr" | "macaddr8" | "xml"
        | "citext" | "unknown" | "bit" | "varbit" | "bit varying" => ValueKind::Text,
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

/// 二进制协议结果中可直接解码的基础类型（其余类型在 SQL 投影里显式 ::text，保持服务端文本格式）
pub(crate) fn safe_binary_type(typname: &str) -> bool {
    matches!(
        typname,
        "int2" | "int4" | "int8" | "numeric" | "bool" | "float4" | "float8" | "text"
            | "varchar" | "bpchar" | "name" | "json" | "jsonb" | "oid" | "uuid" | "inet"
            | "cidr" | "macaddr" | "macaddr8"
    )
}

/// 二进制类列（bytea）
pub(crate) fn is_binary_type(typname: &str) -> bool {
    typname.eq_ignore_ascii_case("bytea")
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// PostgreSQL numeric 二进制格式解码为十进制字符串（保留 dscale，支持 NaN/±Infinity）。
/// 手动解码避免 rust_decimal 96 位精度上限。
pub(crate) fn decode_numeric(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 8 {
        return None;
    }
    let ndigits = i16::from_be_bytes([bytes[0], bytes[1]]);
    if ndigits < 0 {
        return None;
    }
    let ndigits = ndigits as usize;
    let weight = i16::from_be_bytes([bytes[2], bytes[3]]) as i32;
    let sign = u16::from_be_bytes([bytes[4], bytes[5]]);
    let dscale = u16::from_be_bytes([bytes[6], bytes[7]]) as usize;
    match sign {
        0xC000 => return Some("NaN".into()),
        0xD000 => return Some("Infinity".into()),
        0xF000 => return Some("-Infinity".into()),
        0x0000 | 0x4000 => {}
        _ => return None,
    }
    if bytes.len() < 8 + ndigits * 2 {
        return None;
    }
    let mut digits: Vec<i32> = Vec::with_capacity(ndigits);
    for k in 0..ndigits {
        let d = i16::from_be_bytes([bytes[8 + 2 * k], bytes[9 + 2 * k]]);
        if !(0..10000).contains(&d) {
            return None;
        }
        digits.push(d as i32);
    }
    let neg = sign == 0x4000;
    let mut int_part = String::new();
    if weight >= 0 {
        for k in 0..=weight {
            let d = digits.get(k as usize).copied().unwrap_or(0);
            if k == 0 {
                int_part.push_str(&d.to_string());
            } else {
                int_part.push_str(&format!("{:04}", d));
            }
        }
    } else {
        int_part.push('0');
    }
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&int_part);
    if dscale > 0 {
        let groups = (dscale + 3) / 4;
        let mut frac = String::with_capacity(groups * 4);
        for g in 0..groups {
            let idx = weight + 1 + g as i32;
            let d = if idx >= 0 {
                digits.get(idx as usize).copied().unwrap_or(0)
            } else {
                0
            };
            frac.push_str(&format!("{:04}", d));
        }
        frac.truncate(dscale);
        out.push('.');
        out.push_str(&frac);
    }
    Some(out)
}

pub(crate) fn format_uuid(bytes: &[u8]) -> Option<String> {
    if bytes.len() != 16 {
        return None;
    }
    let h = hex_lower(bytes);
    Some(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

pub(crate) fn decode_inet(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 4 {
        return None;
    }
    let family = bytes[0];
    let bits = bytes[1];
    let is_cidr = bytes[2];
    let nb = bytes[3] as usize;
    let addr = &bytes[4..];
    if addr.len() < nb {
        return None;
    }
    let (text, max_bits) = match family {
        2 if nb >= 4 => (Ipv4Addr::new(addr[0], addr[1], addr[2], addr[3]).to_string(), 32u8),
        3 if nb >= 16 => {
            let mut a = [0u8; 16];
            a.copy_from_slice(&addr[..16]);
            (Ipv6Addr::from(a).to_string(), 128u8)
        }
        _ => return None,
    };
    if is_cidr != 0 || bits != max_bits {
        Some(format!("{}/{}", text, bits))
    } else {
        Some(text)
    }
}

fn decode_mac(bytes: &[u8], n: usize) -> Option<String> {
    if bytes.len() < n {
        return None;
    }
    let parts: Vec<String> = bytes[..n].iter().map(|b| format!("{:02x}", b)).collect();
    Some(parts.join(":"))
}

/// 文本格式（简单查询协议 / raw_sql）解码：数值布尔按类型转 JSON，其余保留服务端文本。
fn decode_text(ty: &str, bytes: &[u8]) -> Value {
    let text = String::from_utf8_lossy(bytes);
    match ty {
        "bool" | "boolean" => match text.as_ref() {
            "t" | "true" => Value::Bool(true),
            "f" | "false" => Value::Bool(false),
            _ => Value::String(text.into_owned()),
        },
        "int2" | "int4" => text
            .parse::<i64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(text.into_owned())),
        "float4" | "float8" => text
            .parse::<f64>()
            .ok()
            .and_then(Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(text.into_owned())),
        // int8 / numeric / 其余类型：保留十进制或服务端文本为字符串
        _ => Value::String(text.into_owned()),
    }
}

/// 二进制格式（扩展查询协议，table_rows/export 等带参查询）解码：
/// int2/int4→数字，int8→字符串，numeric→字符串，float4/8→数字，bool→布尔，json/jsonb→JSON 文本。
fn decode_binary(ty: &str, bytes: &[u8]) -> Value {
    let num = |v: f64, raw: &[u8]| -> Value {
        Number::from_f64(v)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(String::from_utf8_lossy(raw).into_owned()))
    };
    match ty {
        "bool" | "boolean" => bytes
            .first()
            .map(|b| Value::Bool(*b != 0))
            .unwrap_or(Value::Null),
        "int2" if bytes.len() == 2 => Value::from(i16::from_be_bytes([bytes[0], bytes[1]])),
        "int4" if bytes.len() == 4 => {
            Value::from(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }
        "int8" if bytes.len() == 8 => {
            let mut a = [0u8; 8];
            a.copy_from_slice(bytes);
            Value::String(i64::from_be_bytes(a).to_string())
        }
        "oid" if bytes.len() == 4 => {
            Value::from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }
        "float4" if bytes.len() == 4 => {
            num(f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64, bytes)
        }
        "float8" if bytes.len() == 8 => {
            let mut a = [0u8; 8];
            a.copy_from_slice(bytes);
            num(f64::from_be_bytes(a), bytes)
        }
        "numeric" => decode_numeric(bytes)
            .map(Value::String)
            .unwrap_or_else(|| Value::String(format!("\\x{}", hex_lower(bytes)))),
        "json" => Value::String(String::from_utf8_lossy(bytes).into_owned()),
        "jsonb" => {
            let body = if bytes.first() == Some(&1) { &bytes[1..] } else { bytes };
            Value::String(String::from_utf8_lossy(body).into_owned())
        }
        "uuid" => format_uuid(bytes)
            .map(Value::String)
            .unwrap_or_else(|| Value::String(format!("\\x{}", hex_lower(bytes)))),
        "inet" | "cidr" => decode_inet(bytes)
            .map(Value::String)
            .unwrap_or_else(|| Value::String(format!("\\x{}", hex_lower(bytes)))),
        "macaddr" => decode_mac(bytes, 6)
            .map(Value::String)
            .unwrap_or_else(|| Value::String(format!("\\x{}", hex_lower(bytes)))),
        "macaddr8" => decode_mac(bytes, 8)
            .map(Value::String)
            .unwrap_or_else(|| Value::String(format!("\\x{}", hex_lower(bytes)))),
        "bytea" => Value::String(format!("\\x{}", hex_lower(bytes))),
        "text" | "varchar" | "bpchar" | "name" | "char" | "citext" | "xml" | "unknown" | "?" => {
            Value::String(String::from_utf8_lossy(bytes).into_owned())
        }
        // 用户枚举/自定义类型二进制输出即文本标签；其余不可读字节退回 \\xHEX
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => Value::String(s.to_string()),
            Err(_) => Value::String(format!("\\x{}", hex_lower(bytes))),
        },
    }
}

/// 单元格序列化：按 PgValueRef 的格式与列类型解码；NULL→null
pub(crate) fn value_ref_json(v: &PgValueRef, ty_name: &str) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    let bytes = match v.as_bytes() {
        Ok(b) => b,
        Err(_) => return Value::Null,
    };
    let ty = ty_name.to_ascii_lowercase();
    match v.format() {
        PgValueFormat::Text => decode_text(&ty, bytes),
        PgValueFormat::Binary => decode_binary(&ty, bytes),
    }
}

pub(crate) fn cell_json(row: &PgRow, i: usize) -> Value {
    let ty = row
        .columns()
        .get(i)
        .map(|c| c.type_info().name().to_string())
        .unwrap_or_default();
    match row.try_get_raw(i) {
        Ok(v) => value_ref_json(&v, &ty),
        Err(_) => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num_bytes(weight: i16, sign: u16, dscale: u16, digits: &[i16]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&(digits.len() as i16).to_be_bytes());
        v.extend_from_slice(&weight.to_be_bytes());
        v.extend_from_slice(&sign.to_be_bytes());
        v.extend_from_slice(&dscale.to_be_bytes());
        for d in digits {
            v.extend_from_slice(&d.to_be_bytes());
        }
        v
    }

    #[test]
    fn value_kind_maps_pg_types_to_seven_kinds() {
        use ValueKind::*;
        let cases: &[(&str, ValueKind)] = &[
            ("int2", Num), ("int4", Num), ("int8", Num), ("numeric", Num), ("numeric(10,2)", Num),
            ("float4", Num), ("float8", Num), ("double precision", Num), ("money", Num), ("oid", Num),
            ("bool", Bool), ("boolean", Bool),
            ("bytea", Binary),
            ("json", Json), ("jsonb", Json),
            ("date", Date), ("timestamp", Date), ("timestamptz", Date),
            ("timestamp without time zone", Date), ("timestamp(3) with time zone", Date),
            ("time", Date), ("time with time zone", Date), ("timetz", Date), ("interval", Date),
            ("text", Text), ("varchar", Text), ("character varying(20)", Text), ("bpchar", Text),
            ("uuid", Text), ("inet", Text), ("cidr", Text), ("macaddr", Text), ("name", Text),
            ("integer", Num), ("smallint", Num), ("bigint", Num), ("character varying", Text),
            ("_int4", Other), ("integer[]", Other), ("text[]", Other),
            ("point", Other), ("geometry", Other), ("", Other), ("my_enum", Other),
        ];
        for (ty, want) in cases {
            assert_eq!(value_kind(ty), *want, "{ty}");
        }
        assert_eq!(value_kind("int8"), ValueKind::Num);
        assert_eq!(serde_json::to_string(&value_kind("int8")).unwrap(), "\"num\"");
    }

    #[test]
    fn stmt_col_and_binary_type_helpers() {
        let c = stmt_col("n", "int8");
        assert_eq!(c.name, "n");
        assert_eq!(c.ty, "int8");
        assert_eq!(c.kind, ValueKind::Num);
        assert!(is_binary_type("bytea"));
        assert!(!is_binary_type("text"));
        assert!(safe_binary_type("int4"));
        assert!(safe_binary_type("jsonb"));
        assert!(safe_binary_type("uuid"));
        assert!(safe_binary_type("inet"));
        assert!(!safe_binary_type("timestamp"));
        assert!(!safe_binary_type("bytea"));
    }

    #[test]
    fn numeric_binary_decoder_handles_scale_negative_and_specials() {
        assert_eq!(decode_numeric(&num_bytes(1, 0, 3, &[1, 2345, 6780])).unwrap(), "12345.678");
        assert_eq!(decode_numeric(&num_bytes(0, 0x4000, 2, &[12, 3400])).unwrap(), "-12.34");
        assert_eq!(decode_numeric(&num_bytes(0, 0, 0, &[42])).unwrap(), "42");
        assert_eq!(decode_numeric(&num_bytes(0, 0, 0, &[])).unwrap(), "0");
        assert_eq!(decode_numeric(&num_bytes(-1, 0, 1, &[5000])).unwrap(), "0.5");
        assert_eq!(decode_numeric(&num_bytes(-1, 0, 2, &[5000])).unwrap(), "0.50");
        assert_eq!(decode_numeric(&num_bytes(-2, 0, 5, &[5000])).unwrap(), "0.00005");
        assert_eq!(decode_numeric(&num_bytes(0, 0, 2, &[1, 5000])).unwrap(), "1.50");
        assert_eq!(decode_numeric(&num_bytes(0, 0xC000, 0, &[])).unwrap(), "NaN");
        assert_eq!(decode_numeric(&num_bytes(0, 0xD000, 0, &[])).unwrap(), "Infinity");
        assert_eq!(decode_numeric(&num_bytes(0, 0xF000, 0, &[])).unwrap(), "-Infinity");
        // 超出 96 位小数范围的大数仍按十进制字符串完整输出
        assert_eq!(decode_numeric(&num_bytes(3, 0, 0, &[1234, 5678, 9012, 3456])).unwrap(), "1234567890123456");
        assert!(decode_numeric(&[0, 1]).is_none());
        assert!(decode_numeric(&num_bytes(0, 0, 0, &[20000])).is_none());
    }

    #[test]
    fn uuid_inet_mac_and_hex_decoders() {
        let uuid = [0x12,0x34,0x56,0x78,0x9a,0xbc,0xde,0xf0,0x11,0x22,0x33,0x44,0x55,0x66,0x77,0x88];
        assert_eq!(format_uuid(&uuid).unwrap(), "12345678-9abc-def0-1122-334455667788");
        assert!(format_uuid(&uuid[..15]).is_none());
        // inet: family=2, bits=32, is_cidr=0, nb=4, 192.168.1.5
        assert_eq!(decode_inet(&[2, 32, 0, 4, 192, 168, 1, 5]).unwrap(), "192.168.1.5");
        // cidr 192.168.1.0/24
        assert_eq!(decode_inet(&[2, 24, 1, 4, 192, 168, 1, 0]).unwrap(), "192.168.1.0/24");
        let mut v6 = vec![3, 128, 0, 16];
        v6.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
        assert_eq!(decode_inet(&v6).unwrap(), "::1");
        v6[1] = 64;
        assert_eq!(decode_inet(&v6).unwrap(), "::1/64");
        assert_eq!(decode_mac(&[0x08, 0x00, 0x2b, 0x01, 0x02, 0x03], 6).unwrap(), "08:00:2b:01:02:03");
        assert_eq!(hex_lower(&[0xde, 0xad, 0x00]), "dead00");
    }

    #[test]
    fn text_format_decodes_bool_and_numbers_but_keeps_bigints_decimal_as_strings() {
        assert_eq!(decode_text("bool", b"t"), Value::Bool(true));
        assert_eq!(decode_text("bool", b"f"), Value::Bool(false));
        assert_eq!(decode_text("int4", b"42"), Value::from(42));
        assert_eq!(decode_text("int8", b"9223372036854775807"), Value::String("9223372036854775807".into()));
        assert_eq!(decode_text("numeric", b"12.50"), Value::String("12.50".into()));
        assert_eq!(decode_text("float8", b"1.5"), Value::from(1.5));
        assert_eq!(decode_text("float8", b"NaN"), Value::String("NaN".into()));
        assert_eq!(decode_text("timestamptz", b"2024-01-02 03:04:05+08"), Value::String("2024-01-02 03:04:05+08".into()));
        assert_eq!(decode_text("jsonb", b"{\"a\":1}"), Value::String("{\"a\":1}".into()));
        assert_eq!(decode_text("bytea", b"\\xdead"), Value::String("\\xdead".into()));
    }

    #[test]
    fn binary_format_decodes_common_types() {
        assert_eq!(decode_binary("bool", &[1]), Value::Bool(true));
        assert_eq!(decode_binary("int2", &(-5i16).to_be_bytes()), Value::from(-5));
        assert_eq!(decode_binary("int4", &7i32.to_be_bytes()), Value::from(7));
        assert_eq!(decode_binary("int8", &9223372036854775807i64.to_be_bytes()), Value::String("9223372036854775807".into()));
        assert_eq!(decode_binary("float8", &1.25f64.to_be_bytes()), Value::from(1.25));
        assert_eq!(decode_binary("text", "中文".as_bytes()), Value::String("中文".into()));
        assert_eq!(decode_binary("jsonb", &[1, b'{', b'}']), Value::String("{}".into()));
        assert_eq!(decode_binary("json", b"[1]"), Value::String("[1]".into()));
        assert_eq!(decode_binary("bytea", &[0xde, 0xad]), Value::String("\\xdead".into()));
    }
}
