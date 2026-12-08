//! What a PostgreSQL database is doing now, from `pg_stat_database`,
//! `pg_stat_activity` and `pg_locks`: for the agent, which is told the
//! shape of the load and never who is connected. No user, client address
//! or application name leaves here; a statement's text does, for the caller
//! to take its values out.

use pg_core::{Connection, Result};
use serde::Serialize;

use crate::rows;

/// The database's counters since they were last reset
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseStats {
    pub backends: i64,
    pub max_connections: i64,
    pub commits: i64,
    pub rollbacks: i64,
    pub blocks_read: i64,
    pub blocks_hit: i64,
    pub deadlocks: i64,
    pub conflicts: i64,
    pub temp_files: i64,
    pub temp_bytes: i64,
    /// Transactions since the oldest unfrozen one: how near wraparound is
    pub frozen_xid_age: i64,
}

/// A connection to the database, and what it is doing
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backend {
    pub pid: i64,
    /// One of N Studio's own connections
    pub is_n_studio: bool,
    pub state: Option<String>,
    pub backend_type: Option<String>,
    pub connected_seconds: Option<i64>,
    /// How long its transaction has been open
    pub transaction_seconds: Option<i64>,
    /// How long its statement has run, or the last one ran
    pub statement_seconds: Option<i64>,
    pub wait_event_type: Option<String>,
    pub wait_event: Option<String>,
    /// Transactions since its own began writing, and since the snapshot it
    /// holds: what keeps VACUUM from cleaning up
    pub xid_age: Option<i64>,
    pub xmin_age: Option<i64>,
    /// The statement it runs, or the last one of a transaction left open;
    /// values in it are the caller's to take out
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    /// The connections holding what it waits for
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<i64>,
    /// The locks it waits for: mode and what on
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
}

/// How many locks of a mode the database's connections hold or wait for
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockCount {
    pub mode: String,
    pub granted: bool,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub database: DatabaseStats,
    /// Oldest transaction first, then the idle by how long connected
    pub backends: Vec<Backend>,
    pub locks: Vec<LockCount>,
}

const DATABASE: &str = "select s.numbackends, current_setting('max_connections')::int, s.xact_commit, \
     s.xact_rollback, s.blks_read, s.blks_hit, s.deadlocks, s.conflicts, s.temp_files, s.temp_bytes, \
     (select age(d.datfrozenxid) from pg_database d where d.datname = current_database()) \
     from pg_stat_database s where s.datname = current_database()";

/// Every connection to this database but the one asking
const BACKENDS: &str = "select a.pid, a.application_name = 'N Studio', a.state, a.backend_type, \
     extract(epoch from now() - a.backend_start)::bigint, extract(epoch from now() - a.xact_start)::bigint, \
     extract(epoch from now() - a.query_start)::bigint, a.wait_event_type, a.wait_event, \
     age(a.backend_xid), age(a.backend_xmin), \
     case when a.state is distinct from 'idle' then a.query end, \
     array_to_string(pg_blocking_pids(a.pid), ','), \
     (select string_agg(l.mode || ' on ' || coalesce(l.relation::regclass::text, l.locktype), ', ' order by l.mode) \
      from pg_locks l where l.pid = a.pid and not l.granted) \
     from pg_stat_activity a \
     where a.datname = current_database() and a.pid <> pg_backend_pid() \
     order by a.xact_start nulls last, a.backend_start";

const LOCKS: &str = "select l.mode, l.granted, count(*) from pg_locks l \
     join pg_stat_activity a on a.pid = l.pid \
     where a.datname = current_database() and a.pid <> pg_backend_pid() \
     group by 1, 2 order by 3 desc, 1";

pub fn activity(conn: &Connection) -> Result<Activity> {
    let number = |v: Option<String>| v.and_then(|n| n.parse::<i64>().ok());
    let database = rows(conn, DATABASE, &[])?
        .into_iter()
        .next()
        .map(|r| {
            let at = |i: usize| number(r.get(i).cloned().flatten()).unwrap_or(0);
            DatabaseStats {
                backends: at(0),
                max_connections: at(1),
                commits: at(2),
                rollbacks: at(3),
                blocks_read: at(4),
                blocks_hit: at(5),
                deadlocks: at(6),
                conflicts: at(7),
                temp_files: at(8),
                temp_bytes: at(9),
                frozen_xid_age: at(10),
            }
        })
        .unwrap_or_default();
    let backends = rows(conn, BACKENDS, &[])?
        .into_iter()
        .map(|r| {
            let at = |i: usize| r.get(i).cloned().flatten();
            Backend {
                pid: number(at(0)).unwrap_or(0),
                is_n_studio: at(1).as_deref() == Some("true"),
                state: at(2),
                backend_type: at(3),
                connected_seconds: number(at(4)),
                transaction_seconds: number(at(5)),
                statement_seconds: number(at(6)),
                wait_event_type: at(7),
                wait_event: at(8),
                xid_age: number(at(9)),
                xmin_age: number(at(10)),
                sql: at(11).filter(|q| !q.trim().is_empty()),
                blocked_by: at(12)
                    .map(|pids| pids.split(',').filter_map(|p| p.parse().ok()).collect())
                    .unwrap_or_default(),
                waiting_for: at(13),
            }
        })
        .collect();
    let locks = rows(conn, LOCKS, &[])?
        .into_iter()
        .map(|r| {
            let at = |i: usize| r.get(i).cloned().flatten();
            LockCount {
                mode: at(0).unwrap_or_default(),
                granted: at(1).as_deref() == Some("true"),
                count: number(at(2)).unwrap_or(0),
            }
        })
        .collect();
    Ok(Activity { database, backends, locks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::fixture;
    use db_types::{ExecuteOptions, TxEnd, TxOptions};

    #[test]
    fn a_transaction_left_open_is_seen() {
        let Some(conn) = fixture() else { return };
        let tx = conn.begin(TxOptions { read_only: true, ..Default::default() }).unwrap();
        let executed =
            conn.execute(tx, "select count(*) from sales.customer", vec![], ExecuteOptions::default()).unwrap();
        if let Some(cursor) = executed.cursor {
            let _ = conn.fetch(cursor, 10).unwrap();
            let _ = conn.close_cursor(cursor);
        }
        let seen = activity(&conn);
        conn.end(tx, TxEnd::Rollback).unwrap();
        let seen = seen.unwrap();
        // The lane's last statement may be the editor's own reading of its
        // statistics: the transaction is what is looked for
        let open = seen
            .backends
            .iter()
            .find(|b| b.is_n_studio && b.state.as_deref() == Some("idle in transaction"))
            .unwrap_or_else(|| panic!("the editor's lane: {} connections", seen.backends.len()));
        assert!(open.sql.is_some());
        assert!(open.transaction_seconds.is_some());
        assert!(seen.database.max_connections > 0);
        assert!(seen.locks.iter().any(|l| l.granted));
    }
}
