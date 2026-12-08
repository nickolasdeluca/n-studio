//! Connections to PostgreSQL, over the `postgres` client.
//!
//! A [`Connection`] holds one client behind a lock for the catalog:
//! PostgreSQL's protocol runs one request at a time on a connection, so
//! requests wait their turn, as a Firebird connection's thread runs them in
//! order. Each editor's transaction gets a connection of its own (see
//! `lane`). Cancelling does not wait: it goes over a connection of its own,
//! as the protocol has it.

mod connection;
mod error;
mod lane;
mod params;
mod statement;
mod tls;
mod types;
mod value;

pub use connection::{Connection, QueryResult, ServerInfo};
pub use error::{Error, Result};
pub use params::{ConnectParams, SslMode};
pub use value::text_of;
