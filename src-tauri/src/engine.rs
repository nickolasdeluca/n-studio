//! An open connection, whatever its engine, and what that engine can do.
//!
//! The app holds a `Session` per connected registration. A feature both
//! engines have matches on it; a feature only one has asks for that engine's
//! connection and is refused on the other. With one engine so far, every
//! match has one arm: the second variant makes the compiler point at each
//! place that has to decide.

use std::sync::Arc;

use db_types::{BlobContent, ColumnInfo, CursorId, ExecuteOptions, Executed, Fetched, TxEnd, TxId, TxOptions, Value};
use fb_core::{ConnectParams, Connection, ServerInfo};
use serde::Serialize;

use crate::error::{AppError, AppResult};

#[derive(Clone)]
pub enum Session {
    Firebird {
        conn: Arc<Connection>,
        /// What it was opened with, for what needs a connection of its own
        /// to the same server as the same user (services, the monitor).
        /// Only in memory, and only while connected.
        params: ConnectParams,
    },
    Postgres {
        conn: Arc<pg_core::Connection>,
        /// As Firebird's: in memory, while connected
        params: pg_core::ConnectParams,
    },
}

impl Session {
    /// The Firebird connection, for what only Firebird has
    pub fn firebird(&self) -> AppResult<&Arc<Connection>> {
        match self {
            Session::Firebird { conn, .. } => Ok(conn),
            Session::Postgres { .. } => Err(unsupported()),
        }
    }

    /// What the Firebird connection was opened with
    pub fn firebird_params(&self) -> AppResult<&ConnectParams> {
        match self {
            Session::Firebird { params, .. } => Ok(params),
            Session::Postgres { .. } => Err(unsupported()),
        }
    }

    /// The password it connected with, to reconnect or to clone a registration
    pub fn password(&self) -> &str {
        match self {
            Session::Firebird { params, .. } => &params.password,
            Session::Postgres { params, .. } => &params.password,
        }
    }

    // The SQL editor's requests, which both engines answer in the same shapes

    pub fn begin(&self, options: TxOptions) -> AppResult<TxId> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.begin(options)?,
            Session::Postgres { conn, .. } => conn.begin(options)?,
        })
    }

    pub fn end(&self, tx: TxId, how: TxEnd) -> AppResult<()> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.end(tx, how)?,
            Session::Postgres { conn, .. } => conn.end(tx, how)?,
        })
    }

    /// Stops what the connection is running; `false` when nothing ran
    pub fn cancel(&self) -> AppResult<bool> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.cancel()?,
            Session::Postgres { conn, .. } => conn.cancel()?,
        })
    }

    pub fn describe_params(&self, tx: TxId, sql: &str) -> AppResult<Vec<ColumnInfo>> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.describe_params(tx, sql)?,
            Session::Postgres { conn, .. } => conn.describe_params(tx, sql)?,
        })
    }

    pub fn execute(&self, tx: TxId, sql: &str, params: Vec<Value>, options: ExecuteOptions) -> AppResult<Executed> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.execute(tx, sql, params, options)?,
            Session::Postgres { conn, .. } => conn.execute(tx, sql, params, options)?,
        })
    }

    pub fn fetch(&self, cursor: CursorId, max: usize) -> AppResult<Fetched> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.fetch(cursor, max)?,
            Session::Postgres { conn, .. } => conn.fetch(cursor, max)?,
        })
    }

    pub fn read_blob(&self, tx: TxId, id: u64, text: bool, max: usize) -> AppResult<BlobContent> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.read_blob(tx, id, text, max)?,
            Session::Postgres { conn, .. } => conn.read_blob(tx, id, text, max)?,
        })
    }

    pub fn close_cursor(&self, cursor: CursorId) -> AppResult<()> {
        Ok(match self {
            Session::Firebird { conn, .. } => conn.close_cursor(cursor)?,
            Session::Postgres { conn, .. } => conn.close_cursor(cursor)?,
        })
    }

    /// What the UI is told of the connection
    pub fn view(&self) -> ServerView {
        match self {
            Session::Firebird { conn, .. } => ServerView {
                engine: "firebird",
                info: ServerDetails::Firebird(conn.info().clone()),
                capabilities: Capabilities::FIREBIRD,
            },
            Session::Postgres { conn, .. } => ServerView {
                engine: "postgres",
                info: ServerDetails::Postgres(conn.info().clone()),
                capabilities: Capabilities::POSTGRES,
            },
        }
    }
}

/// What an engine can do that another may not. The UI hides what is not
/// there; a command reaching an engine without it is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// The activity monitor: a trace of the server, and what it is doing now
    pub activity_monitor: bool,
    /// The server's services: backup, restore, validation, statistics,
    /// users, shutdown
    pub services: bool,
    /// Stepping through a procedure or function
    pub debugger: bool,
    /// Commit and rollback that keep the transaction open
    pub retaining: bool,
}

impl Capabilities {
    pub const FIREBIRD: Capabilities =
        Capabilities { activity_monitor: true, services: true, debugger: true, retaining: true };
    /// What M13 brings: none of these yet (M15 and M16 add the first two)
    pub const POSTGRES: Capabilities =
        Capabilities { activity_monitor: false, services: false, debugger: false, retaining: false };
}

/// A connected registration's server, as the UI is told of it
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerView {
    pub engine: &'static str,
    /// The engine's own description of the server
    #[serde(flatten)]
    pub info: ServerDetails,
    pub capabilities: Capabilities,
}

/// Each engine's description of its server, in its own fields
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum ServerDetails {
    Firebird(ServerInfo),
    Postgres(pg_core::ServerInfo),
}

/// The refusal a feature gives an engine without it
fn unsupported() -> AppError {
    AppError::Invalid { message: "This is not available on a PostgreSQL database yet.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ui_gets_the_server_with_its_engine_and_capabilities() {
        let info = ServerInfo {
            engine_version: "5.0.1".into(),
            major: 5,
            minor: 0,
            ods_major: 13,
            ods_minor: 1,
            page_size: 16384,
            dialect: 3,
            charset: "UTF8".into(),
        };
        let view = ServerView { engine: "firebird", info: ServerDetails::Firebird(info), capabilities: Capabilities::FIREBIRD };
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["engine"], "firebird");
        // The engine's own fields stay where the UI has read them since M1
        assert_eq!(json["engine_version"], "5.0.1");
        assert_eq!(json["ods_major"], 13);
        assert_eq!(
            json["capabilities"],
            serde_json::json!({ "activityMonitor": true, "services": true, "debugger": true, "retaining": true })
        );
    }
}
