//! What a database holds, as the explorer shows it: the kinds of object of
//! every engine, and one object as a list names it.

use serde::{Deserialize, Serialize};

/// The kinds of object the explorer shows. Each engine has some of them:
/// [`ObjectKind::FIREBIRD`], [`ObjectKind::POSTGRES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Domain,
    Table,
    View,
    /// PostgreSQL's
    MaterializedView,
    Procedure,
    /// Stored functions: PSQL ones from Firebird 3, any of PostgreSQL's
    Function,
    /// Firebird 3 and later
    Package,
    Trigger,
    /// Firebird's sequences, as IBExpert names them
    Generator,
    /// PostgreSQL's
    Sequence,
    Exception,
    /// External functions declared with DECLARE EXTERNAL FUNCTION
    Udf,
    /// PostgreSQL's enums, composites and ranges
    Type,
    Role,
    Index,
    /// PostgreSQL's: a level of the explorer more than a kind
    Schema,
    /// PostgreSQL's
    Extension,
}

impl ObjectKind {
    /// Firebird's kinds, in explorer order
    pub const FIREBIRD: [ObjectKind; 12] = [
        ObjectKind::Domain,
        ObjectKind::Table,
        ObjectKind::View,
        ObjectKind::Procedure,
        ObjectKind::Function,
        ObjectKind::Package,
        ObjectKind::Trigger,
        ObjectKind::Generator,
        ObjectKind::Exception,
        ObjectKind::Udf,
        ObjectKind::Role,
        ObjectKind::Index,
    ];

    /// What a PostgreSQL schema holds, in explorer order. Triggers and
    /// indexes are shown with their table.
    pub const POSTGRES: [ObjectKind; 8] = [
        ObjectKind::Table,
        ObjectKind::View,
        ObjectKind::MaterializedView,
        ObjectKind::Function,
        ObjectKind::Procedure,
        ObjectKind::Sequence,
        ObjectKind::Type,
        ObjectKind::Domain,
    ];

    /// What a PostgreSQL database holds beside its schemas
    pub const POSTGRES_DATABASE: [ObjectKind; 2] = [ObjectKind::Extension, ObjectKind::Role];

    /// One of the kind, as a title or a menu names it
    pub fn singular(self) -> &'static str {
        match self {
            ObjectKind::Domain => "Domain",
            ObjectKind::Table => "Table",
            ObjectKind::View => "View",
            ObjectKind::MaterializedView => "Materialized View",
            ObjectKind::Procedure => "Procedure",
            ObjectKind::Function => "Function",
            ObjectKind::Package => "Package",
            ObjectKind::Trigger => "Trigger",
            ObjectKind::Generator => "Generator",
            ObjectKind::Sequence => "Sequence",
            ObjectKind::Exception => "Exception",
            ObjectKind::Udf => "UDF",
            ObjectKind::Type => "Type",
            ObjectKind::Role => "Role",
            ObjectKind::Index => "Index",
            ObjectKind::Schema => "Schema",
            ObjectKind::Extension => "Extension",
        }
    }

    /// The explorer's heading for the kind, as IBExpert names Firebird's
    pub fn label(self) -> &'static str {
        match self {
            ObjectKind::Domain => "Domains",
            ObjectKind::Table => "Tables",
            ObjectKind::View => "Views",
            ObjectKind::MaterializedView => "Materialized Views",
            ObjectKind::Procedure => "Procedures",
            ObjectKind::Function => "Functions",
            ObjectKind::Package => "Packages",
            ObjectKind::Trigger => "Triggers",
            ObjectKind::Generator => "Generators",
            ObjectKind::Sequence => "Sequences",
            ObjectKind::Exception => "Exceptions",
            ObjectKind::Udf => "UDFs",
            ObjectKind::Type => "Types",
            ObjectKind::Role => "Roles",
            ObjectKind::Index => "Indices",
            ObjectKind::Schema => "Schemas",
            ObjectKind::Extension => "Extensions",
        }
    }
}

/// One object, as the explorer lists it
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DbObject {
    /// What names it to the server and to the viewers: on PostgreSQL its
    /// schema too, `sales.orders`
    pub name: String,
    /// The table it belongs to, for triggers and indices
    pub parent: Option<String>,
    /// The start of its COMMENT ON text
    pub description: Option<String>,
    /// What the explorer shows in place of `name` where the schema is
    /// already said: `orders` inside `sales`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}
