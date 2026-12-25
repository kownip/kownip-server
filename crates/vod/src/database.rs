//! Small synchronous database adapter shared by the persistent stores.
use crate::error::{Error, Result};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};

impl rusqlite::ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        use rusqlite::types::{ToSqlOutput, ValueRef};
        Ok(match self {
            Self::Text(value) => ToSqlOutput::Borrowed(ValueRef::Text(value.as_bytes())),
            Self::Blob(value) => ToSqlOutput::Borrowed(ValueRef::Blob(value.as_slice())),
            Self::Int(value) => ToSqlOutput::Owned(rusqlite::types::Value::Integer(*value)),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    SQLite,
    Postgres,
}
impl Dialect {
    pub fn placeholder(self, n: usize) -> String {
        match self {
            Self::SQLite => "?".into(),
            Self::Postgres => format!("${n}"),
        }
    }
    pub fn blob_type(self) -> &'static str {
        match self {
            Self::SQLite => "BLOB",
            Self::Postgres => "BYTEA",
        }
    }
    pub fn int64_type(self) -> &'static str {
        match self {
            Self::SQLite => "INTEGER",
            Self::Postgres => "BIGINT",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    Blob(Vec<u8>),
    Int(i64),
}
#[derive(Clone, Copy)]
pub(crate) enum Column {
    Blob,
    Int32,
    Int64,
}

enum Connection {
    SQLite(rusqlite::Connection),
    Postgres(postgres::Client),
    Closed,
}
pub struct Database {
    conn: Mutex<Connection>,
    dialect: Dialect,
}
fn db_error(err: impl std::fmt::Display) -> Error {
    Error::new(err.to_string())
}
crate::sentinel!(
    /// Another connection held the database for too long: try again.
    pub ERR_BUSY, "database: busy"
);
fn sqlite_error(err: rusqlite::Error) -> Error {
    use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
    match err.sqlite_error_code() {
        Some(DatabaseBusy | DatabaseLocked) => Error::wrap(err.to_string(), &ERR_BUSY),
        _ => db_error(err),
    }
}
impl Database {
    /// Accept an already configured connection, including its TLS policy.
    pub fn from_postgres(conn: postgres::Client) -> Self {
        Self {
            conn: Mutex::new(Connection::Postgres(conn)),
            dialect: Dialect::Postgres,
        }
    }
    pub fn from_sqlite(conn: rusqlite::Connection) -> Self {
        Self {
            conn: Mutex::new(Connection::SQLite(conn)),
            dialect: Dialect::SQLite,
        }
    }
    pub fn sqlite(path: impl AsRef<Path>) -> Result<Self> {
        let conn = rusqlite::Connection::open(path).map_err(db_error)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db_error)?;
        Ok(Self {
            conn: Mutex::new(Connection::SQLite(conn)),
            dialect: Dialect::SQLite,
        })
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn sqlite_memory() -> Result<Self> {
        let conn = rusqlite::Connection::open_in_memory().map_err(db_error)?;
        Ok(Self {
            conn: Mutex::new(Connection::SQLite(conn)),
            dialect: Dialect::SQLite,
        })
    }
    pub fn postgres(url: &str) -> Result<Self> {
        // `postgres::Client::connect` drives the client's own current-thread
        // runtime to completion. A `Runtime::block_on` inside another runtime
        // panics, so the connect runs on a plain thread; the client (and the
        // runtime it owns) then moves here, which is safe. Construction is
        // therefore valid from any context, an async one included.
        let url = url.to_string();
        let conn = std::thread::spawn(move || postgres::Client::connect(&url, postgres::NoTls))
            .join()
            .map_err(|_| Error::new("database: postgres connect thread panicked"))?
            .map_err(db_error)?;
        Ok(Self::from_postgres(conn))
    }
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }
    /// Ping makes the handle prove it can run a statement, like Go's
    /// `db.Ping` in `cmd/vod`'s `openIndexDB`. No column is decoded on purpose:
    /// Postgres returns `int4` for `SELECT 1`, which a `BIGINT` column kind
    /// would fail to deserialize, and Go's driver only cares that the round
    /// trip succeeded.
    pub fn ping(&self) -> Result<()> {
        let row = self.lock().query_one("SELECT 1", &[], &[])?;
        if row.is_some() {
            Ok(())
        } else {
            Err(Error::new("database: SELECT 1 returned no row"))
        }
    }
    /// Close drops the connection now, off the caller's thread (see
    /// [`Database::drop_connection`]); later statements report `database is
    /// closed`.
    pub fn close(&self) {
        let conn = {
            let mut guard = self
                .conn
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut *guard, Connection::Closed)
        };
        Self::drop_connection(conn);
    }
    /// Drop a connection without dropping a `postgres::Client` where it hurts.
    ///
    /// `postgres::Client` owns a current-thread `tokio::Runtime`, and dropping
    /// a runtime from inside an async context panics ("Cannot drop a runtime in
    /// a context where blocking is not allowed"). Tokio's blocking pool keeps
    /// that context too, so the drop moves to a plain `std::thread` and joins:
    /// no async context can see the runtime go away, and `close` stays
    /// synchronous (when it returns, the client is gone). A SQLite connection
    /// is dropped in place.
    fn drop_connection(conn: Connection) {
        if let Connection::Postgres(client) = conn {
            let _ = std::thread::spawn(move || drop(client)).join();
        }
    }
    pub(crate) fn lock(&self) -> DbGuard<'_> {
        DbGuard(self.conn.lock().unwrap())
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let conn = match self.conn.get_mut() {
            Ok(conn) => std::mem::replace(conn, Connection::Closed),
            Err(poisoned) => std::mem::replace(poisoned.into_inner(), Connection::Closed),
        };
        Self::drop_connection(conn);
    }
}
pub(crate) struct DbGuard<'a>(MutexGuard<'a, Connection>);
impl DbGuard<'_> {
    pub fn execute(&mut self, sql: &str, args: &[Value]) -> Result<u64> {
        match &mut *self.0 {
            Connection::Closed => Err(Error::new("database is closed")),
            Connection::SQLite(conn) => conn
                .execute(sql, rusqlite::params_from_iter(args.iter()))
                .map(|n| n as u64)
                .map_err(sqlite_error),
            Connection::Postgres(conn) => {
                let vals: Vec<&(dyn postgres::types::ToSql + Sync)> = args
                    .iter()
                    .map(|v| match v {
                        Value::Text(v) => v as _,
                        Value::Blob(v) => v as _,
                        Value::Int(v) => v as _,
                    })
                    .collect();
                conn.execute(sql, &vals).map_err(db_error)
            }
        }
    }
    pub fn query_one(
        &mut self,
        sql: &str,
        args: &[Value],
        cols: &[Column],
    ) -> Result<Option<Vec<Value>>> {
        match &mut *self.0 {
            Connection::Closed => Err(Error::new("database is closed")),
            Connection::SQLite(conn) => {
                use rusqlite::OptionalExtension;
                conn.query_row(sql, rusqlite::params_from_iter(args.iter()), |row| {
                    cols.iter()
                        .enumerate()
                        .map(|(i, kind)| match kind {
                            Column::Blob => row.get::<_, Vec<u8>>(i).map(Value::Blob),
                            Column::Int32 | Column::Int64 => row.get::<_, i64>(i).map(Value::Int),
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()
                })
                .optional()
                .map_err(sqlite_error)
            }
            Connection::Postgres(conn) => {
                let vals: Vec<&(dyn postgres::types::ToSql + Sync)> = args
                    .iter()
                    .map(|v| match v {
                        Value::Text(v) => v as _,
                        Value::Blob(v) => v as _,
                        Value::Int(v) => v as _,
                    })
                    .collect();
                let row = conn.query_opt(sql, &vals).map_err(db_error)?;
                row.map(|row| {
                    cols.iter()
                        .enumerate()
                        .map(|(i, kind)| match kind {
                            Column::Blob => row.try_get::<_, Vec<u8>>(i).map(Value::Blob),
                            Column::Int32 => row.try_get::<_, i32>(i).map(|v| Value::Int(v as i64)),
                            Column::Int64 => row.try_get::<_, i64>(i).map(Value::Int),
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .map_err(db_error)
                })
                .transpose()
            }
        }
    }
}
