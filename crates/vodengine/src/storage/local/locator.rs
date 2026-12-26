//! The database-backed [`Locator`](super::Locator): a small synchronous
//! connection pool of its own, for the calls vod makes on its own threads
//! (handoff O13).
//!
//! vod's `Source::open` runs inside `spawn_blocking` and cannot await a sqlx
//! query, and sharing vod's single index connection would serialise every open
//! behind the index. So this opens about four connections of its own on the
//! same database: `rusqlite` on the SQLite file (WAL, `busy_timeout` 5000) or
//! `postgres` clients on the same DSN.

use std::sync::{Condvar, Mutex};

use moss_platform::db;

use super::{Located, Locator};
use crate::storage::stream::OnDemand;
use crate::storage::stream_sources::kind;

use crate::{Error, Result, ERR_NOT_FOUND};

/// How many connections the locator keeps.
pub const POOL_SIZE: usize = 4;

/// Why the locator could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocatorError {
    /// The driver is not "sqlite" or "postgres".
    UnsupportedDriver(String),
    /// The DSN is empty.
    EmptyDsn(String),
}

impl std::fmt::Display for LocatorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocatorError::UnsupportedDriver(driver) => {
                write!(f, "storage/local: unsupported driver {driver:?}")
            }
            LocatorError::EmptyDsn(message) => write!(f, "storage/local: {message}"),
        }
    }
}

impl std::error::Error for LocatorError {}

enum Connection {
    Sqlite(Box<rusqlite::Connection>),
    Postgres(Box<postgres::Client>),
}

struct Pool {
    driver: db::Driver,
    dsn: String,
    /// Idle connections.
    idle: Vec<Connection>,
    /// Connections handed out.
    in_use: usize,
    closed: bool,
}

/// A [`Locator`] over the catalog tables.
pub struct DbLocator {
    pool: Mutex<Pool>,
    ready: Condvar,
}

impl Drop for Pool {
    fn drop(&mut self) {
        // A postgres client's `Drop` blocks on its own runtime, which panics on
        // a thread that is inside a tokio runtime; a destructor panic aborts the
        // process. The pool dies wherever the source is dropped, so the idle
        // connections are closed on a plain thread instead.
        let idle = std::mem::take(&mut self.idle);
        if idle.is_empty() {
            return;
        }
        std::thread::spawn(move || drop(idle));
    }
}

impl std::fmt::Debug for DbLocator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("local::DbLocator").finish_non_exhaustive()
    }
}

impl DbLocator {
    /// A locator over `driver` and `dsn`, with no connection opened yet.
    pub fn new(driver: &str, dsn: &str) -> std::result::Result<DbLocator, LocatorError> {
        if dsn.is_empty() {
            return Err(LocatorError::EmptyDsn("no DSN".to_string()));
        }
        let driver = match driver {
            "sqlite" => db::Driver::Sqlite,
            "postgres" => db::Driver::Postgres,
            other => return Err(LocatorError::UnsupportedDriver(other.to_string())),
        };
        Ok(DbLocator {
            pool: Mutex::new(Pool {
                driver,
                dsn: dsn.to_string(),
                idle: Vec::new(),
                in_use: 0,
                closed: false,
            }),
            ready: Condvar::new(),
        })
    }

    fn open(&self, pool: &Pool) -> Result<Connection> {
        match pool.driver {
            db::Driver::Sqlite => {
                let filename = db::sqlite_filename(&pool.dsn);
                let conn = rusqlite::Connection::open(&filename).map_err(|e| {
                    Error::new(format!("storage/local: open {}: {e}", filename.display()))
                })?;
                conn.pragma_update(None, "journal_mode", "WAL")
                    .map_err(|e| Error::new(format!("storage/local: journal mode: {e}")))?;
                conn.busy_timeout(std::time::Duration::from_secs(5))
                    .map_err(|e| Error::new(format!("storage/local: busy timeout: {e}")))?;
                Ok(Connection::Sqlite(Box::new(conn)))
            }
            db::Driver::Postgres => {
                let client = db::connect_postgres_sync(&pool.dsn)
                    .map_err(|e| Error::new(format!("storage/local: connect: {e}")))?;
                Ok(Connection::Postgres(Box::new(client)))
            }
        }
    }
}

/// The located row of `id`, a live file.
fn query(driver: db::Driver, connection: &mut Connection, id: &str) -> Result<Located> {
    const SELECT: &str = "SELECT l.root_path, f.rel_path, f.mtime_ms, s.kind, s.name, s.size, \
         s.job_id, s.layout_key, s.torrent_hash, s.torrent_file, s.client_id FROM video_files f \
         JOIN libraries l ON l.id = f.library_id \
         LEFT JOIN stream_sources s ON s.file_id = f.id \
         WHERE f.removed_at IS NULL AND f.id = ";
    let sql = match driver {
        db::Driver::Sqlite => format!("{SELECT}?"),
        db::Driver::Postgres => format!("{SELECT}$1"),
    };
    match connection {
        Connection::Sqlite(conn) => {
            let mut statement = conn
                .prepare(&sql)
                .map_err(|e| Error::new(format!("storage/local: locate: {e}")))?;
            let row = statement
                .query_row(rusqlite::params![id], |row| {
                    Ok(Raw {
                        root: row.get(0)?,
                        rel: row.get(1)?,
                        mtime_ms: row.get(2)?,
                        kind: row.get(3)?,
                        name: row.get(4)?,
                        size: row.get(5)?,
                        job: row.get(6)?,
                        layout_key: row.get(7)?,
                        hash: row.get(8)?,
                        file: row.get(9)?,
                        client: row.get(10)?,
                    })
                })
                .optional()
                .map_err(|e| Error::new(format!("storage/local: locate: {e}")))?;
            row.map(|raw| raw.located(id))
                .ok_or_else(|| ERR_NOT_FOUND.clone())
        }
        Connection::Postgres(client) => {
            let rows = client
                .query(&sql, &[&id])
                .map_err(|e| Error::new(format!("storage/local: locate: {e}")))?;
            match rows.first() {
                Some(row) => Ok(Raw {
                    root: row.get(0),
                    rel: row.get(1),
                    mtime_ms: row.get(2),
                    kind: row.get(3),
                    name: row.get(4),
                    size: row.get(5),
                    job: row.get(6),
                    layout_key: row.get(7),
                    hash: row.get(8),
                    file: row.get::<_, Option<i32>>(9).map(i64::from),
                    client: row.get(10),
                }
                .located(id)),
                None => Err(ERR_NOT_FOUND.clone()),
            }
        }
    }
}

/// A located row as read, before it becomes a [`Located`].
struct Raw {
    root: String,
    rel: String,
    mtime_ms: i64,
    kind: Option<String>,
    name: Option<String>,
    size: Option<i64>,
    job: Option<String>,
    layout_key: Option<String>,
    hash: Option<String>,
    file: Option<i64>,
    client: Option<String>,
}

impl Raw {
    fn located(self, id: &str) -> Located {
        let size = self.size.unwrap_or(0).max(0) as u64;
        let name = self.name.unwrap_or_default();
        let stream = match self.kind.as_deref() {
            Some(kind::USENET) => Some(OnDemand::Usenet {
                file_id: id.to_string(),
                layout_key: self.layout_key.unwrap_or_default(),
                size,
                name,
                job: self.job,
                client: self.client.clone(),
            }),
            Some(_) => Some(OnDemand::Torrent {
                hash: self.hash.unwrap_or_default(),
                file: self.file.unwrap_or(0).max(0) as usize,
                size,
                name,
                client: self.client,
            }),
            None => None,
        };
        Located {
            root: self.root,
            rel: self.rel,
            stream,
            mtime_ms: self.mtime_ms,
        }
    }
}

/// `rusqlite`'s `OptionalExtension` is a separate trait import.
use rusqlite::OptionalExtension as _;

impl Locator for DbLocator {
    fn locate(&self, id: &str) -> Result<Located> {
        self.with_connection(|driver, connection| query(driver, connection, id))
    }
}

/// The stored probe of a file (`video_file_media.media_info`, the JSON of
/// vod's `MediaInfo` that the scan's probe saved): where a large Matroska
/// file finds the last frames its transcode counts segments from.
impl vod::api::ProbeStore for DbLocator {
    fn get(&self, id: &vod::source::Id) -> Result<Option<vod::api::MediaInfo>> {
        let id = id.as_str().unwrap_or_default();
        let id = id
            .strip_prefix(super::SAVE_PREFIX)
            .unwrap_or(id)
            .to_string();
        let Some(json) =
            self.with_connection(|driver, connection| media_info(driver, connection, &id))?
        else {
            return Ok(None);
        };
        serde_json::from_str(&json)
            .map(Some)
            .map_err(|e| Error::new(format!("storage/local: the stored probe of {id:?}: {e}")))
    }
}

impl DbLocator {
    /// Runs `f` on a connection of the pool, waiting for one when all are
    /// in use. The pool is not locked while `f` runs.
    fn with_connection<T>(
        &self,
        f: impl FnOnce(db::Driver, &mut Connection) -> Result<T>,
    ) -> Result<T> {
        let (driver, mut connection) = {
            let mut pool = self
                .pool
                .lock()
                .map_err(|_| Error::new("storage/local: locator lock poisoned"))?;
            loop {
                if pool.closed {
                    return Err(Error::new("storage/local: locator closed"));
                }
                if let Some(connection) = pool.idle.pop() {
                    pool.in_use += 1;
                    break (pool.driver, connection);
                }
                if pool.in_use < POOL_SIZE {
                    let connection = self.open(&pool)?;
                    pool.in_use += 1;
                    break (pool.driver, connection);
                }
                pool = self
                    .ready
                    .wait(pool)
                    .map_err(|_| Error::new("storage/local: locator lock poisoned"))?;
            }
        };
        let result = f(driver, &mut connection);
        if let Ok(mut pool) = self.pool.lock() {
            pool.in_use = pool.in_use.saturating_sub(1);
            pool.idle.push(connection);
            self.ready.notify_one();
        }
        result
    }
}

/// The stored probe of `id`, if it has one.
fn media_info(driver: db::Driver, connection: &mut Connection, id: &str) -> Result<Option<String>> {
    const SELECT: &str = "SELECT media_info FROM video_file_media WHERE file_id = ";
    let sql = match driver {
        db::Driver::Sqlite => format!("{SELECT}?"),
        db::Driver::Postgres => format!("{SELECT}$1"),
    };
    let error = |e: &dyn std::fmt::Display| Error::new(format!("storage/local: stored probe: {e}"));
    match connection {
        Connection::Sqlite(conn) => conn
            .query_row(&sql, rusqlite::params![id], |row| {
                row.get::<_, Option<String>>(0)
            })
            .optional()
            .map(Option::flatten)
            .map_err(|e| error(&e)),
        Connection::Postgres(client) => client
            .query(&sql, &[&id])
            .map(|rows| rows.first().and_then(|row| row.get::<_, Option<String>>(0)))
            .map_err(|e| error(&e)),
    }
}

impl DbLocator {
    /// Closes every idle connection and refuses new lookups.
    pub fn close(&self) {
        if let Ok(mut pool) = self.pool.lock() {
            pool.closed = true;
            pool.idle.clear();
            self.ready.notify_all();
        }
    }
}
