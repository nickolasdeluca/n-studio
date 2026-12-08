//! What every engine hands the app in the same shape: values, the columns
//! they come in, and exact decimals. The engines' crates produce these and
//! depend on nothing of each other; the app and the UI read only these.

mod column;
mod decimal;
mod value;

pub use column::{ColumnInfo, ColumnKind};
pub use decimal::{Decimal, ParseDecimalError, MAX_SCALE};
pub use value::Value;
