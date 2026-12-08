//! A table's rows changed from a grid: how they can be, and what was done
//! to them. Each engine writes the statements that make the changes.

use serde::{Deserialize, Serialize};

/// How a table's rows can be changed
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowEditing {
    /// The columns that tell a row from every other
    pub key: Vec<String>,
    /// The columns a value can be typed into
    pub editable: Vec<String>,
}

/// A column given a value; `None` is NULL
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Assign {
    pub column: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RowUpdate {
    /// The row's key as it was read, in the key's column order
    pub key: Vec<Option<String>>,
    pub set: Vec<Assign>,
}

/// What was done to a grid's rows and is not in the table yet
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RowChanges {
    pub updates: Vec<RowUpdate>,
    /// The keys of the rows to delete
    pub deletes: Vec<Vec<Option<String>>>,
    /// New rows: the columns given a value; the rest take their defaults
    pub inserts: Vec<Vec<Assign>>,
}
