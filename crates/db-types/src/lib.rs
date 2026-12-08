//! What every engine hands the app in the same shape: values, the columns
//! they come in, exact decimals, and what an SQL editor works with. The engines' crates produce these and
//! depend on nothing of each other; the app and the UI read only these.

pub mod catalog;
pub mod rows;
mod column;
mod decimal;
mod editor;
mod object;
mod value;

pub use column::{ColumnInfo, ColumnKind};
pub use decimal::{Decimal, ParseDecimalError, MAX_SCALE};
pub use editor::{
    BlobContent, CursorId, ExecuteOptions, Executed, Fetched, Isolation, LockWait, Performance, Records, StatementType,
    TablePerformance, TxEnd, TxId, TxOptions,
};
pub use object::{DbObject, ObjectKind};
pub use value::Value;
