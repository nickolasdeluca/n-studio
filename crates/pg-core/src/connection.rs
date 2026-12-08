use std::sync::{Mutex, MutexGuard};

use db_types::Value;
use postgres::types::ToSql;
use postgres::{CancelToken, Client, NoTls};
use serde::Serialize;
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::value::{Cell, Param};
use crate::{tls, ConnectParams, Error, Result};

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

pub struct Connection {
    client: Mutex<Client>,
    cancel: CancelToken,
    /// How the cancel request reaches the server: as the connection did
    tls: Option<MakeRustlsConnect>,
    info: ServerInfo,
}

impl Connection {
    pub fn open(params: &ConnectParams) -> Result<Self> {
        let tls = tls::connector(params.ssl_mode)?;
        let config = params.config();
        let mut client = match &tls {
            Some(tls) => config.connect(tls.clone())?,
            None => config.connect(NoTls)?,
        };
        let info = server_info(&mut client)?;
        Ok(Self { cancel: client.cancel_token(), client: Mutex::new(client), tls, info })
    }

    pub fn info(&self) -> &ServerInfo {
        &self.info
    }

    /// Runs a statement and reads all its rows: for metadata and other
    /// small reads, not for what a grid pages through
    pub fn query(&self, sql: &str, params: Vec<Value>) -> Result<QueryResult> {
        let mut client = self.client()?;
        let statement = client.prepare(sql)?;
        let params: Vec<Param> = params.into_iter().map(Param).collect();
        let refs: Vec<&(dyn ToSql + Sync)> = params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let rows = client.query(&statement, &refs)?;
        let columns = statement.columns().iter().map(|c| c.name().to_string()).collect();
        let rows = rows
            .iter()
            .map(|row| (0..row.len()).map(|i| row.try_get::<_, Cell>(i).map(|c| c.0)).collect::<Result<Vec<_>, _>>())
            .collect::<Result<Vec<_>, _>>()?;
        Ok(QueryResult { columns, rows })
    }

    /// Asks the server to stop what this connection is running. Whether
    /// anything was running, the server does not say.
    pub fn cancel(&self) -> Result<bool> {
        match &self.tls {
            Some(tls) => self.cancel.cancel_query(tls.clone())?,
            None => self.cancel.cancel_query(NoTls)?,
        }
        Ok(true)
    }

    fn client(&self) -> Result<MutexGuard<'_, Client>> {
        let client = self.client.lock().map_err(|_| Error::Closed)?;
        if client.is_closed() {
            return Err(Error::Closed);
        }
        Ok(client)
    }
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

    fn connect() -> Option<Connection> {
        Some(Connection::open(&ConnectParams::from_env()?).expect("connect"))
    }

    #[test]
    fn reports_the_server() {
        let Some(conn) = connect() else { return };
        assert!(conn.info().major >= 13, "{:?}", conn.info());
        assert!(!conn.info().database.is_empty());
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

    fn text(v: &Value) -> String {
        match v {
            Value::Timestamp(t) => t.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            other => format!("{other:?}"),
        }
    }
}
