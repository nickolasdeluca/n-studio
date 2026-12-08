//! What the editor's statements are, as `pg-sql` reads them

use db_types::StatementType;

pub(crate) use pg_sql::kind;

/// Whether the statement may have a plan to show
pub(crate) fn explainable(kind: StatementType) -> bool {
    matches!(kind, StatementType::Select | StatementType::Insert | StatementType::Update | StatementType::Delete)
}
