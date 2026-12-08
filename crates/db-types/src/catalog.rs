//! The names an SQL editor completes, as every engine reads them: each
//! relation with its columns, what else a statement can name, and the
//! foreign keys a join is written from.

use serde::Serialize;

use crate::ObjectKind;

/// A name, and how SQL writes it in its database: quoted where it would not
/// read back bare. On PostgreSQL `name` is what an editor's statement calls
/// it, bare where the `search_path` finds it, `schema.name` elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Word {
    pub name: String,
    pub sql: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Table,
    View,
    /// The catalog's own: Firebird's `RDB$`, `MON$`, `SEC$`
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Relation {
    #[serde(flatten)]
    pub word: Word,
    pub kind: RelationKind,
    /// In the order the relation declares them
    pub columns: Vec<Column>,
    /// Its schema, on PostgreSQL: where `schema.` completes it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// What the explorer names it, where that is not `word.name`: on
    /// PostgreSQL with its schema, quoted as SQL needs
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Column {
    #[serde(flatten)]
    pub word: Word,
    /// As it would be declared: `NUMERIC(18,4)`, `VARCHAR(60)`
    #[serde(rename = "type")]
    pub data_type: String,
    /// The key it is part of, the primary one before a unique one: what a
    /// row is usually looked up by, so what a list of columns starts with
    pub key: Option<Key>,
    /// Where it is in that key, from 0: a key's columns are listed in the
    /// order the key declares them, not in the relation's or by name
    pub key_position: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Primary,
    /// A unique constraint, or a unique index without one
    Unique,
}

/// Something that is not a relation but is named in statements
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    #[serde(flatten)]
    pub word: Word,
    pub kind: ObjectKind,
    /// What the explorer names it, where that is not `word.name`: a
    /// PostgreSQL routine with its argument types
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Catalog {
    /// By name
    pub relations: Vec<Relation>,
    pub others: Vec<Named>,
    /// Every foreign key: what a join between two relations is on
    pub references: Vec<Reference>,
}

/// A foreign key: `from` holds it, `to` has the key it points at, both by
/// the names relations have in the catalog
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub name: String,
    pub from: String,
    pub from_columns: Vec<String>,
    pub to: String,
    pub to_columns: Vec<String>,
}
