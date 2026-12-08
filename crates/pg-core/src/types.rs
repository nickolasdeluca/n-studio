//! A column's or parameter's type, as the editor shows and the grid treats it

use db_types::{ColumnInfo, ColumnKind};
use postgres::types::{Kind, Type};
use postgres::Column;

/// The name the type is declared with: `integer`, `numeric(10,2)`,
/// `character varying(60)`, `integer[]`
pub(crate) fn type_name(ty: &Type, modifier: i32) -> String {
    if let Kind::Array(element) = ty.kind() {
        return format!("{}[]", type_name(element, modifier));
    }
    let base = match *ty {
        Type::INT2 => "smallint",
        Type::INT4 => "integer",
        Type::INT8 => "bigint",
        Type::FLOAT4 => "real",
        Type::FLOAT8 => "double precision",
        Type::BOOL => "boolean",
        Type::VARCHAR => "character varying",
        Type::BPCHAR => "character",
        Type::TIMESTAMPTZ => "timestamp with time zone",
        Type::TIMESTAMP => "timestamp without time zone",
        Type::TIMETZ => "time with time zone",
        Type::TIME => "time without time zone",
        _ => ty.name(),
    };
    // The modifier carries the length or precision, offset as the server keeps it
    match *ty {
        Type::VARCHAR | Type::BPCHAR if modifier >= 4 => format!("{base}({})", modifier - 4),
        Type::NUMERIC if modifier >= 4 => {
            let m = modifier - 4;
            format!("{base}({},{})", (m >> 16) & 0xffff, m & 0xffff)
        }
        _ => base.to_string(),
    }
}

/// How the grid treats the type's values, as `value::decode` gives them
pub(crate) fn kind(ty: &Type) -> ColumnKind {
    match *ty {
        Type::INT2 | Type::INT4 | Type::INT8 | Type::OID => ColumnKind::Integer,
        Type::NUMERIC | Type::MONEY => ColumnKind::Decimal,
        Type::FLOAT4 | Type::FLOAT8 => ColumnKind::Float,
        Type::BOOL => ColumnKind::Boolean,
        Type::DATE => ColumnKind::Date,
        Type::TIME => ColumnKind::Time,
        Type::TIMESTAMP => ColumnKind::Timestamp,
        Type::BYTEA => ColumnKind::Blob,
        _ => match ty.kind() {
            Kind::Domain(base) => kind(base),
            // Everything else arrives as its text
            _ => ColumnKind::Text,
        },
    }
}

/// A result column. Which table's column it is, the server says by numbers:
/// the lane looks their names up.
pub(crate) fn column(c: &Column) -> ColumnInfo {
    ColumnInfo {
        name: c.name().to_string(),
        field: String::new(),
        relation: String::new(),
        type_name: type_name(c.type_(), c.type_modifier()),
        kind: kind(c.type_()),
        // The protocol does not say; a column may hold NULL unless known
        nullable: true,
    }
}

/// A statement's parameter, `$1` and on
pub(crate) fn parameter(index: usize, ty: &Type) -> ColumnInfo {
    ColumnInfo {
        name: format!("${}", index + 1),
        field: String::new(),
        relation: String::new(),
        type_name: type_name(ty, -1),
        kind: kind(ty),
        nullable: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_types_as_declared() {
        assert_eq!(type_name(&Type::NUMERIC, ((10 << 16) | 2) + 4), "numeric(10,2)");
        assert_eq!(type_name(&Type::VARCHAR, 64), "character varying(60)");
        assert_eq!(type_name(&Type::NUMERIC, -1), "numeric");
        assert_eq!(type_name(&Type::INT4_ARRAY, -1), "integer[]");
        assert_eq!(kind(&Type::JSONB), ColumnKind::Text);
    }
}
