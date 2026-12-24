//! Opens the moss database and applies embedded schema migrations. Port of
//! `internal/platform/db`.
//!
//! # Why a `Db` enum and not `sqlx::Any`
//!
//! Handoff decision O2 asked for an experiment: run the real migrations on
//! SQLite and Postgres with `sqlx::Any` and read back every column type moss
//! uses. `Any` handles `TEXT`, `BIGINT`, `INTEGER` and `NULL`, but it refuses
//! SQLite `BOOLEAN` columns:
//!
//! ```text
//! Any driver does not support the SQLite type SqliteTypeInfo(Bool)
//! ```
//!
//! The schema declares seven `BOOLEAN` columns (`movies.adult`,
//! `tracks.is_default`, ...), so `Any` cannot serve moss. This module therefore
//! keeps a thin [`Db`] enum over `SqlitePool` and `PgPool`, with [`Query`],
//! [`Row`] and [`Tx`] wrappers so callers write one dialect-agnostic line, as
//! they did with Go's `database/sql`. See `docs/rust-port-handoff.md` section 7.
//!
//! SQL is written for both dialects with `?` placeholders and rewritten by
//! [`Db::rebind`], exactly as the Go server did.

pub mod backup;
pub mod dbtest;
mod migrate;

use std::str::FromStr;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgRow};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteRow,
    SqliteSynchronous,
};
use sqlx::{AssertSqlSafe, Column as _, Row as _, SqlSafeStr as _, Transaction};
use thiserror::Error;

use crate::changes::{Bus, Change};

pub use migrate::{migrate, plan, Plan, MIGRATIONS};
pub use migrate::{migrate_with, plan_with};

/// Which database a [`Db`] talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// SQLite, a local file or `:memory:`.
    Sqlite,
    /// PostgreSQL.
    Postgres,
}

impl Driver {
    /// The name the config uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Driver::Sqlite => "sqlite",
            Driver::Postgres => "postgres",
        }
    }
}

/// A database error.
#[derive(Debug, Error)]
pub enum Error {
    /// The DSN is empty.
    #[error("db: empty DSN")]
    EmptyDsn,
    /// The driver is not sqlite or postgres.
    #[error("db: unsupported driver {0:?}")]
    UnsupportedDriver(String),
    /// Opening or pinging failed.
    #[error("db: {step} {driver}: {detail}")]
    Connect {
        /// "open" or "ping".
        step: &'static str,
        /// The driver name.
        driver: &'static str,
        /// The underlying error.
        detail: String,
    },
    /// A migration or query failed.
    #[error("db: {context}: {detail}")]
    Query {
        /// What was being done.
        context: String,
        /// The underlying error.
        detail: String,
    },
    /// A row did not have the expected column.
    #[error("db: {0}")]
    Column(String),
    /// Anything else.
    #[error("db: {0}")]
    Message(String),
}

impl Error {
    fn connect(step: &'static str, driver: Driver, error: impl std::fmt::Display) -> Error {
        Error::Connect {
            step,
            driver: driver.as_str(),
            detail: error.to_string(),
        }
    }

    pub(crate) fn query(context: impl Into<String>, error: impl std::fmt::Display) -> Error {
        Error::Query {
            context: context.into(),
            detail: error.to_string(),
        }
    }
}

/// Wraps a runtime-built SQL string so sqlx accepts it.
///
/// moss builds SQL from constants plus the `?`-to-`$n` rewrite, never from user
/// input, which is the same discipline the Go code follows with
/// `database/sql`. `AssertSqlSafe` is sqlx 0.9's explicit acknowledgement of
/// that audit.
pub fn sql(query: impl Into<String>) -> AssertSqlSafe<String> {
    AssertSqlSafe(query.into())
}

/// Opens the synchronous `postgres` client that the O13 locator uses, on a
/// thread with no async runtime.
///
/// The `postgres` crate builds and drives its own small runtime inside
/// `Client::connect`, and creating one inside a tokio context panics with
/// "Cannot start a runtime from within a runtime". Its `Drop` is the same
/// (`storage::local`'s pool closes idle connections on a plain thread), so the
/// locator cannot open on a runtime thread, nor inside `spawn_blocking`, whose
/// thread still carries the runtime handle. A fresh thread has neither. vod's
/// own index `Database` keeps both directions off the runtime itself (vod notes
/// V6), so `moss_vodengine::indexdb` no longer needs this.
pub fn connect_postgres_sync(dsn: &str) -> std::result::Result<postgres::Client, String> {
    let dsn = dsn.to_string();
    match std::thread::spawn(move || postgres::Client::connect(&dsn, postgres::NoTls)).join() {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("the postgres connect thread panicked".to_string()),
    }
}

/// A value bound to a query, with its SQL type kept for NULLs so a typed NULL
/// lands in the right column on Postgres.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A text value.
    Text(String),
    /// NULL in a text column.
    NullText,
    /// A 64-bit integer.
    I64(i64),
    /// NULL in an integer column.
    NullI64,
    /// A float.
    F64(f64),
    /// NULL in a float column.
    NullF64,
    /// A boolean.
    Bool(bool),
    /// NULL in a boolean column.
    NullBool,
    /// A blob.
    Bytes(Vec<u8>),
    /// NULL in a blob column.
    NullBytes,
}

/// A type that can be bound, and whose NULL form is known.
pub trait Bindable: Into<Value> {
    /// The NULL value of this type.
    fn null() -> Value;
}

impl Bindable for String {
    fn null() -> Value {
        Value::NullText
    }
}

impl Bindable for &str {
    fn null() -> Value {
        Value::NullText
    }
}

impl Bindable for i64 {
    fn null() -> Value {
        Value::NullI64
    }
}

impl Bindable for i32 {
    fn null() -> Value {
        Value::NullI64
    }
}

impl Bindable for f64 {
    fn null() -> Value {
        Value::NullF64
    }
}

impl Bindable for bool {
    fn null() -> Value {
        Value::NullBool
    }
}

impl Bindable for Vec<u8> {
    fn null() -> Value {
        Value::NullBytes
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Value {
        Value::Text(value.to_string())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Value {
        Value::Text(value)
    }
}

impl From<&String> for Value {
    fn from(value: &String) -> Value {
        Value::Text(value.clone())
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Value {
        Value::I64(value)
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Value {
        Value::I64(i64::from(value))
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Value {
        Value::F64(value)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Value {
        Value::Bool(value)
    }
}

impl From<Vec<u8>> for Value {
    fn from(value: Vec<u8>) -> Value {
        Value::Bytes(value)
    }
}

impl From<&[u8]> for Value {
    fn from(value: &[u8]) -> Value {
        Value::Bytes(value.to_vec())
    }
}

impl<T: Bindable> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Value {
        match value {
            Some(value) => value.into(),
            None => T::null(),
        }
    }
}

/// A query built for one database. The `?` placeholders are rewritten when the
/// query is created by [`Db::query`] or [`Tx::query`].
pub struct Query {
    sql: String,
    values: Vec<Value>,
}

impl Query {
    /// Binds one parameter.
    pub fn bind(mut self, value: impl Into<Value>) -> Query {
        self.values.push(value.into());
        self
    }

    /// Runs the query and returns the rows it changed.
    pub async fn execute(self, db: &Db) -> Result<u64, Error> {
        let mut conn = db.acquire().await?;
        self.execute_conn(&mut conn).await
    }

    /// Runs the query and returns every row.
    pub async fn fetch_all(self, db: &Db) -> Result<Vec<Row>, Error> {
        let mut conn = db.acquire().await?;
        self.fetch_all_conn(&mut conn).await
    }

    /// Runs the query and returns its one row, or `None`.
    pub async fn fetch_optional(self, db: &Db) -> Result<Option<Row>, Error> {
        let mut conn = db.acquire().await?;
        self.fetch_optional_conn(&mut conn).await
    }

    /// Runs the query and returns its one row.
    pub async fn fetch_one(self, db: &Db) -> Result<Row, Error> {
        match self.fetch_optional(db).await? {
            Some(row) => Ok(row),
            None => Err(Error::Message("no rows in result set".to_string())),
        }
    }

    /// [`Query::execute`] on a borrowed connection or database.
    pub async fn execute_on(self, db: &mut DbRef<'_>) -> Result<u64, Error> {
        match db {
            DbRef::Db(db) => self.execute(db).await,
            DbRef::Conn(conn) => self.execute_conn(conn).await,
        }
    }

    /// [`Query::fetch_all`] on a borrowed connection or database.
    pub async fn fetch_all_on(self, db: &mut DbRef<'_>) -> Result<Vec<Row>, Error> {
        match db {
            DbRef::Db(db) => self.fetch_all(db).await,
            DbRef::Conn(conn) => self.fetch_all_conn(conn).await,
        }
    }

    /// [`Query::fetch_optional`] on a borrowed connection or database.
    pub async fn fetch_optional_on(self, db: &mut DbRef<'_>) -> Result<Option<Row>, Error> {
        match db {
            DbRef::Db(db) => self.fetch_optional(db).await,
            DbRef::Conn(conn) => self.fetch_optional_conn(conn).await,
        }
    }

    /// [`Query::fetch_one`] on a borrowed connection or database.
    pub async fn fetch_one_on(self, db: &mut DbRef<'_>) -> Result<Row, Error> {
        match self.fetch_optional_on(db).await? {
            Some(row) => Ok(row),
            None => Err(Error::Message("no rows in result set".to_string())),
        }
    }

    async fn execute_conn(self, conn: &mut DbConn) -> Result<u64, Error> {
        match conn {
            DbConn::Sqlite(conn) => build_sqlite(&self.sql, &self.values)
                .execute(&mut **conn)
                .await
                .map(|result| result.rows_affected())
                .map_err(|e| Error::query("execute", e)),
            DbConn::Postgres(conn) => build_postgres(&self.sql, &self.values)
                .execute(&mut **conn)
                .await
                .map(|result| result.rows_affected())
                .map_err(|e| Error::query("execute", e)),
        }
    }

    async fn fetch_all_conn(self, conn: &mut DbConn) -> Result<Vec<Row>, Error> {
        match conn {
            DbConn::Sqlite(conn) => build_sqlite(&self.sql, &self.values)
                .fetch_all(&mut **conn)
                .await
                .map(|rows| rows.into_iter().map(Row::Sqlite).collect())
                .map_err(|e| Error::query("fetch", e)),
            DbConn::Postgres(conn) => build_postgres(&self.sql, &self.values)
                .fetch_all(&mut **conn)
                .await
                .map(|rows| rows.into_iter().map(Row::Postgres).collect())
                .map_err(|e| Error::query("fetch", e)),
        }
    }

    async fn fetch_optional_conn(self, conn: &mut DbConn) -> Result<Option<Row>, Error> {
        match conn {
            DbConn::Sqlite(conn) => build_sqlite(&self.sql, &self.values)
                .fetch_optional(&mut **conn)
                .await
                .map(|row| row.map(Row::Sqlite))
                .map_err(|e| Error::query("fetch", e)),
            DbConn::Postgres(conn) => build_postgres(&self.sql, &self.values)
                .fetch_optional(&mut **conn)
                .await
                .map(|row| row.map(Row::Postgres))
                .map_err(|e| Error::query("fetch", e)),
        }
    }

    /// [`Query::fetch_all`] inside a transaction.
    pub async fn fetch_all_tx(self, tx: &mut Tx) -> Result<Vec<Row>, Error> {
        tx.fetch_all(self).await
    }

    /// [`Query::fetch_optional`] inside a transaction.
    pub async fn fetch_optional_tx(self, tx: &mut Tx) -> Result<Option<Row>, Error> {
        tx.fetch_optional(self).await
    }

    /// [`Query::fetch_one`] inside a transaction.
    pub async fn fetch_one_tx(self, tx: &mut Tx) -> Result<Row, Error> {
        tx.fetch_one(self).await
    }

    /// [`Query::execute`] inside a transaction.
    pub async fn execute_tx(self, tx: &mut Tx) -> Result<u64, Error> {
        tx.execute(self).await
    }
}

fn bind_sqlite(
    query: sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    value: Value,
) -> sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    match value {
        Value::Text(v) => query.bind(v),
        Value::NullText => query.bind(Option::<String>::None),
        Value::I64(v) => query.bind(v),
        Value::NullI64 => query.bind(Option::<i64>::None),
        Value::F64(v) => query.bind(v),
        Value::NullF64 => query.bind(Option::<f64>::None),
        Value::Bool(v) => query.bind(v),
        Value::NullBool => query.bind(Option::<bool>::None),
        Value::Bytes(v) => query.bind(v),
        Value::NullBytes => query.bind(Option::<Vec<u8>>::None),
    }
}

fn bind_postgres(
    query: sqlx::query::Query<'static, sqlx::Postgres, sqlx::postgres::PgArguments>,
    value: Value,
) -> sqlx::query::Query<'static, sqlx::Postgres, sqlx::postgres::PgArguments> {
    match value {
        Value::Text(v) => query.bind(v),
        Value::NullText => query.bind(Option::<String>::None),
        Value::I64(v) => query.bind(v),
        Value::NullI64 => query.bind(Option::<i64>::None),
        Value::F64(v) => query.bind(v),
        Value::NullF64 => query.bind(Option::<f64>::None),
        Value::Bool(v) => query.bind(v),
        Value::NullBool => query.bind(Option::<bool>::None),
        Value::Bytes(v) => query.bind(v),
        Value::NullBytes => query.bind(Option::<Vec<u8>>::None),
    }
}

fn build_sqlite(
    sql: &str,
    values: &[Value],
) -> sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    let mut query = sqlx::query(AssertSqlSafe(sql.to_string()));
    for value in values {
        query = bind_sqlite(query, value.clone());
    }
    query
}

fn build_postgres(
    sql: &str,
    values: &[Value],
) -> sqlx::query::Query<'static, sqlx::Postgres, sqlx::postgres::PgArguments> {
    let mut query = sqlx::query(AssertSqlSafe(sql.to_string()));
    for value in values {
        query = bind_postgres(query, value.clone());
    }
    query
}

/// A row from either database.
pub enum Row {
    /// A SQLite row.
    Sqlite(SqliteRow),
    /// A Postgres row.
    Postgres(PgRow),
}

impl Row {
    /// The value of `column`, converted to `T`.
    pub fn get<T: FromValue>(&self, column: &str) -> Result<T, Error> {
        let index = self.column_index(column)?;
        self.get_index(index)
    }

    /// The value of column `index`, converted to `T`.
    pub fn get_index<T: FromValue>(&self, index: usize) -> Result<T, Error> {
        T::from_row_at(self, index)
    }

    /// The index of `column`, comparing names in place: [`Row::columns`]
    /// allocates one `String` per column, and the row mappers read several
    /// columns per row (profile P4).
    fn column_index(&self, column: &str) -> Result<usize, Error> {
        match self {
            Row::Sqlite(row) => row
                .columns()
                .iter()
                .position(|c| c.name() == column)
                .ok_or_else(|| Error::Column(format!("no column {column:?}"))),
            Row::Postgres(row) => row
                .columns()
                .iter()
                .position(|c| c.name() == column)
                .ok_or_else(|| Error::Column(format!("no column {column:?}"))),
        }
    }

    /// The column names, in the order the query selected them.
    pub fn columns(&self) -> Vec<String> {
        match self {
            Row::Sqlite(row) => row.columns().iter().map(|c| c.name().to_string()).collect(),
            Row::Postgres(row) => row.columns().iter().map(|c| c.name().to_string()).collect(),
        }
    }

    fn is_null(&self, index: usize) -> Result<bool, Error> {
        use sqlx::ValueRef as _;
        match self {
            Row::Sqlite(row) => row
                .try_get_raw(index)
                .map(|value| value.is_null())
                .map_err(|e| Error::query("read column", e)),
            Row::Postgres(row) => row
                .try_get_raw(index)
                .map(|value| value.is_null())
                .map_err(|e| Error::query("read column", e)),
        }
    }
}

/// A type that can be read from a [`Row`].
pub trait FromValue: Sized {
    /// Reads the value at `index`.
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error>;
}

fn decode_error(index: usize, error: sqlx::Error) -> Error {
    Error::query(format!("decode column {index}"), error)
}

impl FromValue for String {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        match row {
            Row::Sqlite(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
            Row::Postgres(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
        }
    }
}

impl FromValue for i64 {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        match row {
            Row::Sqlite(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
            Row::Postgres(row) => match row.try_get::<i64, _>(index) {
                Ok(value) => Ok(value),
                // Postgres INTEGER columns are int4; Go's database/sql scanned
                // both into an int.
                Err(_) => match row.try_get::<i32, _>(index) {
                    Ok(value) => Ok(i64::from(value)),
                    // SUM of BIGINT is NUMERIC in Postgres; Go's driver
                    // converted it to an int64 the same way.
                    Err(_) => match row.try_get::<f64, _>(index) {
                        Ok(value) => Ok(value as i64),
                        // SUM of BIGINT is NUMERIC in Postgres; Go's driver
                        // converted it to an int64 the same way.
                        Err(_) => row
                            .try_get::<sqlx::types::BigDecimal, _>(index)
                            .map(|value| {
                                value
                                    .to_string()
                                    .parse::<f64>()
                                    .map(|value| value as i64)
                                    .unwrap_or(0)
                            })
                            .map_err(|e| decode_error(index, e)),
                    },
                },
            },
        }
    }
}

impl FromValue for i32 {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        i64::from_row_at(row, index).map(|v| v as i32)
    }
}

impl FromValue for f64 {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        match row {
            Row::Sqlite(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
            Row::Postgres(row) => match row.try_get::<f64, _>(index) {
                Ok(value) => Ok(value),
                Err(_) => row
                    .try_get::<f32, _>(index)
                    .map(f64::from)
                    .map_err(|e| decode_error(index, e)),
            },
        }
    }
}

impl FromValue for bool {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        match row {
            Row::Sqlite(row) => match row.try_get::<bool, _>(index) {
                Ok(value) => Ok(value),
                // SQLite stores BOOLEAN as an integer; sqlx accepts the
                // declared type, but a plain INTEGER 0/1 also counts.
                Err(_) => row
                    .try_get::<i64, _>(index)
                    .map(|value| value != 0)
                    .map_err(|e| decode_error(index, e)),
            },
            Row::Postgres(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
        }
    }
}

impl FromValue for Vec<u8> {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        match row {
            Row::Sqlite(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
            Row::Postgres(row) => row.try_get(index).map_err(|e| decode_error(index, e)),
        }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_row_at(row: &Row, index: usize) -> Result<Self, Error> {
        if row.is_null(index)? {
            return Ok(None);
        }
        T::from_row_at(row, index).map(Some)
    }
}

/// A transaction on either database. SQLite transactions begin with
/// `BEGIN IMMEDIATE`, as Go's `_txlock=immediate` did, so a transaction that
/// reads and then writes takes the write lock up front.
///
/// It also collects the [`Change`]s its writes record
/// ([`Tx::announce`]); [`Tx::commit`] publishes them after the commit
/// succeeded, and a rollback or a drop forgets them.
pub struct Tx {
    conn: TxConn,
    changes: Vec<Change>,
    bus: Bus,
}

enum TxConn {
    Sqlite(Transaction<'static, sqlx::Sqlite>),
    Postgres(Transaction<'static, sqlx::Postgres>),
}

impl Tx {
    /// Builds a query for this transaction's dialect.
    pub fn query(&self, sql: &str) -> Query {
        Query {
            sql: rebind(self.is_postgres(), sql),
            values: Vec::new(),
        }
    }

    /// Whether this is a Postgres transaction.
    pub fn is_postgres(&self) -> bool {
        matches!(self.conn, TxConn::Postgres(_))
    }

    /// Runs the query and returns the rows it changed.
    pub async fn execute(&mut self, query: Query) -> Result<u64, Error> {
        match &mut self.conn {
            TxConn::Sqlite(tx) => build_sqlite(&query.sql, &query.values)
                .execute(&mut **tx)
                .await
                .map(|result| result.rows_affected())
                .map_err(|e| Error::query("execute", e)),
            TxConn::Postgres(tx) => build_postgres(&query.sql, &query.values)
                .execute(&mut **tx)
                .await
                .map(|result| result.rows_affected())
                .map_err(|e| Error::query("execute", e)),
        }
    }

    /// Runs the query and returns every row.
    pub async fn fetch_all(&mut self, query: Query) -> Result<Vec<Row>, Error> {
        match &mut self.conn {
            TxConn::Sqlite(tx) => build_sqlite(&query.sql, &query.values)
                .fetch_all(&mut **tx)
                .await
                .map(|rows| rows.into_iter().map(Row::Sqlite).collect())
                .map_err(|e| Error::query("fetch", e)),
            TxConn::Postgres(tx) => build_postgres(&query.sql, &query.values)
                .fetch_all(&mut **tx)
                .await
                .map(|rows| rows.into_iter().map(Row::Postgres).collect())
                .map_err(|e| Error::query("fetch", e)),
        }
    }

    /// Runs the query and returns its one row, or `None`.
    pub async fn fetch_optional(&mut self, query: Query) -> Result<Option<Row>, Error> {
        match &mut self.conn {
            TxConn::Sqlite(tx) => build_sqlite(&query.sql, &query.values)
                .fetch_optional(&mut **tx)
                .await
                .map(|row| row.map(Row::Sqlite))
                .map_err(|e| Error::query("fetch", e)),
            TxConn::Postgres(tx) => build_postgres(&query.sql, &query.values)
                .fetch_optional(&mut **tx)
                .await
                .map(|row| row.map(Row::Postgres))
                .map_err(|e| Error::query("fetch", e)),
        }
    }

    /// Runs the query and returns its one row.
    pub async fn fetch_one(&mut self, query: Query) -> Result<Row, Error> {
        match self.fetch_optional(query).await? {
            Some(row) => Ok(row),
            None => Err(Error::Message("no rows in result set".to_string())),
        }
    }

    /// Runs one or more statements with no parameters, taking the raw
    /// multi-statement executor the migrations need.
    pub async fn execute_raw(&mut self, sql: &str) -> Result<(), Error> {
        let statement = AssertSqlSafe(sql.to_string());
        match &mut self.conn {
            TxConn::Sqlite(tx) => sqlx::raw_sql(statement)
                .execute(&mut **tx)
                .await
                .map(|_| ())
                .map_err(|e| Error::query("execute", e)),
            TxConn::Postgres(tx) => sqlx::raw_sql(statement)
                .execute(&mut **tx)
                .await
                .map(|_| ())
                .map_err(|e| Error::query("execute", e)),
        }
    }

    /// Commits the transaction.
    pub async fn commit(self) -> Result<(), Error> {
        let Tx { conn, changes, bus } = self;
        match conn {
            TxConn::Sqlite(tx) => tx.commit().await.map_err(|e| Error::query("commit", e))?,
            TxConn::Postgres(tx) => tx.commit().await.map_err(|e| Error::query("commit", e))?,
        }
        bus.publish(changes);
        Ok(())
    }

    /// Records that this transaction changed a row. The change is published
    /// when [`Tx::commit`] succeeds, and never otherwise.
    pub fn announce(&mut self, change: Change) {
        self.changes.push(change);
    }

    /// Rolls the transaction back.
    pub async fn rollback(self) -> Result<(), Error> {
        match self.conn {
            TxConn::Sqlite(tx) => tx.rollback().await.map_err(|e| Error::query("rollback", e)),
            TxConn::Postgres(tx) => tx.rollback().await.map_err(|e| Error::query("rollback", e)),
        }
    }
}

/// A database handle.
///
/// It is one pool and a counter of the connections it has handed out. A request
/// path that holds one connection for its whole run (handoff O34) takes the
/// connection from [`Db::acquire`]; everything else keeps taking one per
/// statement, which is what Go's `database/sql` did.
#[derive(Clone)]
pub struct Db {
    pool: Pool,
    acquires: std::sync::Arc<std::sync::atomic::AtomicU64>,
    changes: Bus,
    /// The key that seals secrets stored in this database
    /// (`platform::sealed`). It is kept outside the database and set once at
    /// start; every clone of the handle shares it.
    sealing: std::sync::Arc<std::sync::RwLock<Option<std::sync::Arc<crate::sealed::SealingKey>>>>,
}

#[derive(Clone)]
enum Pool {
    Sqlite(SqlitePool),
    Postgres(PgPool),
}

/// Opens a database with `driver` ("sqlite" or "postgres") at `dsn`.
pub async fn open(driver: &str, dsn: &str) -> Result<Db, Error> {
    if dsn.is_empty() {
        return Err(Error::EmptyDsn);
    }
    match driver {
        "sqlite" => open_sqlite(dsn).await,
        "postgres" => open_postgres(dsn).await,
        other => Err(Error::UnsupportedDriver(other.to_string())),
    }
}

/// Opens SQLite at `dsn`, applying the same pragmas as [`open`].
pub async fn open_sqlite(dsn: &str) -> Result<Db, Error> {
    let memory = is_memory_dsn(dsn);
    let options = if memory {
        // A private in-memory database; the pool is capped at one connection
        // because every connection to :memory: is its own empty database.
        SqliteConnectOptions::from_str("sqlite::memory:")
            .map_err(|e| Error::connect("open", Driver::Sqlite, e))?
    } else {
        SqliteConnectOptions::new()
            .filename(sqlite_filename(dsn))
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(std::time::Duration::from_millis(5000))
            .synchronous(SqliteSynchronous::Normal)
    };
    let max_connections = if memory { 1 } else { sqlite_max_conns() };
    let pool = SqlitePoolOptions::new()
        .max_connections(max_connections)
        // Go's `database/sql` never tested a connection before handing it out:
        // an idle connection that died is found by the query that uses it, not
        // by a ping. sqlx's own test-before-acquire is one extra worker round
        // trip per statement (handoff decision O33).
        .test_before_acquire(false)
        .connect_with(options)
        .await
        .map_err(|e| Error::connect("open", Driver::Sqlite, e))?;
    let db = Db::over_sqlite(pool);
    db.ping().await?;
    Ok(db)
}

/// Opens Postgres at `dsn`.
pub async fn open_postgres(dsn: &str) -> Result<Db, Error> {
    let options =
        PgConnectOptions::from_str(dsn).map_err(|e| Error::connect("open", Driver::Postgres, e))?;
    let pool = PgPoolOptions::new()
        .max_connections(POSTGRES_MAX_CONNS)
        // As on SQLite: Go did not ping before use (O33).
        .test_before_acquire(false)
        .connect_with(options)
        .await
        .map_err(|e| Error::connect("open", Driver::Postgres, e))?;
    let db = Db::over_postgres(pool);
    db.ping().await?;
    Ok(db)
}

/// Go's `database/sql` left Postgres unlimited; sqlx needs a number.
const POSTGRES_MAX_CONNS: u32 = 32;

/// Whether a SQLite DSN names a private in-memory database.
pub fn is_memory_dsn(dsn: &str) -> bool {
    dsn.starts_with(":memory:") || dsn.starts_with("file::memory:") || dsn.contains("mode=memory")
}

/// Sizes the pool for SQLite file databases: `min(max(NumCPU, 4), 8)`.
fn sqlite_max_conns() -> u32 {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    cpus.clamp(4, 8) as u32
}

/// The file a SQLite DSN names: `:memory:` and `file:` URLs included.
pub fn sqlite_filename(dsn: &str) -> std::path::PathBuf {
    let path = dsn.strip_prefix("file:").unwrap_or(dsn);
    let path = path.split('?').next().unwrap_or(path);
    if path.starts_with(":memory:") || path.is_empty() {
        return std::path::PathBuf::from(":memory:");
    }
    std::path::PathBuf::from(path)
}

/// Rewrites `?` placeholders to `$1, $2, ...` for Postgres.
fn rebind(postgres: bool, query: &str) -> String {
    if !postgres {
        return query.to_string();
    }
    let mut out = String::with_capacity(query.len() + 8);
    let mut n = 0;
    for c in query.chars() {
        if c != '?' {
            out.push(c);
            continue;
        }
        n += 1;
        out.push('$');
        out.push_str(&n.to_string());
    }
    out
}

impl Db {
    fn over_sqlite(pool: SqlitePool) -> Db {
        Db {
            pool: Pool::Sqlite(pool),
            acquires: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            changes: Bus::new(),
            sealing: std::sync::Arc::default(),
        }
    }

    fn over_postgres(pool: PgPool) -> Db {
        Db {
            pool: Pool::Postgres(pool),
            acquires: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            changes: Bus::new(),
            sealing: std::sync::Arc::default(),
        }
    }

    /// Sets the key that seals secrets in this database, for every clone
    /// of the handle.
    pub fn set_sealing_key(&self, key: crate::sealed::SealingKey) {
        *self.sealing.write().expect("sealing key lock") = Some(std::sync::Arc::new(key));
    }

    /// The key that seals secrets in this database, once set.
    pub fn sealing_key(&self) -> Option<std::sync::Arc<crate::sealed::SealingKey>> {
        self.sealing.read().expect("sealing key lock").clone()
    }

    /// A database over an already built SQLite pool, for tests.
    pub fn from_sqlite_pool(pool: SqlitePool) -> Db {
        Db::over_sqlite(pool)
    }

    /// A database over an already built Postgres pool, for tests.
    pub fn from_postgres_pool(pool: PgPool) -> Db {
        Db::over_postgres(pool)
    }

    /// One connection from the pool, held until it is dropped.
    pub async fn acquire(&self) -> Result<DbConn, Error> {
        self.acquires
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match &self.pool {
            Pool::Sqlite(pool) => pool
                .acquire()
                .await
                .map(DbConn::Sqlite)
                .map_err(|e| Error::query("acquire", e)),
            Pool::Postgres(pool) => pool
                .acquire()
                .await
                .map(DbConn::Postgres)
                .map_err(|e| Error::query("acquire", e)),
        }
    }

    /// How many connections this database handle has handed out. The tests of
    /// handoff O34 read it before and after one request.
    pub fn acquires(&self) -> u64 {
        self.acquires.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The driver in use.
    pub fn driver(&self) -> Driver {
        match &self.pool {
            Pool::Sqlite(_) => Driver::Sqlite,
            Pool::Postgres(_) => Driver::Postgres,
        }
    }

    /// Whether the database is Postgres, so callers can pick a dialect where
    /// they really differ.
    pub fn is_postgres(&self) -> bool {
        matches!(&self.pool, Pool::Postgres(_))
    }

    /// The SQLite pool, when this is SQLite.
    pub fn sqlite_pool(&self) -> Option<&SqlitePool> {
        match &self.pool {
            Pool::Sqlite(pool) => Some(pool),
            Pool::Postgres(_) => None,
        }
    }

    /// The Postgres pool, when this is Postgres.
    pub fn postgres_pool(&self) -> Option<&PgPool> {
        match &self.pool {
            Pool::Postgres(pool) => Some(pool),
            Pool::Sqlite(_) => None,
        }
    }

    /// Closes the pool.
    pub async fn close(&self) {
        match &self.pool {
            Pool::Sqlite(pool) => pool.close().await,
            Pool::Postgres(pool) => pool.close().await,
        }
    }

    /// Refreshes the query planner's statistics for the tables that changed
    /// much since they were last analysed. On SQLite nothing else does this
    /// (`PRAGMA optimize`: every table, with a bounded amount of work per
    /// table); without statistics the planner picks an index by its shape
    /// alone. Postgres analyses on its own, so this does nothing there.
    pub async fn optimize(&self) -> Result<(), Error> {
        if self.is_postgres() {
            return Ok(());
        }
        self.execute("PRAGMA optimize=0x10002").await.map(|_| ())
    }

    /// Rewrites `?` placeholders to `$1, $2, ...` on Postgres, so queries can
    /// be written once. The query must not contain a literal `?`.
    pub fn rebind(&self, query: &str) -> String {
        rebind(self.is_postgres(), query)
    }

    /// Builds a query for this database.
    pub fn query(&self, sql: &str) -> Query {
        Query {
            sql: self.rebind(sql),
            values: Vec::new(),
        }
    }

    /// Runs a query with no parameters and returns the rows it changed.
    pub async fn execute(&self, sql: &str) -> Result<u64, Error> {
        self.query(sql).execute(self).await
    }

    /// Runs a query with no parameters and returns every row.
    pub async fn fetch_all(&self, sql: &str) -> Result<Vec<Row>, Error> {
        self.query(sql).fetch_all(self).await
    }

    /// Runs a query with no parameters and returns its one row, or `None`.
    pub async fn fetch_optional(&self, sql: &str) -> Result<Option<Row>, Error> {
        self.query(sql).fetch_optional(self).await
    }

    /// Runs a query with no parameters and returns its one row.
    pub async fn fetch_one(&self, sql: &str) -> Result<Row, Error> {
        self.query(sql).fetch_one(self).await
    }

    /// Begins a transaction. SQLite uses `BEGIN IMMEDIATE`.
    pub async fn begin(&self) -> Result<Tx, Error> {
        match &self.pool {
            Pool::Sqlite(pool) => {
                let connection = pool.acquire().await.map_err(|e| Error::query("begin", e))?;
                let transaction = Transaction::begin(
                    connection,
                    Some(AssertSqlSafe("BEGIN IMMEDIATE").into_sql_str()),
                )
                .await
                .map_err(|e| Error::query("begin", e))?;
                Ok(self.tx(TxConn::Sqlite(transaction)))
            }
            Pool::Postgres(pool) => {
                let transaction = pool.begin().await.map_err(|e| Error::query("begin", e))?;
                Ok(self.tx(TxConn::Postgres(transaction)))
            }
        }
    }

    fn tx(&self, conn: TxConn) -> Tx {
        Tx {
            conn,
            changes: Vec::new(),
            bus: self.changes.clone(),
        }
    }

    /// Where this database's commits publish their changes.
    pub fn changes(&self) -> &Bus {
        &self.changes
    }

    /// Publishes changes written by statements outside a transaction. Call
    /// it after they succeeded; inside a transaction use [`Tx::announce`].
    pub fn announce(&self, changes: Vec<Change>) {
        self.changes.publish(changes);
    }

    async fn ping(&self) -> Result<(), Error> {
        let result = match &self.pool {
            Pool::Sqlite(pool) => sqlx::query("SELECT 1").execute(pool).await.map(|_| ()),
            Pool::Postgres(pool) => sqlx::query("SELECT 1").execute(pool).await.map(|_| ()),
        };
        result.map_err(|e| Error::connect("ping", self.driver(), e))
    }

    /// Applies every embedded migration not yet recorded.
    pub async fn migrate(&self) -> Result<(), Error> {
        migrate(self).await
    }
}

/// One pooled connection, held for as long as the value lives.
pub enum DbConn {
    /// A SQLite connection from the pool.
    Sqlite(sqlx::pool::PoolConnection<sqlx::Sqlite>),
    /// A Postgres connection from the pool.
    Postgres(sqlx::pool::PoolConnection<sqlx::Postgres>),
}

/// Where a query runs: on the database, which takes a connection per statement,
/// or on one connection the request path holds from its first statement to its
/// last (handoff O34).
pub enum DbRef<'a> {
    /// The database: every statement takes and releases its own connection.
    Db(&'a Db),
    /// One connection, held by the caller for the whole path.
    Conn(&'a mut DbConn),
}

impl<'a> From<&'a Db> for DbRef<'a> {
    fn from(db: &'a Db) -> DbRef<'a> {
        DbRef::Db(db)
    }
}

impl<'a> DbRef<'a> {
    /// Whether this is Postgres.
    pub fn is_postgres(&self) -> bool {
        match self {
            DbRef::Db(db) => db.is_postgres(),
            DbRef::Conn(DbConn::Sqlite(_)) => false,
            DbRef::Conn(DbConn::Postgres(_)) => true,
        }
    }

    /// Builds a query for this target's dialect.
    pub fn query(&self, sql: &str) -> Query {
        Query {
            sql: rebind(self.is_postgres(), sql),
            values: Vec::new(),
        }
    }
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("driver", &self.driver())
            .finish()
    }
}

#[cfg(test)]
mod migrate_tests;
#[cfg(test)]
mod tests;
