//! Values cross between PostgreSQL and the app's here.
//!
//! Results arrive in binary, as the client asks for them; each type is read
//! into the closest `Value`. Types the grid has no editor for arrive as the
//! text PostgreSQL would print for them, as DECFLOAT and the time-zone types
//! do on Firebird. Parameters go the other way as text, which the server
//! reads by the type it expects, so one encoding fits every type.

use std::error::Error as StdError;
use std::fmt::Write;

use bytes::BytesMut;
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use db_types::{Decimal, Value};
use postgres::types::{to_sql_checked, Format, FromSql, IsNull, Kind, ToSql, Type};

type Boxed = Box<dyn StdError + Sync + Send>;

/// A result cell, of any type
pub(crate) struct Cell(pub Value);

impl<'a> FromSql<'a> for Cell {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Boxed> {
        decode(ty, raw).map(Cell)
    }

    fn from_sql_null(_: &Type) -> Result<Self, Boxed> {
        Ok(Cell(Value::Null))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

fn decode(ty: &Type, raw: &[u8]) -> Result<Value, Boxed> {
    Ok(match *ty {
        Type::BOOL => Value::Boolean(bool::from_sql(ty, raw)?),
        Type::INT2 => Value::Integer(i16::from_sql(ty, raw)?.into()),
        Type::INT4 => Value::Integer(i32::from_sql(ty, raw)?.into()),
        Type::INT8 => Value::Integer(i64::from_sql(ty, raw)?),
        Type::OID | Type::XID | Type::CID => Value::Integer(u32::from_be_bytes(raw.try_into()?).into()),
        Type::FLOAT4 => Value::Float(f32::from_sql(ty, raw)?.into()),
        Type::FLOAT8 => Value::Float(f64::from_sql(ty, raw)?),
        Type::NUMERIC => {
            let text = numeric(raw)?;
            match text.parse::<Decimal>() {
                Ok(d) => Value::Decimal(d),
                // NaN, the infinities, and what is wider than 38 digits
                Err(_) => Value::Text(text),
            }
        }
        Type::CHAR => Value::Text(char::from(raw.first().copied().unwrap_or(0)).to_string()),
        Type::BYTEA => Value::Binary(raw.to_vec()),
        Type::DATE => match NaiveDate::from_sql(ty, raw) {
            Ok(d) => Value::Timestamp(d.and_time(NaiveTime::MIN)),
            Err(_) => Value::Text(infinity(i32::from_sql(ty, raw)?.is_positive())),
        },
        Type::TIME => Value::Timestamp(NaiveDate::default().and_time(NaiveTime::from_sql(ty, raw)?)),
        Type::TIMESTAMP => match NaiveDateTime::from_sql(ty, raw) {
            Ok(t) => Value::Timestamp(t),
            Err(_) => Value::Text(infinity(i64::from_sql(ty, raw)?.is_positive())),
        },
        Type::TIMESTAMPTZ => match DateTime::<Utc>::from_sql(ty, raw) {
            Ok(t) => Value::Text(format!("{}+00", t.naive_utc().format("%Y-%m-%d %H:%M:%S%.f"))),
            Err(_) => Value::Text(infinity(i64::from_sql(ty, raw)?.is_positive())),
        },
        Type::TIMETZ => Value::Text(timetz(raw)?),
        Type::INTERVAL => Value::Text(interval(raw)?),
        Type::UUID => Value::Text(uuid::Uuid::from_sql(ty, raw)?.to_string()),
        Type::JSON => Value::Text(std::str::from_utf8(raw)?.to_string()),
        // A version byte, then the text
        Type::JSONB => Value::Text(std::str::from_utf8(raw.get(1..).unwrap_or_default())?.to_string()),
        Type::INET | Type::CIDR => Value::Text(inet(ty, raw)?),
        Type::MACADDR => Value::Text(hex_pairs(raw, ":")),
        Type::MONEY => Value::Text(Decimal::new(i64::from_sql(&Type::INT8, raw)?.into(), 2).to_string()),
        // What arrives as its own text: the character types, names, xml,
        // and an extension's text types (citext)
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN | Type::XML => {
            Value::Text(std::str::from_utf8(raw)?.to_string())
        }
        _ => match ty.kind() {
            // An enum's label is its binary form
            Kind::Enum(_) => Value::Text(std::str::from_utf8(raw)?.to_string()),
            Kind::Domain(base) => decode(base, raw)?,
            Kind::Array(element) => Value::Text(array(element, raw)?),
            _ if ty.name() == "citext" => Value::Text(std::str::from_utf8(raw)?.to_string()),
            _ => return Err(format!("values of type {} cannot be read yet", ty.name()).into()),
        },
    })
}

fn infinity(positive: bool) -> String {
    if positive { "infinity" } else { "-infinity" }.into()
}

fn be_i16(raw: &[u8], at: usize) -> Result<i16, Boxed> {
    Ok(i16::from_be_bytes(raw.get(at..at + 2).ok_or("numeric is cut short")?.try_into()?))
}

/// A NUMERIC as PostgreSQL prints it: base-10000 digits, a weight (the
/// power of 10000 of the first one) and the digits shown after the point
pub(crate) fn numeric(raw: &[u8]) -> Result<String, Boxed> {
    let ndigits = be_i16(raw, 0)?.max(0) as usize;
    let weight = be_i16(raw, 2)? as i32;
    let sign = be_i16(raw, 4)? as u16;
    let dscale = be_i16(raw, 6)?.max(0) as usize;
    match sign {
        0xC000 => return Ok("NaN".into()),
        0xD000 => return Ok("Infinity".into()),
        0xF000 => return Ok("-Infinity".into()),
        _ => {}
    }
    let digits: Vec<i16> = (0..ndigits).map(|i| be_i16(raw, 8 + 2 * i)).collect::<Result<_, _>>()?;
    let digit = |i: i32| if i >= 0 && (i as usize) < digits.len() { digits[i as usize] } else { 0 };
    let mut text = String::new();
    if sign == 0x4000 {
        text.push('-');
    }
    if weight < 0 {
        text.push('0');
    } else {
        for i in 0..=weight {
            if i == 0 {
                write!(text, "{}", digit(i))?;
            } else {
                write!(text, "{:04}", digit(i))?;
            }
        }
    }
    if dscale > 0 {
        let mut fraction = String::new();
        let mut i = weight + 1;
        while fraction.len() < dscale {
            write!(fraction, "{:04}", digit(i))?;
            i += 1;
        }
        fraction.truncate(dscale);
        text.push('.');
        text.push_str(&fraction);
    }
    Ok(text)
}

/// "04:05:06.5+03", as the server prints a time with its zone
fn timetz(raw: &[u8]) -> Result<String, Boxed> {
    let micros = i64::from_be_bytes(raw.get(..8).ok_or("timetz is cut short")?.try_into()?);
    // Seconds west of UTC
    let west = i32::from_be_bytes(raw.get(8..12).ok_or("timetz is cut short")?.try_into()?);
    let time = NaiveTime::MIN + chrono::Duration::microseconds(micros);
    let east = -west;
    let sign = if east < 0 { '-' } else { '+' };
    let (h, m, s) = (east.abs() / 3600, east.abs() % 3600 / 60, east.abs() % 60);
    let mut zone = format!("{sign}{h:02}");
    if m != 0 || s != 0 {
        write!(zone, ":{m:02}")?;
    }
    if s != 0 {
        write!(zone, ":{s:02}")?;
    }
    Ok(format!("{}{zone}", time.format("%H:%M:%S%.f")))
}

/// "1 year 2 mons 3 days 04:05:06", as the server prints an interval
pub(crate) fn interval(raw: &[u8]) -> Result<String, Boxed> {
    let micros = i64::from_be_bytes(raw.get(..8).ok_or("interval is cut short")?.try_into()?);
    let days = i32::from_be_bytes(raw.get(8..12).ok_or("interval is cut short")?.try_into()?);
    let months = i32::from_be_bytes(raw.get(12..16).ok_or("interval is cut short")?.try_into()?);
    let mut parts = Vec::new();
    let unit = |n: i64, one: &str, many: &str| format!("{n} {}", if n.abs() == 1 { one } else { many });
    let (years, months) = (months / 12, months % 12);
    if years != 0 {
        parts.push(unit(years.into(), "year", "years"));
    }
    if months != 0 {
        parts.push(unit(months.into(), "mon", "mons"));
    }
    if days != 0 {
        parts.push(unit(days.into(), "day", "days"));
    }
    if micros != 0 || parts.is_empty() {
        let sign = if micros < 0 { "-" } else { "" };
        let total = micros.unsigned_abs();
        let (h, m, s, frac) =
            (total / 3_600_000_000, total / 60_000_000 % 60, total / 1_000_000 % 60, total % 1_000_000);
        let mut time = format!("{sign}{h:02}:{m:02}:{s:02}");
        if frac != 0 {
            let digits = format!("{frac:06}");
            time.push('.');
            time.push_str(digits.trim_end_matches('0'));
        }
        parts.push(time);
    }
    Ok(parts.join(" "))
}

fn inet(ty: &Type, raw: &[u8]) -> Result<String, Boxed> {
    let inet = postgres_protocol::types::inet_from_sql(raw)?;
    let full = if inet.addr().is_ipv4() { 32 } else { 128 };
    // An inet of one host prints without its netmask; a cidr always has one
    Ok(if *ty == Type::INET && inet.netmask() == full {
        inet.addr().to_string()
    } else {
        format!("{}/{}", inet.addr(), inet.netmask())
    })
}

fn hex_pairs(raw: &[u8], separator: &str) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(separator)
}

/// "{1,2,NULL}" and "{{a,b},{c,d}}", as the server prints an array
fn array(element: &Type, raw: &[u8]) -> Result<String, Boxed> {
    use postgres::fallible_iterator::FallibleIterator;
    use postgres_protocol::types::array_from_sql;
    let array = array_from_sql(raw)?;
    let lengths: Vec<usize> = array.dimensions().map(|d| Ok(d.len as usize)).collect()?;
    let items: Vec<String> = array
        .values()
        .map(|v| {
            Ok(match v {
                None => "NULL".to_string(),
                Some(raw) => array_item(&text_of(&decode(element, raw)?)),
            })
        })
        .collect()?;
    if lengths.is_empty() {
        return Ok("{}".into());
    }
    let mut out = String::new();
    nest(&lengths, &items, &mut 0, &mut out);
    Ok(out)
}

fn nest(lengths: &[usize], items: &[String], next: &mut usize, out: &mut String) {
    out.push('{');
    for i in 0..lengths[0] {
        if i > 0 {
            out.push(',');
        }
        if lengths.len() > 1 {
            nest(&lengths[1..], items, next, out);
        } else {
            out.push_str(&items[*next]);
            *next += 1;
        }
    }
    out.push('}');
}

/// An element as an array literal has it: quoted when it would be misread
fn array_item(text: &str) -> String {
    let plain = !text.is_empty()
        && !text.eq_ignore_ascii_case("null")
        && !text.chars().any(|c| matches!(c, '{' | '}' | ',' | '"' | '\\') || c.is_whitespace());
    if plain {
        text.to_string()
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// A row's values, each read as its type is
pub(crate) fn row_values(row: &postgres::Row) -> crate::Result<Vec<Value>> {
    (0..row.len()).map(|i| row.try_get::<_, Cell>(i).map(|c| c.0).map_err(Into::into)).collect()
}

/// A value as the server would read it back as text
pub(crate) fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Integer(i) => i.to_string(),
        Value::Decimal(d) => d.to_string(),
        Value::Float(f) if f.is_nan() => "NaN".into(),
        Value::Float(f) if f.is_infinite() => if *f > 0.0 { "Infinity" } else { "-Infinity" }.into(),
        Value::Float(f) => f.to_string(),
        Value::Text(s) => s.clone(),
        Value::Binary(b) => format!("\\x{}", hex_pairs(b, "")),
        Value::Boolean(b) => if *b { "t" } else { "f" }.into(),
        Value::Timestamp(t) => t.format("%Y-%m-%d %H:%M:%S%.f").to_string(),
        Value::BlobRef { .. } => String::new(),
    }
}

/// A parameter, sent as text for the server to read as the type it expects
#[derive(Debug)]
pub(crate) struct Param(pub Value);

impl ToSql for Param {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Boxed> {
        match &self.0 {
            Value::Null => return Ok(IsNull::Yes),
            Value::BlobRef { .. } => return Err("a blob reference cannot be a parameter".into()),
            value => out.extend_from_slice(text_of(value).as_bytes()),
        }
        Ok(IsNull::No)
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }

    to_sql_checked!();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numeric_raw(weight: i16, sign: u16, dscale: i16, digits: &[i16]) -> Vec<u8> {
        let mut raw = Vec::new();
        for n in [digits.len() as i16, weight, sign as i16, dscale] {
            raw.extend_from_slice(&n.to_be_bytes());
        }
        for d in digits {
            raw.extend_from_slice(&d.to_be_bytes());
        }
        raw
    }

    #[test]
    fn numerics_print_as_the_server_prints_them() {
        assert_eq!(numeric(&numeric_raw(0, 0, 2, &[123, 4500])).unwrap(), "123.45");
        assert_eq!(numeric(&numeric_raw(1, 0x4000, 0, &[1, 2345])).unwrap(), "-12345");
        assert_eq!(numeric(&numeric_raw(-1, 0, 3, &[50])).unwrap(), "0.005");
        assert_eq!(numeric(&numeric_raw(2, 0, 0, &[1])).unwrap(), "100000000");
        assert_eq!(numeric(&numeric_raw(0, 0, 0, &[])).unwrap(), "0");
        assert_eq!(numeric(&numeric_raw(0, 0xC000, 0, &[])).unwrap(), "NaN");
        let wide = numeric(&numeric_raw(10, 0, 0, &[1; 11])).unwrap();
        assert!(
            matches!(decode(&Type::NUMERIC, &numeric_raw(10, 0, 0, &[1; 11])).unwrap(), Value::Text(t) if t == wide)
        );
    }

    #[test]
    fn intervals_print_as_the_server_prints_them() {
        let raw = |micros: i64, days: i32, months: i32| {
            [micros.to_be_bytes().as_slice(), &days.to_be_bytes(), &months.to_be_bytes()].concat()
        };
        assert_eq!(interval(&raw(14_706_500_000, 3, 14)).unwrap(), "1 year 2 mons 3 days 04:05:06.5");
        assert_eq!(interval(&raw(0, 1, 0)).unwrap(), "1 day");
        assert_eq!(interval(&raw(0, 0, 0)).unwrap(), "00:00:00");
        assert_eq!(interval(&raw(-60_000_000, 0, 0)).unwrap(), "-00:01:00");
    }

    #[test]
    fn parameters_go_as_text() {
        assert_eq!(text_of(&Value::Decimal(Decimal::new(-5, 3))), "-0.005");
        assert_eq!(text_of(&Value::Binary(vec![0xde, 0xad])), "\\xdead");
        assert_eq!(text_of(&Value::Boolean(true)), "t");
        assert_eq!(array_item("a b"), "\"a b\"");
        assert_eq!(array_item("NULL"), "\"NULL\"");
        assert_eq!(array_item("x"), "x");
    }
}
