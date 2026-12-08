//! What a PostgreSQL database holds, read from `pg_catalog`.
//!
//! Objects are named as SQL names them, quoted by the server where they
//! need it and with their schema: `sales."order"`, and a routine with its
//! argument types, `sales.order_total(bigint)`, since routines overload.
//! Those names go to the UI and come back, and the server reads them with
//! `::regclass`, `::regprocedure` and `::regtype`. What an extension
//! installed is the extension's, not the user's: it is left out.
//!
//! Every query here only reads.

pub mod activity;
pub mod complete;
pub mod data;
pub mod ddl;
pub mod deps;
pub mod table;
pub mod tree;

use db_types::Value;
use pg_core::{Connection, Error, Result};

pub use tree::{counts, objects, schemas, KindCount};

/// The rows of a query, each value as text or `None`
pub(crate) fn rows(conn: &Connection, sql: &str, params: &[&str]) -> Result<Vec<Vec<Option<String>>>> {
    let params = params.iter().map(|p| Value::Text(p.to_string())).collect();
    Ok(conn.query(sql, params)?.rows.into_iter().map(|row| row.iter().map(text).collect()).collect())
}

/// A value as the catalog has it, as text
pub(crate) fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Text(s) => Some(s.clone()),
        Value::Boolean(b) => Some(if *b { "true" } else { "false" }.into()),
        Value::Integer(i) => Some(i.to_string()),
        other => Some(pg_core::text_of(other)),
    }
}

/// The one row a query about one object returns, or the error that says it
/// is not there
pub(crate) fn one(rows: Vec<Vec<Option<String>>>, what: &str) -> Result<Vec<Option<String>>> {
    rows.into_iter().next().ok_or_else(|| Error::Client { message: format!("{what} is not in the database.") })
}

/// Splits a name the way SQL reads it: at dots outside double quotes, each
/// part unquoted. `sales."my.table"` is `["sales", "my.table"]`.
pub fn split_name(name: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                parts.last_mut().unwrap().push('"');
            }
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(String::new()),
            c => parts.last_mut().unwrap().push(c),
        }
    }
    parts
}

#[cfg(test)]
pub(crate) mod live {
    use pg_core::{ConnectParams, Connection};

    /// The fixture's database (`docker/seed-postgres`), when `PG_FIXTURE=1`
    /// says the server `PG_*` names has it
    pub fn fixture() -> Option<Connection> {
        if std::env::var("PG_FIXTURE").as_deref() != Ok("1") {
            return None;
        }
        Some(Connection::open(&ConnectParams::from_env()?).expect("connect"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_split_as_sql_reads_them() {
        assert_eq!(split_name("sales.order"), ["sales", "order"]);
        assert_eq!(split_name(r#""Mixed Case"."a.b""c""#), ["Mixed Case", r#"a.b"c"#]);
        assert_eq!(split_name("s.t.trg"), ["s", "t", "trg"]);
    }
}
