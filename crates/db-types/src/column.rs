use serde::Serialize;

/// How a grid should treat a column's values
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Integer,
    /// Exact: NUMERIC, DECIMAL, INT128, DECFLOAT
    Decimal,
    Float,
    Text,
    Date,
    Time,
    Timestamp,
    Boolean,
    TextBlob,
    Blob,
    Other,
}

impl ColumnKind {
    /// Numbers line up on the right
    pub fn numeric(self) -> bool {
        matches!(self, ColumnKind::Integer | ColumnKind::Decimal | ColumnKind::Float)
    }
}

/// An output column, as the "Query columns" tab lists it
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnInfo {
    /// The alias, which is what the grid heads it with
    pub name: String,
    /// The table column it comes from, if any
    pub field: String,
    pub relation: String,
    /// As it would be declared: `NUMERIC(18,4)`, `VARCHAR(60)`, …
    pub type_name: String,
    pub kind: ColumnKind,
    pub nullable: bool,
}
