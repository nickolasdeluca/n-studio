//! What an SQL editor works with, whatever the engine: its transaction,
//! the statements run in it, the pages of rows they return, and what each
//! statement cost.

use serde::{Deserialize, Serialize};

use crate::{ColumnInfo, Value};

/// An editor's transaction, by the id `Connection::begin` gave it
pub type TxId = u64;
/// An open result set, by the id `Connection::execute` gave it
pub type CursorId = u64;

/// The transaction isolation level: Firebird's as IBExpert's TIL selector
/// names them, and PostgreSQL's. Each engine refuses the other's.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    /// Sees what others commit; never waits on a newer record version
    #[default]
    ReadCommitted,
    /// Read committed that waits on (or, without wait, fails at) an
    /// uncommitted record version
    ReadCommittedNoRecVersion,
    /// One consistent view from the transaction's start
    Snapshot,
    /// Snapshot, and other transactions cannot write the tables it reads
    SnapshotTableStability,
    /// PostgreSQL's: one view from the first statement on
    RepeatableRead,
    /// PostgreSQL's: as if the transactions ran one after another
    Serializable,
}

/// What a transaction does when a record it needs is locked
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LockWait {
    #[default]
    Wait,
    NoWait,
    Timeout {
        seconds: u32,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TxOptions {
    pub isolation: Isolation,
    pub read_only: bool,
    pub lock_wait: LockWait,
}

/// How a transaction ends
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxEnd {
    Commit,
    /// Commits and keeps the transaction (and its cursors) open
    CommitRetaining,
    Rollback,
    RollbackRetaining,
}

impl TxEnd {
    /// Whether the transaction is over afterwards
    pub fn closes(self) -> bool {
        matches!(self, TxEnd::Commit | TxEnd::Rollback)
    }
}

/// What kind of statement ran
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementType {
    Select,
    SelectForUpdate,
    Insert,
    Update,
    Delete,
    Ddl,
    ExecProcedure,
    SetGenerator,
    Savepoint,
    Commit,
    Rollback,
    StartTransaction,
    Other,
}

impl StatementType {
    /// Leaves a cursor open to fetch from
    pub fn has_cursor(self) -> bool {
        matches!(self, StatementType::Select | StatementType::SelectForUpdate)
    }

    /// Has an access plan to show
    pub fn has_plan(self) -> bool {
        matches!(
            self,
            StatementType::Select
                | StatementType::SelectForUpdate
                | StatementType::Insert
                | StatementType::Update
                | StatementType::Delete
                | StatementType::ExecProcedure
        )
    }
}

/// What one statement did
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Executed {
    pub statement_type: StatementType,
    pub columns: Vec<ColumnInfo>,
    /// Open for a select: fetch from it, then close it
    pub cursor: Option<CursorId>,
    /// An EXECUTE PROCEDURE's output row
    pub rows: Vec<Vec<Value>>,
    pub records: Records,
    pub plan: Option<String>,
    /// Firebird 3+
    pub explained_plan: Option<String>,
    pub prepare_ms: f64,
    pub execute_ms: f64,
    /// A COMMIT or ROLLBACK typed in the editor ends its transaction
    pub ended: Option<TxEnd>,
    /// Without a cursor, the counters are final already
    pub performance: Option<Performance>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Records {
    pub selected: i64,
    pub inserted: i64,
    pub updated: i64,
    pub deleted: i64,
}

/// A page of rows from a cursor
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fetched {
    pub rows: Vec<Vec<Value>>,
    /// The cursor has no more rows (and is closed)
    pub eof: bool,
    pub fetch_ms: f64,
    /// At the end, what the whole statement cost, if it ran with
    /// `performance`
    pub performance: Option<Performance>,
}

/// A blob's content, or as much of it as was asked for
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlobContent {
    /// A TEXT blob, decoded
    pub text: Option<String>,
    /// Any other blob
    pub bytes: Vec<u8>,
    /// All of it: not cut at the size asked for
    pub complete: bool,
}

/// IBExpert's Performance Analysis: the attachment's counters since the
/// statement started. PostgreSQL counts by table only: its page and memory
/// figures stay zero.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Performance {
    pub reads: i64,
    pub writes: i64,
    pub fetches: i64,
    pub marks: i64,
    pub current_memory: i64,
    pub max_memory: i64,
    pub buffers: i64,
    pub page_size: i64,
    pub tables: Vec<TablePerformance>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePerformance {
    pub table: String,
    pub indexed_reads: i64,
    pub non_indexed_reads: i64,
    pub inserts: i64,
    pub updates: i64,
    pub deletes: i64,
    pub backouts: i64,
    pub purges: i64,
    pub expunges: i64,
}

/// How `execute` should go
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteOptions {
    /// Ask for the plans: one more round trip
    pub plan: bool,
    /// Snapshot the counters before, for `performance`: one more round trip
    /// before and one for each reading
    pub performance: bool,
}

impl Default for ExecuteOptions {
    fn default() -> Self {
        Self { plan: true, performance: true }
    }
}
