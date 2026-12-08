use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use db_types::{
    BlobContent, ColumnInfo, CursorId, ExecuteOptions, Executed, Fetched, Records, StatementType, TxEnd, TxId,
    TxOptions, Value,
};
use postgres::types::ToSql;
use postgres::{CancelToken, Client, NoTls};
use serde::Serialize;
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::lane::{Lane, Request};
use crate::value::{row_values, Param};
use crate::{statement, tls, ConnectParams, Error, Result};

/// Idle lanes kept for the next transaction, so a commit and a new
/// statement do not cost a new connection
const IDLE_LANES: usize = 2;

/// The server and database a connection reached
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerInfo {
    /// As the server reports it, e.g. "18.1" or "16.4 (Debian 16.4-1)"
    pub engine_version: String,
    pub major: u32,
    pub minor: u32,
    pub database: String,
    /// The user connected as
    pub user: String,
    /// The database's encoding
    pub encoding: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

/// A connection for reading the catalog and what needs no transaction of
/// the editor's, and a lane of its own for each editor's transaction
pub struct Connection {
    client: Mutex<Client>,
    cancel: CancelToken,
    /// How lanes and cancel requests reach the server: as the connection did
    tls: Option<MakeRustlsConnect>,
    params: ConnectParams,
    info: ServerInfo,
    lanes: Mutex<HashMap<TxId, Arc<Lane>>>,
    idle: Mutex<Vec<Arc<Lane>>>,
    /// Each open cursor's transaction
    cursors: Mutex<HashMap<CursorId, TxId>>,
    next: AtomicU64,
    /// The catalog's connection is running a request
    busy: AtomicBool,
}

impl Connection {
    pub fn open(params: &ConnectParams) -> Result<Self> {
        let tls = tls::connector(params.ssl_mode)?;
        let config = params.config();
        let mut client = connect(&config, &tls)?;
        let info = server_info(&mut client)?;
        Ok(Self {
            cancel: client.cancel_token(),
            client: Mutex::new(client),
            tls,
            params: params.clone(),
            info,
            lanes: Mutex::default(),
            idle: Mutex::default(),
            cursors: Mutex::default(),
            next: AtomicU64::new(1),
            busy: AtomicBool::new(false),
        })
    }

    pub fn info(&self) -> &ServerInfo {
        &self.info
    }

    /// Runs a statement and reads all its rows: for metadata and other
    /// small reads, not for what a grid pages through
    pub fn query(&self, sql: &str, params: Vec<Value>) -> Result<QueryResult> {
        let mut client = self.client()?;
        self.busy.store(true, Ordering::SeqCst);
        let result = Self::read(&mut client, sql, params);
        self.busy.store(false, Ordering::SeqCst);
        result
    }

    fn read(client: &mut Client, sql: &str, params: Vec<Value>) -> Result<QueryResult> {
        let statement = client.prepare(sql)?;
        let params: Vec<Param> = params.into_iter().map(Param).collect();
        let refs: Vec<&(dyn ToSql + Sync)> = params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let rows = client.query(&statement, &refs)?;
        let columns = statement.columns().iter().map(|c| c.name().to_string()).collect();
        let rows = rows.iter().map(row_values).collect::<Result<Vec<_>>>()?;
        Ok(QueryResult { columns, rows })
    }

    /// Asks the server to stop what this connection and its editors'
    /// transactions are running; `false` when none was running a request
    pub fn cancel(&self) -> Result<bool> {
        let mut any = self.busy.load(Ordering::SeqCst);
        if any {
            self.send_cancel(&self.cancel)?;
        }
        let lanes: Vec<Arc<Lane>> = self.lanes.lock().unwrap().values().cloned().collect();
        for lane in lanes.iter().filter(|l| l.busy()) {
            self.send_cancel(lane.cancel_token())?;
            any = true;
        }
        Ok(any)
    }

    fn send_cancel(&self, token: &CancelToken) -> Result<()> {
        match &self.tls {
            Some(tls) => token.cancel_query(tls.clone())?,
            None => token.cancel_query(NoTls)?,
        }
        Ok(())
    }

    /// Starts an editor's transaction, on a lane of its own
    pub fn begin(&self, options: TxOptions) -> Result<TxId> {
        let reused = self.idle.lock().unwrap().pop();
        let lane = match reused {
            Some(lane) => lane,
            None => Arc::new(Lane::open(connect(&self.params.config(), &self.tls)?)),
        };
        lane.call(|reply| Request::Begin { options, reply })?;
        let tx = self.next.fetch_add(1, Ordering::Relaxed);
        self.lanes.lock().unwrap().insert(tx, lane);
        Ok(tx)
    }

    /// Commits or rolls back. PostgreSQL cannot keep a transaction across a
    /// commit: the retaining ways are refused.
    pub fn end(&self, tx: TxId, how: TxEnd) -> Result<()> {
        let lane = self.lane(tx)?;
        let ended = lane.call(|reply| Request::End { how, reply });
        // A commit that fails has rolled back: the transaction is over either way
        if how.closes() && !matches!(&ended, Err(Error::Client { .. })) {
            self.done_with(tx);
        }
        ended
    }

    /// Runs one statement in `tx`. A select leaves a cursor to fetch from.
    pub fn execute(&self, tx: TxId, sql: &str, params: Vec<Value>, options: ExecuteOptions) -> Result<Executed> {
        let lane = self.lane(tx)?;
        let cursor = self.next.fetch_add(1, Ordering::Relaxed);
        let executed = lane.call(|reply| Request::Execute {
            sql: sql.to_string(),
            params: params.clone(),
            options,
            cursor,
            reply,
        });
        match executed {
            Ok(executed) => {
                if executed.cursor.is_some() {
                    self.cursors.lock().unwrap().insert(cursor, tx);
                }
                if executed.ended.is_some_and(TxEnd::closes) {
                    self.done_with(tx);
                }
                Ok(executed)
            }
            // VACUUM, CREATE DATABASE and their like refuse a transaction
            // block: they run on their own, committed as they end
            Err(Error::Server { sqlstate, .. }) if sqlstate == "25001" => self.run_alone(sql, params),
            Err(e) => Err(e),
        }
    }

    fn run_alone(&self, sql: &str, params: Vec<Value>) -> Result<Executed> {
        let mut client = self.client()?;
        let started = std::time::Instant::now();
        let params: Vec<Param> = params.into_iter().map(Param).collect();
        let refs: Vec<&(dyn ToSql + Sync)> = params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let changed = client.execute(sql, &refs)?;
        let kind = statement::kind(sql);
        let mut records = Records::default();
        if kind == StatementType::Delete {
            records.deleted = changed as i64;
        }
        Ok(Executed {
            statement_type: kind,
            columns: Vec::new(),
            cursor: None,
            rows: Vec::new(),
            records,
            plan: None,
            explained_plan: None,
            prepare_ms: 0.0,
            execute_ms: started.elapsed().as_secs_f64() * 1000.0,
            ended: None,
            performance: None,
        })
    }

    /// The parameters `sql` takes, as the server declares them
    pub fn describe_params(&self, tx: TxId, sql: &str) -> Result<Vec<ColumnInfo>> {
        self.lane(tx)?.call(|reply| Request::Describe { sql: sql.to_string(), reply })
    }

    /// Up to `max` more rows of a cursor; at the end it is closed
    pub fn fetch(&self, cursor: CursorId, max: usize) -> Result<Fetched> {
        let tx = self.cursor_tx(cursor)?;
        let fetched = self.lane(tx)?.call(|reply| Request::Fetch { cursor, max, reply });
        if fetched.as_ref().map_or(true, |f| f.eof) {
            self.cursors.lock().unwrap().remove(&cursor);
        }
        fetched
    }

    pub fn close_cursor(&self, cursor: CursorId) -> Result<()> {
        let Some(tx) = self.cursors.lock().unwrap().remove(&cursor) else { return Ok(()) };
        match self.lane(tx) {
            Ok(lane) => lane.call(|reply| Request::Close { cursor, reply }),
            // Its transaction ended, and the cursor with it
            Err(_) => Ok(()),
        }
    }

    /// PostgreSQL sends a `bytea` or a `text` whole, with its row: there
    /// are no blobs to read later
    pub fn read_blob(&self, _tx: TxId, _id: u64, _text: bool, _max: usize) -> Result<BlobContent> {
        Err(Error::client("PostgreSQL values arrive whole: there is no blob to read."))
    }

    fn lane(&self, tx: TxId) -> Result<Arc<Lane>> {
        self.lanes
            .lock()
            .unwrap()
            .get(&tx)
            .cloned()
            .ok_or_else(|| Error::client("The transaction is over: start another."))
    }

    fn cursor_tx(&self, cursor: CursorId) -> Result<TxId> {
        self.cursors.lock().unwrap().get(&cursor).copied().ok_or_else(|| Error::client("That result is closed."))
    }

    /// The transaction is over: its cursors go, and its lane waits for the next
    fn done_with(&self, tx: TxId) {
        self.cursors.lock().unwrap().retain(|_, t| *t != tx);
        let Some(lane) = self.lanes.lock().unwrap().remove(&tx) else { return };
        let mut idle = self.idle.lock().unwrap();
        if !lane.closed() && idle.len() < IDLE_LANES {
            idle.push(lane);
        }
    }

    fn client(&self) -> Result<MutexGuard<'_, Client>> {
        let client = self.client.lock().map_err(|_| Error::Closed)?;
        if client.is_closed() {
            return Err(Error::Closed);
        }
        Ok(client)
    }
}

fn connect(config: &postgres::Config, tls: &Option<MakeRustlsConnect>) -> Result<Client> {
    Ok(match tls {
        Some(tls) => config.connect(tls.clone())?,
        None => config.connect(NoTls)?,
    })
}

fn server_info(client: &mut Client) -> Result<ServerInfo> {
    let row = client.query_one(
        "select current_setting('server_version'), current_setting('server_version_num')::int4, \
         current_database()::text, current_user::text, current_setting('server_encoding')",
        &[],
    )?;
    let number: i32 = row.get(1);
    // 180001 is 18.1; before 10, 90624 was 9.6.24
    let (major, minor) =
        if number >= 100_000 { (number / 10_000, number % 10_000) } else { (number / 10_000, number / 100 % 100) };
    Ok(ServerInfo {
        engine_version: row.get(0),
        major: major as u32,
        minor: minor as u32,
        database: row.get(2),
        user: row.get(3),
        encoding: row.get(4),
    })
}

#[cfg(test)]
mod live {
    //! Against the server `PG_*` names; skipped without one. Read-only: no
    //! statement here writes.

    use super::*;
    use db_types::Isolation;

    fn connect() -> Option<Connection> {
        Some(Connection::open(&ConnectParams::from_env()?).expect("connect"))
    }

    #[test]
    fn reports_the_server() {
        let Some(conn) = connect() else { return };
        assert!(conn.info().major >= 13, "{:?}", conn.info());
        assert!(!conn.info().database.is_empty());
    }

    /// With `PG_SSLMODE=require`, as CI sets it: the catalog's connection
    /// and an editor's lane are both encrypted
    #[test]
    fn require_encrypts_every_connection() {
        if std::env::var("PG_SSLMODE").as_deref() != Ok("require") {
            return;
        }
        let Some(conn) = connect() else { return };
        let encrypted = "select ssl from pg_stat_ssl where pid = pg_backend_pid()";
        let catalog = conn.query(encrypted, vec![]).unwrap();
        assert_eq!(catalog.rows[0][0], Value::Boolean(true));
        let tx = conn.begin(TxOptions { read_only: true, ..Default::default() }).unwrap();
        let executed = conn.execute(tx, encrypted, vec![], ExecuteOptions::default()).unwrap();
        let fetched = conn.fetch(executed.cursor.expect("a cursor"), 1).unwrap();
        conn.end(tx, TxEnd::Rollback).unwrap();
        assert_eq!(fetched.rows[0][0], Value::Boolean(true));
    }

    #[test]
    fn reads_values_as_declared() {
        let Some(conn) = connect() else { return };
        let r = conn
            .query(
                "select 1::int2, 2::int4, 3::int8, 1.5::float8, 123.45::numeric(10,2), 'x'::text, \
                 true, '\\xdead'::bytea, date '2024-02-29', timestamp '2024-02-29 13:14:15.5', \
                 interval '1 day 2 hours', '{1,2,null}'::int4[], '{\"a\": 1}'::jsonb, \
                 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid, '10.0.0.1'::inet, null::text, \
                 1e40::numeric, 'NaN'::numeric",
                vec![],
            )
            .unwrap();
        let row = &r.rows[0];
        assert_eq!(row[0], Value::Integer(1));
        assert_eq!(row[2], Value::Integer(3));
        assert_eq!(row[3], Value::Float(1.5));
        assert_eq!(row[4], Value::Decimal("123.45".parse().unwrap()));
        assert_eq!(row[5], Value::Text("x".into()));
        assert_eq!(row[6], Value::Boolean(true));
        assert_eq!(row[7], Value::Binary(vec![0xde, 0xad]));
        assert_eq!(text(&row[8]), "2024-02-29 00:00:00.000");
        assert_eq!(text(&row[9]), "2024-02-29 13:14:15.500");
        assert_eq!(row[10], Value::Text("1 day 02:00:00".into()));
        assert_eq!(row[11], Value::Text("{1,2,NULL}".into()));
        assert_eq!(row[12], Value::Text("{\"a\": 1}".into()));
        assert_eq!(row[13], Value::Text("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11".into()));
        assert_eq!(row[14], Value::Text("10.0.0.1".into()));
        assert_eq!(row[15], Value::Null);
        assert_eq!(row[16], Value::Text(format!("1{}", "0".repeat(40))));
        assert_eq!(row[17], Value::Text("NaN".into()));
    }

    #[test]
    fn parameters_are_read_as_the_server_expects() {
        let Some(conn) = connect() else { return };
        let r = conn
            .query(
                "select $1::int8 + 1, $2::numeric * 2, $3::text || '!', $4::bool, $5::date",
                vec![
                    Value::Integer(41),
                    Value::Decimal("1.25".parse().unwrap()),
                    Value::Text("hi".into()),
                    Value::Boolean(false),
                    Value::Text("2024-01-02".into()),
                ],
            )
            .unwrap();
        assert_eq!(r.rows[0][0], Value::Integer(42));
        assert_eq!(r.rows[0][1], Value::Decimal("2.50".parse().unwrap()));
        assert_eq!(r.rows[0][2], Value::Text("hi!".into()));
        assert_eq!(r.rows[0][3], Value::Boolean(false));
    }

    #[test]
    fn a_server_error_carries_its_sqlstate() {
        let Some(conn) = connect() else { return };
        let e = conn.query("select * from no_such_table_here", vec![]).unwrap_err();
        assert!(matches!(&e, Error::Server { sqlstate, .. } if sqlstate == "42P01"), "{e:?}");
        // The connection is still usable after a failed statement
        assert_eq!(conn.query("select 1", vec![]).unwrap().rows[0][0], Value::Integer(1));
    }

    #[test]
    fn cancel_stops_a_running_statement_without_waiting_for_it() {
        let Some(conn) = connect() else { return };
        let conn = std::sync::Arc::new(conn);
        let running = {
            let conn = conn.clone();
            std::thread::spawn(move || conn.query("select pg_sleep(30)", vec![]))
        };
        // Long enough for the statement to reach the server
        std::thread::sleep(std::time::Duration::from_millis(500));
        let started = std::time::Instant::now();
        assert!(conn.cancel().unwrap());
        let e = running.join().unwrap().unwrap_err();
        assert!(matches!(&e, Error::Server { sqlstate, .. } if sqlstate == "57014"), "{e:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        // And the connection goes on
        assert_eq!(conn.query("select 1", vec![]).unwrap().rows[0][0], Value::Integer(1));
    }

    fn read_only() -> TxOptions {
        TxOptions { read_only: true, ..Default::default() }
    }

    fn run(conn: &Connection, tx: TxId, sql: &str) -> Result<Executed> {
        conn.execute(tx, sql, vec![], ExecuteOptions::default())
    }

    #[test]
    fn an_editor_pages_through_a_select() {
        let Some(conn) = connect() else { return };
        let tx = conn.begin(read_only()).unwrap();
        let executed = run(&conn, tx, "select g, g * 2 as twice from generate_series(1, 250) g").unwrap();
        assert_eq!(executed.statement_type, StatementType::Select);
        assert_eq!(executed.columns[1].name, "twice");
        assert_eq!(executed.columns[0].type_name, "integer");
        assert!(executed.plan.as_deref().is_some_and(|p| p.contains("Function Scan")), "{:?}", executed.plan);
        let cursor = executed.cursor.unwrap();
        let first = conn.fetch(cursor, 100).unwrap();
        assert_eq!((first.rows.len(), first.eof), (100, false));
        assert_eq!(first.rows[0], vec![Value::Integer(1), Value::Integer(2)]);
        let rest = conn.fetch(cursor, 1000).unwrap();
        assert_eq!((rest.rows.len(), rest.eof), (150, true));
        assert!(conn.fetch(cursor, 10).is_err(), "a cursor at its end is closed");
        conn.end(tx, TxEnd::Rollback).unwrap();
        assert!(run(&conn, tx, "select 1").is_err(), "the transaction is over");
    }

    #[test]
    fn a_result_column_says_which_tables_column_it_is() {
        let Some(conn) = connect() else { return };
        let tx = conn.begin(read_only()).unwrap();
        let executed = run(&conn, tx, "select c.relname as name, 1 as one from pg_class c limit 1").unwrap();
        conn.end(tx, TxEnd::Rollback).unwrap();
        let name = &executed.columns[0];
        assert_eq!((name.relation.as_str(), name.field.as_str()), ("pg_catalog.pg_class", "relname"));
        assert_eq!((executed.columns[1].relation.as_str(), executed.columns[1].field.as_str()), ("", ""));
    }

    #[test]
    fn a_failed_statement_leaves_the_transaction_going() {
        let Some(conn) = connect() else { return };
        let tx = conn.begin(read_only()).unwrap();
        let first = run(&conn, tx, "select txid_current_if_assigned() is null, pg_backend_pid()").unwrap();
        let pid = conn.fetch(first.cursor.unwrap(), 10).unwrap().rows[0][1].clone();
        let e = run(&conn, tx, "select 1/0").and_then(|x| conn.fetch(x.cursor.unwrap(), 10).map(|_| x)).unwrap_err();
        assert!(matches!(&e, Error::Server { sqlstate, .. } if sqlstate == "22012"), "{e:?}");
        assert!(run(&conn, tx, "selec 1").is_err());
        // The same transaction, on the same connection, still works
        let again = run(&conn, tx, "select pg_backend_pid()").unwrap();
        assert_eq!(conn.fetch(again.cursor.unwrap(), 10).unwrap().rows[0][0], pid);
        conn.end(tx, TxEnd::Commit).unwrap();
    }

    #[test]
    fn commit_typed_in_the_editor_ends_its_transaction() {
        let Some(conn) = connect() else { return };
        let tx = conn.begin(read_only()).unwrap();
        let executed = run(&conn, tx, "  commit").unwrap();
        assert_eq!(executed.ended, Some(TxEnd::Commit));
        assert!(run(&conn, tx, "select 1").is_err());
        // Its lane serves the next transaction
        let next = conn.begin(read_only()).unwrap();
        assert!(run(&conn, next, "select 1").is_ok());
        assert!(conn.end(next, TxEnd::CommitRetaining).is_err(), "no retaining on PostgreSQL");
        conn.end(next, TxEnd::Rollback).unwrap();
    }

    #[test]
    fn each_transaction_has_its_own_isolation() {
        let Some(conn) = connect() else { return };
        let a = conn
            .begin(TxOptions { isolation: Isolation::Serializable, read_only: true, ..Default::default() })
            .unwrap();
        let b = conn.begin(read_only()).unwrap();
        let level = |tx| {
            let x = run(&conn, tx, "show transaction_isolation").unwrap();
            conn.fetch(x.cursor.unwrap(), 1).unwrap().rows[0][0].clone()
        };
        assert_eq!(level(a), Value::Text("serializable".into()));
        assert_eq!(level(b), Value::Text("read committed".into()));
        assert!(conn.begin(TxOptions { isolation: Isolation::Snapshot, ..Default::default() }).is_err());
        conn.end(a, TxEnd::Rollback).unwrap();
        conn.end(b, TxEnd::Rollback).unwrap();
    }

    #[test]
    fn parameters_are_described_and_given() {
        let Some(conn) = connect() else { return };
        let tx = conn.begin(read_only()).unwrap();
        let described = conn.describe_params(tx, "select $1::int8 + $2::numeric").unwrap();
        assert_eq!(described.iter().map(|p| p.type_name.as_str()).collect::<Vec<_>>(), ["bigint", "numeric"]);
        let x = conn
            .execute(tx, "select $1::int8 + $2::numeric", vec!["2".into(), "0.5".into()], ExecuteOptions::default())
            .unwrap();
        assert_eq!(conn.fetch(x.cursor.unwrap(), 1).unwrap().rows[0][0], Value::Decimal("2.5".parse().unwrap()));
        conn.end(tx, TxEnd::Rollback).unwrap();
    }

    #[test]
    fn the_editors_named_parameters_reach_the_server_as_numbers() {
        let Some(conn) = connect() else { return };
        let tx = conn.begin(read_only()).unwrap();
        let bound = pg_sql::parameters("select :a::int * 10 + :b::int + :a::int, $1::text is null");
        assert_eq!(bound.names, [None, Some("a".into()), Some("b".into())]);
        let types: Vec<_> = conn.describe_params(tx, &bound.sql).unwrap().into_iter().map(|p| p.type_name).collect();
        assert_eq!(types, ["text", "integer", "integer"]);
        let x = conn
            .execute(tx, &bound.sql, vec![Value::Null, "4".into(), "2".into()], ExecuteOptions::default())
            .unwrap();
        let row = conn.fetch(x.cursor.unwrap(), 1).unwrap().rows.remove(0);
        assert_eq!(row, vec![Value::Integer(46), Value::Boolean(true)]);
        conn.end(tx, TxEnd::Rollback).unwrap();
    }

    #[test]
    fn cancel_stops_an_editors_statement() {
        let Some(conn) = connect() else { return };
        let conn = std::sync::Arc::new(conn);
        let tx = conn.begin(read_only()).unwrap();
        let running = {
            let conn = conn.clone();
            std::thread::spawn(move || {
                run(&conn, tx, "select pg_sleep(30)").and_then(|x| conn.fetch(x.cursor.unwrap(), 1))
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(conn.cancel().unwrap(), "the editor's lane was busy");
        let e = running.join().unwrap().unwrap_err();
        assert!(matches!(&e, Error::Server { sqlstate, .. } if sqlstate == "57014"), "{e:?}");
        assert!(run(&conn, tx, "select 1").is_ok(), "the transaction survives its cancelled statement");
        conn.end(tx, TxEnd::Rollback).unwrap();
    }

    /// Writes, in temporary tables only: needs `PG_FIXTURE=1`
    #[test]
    fn changes_are_counted_and_kept_or_undone() {
        if std::env::var("PG_FIXTURE").as_deref() != Ok("1") {
            return;
        }
        let Some(conn) = connect() else { return };
        let tx = conn.begin(TxOptions::default()).unwrap();
        run(&conn, tx, "create temp table t (id int primary key, name text)").unwrap();
        let inserted = run(&conn, tx, "insert into t select g, 'n' || g from generate_series(1, 10) g").unwrap();
        assert_eq!(inserted.records.inserted, 10);
        let perf = inserted.performance.unwrap();
        assert_eq!(perf.tables.iter().find(|t| t.table.ends_with(".t")).map(|t| t.inserts), Some(10), "{perf:?}");
        assert!(run(&conn, tx, "insert into t values (1, 'again')").is_err(), "a duplicate key");
        let updated = run(&conn, tx, "update t set name = 'x' where id <= 3").unwrap();
        assert_eq!(updated.records.updated, 3);
        let deleted = run(&conn, tx, "delete from t where id > 8").unwrap();
        assert_eq!(deleted.records.deleted, 2);
        let returning = run(&conn, tx, "delete from t where id = 1 returning name").unwrap();
        assert_eq!(conn.fetch(returning.cursor.unwrap(), 10).unwrap().rows, vec![vec![Value::Text("x".into())]]);
        let count = run(&conn, tx, "select count(*) from t").unwrap();
        assert_eq!(conn.fetch(count.cursor.unwrap(), 1).unwrap().rows[0][0], Value::Integer(7));
        conn.end(tx, TxEnd::Rollback).unwrap();
    }

    fn text(v: &Value) -> String {
        match v {
            Value::Timestamp(t) => t.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            other => format!("{other:?}"),
        }
    }
}
