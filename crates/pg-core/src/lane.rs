//! An editor's transaction, on a connection of its own.
//!
//! PostgreSQL runs one transaction at a time on a connection, where Firebird
//! runs many on one attachment; every SQL editor owns its transaction, so
//! each gets a connection, a *lane*. A lane's thread holds the client and,
//! while it is open, the transaction, and runs the editor's requests in
//! order. Each statement runs under a savepoint: one that fails is rolled
//! back alone, and the transaction goes on, as it does on Firebird.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use db_types::{
    ColumnInfo, CursorId, ExecuteOptions, Executed, Fetched, Isolation, LockWait, Performance, Records, StatementType,
    TablePerformance, TxEnd, TxOptions, Value,
};
use postgres::types::ToSql;
use postgres::{CancelToken, Client, IsolationLevel, Portal, Transaction};

use crate::statement;
use crate::types;
use crate::value::{row_values, Param};
use crate::{Error, Result};

type Reply<T> = Sender<Result<T>>;

pub(crate) enum Request {
    Begin { options: TxOptions, reply: Reply<()> },
    Execute { sql: String, params: Vec<Value>, options: ExecuteOptions, cursor: CursorId, reply: Reply<Executed> },
    Describe { sql: String, reply: Reply<Vec<ColumnInfo>> },
    Fetch { cursor: CursorId, max: usize, reply: Reply<Fetched> },
    Close { cursor: CursorId, reply: Reply<()> },
    End { how: TxEnd, reply: Reply<()> },
}

impl Request {
    /// Answers a request that cannot be run now
    fn refuse(self, message: &str) {
        fn e<T>(message: &str) -> Result<T> {
            Err(Error::client(message))
        }
        let _ = match self {
            Request::Begin { reply, .. } => reply.send(e(message)).is_ok(),
            Request::Execute { reply, .. } => reply.send(e(message)).is_ok(),
            Request::Describe { reply, .. } => reply.send(e(message)).is_ok(),
            Request::Fetch { reply, .. } => reply.send(e(message)).is_ok(),
            Request::Close { reply, .. } => reply.send(e(message)).is_ok(),
            Request::End { reply, .. } => reply.send(e(message)).is_ok(),
        };
    }
}

pub(crate) struct Lane {
    requests: Sender<Request>,
    cancel: CancelToken,
    /// Running a request now: what a cancel stops
    busy: Arc<AtomicBool>,
    /// The client's connection broke: the lane is not used again
    closed: Arc<AtomicBool>,
}

impl Lane {
    pub(crate) fn open(client: Client) -> Self {
        let (requests, receiver) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let cancel = client.cancel_token();
        let (b, c) = (busy.clone(), closed.clone());
        std::thread::Builder::new()
            .name("pg-lane".into())
            .spawn(move || {
                run(client, receiver, &b);
                c.store(true, Ordering::SeqCst);
            })
            .expect("a thread for the transaction");
        Self { requests, cancel, busy, closed }
    }

    pub(crate) fn call<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T> {
        let (reply, answer) = mpsc::channel();
        self.requests.send(make(reply)).map_err(|_| Error::Closed)?;
        answer.recv().map_err(|_| Error::Closed)?
    }

    pub(crate) fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub(crate) fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }
}

fn run(mut client: Client, requests: Receiver<Request>, busy: &AtomicBool) {
    while let Ok(request) = requests.recv() {
        match request {
            Request::Begin { options, reply } => {
                {
                    busy.store(true, Ordering::SeqCst);
                    let started = begin(&mut client, options);
                    busy.store(false, Ordering::SeqCst);
                    match started {
                        Ok(tx) => {
                            let _ = reply.send(Ok(()));
                            in_transaction(tx, &requests, busy);
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e));
                        }
                    }
                }
                if client.is_closed() {
                    return;
                }
            }
            other => other.refuse("The transaction is over: start another."),
        }
    }
}

fn begin(client: &mut Client, options: TxOptions) -> Result<Transaction<'_>> {
    let isolation = match options.isolation {
        Isolation::ReadCommitted => IsolationLevel::ReadCommitted,
        Isolation::RepeatableRead => IsolationLevel::RepeatableRead,
        Isolation::Serializable => IsolationLevel::Serializable,
        Isolation::ReadCommittedNoRecVersion | Isolation::Snapshot | Isolation::SnapshotTableStability => {
            return Err(Error::client(
                "PostgreSQL has no such isolation level: pick Read Committed, Repeatable Read or Serializable.",
            ))
        }
    };
    let mut tx = client.build_transaction().isolation_level(isolation).read_only(options.read_only).start()?;
    // How long a statement waits for a lock; none is PostgreSQL's default,
    // forever. NOWAIT exists per statement only: a millisecond is as close.
    match options.lock_wait {
        LockWait::Wait => {}
        LockWait::NoWait => tx.batch_execute("SET LOCAL lock_timeout = 1")?,
        LockWait::Timeout { seconds } => tx.batch_execute(&format!("SET LOCAL lock_timeout = '{seconds}s'"))?,
    }
    Ok(tx)
}

/// A select's rows, read a page at a time
struct Cursor {
    portal: Portal,
    /// The tables' counters before it ran, when it runs with `performance`
    before: Option<Counters>,
}

/// Serves the editor's requests until its transaction ends
fn in_transaction(mut tx: Transaction<'_>, requests: &Receiver<Request>, busy: &AtomicBool) {
    let mut cursors: HashMap<CursorId, Cursor> = HashMap::new();
    while let Ok(request) = requests.recv() {
        busy.store(true, Ordering::SeqCst);
        match request {
            Request::Execute { sql, params, options, cursor, reply } => {
                let kind = statement::kind(&sql);
                if let StatementType::Commit | StatementType::Rollback = kind {
                    // A COMMIT or ROLLBACK typed in the editor ends its transaction
                    let how = if kind == StatementType::Commit { TxEnd::Commit } else { TxEnd::Rollback };
                    let started = Instant::now();
                    cursors.clear();
                    let ended = finish(tx, how).map(|()| Executed {
                        statement_type: kind,
                        columns: Vec::new(),
                        cursor: None,
                        rows: Vec::new(),
                        records: Records::default(),
                        plan: None,
                        explained_plan: None,
                        prepare_ms: 0.0,
                        execute_ms: ms(started),
                        ended: Some(how),
                        performance: None,
                    });
                    let _ = reply.send(ended);
                    busy.store(false, Ordering::SeqCst);
                    return;
                }
                let _ = reply.send(execute(&mut tx, &mut cursors, &sql, params, options, cursor, kind));
            }
            Request::Describe { sql, reply } => {
                let described = guarded(&mut tx, |tx| {
                    let statement = tx.prepare(&sql)?;
                    Ok(statement.params().iter().enumerate().map(|(i, ty)| types::parameter(i, ty)).collect())
                });
                let _ = reply.send(described);
            }
            Request::Fetch { cursor, max, reply } => {
                let _ = reply.send(fetch(&mut tx, &mut cursors, cursor, max));
            }
            Request::Close { cursor, reply } => {
                cursors.remove(&cursor);
                let _ = reply.send(Ok(()));
            }
            Request::End { how: how @ (TxEnd::Commit | TxEnd::Rollback), reply } => {
                cursors.clear();
                let _ = reply.send(finish(tx, how));
                busy.store(false, Ordering::SeqCst);
                return;
            }
            Request::End { reply, .. } => {
                let _ = reply.send(Err(Error::client(
                    "PostgreSQL cannot commit or roll back and keep the transaction: use Commit or Rollback.",
                )));
            }
            Request::Begin { reply, .. } => {
                let _ = reply.send(Err(Error::client("A transaction is open already.")));
            }
        }
        busy.store(false, Ordering::SeqCst);
    }
    // The editor is gone: dropping the transaction rolls it back
}

fn finish(tx: Transaction<'_>, how: TxEnd) -> Result<()> {
    Ok(match how {
        TxEnd::Commit => tx.commit()?,
        _ => tx.rollback()?,
    })
}

/// Runs `f` under a savepoint: if it fails, what it did is rolled back and
/// the transaction can go on
fn guarded<T>(tx: &mut Transaction<'_>, f: impl FnOnce(&mut Transaction<'_>) -> Result<T>) -> Result<T> {
    tx.batch_execute("SAVEPOINT n_studio")?;
    match f(tx) {
        Ok(value) => {
            tx.batch_execute("RELEASE SAVEPOINT n_studio")?;
            Ok(value)
        }
        Err(e) => {
            tx.batch_execute("ROLLBACK TO SAVEPOINT n_studio; RELEASE SAVEPOINT n_studio")?;
            Err(e)
        }
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

#[allow(clippy::too_many_arguments)]
fn execute(
    tx: &mut Transaction<'_>,
    cursors: &mut HashMap<CursorId, Cursor>,
    sql: &str,
    params: Vec<Value>,
    options: ExecuteOptions,
    cursor: CursorId,
    kind: StatementType,
) -> Result<Executed> {
    // A savepoint the user sets, releases or rolls back to is theirs: one of
    // ours around it would release it along with ours
    if kind == StatementType::Savepoint {
        return run_statement(tx, cursors, sql, params, options, cursor, kind);
    }
    guarded(tx, |tx| run_statement(tx, cursors, sql, params, options, cursor, kind))
}

fn run_statement(
    tx: &mut Transaction<'_>,
    cursors: &mut HashMap<CursorId, Cursor>,
    sql: &str,
    params: Vec<Value>,
    options: ExecuteOptions,
    cursor: CursorId,
    kind: StatementType,
) -> Result<Executed> {
    let prepared = Instant::now();
    let statement = tx.prepare(sql)?;
    let prepare_ms = ms(prepared);
    let mut columns: Vec<ColumnInfo> = statement.columns().iter().map(types::column).collect();
    origins(tx, &statement, &mut columns)?;
    let params: Vec<Param> = params.into_iter().map(Param).collect();
    let refs: Vec<&(dyn ToSql + Sync)> = params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
    let plan = if options.plan && statement::explainable(kind) { explain(tx, sql, &refs) } else { None };
    let before = if options.performance { Some(counters(tx)?) } else { None };
    let executed = Instant::now();
    let mut done = Executed {
        statement_type: kind,
        columns,
        cursor: None,
        rows: Vec::new(),
        records: Records::default(),
        plan,
        explained_plan: None,
        prepare_ms,
        execute_ms: 0.0,
        ended: None,
        performance: None,
    };
    if !done.columns.is_empty() {
        // Rows to page through: the statement runs as they are fetched
        let portal = tx.bind(&statement, &refs)?;
        done.execute_ms = ms(executed);
        if done.statement_type == StatementType::Other {
            done.statement_type = StatementType::Select;
        }
        done.cursor = Some(cursor);
        cursors.insert(cursor, Cursor { portal, before });
        return Ok(done);
    }
    let changed = tx.execute(&statement, &refs)? as i64;
    done.execute_ms = ms(executed);
    match kind {
        StatementType::Insert => done.records.inserted = changed,
        StatementType::Update => done.records.updated = changed,
        StatementType::Delete => done.records.deleted = changed,
        _ => {}
    }
    if let Some(before) = before {
        done.performance = Some(performance(&before, &counters(tx)?));
    }
    Ok(done)
}

/// Which table's column each result column is, where it is one: the
/// server gives the table's oid and the column's number, and the catalog
/// their names. The table is named as SQL names it, with its schema.
fn origins(tx: &mut Transaction<'_>, statement: &postgres::Statement, columns: &mut [ColumnInfo]) -> Result<()> {
    let mut tables: Vec<u32> = statement.columns().iter().filter_map(|c| c.table_oid()).collect();
    if tables.is_empty() {
        return Ok(());
    }
    tables.sort_unstable();
    tables.dedup();
    let found = tx.query(
        "select a.attrelid::int8, a.attnum::int4, quote_ident(n.nspname) || '.' || quote_ident(c.relname), a.attname::text \
         from pg_attribute a join pg_class c on c.oid = a.attrelid join pg_namespace n on n.oid = c.relnamespace \
         where a.attrelid = any ($1) and a.attnum > 0",
        &[&tables],
    )?;
    for (info, column) in columns.iter_mut().zip(statement.columns()) {
        let (Some(table), Some(number)) = (column.table_oid(), column.column_id()) else { continue };
        let origin =
            found.iter().find(|r| r.get::<_, i64>(0) == i64::from(table) && r.get::<_, i32>(1) == i32::from(number));
        if let Some(row) = origin {
            info.relation = row.get(2);
            info.field = row.get(3);
        }
    }
    Ok(())
}

fn fetch(
    tx: &mut Transaction<'_>,
    cursors: &mut HashMap<CursorId, Cursor>,
    cursor: CursorId,
    max: usize,
) -> Result<Fetched> {
    let Some(open) = cursors.get(&cursor) else {
        return Err(Error::client("That result is closed."));
    };
    if max == 0 {
        // The protocol takes zero as "all of them"
        return Ok(Fetched { rows: Vec::new(), eof: false, fetch_ms: 0.0, performance: None });
    }
    let started = Instant::now();
    let portal = open.portal.clone();
    let rows = match guarded(tx, |tx| Ok(tx.query_portal(&portal, i32::try_from(max).unwrap_or(i32::MAX))?)) {
        Ok(rows) => rows,
        Err(e) => {
            // A cursor that failed has nothing more to give
            cursors.remove(&cursor);
            return Err(e);
        }
    };
    let rows = rows.iter().map(row_values).collect::<Result<Vec<_>>>()?;
    let fetch_ms = ms(started);
    let eof = rows.len() < max;
    let mut performance_at_end = None;
    if eof {
        if let Some(Cursor { before: Some(before), .. }) = cursors.remove(&cursor) {
            performance_at_end = Some(performance(&before, &counters(tx)?));
        }
    }
    Ok(Fetched { rows, eof, fetch_ms, performance: performance_at_end })
}

/// The plan, as `EXPLAIN` prints it; none when the server will not explain
/// the statement. It is planned, not run.
fn explain(tx: &mut Transaction<'_>, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Option<String> {
    let explained = guarded(tx, |tx| {
        let rows = tx.query(&format!("EXPLAIN {sql}"), params)?;
        Ok(rows.iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>().join("\n"))
    });
    explained.ok()
}

/// A table's counters for this transaction, by "schema.table"
type Counters = HashMap<String, [i64; 5]>;

/// What this transaction has read and changed, by table. The `xact` views
/// count the transaction's own work, as Firebird's counters are the
/// attachment's.
fn counters(tx: &mut Transaction<'_>) -> Result<Counters> {
    let rows = tx.query(
        "select schemaname::text, relname::text, coalesce(seq_tup_read, 0), coalesce(idx_tup_fetch, 0), \
         n_tup_ins, n_tup_upd, n_tup_del from pg_stat_xact_user_tables",
        &[],
    )?;
    Ok(rows
        .iter()
        .map(|r| {
            let schema: String = r.get(0);
            let table: String = r.get(1);
            let name = if schema == "public" { table } else { format!("{schema}.{table}") };
            (name, [r.get(2), r.get(3), r.get(4), r.get(5), r.get(6)])
        })
        .collect())
}

/// The counters' difference. PostgreSQL has no per-statement pages or
/// memory to show: those stay zero.
fn performance(before: &Counters, after: &Counters) -> Performance {
    let mut tables: Vec<TablePerformance> = after
        .iter()
        .filter_map(|(table, a)| {
            let b = before.get(table).copied().unwrap_or_default();
            let d: Vec<i64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            (d.iter().any(|n| *n != 0)).then(|| TablePerformance {
                table: table.clone(),
                non_indexed_reads: d[0],
                indexed_reads: d[1],
                inserts: d[2],
                updates: d[3],
                deletes: d[4],
                ..Default::default()
            })
        })
        .collect();
    tables.sort_by(|a, b| a.table.cmp(&b.table));
    Performance { tables, ..Default::default() }
}
