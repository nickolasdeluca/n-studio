//! Values cross between the driver's types and the app's here.

use db_types::{Decimal, Value};
use rsfbclient_core::{self as wire, SqlType};

use crate::{Error, Result};

/// A value as the driver read it
pub(crate) fn from_sql(v: SqlType) -> Value {
    match v {
        SqlType::Null => Value::Null,
        SqlType::Integer(i) => Value::Integer(i),
        SqlType::Decimal(d) => Value::Decimal(Decimal::new(d.mantissa(), d.scale())),
        SqlType::Floating(f) => Value::Float(f),
        SqlType::Text(s) => Value::Text(s),
        SqlType::Binary(b) => Value::Binary(b),
        SqlType::Boolean(b) => Value::Boolean(b),
        SqlType::Timestamp(t) => Value::Timestamp(t),
    }
}

/// A value as a parameter. A blob reference is not one: it stands for data
/// the server has not sent.
pub(crate) fn to_sql(v: Value) -> Result<SqlType> {
    Ok(match v {
        Value::Null => SqlType::Null,
        Value::Integer(i) => SqlType::Integer(i),
        Value::Decimal(d) => SqlType::Decimal(wire::Decimal::new(d.mantissa(), d.scale())),
        Value::Float(f) => SqlType::Floating(f),
        Value::Text(s) => SqlType::Text(s),
        Value::Binary(b) => SqlType::Binary(b),
        Value::Boolean(b) => SqlType::Boolean(b),
        Value::Timestamp(t) => SqlType::Timestamp(t),
        Value::BlobRef { .. } => {
            return Err(Error::Client { message: "a blob reference cannot be a parameter".into() })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_cross_the_boundary_exactly() {
        let d = Decimal::new(-12345, 2);
        let sql = to_sql(Value::Decimal(d)).unwrap();
        assert!(matches!(&sql, SqlType::Decimal(w) if *w == wire::Decimal::new(-12345, 2)));
        assert_eq!(from_sql(sql), Value::Decimal(d));
    }
}
