//! How each indexer is doing, and what it may still be asked.
//!
//! - **Back-off.** A failed call pauses the indexer for longer each time it
//!   fails in a row ([`BACKOFF_MINUTES`]); a good answer clears it.
//! - **Limits the indexer reports.** HTTP 429, or Newznab error 500 or 501,
//!   pauses it for the `Retry-After` it sent, else [`LIMIT_PAUSE`]. Error 501
//!   during a file fetch pauses only grabs.
//! - **Limits the administrator sets.** Every request and file fetch is
//!   counted ([`indexer_hits`]); a search or grab that would pass the
//!   indexer's `query_limit` or `grab_limit` for its window is skipped.
//! - **Result cache.** A search's items are kept per indexer and query for the
//!   indexer's `cache_minutes`, so a search repeated soon after (a failed
//!   download trying the next release) does not ask the indexer again.
//!
//! Two searches running at once can each see room for one more request, so a
//! limit can be passed by a few requests.

use std::collections::HashMap;

use sha1::{Digest, Sha1};

use crate::clients::model::IndexerSettings;
use moss_download::indexer::{FetchError, IndexerRelease, Query};
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::{Duration, Timestamp, DAY, HOUR, MINUTE};

/// The pause after the first, second, ... failure in a row, in minutes. The
/// last one repeats.
pub const BACKOFF_MINUTES: [i64; 8] = [5, 15, 30, 60, 180, 360, 720, 1440];

/// The pause after the indexer reports a limit without saying for how long.
pub const LIMIT_PAUSE: Duration = HOUR;

/// The longest `Retry-After` honoured.
const MAX_RETRY_AFTER: Duration = Duration(2 * DAY.0);

/// Why an indexer is paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    /// It failed; the back-off runs.
    Failing,
    /// It said its request limit is used up.
    Limit,
}

impl PauseReason {
    /// The stored and API key.
    pub fn key(self) -> &'static str {
        match self {
            PauseReason::Failing => "failing",
            PauseReason::Limit => "limit",
        }
    }

    fn from_key(key: &str) -> Option<PauseReason> {
        match key {
            "failing" => Some(PauseReason::Failing),
            "limit" => Some(PauseReason::Limit),
            _ => None,
        }
    }
}

/// An indexer's stored state. The default is a healthy indexer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// Failed calls in a row.
    pub failures: u32,
    /// Not asked until then.
    pub paused_until: Option<Timestamp>,
    /// Why it is paused.
    pub pause_reason: Option<PauseReason>,
    /// No files fetched until then.
    pub grabs_paused_until: Option<Timestamp>,
    /// The last failure's text.
    pub last_error: Option<String>,
    /// Its kind ([`FetchError::code`]); `None` for a failure from before the
    /// code was kept.
    pub last_error_code: Option<String>,
    /// When it last failed.
    pub last_failure_at: Option<Timestamp>,
}

impl Status {
    /// The running pause at `now`, with its end.
    pub fn paused(&self, now: Timestamp) -> Option<(PauseReason, Timestamp)> {
        let until = self.paused_until.filter(|u| *u > now)?;
        Some((self.pause_reason.unwrap_or(PauseReason::Failing), until))
    }

    /// The end of the running grab pause at `now`.
    pub fn grabs_paused(&self, now: Timestamp) -> Option<Timestamp> {
        self.grabs_paused_until.filter(|u| *u > now)
    }
}

/// What is counted against a limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A request: a result page or a caps call.
    Query,
    /// A `.nzb` or `.torrent` fetched.
    Grab,
}

impl HitKind {
    fn key(self) -> &'static str {
        match self {
            HitKind::Query => "query",
            HitKind::Grab => "grab",
        }
    }
}

/// Hits in a window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// How many.
    pub used: u32,
    /// When the oldest one leaves the window; `None` when there are none.
    pub frees_at: Option<Timestamp>,
}

impl Usage {
    /// How many more fit under `limit` (`None`: no limit).
    pub fn left(&self, limit: Option<u32>) -> Option<u32> {
        limit.map(|l| l.saturating_sub(self.used))
    }
}

/// The cache key of a search: the query and every setting that shapes the
/// answer (not the API key), hashed.
pub fn cache_key(settings: &IndexerSettings, query: &Query, pages: u32) -> String {
    let text = format!(
        "{}\n{}\n{}\n{:?}\n{}\n{pages}\n{query:?}",
        settings.kind,
        settings.base_url,
        settings.api_path,
        settings.categories,
        settings.extra_query
    );
    Sha1::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The pause after failure number `failures` (1 is the first).
pub fn backoff(failures: u32) -> Duration {
    let step = (failures.max(1) as usize - 1).min(BACKOFF_MINUTES.len() - 1);
    Duration(BACKOFF_MINUTES[step] * MINUTE.0)
}

fn limit_pause(retry_after: Option<u64>) -> Duration {
    match retry_after {
        Some(s) => Duration(
            i64::try_from(s)
                .unwrap_or(i64::MAX)
                .saturating_mul(1_000_000_000),
        )
        .min(MAX_RETRY_AFTER)
        .max(MINUTE),
        None => LIMIT_PAUSE,
    }
}

fn scan(row: &Row) -> Result<Status, db::Error> {
    let failures: i64 = row.get("failures")?;
    let reason: Option<String> = row.get("pause_reason")?;
    Ok(Status {
        failures: u32::try_from(failures).unwrap_or(0),
        paused_until: row.get::<Option<i64>>("paused_until")?.map(Timestamp),
        pause_reason: reason.as_deref().and_then(PauseReason::from_key),
        grabs_paused_until: row.get::<Option<i64>>("grabs_paused_until")?.map(Timestamp),
        last_error: row.get("last_error")?,
        last_error_code: row.get("last_error_code")?,
        last_failure_at: row.get::<Option<i64>>("last_failure_at")?.map(Timestamp),
    })
}

const COLUMNS: &str = "indexer_id, failures, paused_until, pause_reason, grabs_paused_until, \
                       last_error, last_error_code, last_failure_at";

/// Keeps indexer state, hits and cached results.
#[derive(Clone)]
pub struct Health {
    db: Db,
}

impl Health {
    /// The store over `db`.
    pub fn new(db: Db) -> Health {
        Health { db }
    }

    /// One indexer's state.
    pub async fn status(&self, indexer_id: &str) -> Result<Status, db::Error> {
        let sql = format!("SELECT {COLUMNS} FROM indexer_status WHERE indexer_id = ?");
        match self
            .db
            .query(&sql)
            .bind(indexer_id)
            .fetch_optional(&self.db)
            .await?
        {
            Some(row) => scan(&row),
            None => Ok(Status::default()),
        }
    }

    /// Every indexer's state, by indexer id; a missing one is healthy.
    pub async fn statuses(&self) -> Result<HashMap<String, Status>, db::Error> {
        let sql = format!("SELECT {COLUMNS} FROM indexer_status");
        let rows = self.db.query(&sql).fetch_all(&self.db).await?;
        rows.iter()
            .map(|row| Ok((row.get("indexer_id")?, scan(row)?)))
            .collect()
    }

    async fn save(&self, indexer_id: &str, s: &Status) -> Result<(), db::Error> {
        let sql = format!(
            "INSERT INTO indexer_status ({COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (indexer_id) DO UPDATE SET failures = excluded.failures, \
             paused_until = excluded.paused_until, pause_reason = excluded.pause_reason, \
             grabs_paused_until = excluded.grabs_paused_until, last_error = excluded.last_error, \
             last_error_code = excluded.last_error_code, \
             last_failure_at = excluded.last_failure_at"
        );
        self.db
            .query(&sql)
            .bind(indexer_id)
            .bind(i64::from(s.failures))
            .bind(s.paused_until.map(|t| t.0))
            .bind(s.pause_reason.map(|r| r.key()))
            .bind(s.grabs_paused_until.map(|t| t.0))
            .bind(s.last_error.clone())
            .bind(s.last_error_code.clone())
            .bind(s.last_failure_at.map(|t| t.0))
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Records a good answer: the failure count and a back-off pause clear.
    pub async fn succeeded(&self, indexer_id: &str) -> Result<(), db::Error> {
        let mut s = self.status(indexer_id).await?;
        if s.failures == 0 && s.pause_reason != Some(PauseReason::Failing) {
            return Ok(());
        }
        s.failures = 0;
        if s.pause_reason == Some(PauseReason::Failing) {
            s.paused_until = None;
            s.pause_reason = None;
        }
        self.save(indexer_id, &s).await
    }

    /// Records a failed call and pauses the indexer: for the limit it
    /// reported, or for the next back-off step. A request moss could not
    /// build is not the indexer's fault and changes nothing. Returns the new
    /// state.
    pub async fn failed(
        &self,
        indexer_id: &str,
        error: &FetchError,
        now: Timestamp,
    ) -> Result<Status, db::Error> {
        let mut s = self.status(indexer_id).await?;
        match error {
            FetchError::Url(_) => return Ok(s),
            FetchError::Limited { retry_after } => {
                s.paused_until = Some(now.add(limit_pause(*retry_after)));
                s.pause_reason = Some(PauseReason::Limit);
            }
            _ => {
                s.failures = s.failures.saturating_add(1);
                s.paused_until = Some(now.add(backoff(s.failures)));
                s.pause_reason = Some(PauseReason::Failing);
            }
        }
        s.last_error = Some(error.to_string());
        s.last_error_code = Some(error.code().into());
        s.last_failure_at = Some(now);
        self.save(indexer_id, &s).await?;
        Ok(s)
    }

    /// Records that the indexer refused a file fetch for its download limit:
    /// grabs from it pause.
    pub async fn grabs_limited(
        &self,
        indexer_id: &str,
        retry_after: Option<u64>,
        now: Timestamp,
    ) -> Result<(), db::Error> {
        let mut s = self.status(indexer_id).await?;
        s.grabs_paused_until = Some(now.add(limit_pause(retry_after)));
        s.last_error = Some("the download limit is reached".into());
        s.last_error_code = Some(FetchError::Limited { retry_after }.code().into());
        s.last_failure_at = Some(now);
        self.save(indexer_id, &s).await
    }

    /// Clears every pause and the failure count.
    pub async fn resume(&self, indexer_id: &str) -> Result<(), db::Error> {
        self.db
            .query("DELETE FROM indexer_status WHERE indexer_id = ?")
            .bind(indexer_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The hits of `kind` in the `window` before `now`.
    pub async fn usage(
        &self,
        indexer_id: &str,
        kind: HitKind,
        window: Duration,
        now: Timestamp,
    ) -> Result<Usage, db::Error> {
        let since = now.sub(window);
        let row = self
            .db
            .query(
                "SELECT COUNT(*) AS n, MIN(at) AS oldest FROM indexer_hits \
                 WHERE indexer_id = ? AND kind = ? AND at > ?",
            )
            .bind(indexer_id)
            .bind(kind.key())
            .bind(since.0)
            .fetch_one(&self.db)
            .await?;
        let n: i64 = row.get("n")?;
        let oldest: Option<i64> = row.get("oldest")?;
        Ok(Usage {
            used: u32::try_from(n).unwrap_or(u32::MAX),
            frees_at: oldest.map(|t| Timestamp(t).add(window)),
        })
    }

    /// Counts `n` hits of `kind` at `now`, and drops hits older than a day.
    pub async fn record(
        &self,
        indexer_id: &str,
        kind: HitKind,
        n: u32,
        now: Timestamp,
    ) -> Result<(), db::Error> {
        for _ in 0..n {
            self.db
                .query("INSERT INTO indexer_hits (id, indexer_id, kind, at) VALUES (?, ?, ?, ?)")
                .bind(moss_catalog::new_id())
                .bind(indexer_id)
                .bind(kind.key())
                .bind(now.0)
                .execute(&self.db)
                .await?;
        }
        self.db
            .query("DELETE FROM indexer_hits WHERE at < ?")
            .bind(now.sub(DAY).sub(HOUR).0)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The items cached under `key` if they are younger than `max_age`, with
    /// the time they were fetched.
    pub async fn cached(
        &self,
        indexer_id: &str,
        key: &str,
        max_age: Duration,
        now: Timestamp,
    ) -> Result<Option<(Vec<IndexerRelease>, Timestamp)>, db::Error> {
        let row = self
            .db
            .query(
                "SELECT body, fetched_at FROM indexer_cache \
                 WHERE indexer_id = ? AND query_key = ? AND fetched_at > ?",
            )
            .bind(indexer_id)
            .bind(key)
            .bind(now.sub(max_age).0)
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let body: String = row.get("body")?;
        // A body that no longer reads (an older layout) is a miss.
        Ok(serde_json::from_str(&body)
            .ok()
            .map(|items| (items, Timestamp(row.get("fetched_at").unwrap_or(0)))))
    }

    /// Keeps `items` under `key`, and drops entries older than a day.
    pub async fn store(
        &self,
        indexer_id: &str,
        key: &str,
        items: &[IndexerRelease],
        now: Timestamp,
    ) -> Result<(), db::Error> {
        let body = serde_json::to_string(items).expect("items are JSON");
        self.db
            .query(
                "INSERT INTO indexer_cache (indexer_id, query_key, body, fetched_at) VALUES (?, ?, ?, ?) \
                 ON CONFLICT (indexer_id, query_key) DO UPDATE SET body = excluded.body, \
                 fetched_at = excluded.fetched_at",
            )
            .bind(indexer_id)
            .bind(key)
            .bind(body)
            .bind(now.0)
            .execute(&self.db)
            .await?;
        self.db
            .query("DELETE FROM indexer_cache WHERE fetched_at < ?")
            .bind(now.sub(DAY).0)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Drops every cached result of one indexer.
    pub async fn clear_cache(&self, indexer_id: &str) -> Result<(), db::Error> {
        self.db
            .query("DELETE FROM indexer_cache WHERE indexer_id = ?")
            .bind(indexer_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}
