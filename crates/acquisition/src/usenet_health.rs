//! Health checks of on-demand Usenet files (`usenet_health`).
//!
//! A catalog file with a Usenet stream marker reads its articles from the
//! provider as it plays. Providers drop old articles, so each file is
//! checked on a schedule:
//! - seeding gives every such file a row: a file imported with `verify`
//!   `full` counts as checked at import; others (`header`, the default) are
//!   due now;
//! - a new file's first check is a task of its own (`usenet-health.check`,
//!   key = the file id, lane `health_now`), queued when the seeding finds
//!   a file that was never checked, so a `header` import is swept within
//!   seconds of the import;
//! - the `usenet-health` job (every 5 minutes) checks the other due files one
//!   at a time, newest post first, for at most 4 minutes;
//! - checks run while a stream is open: the connection pool serves playback
//!   before health requests (`Workload::Health` is its lowest lane and leaves
//!   a slot for streams). Only a PAR2 repair waits until no stream or
//!   download is open;
//! - a check STATs every segment and reads the first and 2 random bodies,
//!   with at most [`MAX_IN_FLIGHT`] requests on the engine's own client;
//! - healthy: next check at `posted + 2 × (now − posted)`, 1 to 90 days
//!   away, ±10 %. One miss: `suspect`, again in 15 minutes. Two in a row:
//!   `unhealthy`, then the client's `on_unhealthy` action, unless the
//!   release kept PAR2 volumes and the client's `repair` is on: then
//!   `repairing` until the repair ends (`usenet_repair`), and `repaired`
//!   when it worked and the next check finds everything. A connection,
//!   login or time-out error: `inconclusive`, again in 30 minutes, no
//!   action;
//! - a playback read that zero-fills an article makes its file due now.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use async_trait::async_trait;
use futures_util::StreamExt as _;
use serde::Serialize;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use moss_catalog::history;
use moss_catalog::libraries::{delete_catalog_file, Invalidator, Removed};
use moss_download::engine_usenet::{
    self, ArticleError, UsenetClient, UsenetRuntime, UsenetRuntimes, Workload,
};
use moss_download::{OnUnhealthy, Repair};
use moss_jobs::tasks::{self, Kind, Priority, Scheduler, TaskFailure};
use moss_platform::db::{self, Db};
use moss_platform::timestamp::{Duration, Timestamp, MINUTE};
use moss_release::Protocol;
use moss_vodengine::storage::stream::OnDemand;

/// The job kind; its key is the kind.
pub const JOB: &str = "usenet-health";
/// The one task of a job.
pub const KIND: &str = "usenet-health.run";
/// The first check of one new file: key = the file id.
pub const KIND_CHECK: &str = "usenet-health.check";
/// The most first-check tasks one pass of the seeding queues.
const FIRST_CHECKS_PER_PASS: i64 = 500;
/// A file is "new" for its first-check task while the scan found it less than
/// this long ago. Older files that were never checked (a library from before
/// the setting, a restored database) are left to the timed job, one at a
/// time: a sweep of every old file at once would crowd out grabs.
pub const NEW_FILE_MS: i64 = 30 * MINUTE_MS;
/// The timer's schedule id.
pub const SCHEDULE_ID: &str = "usenet.health";
/// How often the timer runs.
pub const EVERY: Duration = Duration(5 * MINUTE.0);
/// How long one job checks files.
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(4 * 60);
/// Article requests in flight for one check.
pub const MAX_IN_FLIGHT: usize = 10;
/// Bodies read besides the first segment's.
pub const RANDOM_BODIES: usize = 2;
/// Errors (not 430) after which a check stops asking.
const MAX_ERRORS: usize = 10;

const MINUTE_MS: i64 = 60 * 1000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;
/// A suspect file is checked again after this.
pub const SUSPECT_RECHECK_MS: i64 = 15 * MINUTE_MS;
/// An inconclusive check is tried again after this.
pub const INCONCLUSIVE_RECHECK_MS: i64 = 30 * MINUTE_MS;
/// The shortest wait after a healthy check.
pub const MIN_INTERVAL_MS: i64 = DAY_MS;
/// The longest wait after a healthy check.
pub const MAX_INTERVAL_MS: i64 = 90 * DAY_MS;
/// The spread added to a healthy wait (±).
pub const JITTER: f64 = 0.10;

/// The blocklist reason of a release whose file failed.
pub const REASON: &str = "Health check: articles are missing";

/// The values of `usenet_health.state`.
pub mod state {
    /// Not checked yet.
    pub const UNKNOWN: &str = "unknown";
    /// Every article was there.
    pub const HEALTHY: &str = "healthy";
    /// One check found articles gone.
    pub const SUSPECT: &str = "suspect";
    /// Two checks in a row found articles gone.
    pub const UNHEALTHY: &str = "unhealthy";
    /// The last check could not reach a verdict.
    pub const INCONCLUSIVE: &str = "inconclusive";
    /// Articles are gone; a PAR2 repair is queued or running.
    pub const REPAIRING: &str = "repairing";
    /// Every article is there, some rebuilt from PAR2.
    pub const REPAIRED: &str = "repaired";
}

/// When to check a healthy file next: `posted + 2 × (now − posted)`, with
/// the wait clamped to [`MIN_INTERVAL_MS`]..[`MAX_INTERVAL_MS`], then
/// spread by `jitter` (-1 to 1) × [`JITTER`]. Unix ms.
pub fn next_check_at(posted_at: i64, now: i64, jitter: f64) -> i64 {
    // posted + 2 × (now − posted) − now = now − posted.
    let wait = now
        .saturating_sub(posted_at)
        .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    let spread = 1.0 + jitter.clamp(-1.0, 1.0) * JITTER;
    now + (wait as f64 * spread).round() as i64
}

/// [`next_check_at`] with a random jitter.
pub fn schedule(posted_at: i64, now: i64) -> i64 {
    let unit = random_u64() as f64 / u64::MAX as f64;
    next_check_at(posted_at, now, unit * 2.0 - 1.0)
}

fn random_u64() -> u64 {
    u64::from_le_bytes(moss_platform::random::bytes())
}

/// A file's health, as the admin files listing shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Health {
    /// One of [`state`].
    pub state: String,
    /// When the last check ran.
    pub last_check_at: Option<Timestamp>,
    /// When the next check is due.
    pub next_check_at: Timestamp,
    /// Articles gone at the last check.
    pub missing_count: i64,
}

fn health_of_row(row: &db::Row) -> Result<Health, db::Error> {
    let last: Option<i64> = row.get("last_check_at")?;
    Ok(Health {
        state: row.get("state")?,
        last_check_at: last.map(Timestamp),
        next_check_at: Timestamp(row.get("next_check_at")?),
        missing_count: row.get("missing_count")?,
    })
}

/// The health rows of `ids` (files with none are left out).
pub async fn health_of(db: &Db, ids: &[String]) -> Result<HashMap<String, Health>, db::Error> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(200) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT file_id, state, last_check_at, next_check_at, missing_count \
             FROM usenet_health WHERE file_id IN ({marks})"
        );
        let mut q = db.query(&sql);
        for id in chunk {
            q = q.bind(id.as_str());
        }
        for row in q.fetch_all(db).await? {
            out.insert(row.get("file_id")?, health_of_row(&row)?);
        }
    }
    Ok(out)
}

/// An on-demand Usenet file as a check reads it.
pub(crate) struct UsenetFile {
    /// Its post list.
    pub layout: engine_usenet::StoredLayout,
    /// Its name in the release.
    pub name: String,
    /// The client that serves it; `None` when it is gone.
    pub client: Option<String>,
}

/// On-demand Usenet file `id`: `Ok(None)` when the file is not one (no
/// `stream_sources` row, or a torrent), `Err` with why when its post list
/// cannot be read.
pub(crate) async fn usenet_layout(
    db: &Db,
    usenet: &UsenetRuntimes,
    id: &str,
) -> Result<Option<Result<UsenetFile, String>>, db::Error> {
    let Some(OnDemand::Usenet {
        file_id,
        layout_key,
        name,
        client,
        ..
    }) = moss_vodengine::storage::stream_sources::get(db, id).await?
    else {
        return Ok(None);
    };
    Ok(Some(
        usenet
            .load_layout(&file_id, &layout_key)
            .await
            .map(|layout| UsenetFile {
                layout,
                name,
                client,
            })
            .map_err(|e| format!("cannot read the post list: {e}")),
    ))
}

/// Gives each live on-demand Usenet file without a row one, and drops the
/// rows of files that left the catalog. Returns how many rows it added.
async fn seed(db: &Db, usenet: Option<&UsenetRuntimes>, now: i64) -> Result<usize, db::Error> {
    db.query(
        "DELETE FROM usenet_health WHERE file_id NOT IN \
         (SELECT id FROM video_files WHERE removed_at IS NULL)",
    )
    .execute(db)
    .await?;
    super::usenet_repair::drop_orphans(db, usenet).await?;
    let rows = db
        .query(
            "SELECT v.id, v.added_at, s.job_id, s.layout_key FROM video_files v \
             JOIN stream_sources s ON s.file_id = v.id \
             LEFT JOIN usenet_health h ON h.file_id = v.id \
             WHERE v.removed_at IS NULL AND h.file_id IS NULL AND s.kind = ?",
        )
        .bind(moss_vodengine::storage::stream_sources::kind::USENET)
        .fetch_all(db)
        .await?;
    let mut added = 0;
    for row in rows {
        let id: String = row.get("id")?;
        let added_at: i64 = row.get("added_at")?;
        let job: Option<String> = row.get("job_id")?;
        let layout_key: Option<String> = row.get("layout_key")?;
        let download = match &job {
            Some(job) => {
                db.query(
                    "SELECT posted_at, verify, created_at FROM usenet_downloads \
                     WHERE download_id = ?",
                )
                .bind(job.as_str())
                .fetch_optional(db)
                .await?
            }
            None => None,
        };
        let (posted, verify, imported) = match &download {
            Some(r) => (
                r.get::<Option<i64>>("posted_at")?,
                r.get::<Option<String>>("verify")?,
                Some(r.get::<i64>("created_at")?),
            ),
            None => (None, None, None),
        };
        let posted_at = posted.unwrap_or(added_at);
        let (state, last, next) = match (verify.as_deref(), imported) {
            (Some("full"), Some(at)) => (state::HEALTHY, Some(at), schedule(posted_at, at)),
            _ => (state::UNKNOWN, None, now),
        };
        let n = db
            .query(
                "INSERT INTO usenet_health (file_id, job_id, stream_key, posted_at, \
                 last_check_at, next_check_at, state, misses, missing_count, last_error, \
                 updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, NULL, ?) \
                 ON CONFLICT (file_id) DO NOTHING",
            )
            .bind(id.as_str())
            .bind(job)
            .bind(layout_key)
            .bind(posted_at)
            .bind(last)
            .bind(next)
            .bind(state)
            .bind(now)
            .execute(db)
            .await?;
        added += n as usize;
    }
    Ok(added)
}

/// Makes due now the files a playback read zero-filled an article of
/// on any downloader ([`UsenetRuntimes::take_misses`]). Their state stays.
pub async fn drain_misses(db: &Db, usenet: &UsenetRuntimes, now: i64) -> Result<u64, db::Error> {
    let mut n = 0;
    for key in usenet.take_misses().await {
        n += db
            .query(
                "UPDATE usenet_health SET next_check_at = ?, updated_at = ? \
                 WHERE stream_key = ? AND next_check_at > ?",
            )
            .bind(now)
            .bind(now)
            .bind(key)
            .bind(now)
            .execute(db)
            .await?;
    }
    Ok(n)
}

/// The Usenet provider changed: inconclusive and suspect files start over,
/// due now.
pub async fn provider_changed(db: &Db, now: i64) -> Result<u64, db::Error> {
    db.query(
        "UPDATE usenet_health SET state = ?, misses = 0, next_check_at = ?, updated_at = ? \
         WHERE state IN (?, ?)",
    )
    .bind(state::UNKNOWN)
    .bind(now)
    .bind(now)
    .bind(state::INCONCLUSIVE)
    .bind(state::SUSPECT)
    .execute(db)
    .await
}

/// The ids of due files: oldest due first, then newest post.
pub async fn due(db: &Db, now: i64, limit: i64) -> Result<Vec<String>, db::Error> {
    let rows = db
        .query(
            "SELECT file_id FROM usenet_health WHERE next_check_at <= ? \
             ORDER BY next_check_at, COALESCE(posted_at, 0) DESC LIMIT ?",
        )
        .bind(now)
        .bind(limit)
        .fetch_all(db)
        .await?;
    rows.iter().map(|r| r.get("file_id")).collect()
}

/// The ids of new files (found by a scan in the last [`NEW_FILE_MS`]) that
/// were never checked and are due: their first check. Oldest due first, then
/// newest post.
pub async fn never_checked(db: &Db, now: i64, limit: i64) -> Result<Vec<String>, db::Error> {
    let rows = db
        .query(
            "SELECT h.file_id FROM usenet_health h \
             JOIN video_files v ON v.id = h.file_id \
             WHERE h.state = ? AND h.last_check_at IS NULL AND h.next_check_at <= ? \
             AND v.removed_at IS NULL AND v.added_at >= ? \
             ORDER BY h.next_check_at, COALESCE(h.posted_at, 0) DESC LIMIT ?",
        )
        .bind(state::UNKNOWN)
        .bind(now)
        .bind(now - NEW_FILE_MS)
        .bind(limit)
        .fetch_all(db)
        .await?;
    rows.iter().map(|r| r.get("file_id")).collect()
}

/// What one check of the articles found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// Every article answered.
    Healthy,
    /// This many articles are gone (430) or their body is damaged.
    Missing(usize),
    /// No article is gone, but some could not be checked; why.
    Inconclusive(String),
}

/// A provider error as a safe message (no reply text, host or user).
pub(crate) fn error_text(e: &ArticleError) -> &'static str {
    match e {
        ArticleError::Transient(msg) => msg,
        ArticleError::NotFound | ArticleError::Corrupt => "the provider answered with an error",
    }
}

enum Answer {
    Found,
    Gone,
    Failed(&'static str),
    Skipped,
}

/// STATs every segment in `ids` and reads the bodies of the first and
/// [`RANDOM_BODIES`] random others, with at most `in_flight` requests at
/// once. A 430 or a damaged body is a miss; other errors make the check
/// inconclusive unless something is gone.
pub async fn probe(client: &UsenetClient, ids: &[String], in_flight: usize) -> Probe {
    if ids.is_empty() {
        return Probe::Healthy;
    }
    let mut bodies = HashSet::from([0usize]);
    let others = ids.len() - 1;
    for _ in 0..RANDOM_BODIES.min(others) {
        loop {
            let pick = 1 + (random_u64() % others as u64) as usize;
            if bodies.insert(pick) {
                break;
            }
        }
    }
    let errors = std::sync::atomic::AtomicUsize::new(0);
    let answers: Vec<Answer> = futures_util::stream::iter(ids.iter().cloned().enumerate())
        .map(|(i, id): (usize, String)| {
            let (errors, body) = (&errors, bodies.contains(&i));
            async move {
                use std::sync::atomic::Ordering;
                if errors.load(Ordering::Relaxed) >= MAX_ERRORS {
                    return Answer::Skipped;
                }
                let result = if body {
                    client.body(&id, Workload::Health).await.map(|_| ())
                } else {
                    client.stat(&id, Workload::Health).await
                };
                match result {
                    Ok(()) => Answer::Found,
                    Err(ArticleError::NotFound | ArticleError::Corrupt) => Answer::Gone,
                    Err(e) => {
                        errors.fetch_add(1, Ordering::Relaxed);
                        Answer::Failed(error_text(&e))
                    }
                }
            }
        })
        .buffer_unordered(in_flight.max(1))
        .collect()
        .await;
    let gone = answers.iter().filter(|a| matches!(a, Answer::Gone)).count();
    if gone > 0 {
        return Probe::Missing(gone);
    }
    let failed = answers.iter().find_map(|a| match a {
        Answer::Failed(why) => Some(*why),
        _ => None,
    });
    match failed {
        Some(why) => Probe::Inconclusive(why.to_string()),
        None if answers.iter().any(|a| matches!(a, Answer::Skipped)) => {
            Probe::Inconclusive("the provider answered with an error".into())
        }
        None => Probe::Healthy,
    }
}

/// The film or episode a file belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// A row of `movies`.
    Movie(String),
    /// A row of `episodes`.
    Episode(String),
}

/// Searches a title again after its file was removed. Only called when the
/// film, or the episode with its season and series, is monitored.
#[async_trait]
pub trait Research: Send + Sync {
    /// Searches `owner`.
    async fn search(&self, owner: &Owner);
}

#[async_trait]
impl Research for super::titles::TitleSearch {
    async fn search(&self, owner: &Owner) {
        let result = match owner {
            Owner::Movie(id) => self
                .search_title(
                    super::titles::TitleKind::Movie,
                    id,
                    super::holds::How::Automatic,
                    &|_| {},
                )
                .await
                .map(|_| ()),
            Owner::Episode(id) => self
                .search_episode(id, super::holds::How::Automatic)
                .await
                .map(|_| ()),
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, "usenet health: the search after a failed check failed");
        }
    }
}

/// Why a check did not run.
#[derive(Debug)]
pub enum CheckError {
    /// No live Usenet stream file has the id.
    NotFound,
    /// A check of the file runs now.
    Busy,
    /// The database failed.
    Db(db::Error),
}

impl From<db::Error> for CheckError {
    fn from(e: db::Error) -> CheckError {
        CheckError::Db(e)
    }
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::NotFound => f.write_str("no live Usenet stream file has this id"),
            CheckError::Busy => f.write_str("a health check of this file is running"),
            CheckError::Db(e) => write!(f, "usenet health: {e}"),
        }
    }
}

/// How long a check that must follow another check of the same file waits
/// for that one to end.
const CLAIM_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Files being checked now (by the job or by hand), each with the signal
/// its release sends.
type Claims = Mutex<HashMap<String, Arc<Notify>>>;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Checking {
    claims: Arc<Claims>,
    id: String,
    released: Arc<Notify>,
}

impl Checking {
    /// Claims file `id`, or returns the signal of the claim that holds it.
    fn claim(claims: &Arc<Claims>, id: &str) -> Result<Checking, Arc<Notify>> {
        match lock(claims).entry(id.to_string()) {
            std::collections::hash_map::Entry::Occupied(held) => Err(Arc::clone(held.get())),
            std::collections::hash_map::Entry::Vacant(free) => {
                let released = Arc::new(Notify::new());
                free.insert(Arc::clone(&released));
                Ok(Checking {
                    claims: Arc::clone(claims),
                    id: id.to_string(),
                    released,
                })
            }
        }
    }

    /// Claims file `id`, waiting up to `max` for the claims that hold it.
    /// `None` when it is still held then.
    async fn wait(claims: &Arc<Claims>, id: &str, max: std::time::Duration) -> Option<Checking> {
        let deadline = tokio::time::Instant::now() + max;
        loop {
            let holder = match Checking::claim(claims, id) {
                Ok(claim) => return Some(claim),
                Err(holder) => holder,
            };
            let released = holder.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            let still_held = lock(claims)
                .get(id)
                .is_some_and(|current| Arc::ptr_eq(current, &holder));
            if !still_held {
                continue;
            }
            if tokio::time::timeout_at(deadline, released).await.is_err() {
                return None;
            }
        }
    }
}

impl Drop for Checking {
    fn drop(&mut self) {
        lock(&self.claims).remove(&self.id);
        self.released.notify_waiters();
    }
}

/// A row with its file, as a check needs it.
struct Target {
    file_id: String,
    job_id: Option<String>,
    posted_at: i64,
    state: String,
    misses: i64,
    rel_path: String,
    root_path: String,
    owner_kind: String,
    owner_id: String,
    release_title: Option<String>,
}

/// What a job did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TickResult {
    /// Files checked.
    pub checked: usize,
    /// Of those, found healthy.
    pub healthy: usize,
    /// Found with articles gone (suspect or unhealthy).
    pub missing: usize,
    /// Inconclusive.
    pub inconclusive: usize,
    /// Files due but not checked (the time was up).
    pub left: usize,
}

/// The downloader a check or a repair of one file reads through, and what
/// its client does about a failed file.
pub(crate) struct Serving {
    runtime: Arc<UsenetRuntime>,
    action: OnUnhealthy,
    repair: Repair,
}

/// Runs the checks.
#[derive(Clone)]
pub struct UsenetHealth {
    db: Db,
    catalog: Arc<moss_catalog::Store>,
    invalidator: Option<Arc<dyn Invalidator>>,
    research: Option<Arc<dyn Research>>,
    in_flight: usize,
    /// The files being checked now.
    claims: Arc<Claims>,
    /// The PAR2 repairs, one at a time.
    repairs: Arc<super::usenet_repair::Repairs>,
    /// The built-in Usenet downloaders.
    usenet: Arc<UsenetRuntimes>,
}

impl UsenetHealth {
    /// Checks over `db`; removals go through `catalog` and `invalidator`.
    pub fn new(
        db: Db,
        catalog: Arc<moss_catalog::Store>,
        invalidator: Option<Arc<dyn Invalidator>>,
        background: &moss_platform::background::Background,
        usenet: Arc<UsenetRuntimes>,
    ) -> UsenetHealth {
        UsenetHealth {
            db,
            catalog,
            invalidator,
            research: None,
            in_flight: MAX_IN_FLIGHT,
            claims: Arc::default(),
            repairs: Arc::new(super::usenet_repair::Repairs::new(background.clone())),
            usenet,
        }
    }

    /// Gives each live on-demand Usenet file without a health row one and
    /// drops the rows of files that left the catalog; returns how many rows
    /// it added.
    pub async fn seed(&self, now: i64) -> Result<usize, db::Error> {
        seed(&self.db, Some(&self.usenet), now).await
    }

    /// Queues the first check of each new file that was never checked, as a
    /// [`KIND_CHECK`] task in the `health_now` lane; returns how many files
    /// it queued. A file queued again while its task waits is one task.
    pub async fn queue_first_checks(
        &self,
        scheduler: &Arc<Scheduler>,
        now: i64,
    ) -> Result<usize, db::Error> {
        let ids = never_checked(&self.db, now, FIRST_CHECKS_PER_PASS).await?;
        if ids.is_empty() {
            return Ok(0);
        }
        let tasks: Vec<tasks::NewTask> = ids
            .iter()
            .map(|id| tasks::NewTask {
                payload: Some(serde_json::json!({ "file_id": id })),
                ..tasks::NewTask::new(KIND_CHECK, id)
            })
            .collect();
        let n = tasks.len();
        match scheduler.enqueue(Priority::Normal, tasks).await {
            Ok(()) => Ok(n),
            Err(e) => {
                tracing::warn!(error = %e, "usenet health: cannot queue the first checks");
                Ok(0)
            }
        }
    }

    /// Searches again with `research` after a `research` removal.
    pub fn with_research(mut self, research: Arc<dyn Research>) -> UsenetHealth {
        self.research = Some(research);
        self
    }

    /// The database.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Takes the playback misses, seeds, then checks due files one at a
    /// time until `budget` is spent or nothing is due. A stream that is open
    /// does not stop it. `progress` is told after each file.
    pub async fn tick(
        &self,
        budget: std::time::Duration,
        progress: &(dyn Fn(&TickResult) + Send + Sync),
    ) -> Result<TickResult, db::Error> {
        let started = Instant::now();
        let now = Timestamp::now().0;
        drain_misses(&self.db, &self.usenet, now).await?;
        self.seed(now).await?;
        let ids = due(&self.db, now, 1000).await?;
        let mut result = TickResult::default();
        for (i, id) in ids.iter().enumerate() {
            if started.elapsed() >= budget {
                result.left = ids.len() - i;
                break;
            }
            match self.check_if_due(id).await {
                Ok(h) => {
                    result.checked += 1;
                    match h.as_ref().map(|h| h.state.as_str()) {
                        Some(state::HEALTHY | state::REPAIRED) => result.healthy += 1,
                        Some(state::INCONCLUSIVE) => result.inconclusive += 1,
                        Some(state::SUSPECT | state::UNHEALTHY | state::REPAIRING) | None => {
                            result.missing += 1
                        }
                        Some(_) => {}
                    }
                }
                Err(CheckError::Db(e)) => return Err(e),
                Err(CheckError::NotFound | CheckError::Busy) => {}
            }
            progress(&result);
        }
        Ok(result)
    }

    /// Checks file `id` now, by hand: seeds it first when it has no row.
    /// Misses follow the same two-in-a-row rule as the job.
    pub async fn check_now(&self, id: &str) -> Result<Option<Health>, CheckError> {
        self.seed(Timestamp::now().0).await?;
        self.check(id).await
    }

    /// Claims file `id`, as a running check does.
    #[cfg(any(test, feature = "testing"))]
    pub fn hold_for_test(&self, id: &str) -> impl Drop {
        Checking::claim(&self.claims, id).unwrap_or_else(|_| panic!("{id} is held"))
    }

    /// Checks file `id` and records the result. Returns the new health;
    /// `None` when the file was removed.
    pub async fn check(&self, id: &str) -> Result<Option<Health>, CheckError> {
        self.check_with(id, true).await
    }

    /// [`check`](Self::check) for the automatic paths (the timed job and the
    /// first-check task). Once it holds the claim it checks only if the file
    /// is still due: another path may have checked it since this one chose it,
    /// and a second miss seconds after the first would skip the wait that
    /// keeps a not-yet-propagated article from being taken for a gone one.
    pub(crate) async fn check_if_due(&self, id: &str) -> Result<Option<Health>, CheckError> {
        let _claim = Checking::claim(&self.claims, id).map_err(|_| CheckError::Busy)?;
        let next = self
            .db
            .query("SELECT next_check_at FROM usenet_health WHERE file_id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .map(|r| r.get::<i64>("next_check_at"))
            .transpose()?;
        if next.is_some_and(|at| at > Timestamp::now().0) {
            return self.current(id).await;
        }
        self.check_claimed(id, true).await
    }

    /// [`check`](Self::check); a second miss may start a PAR2 repair when
    /// `allow_repair`.
    async fn check_with(&self, id: &str, allow_repair: bool) -> Result<Option<Health>, CheckError> {
        let _claim = Checking::claim(&self.claims, id).map_err(|_| CheckError::Busy)?;
        self.check_claimed(id, allow_repair).await
    }

    /// [`check_with`](Self::check_with) for a caller that holds the claim
    /// of file `id`.
    async fn check_claimed(
        &self,
        id: &str,
        allow_repair: bool,
    ) -> Result<Option<Health>, CheckError> {
        let target = self.target(id).await?.ok_or(CheckError::NotFound)?;
        // A queued repair checks again itself (`allow_repair` off).
        if allow_repair && self.repairs.pending(id) {
            return self.current(id).await;
        }
        let (ids, client) = match usenet_layout(&self.db, &self.usenet, id).await? {
            Some(Ok(file)) => (file.layout.segments(), file.client),
            None => {
                self.drop_row(id).await?;
                return Err(CheckError::NotFound);
            }
            Some(Err(e)) => {
                self.inconclusive(&target, &e).await?;
                return self.current(id).await;
            }
        };
        let serving = match self.provider(client.as_deref()).await {
            Ok(p) => p,
            Err(e) => {
                self.inconclusive(&target, &e).await?;
                return self.current(id).await;
            }
        };
        let (action, repair) = (serving.action, serving.repair);
        if let Some(job) = &target.job_id {
            self.usenet.load_patches(job);
        }
        let result = probe(&serving.runtime.client(), &ids, self.in_flight).await;
        let now = Timestamp::now().0;
        match result {
            Probe::Healthy => {
                let patched = ids.iter().any(|s| self.usenet.patched(s));
                self.db
                    .query(
                        "UPDATE usenet_health SET state = ?, misses = 0, missing_count = 0, \
                         last_error = NULL, last_check_at = ?, next_check_at = ?, updated_at = ? \
                         WHERE file_id = ?",
                    )
                    .bind(if patched {
                        state::REPAIRED
                    } else {
                        state::HEALTHY
                    })
                    .bind(now)
                    .bind(schedule(target.posted_at, now))
                    .bind(now)
                    .bind(id)
                    .execute(&self.db)
                    .await?;
            }
            Probe::Inconclusive(why) => self.inconclusive(&target, &why).await?,
            Probe::Missing(n) => {
                let misses = target.misses + 1;
                let was_unhealthy = target.state == state::UNHEALTHY;
                if misses >= 2
                    && !was_unhealthy
                    && allow_repair
                    && repair == Repair::On
                    && self.has_par2(&target).await?
                {
                    self.db
                        .query(
                            "UPDATE usenet_health SET state = ?, misses = ?, missing_count = ?, \
                             last_error = NULL, last_check_at = ?, next_check_at = ?, \
                             updated_at = ? WHERE file_id = ?",
                        )
                        .bind(state::REPAIRING)
                        .bind(misses)
                        .bind(n as i64)
                        .bind(now)
                        .bind(now + INCONCLUSIVE_RECHECK_MS)
                        .bind(now)
                        .bind(id)
                        .execute(&self.db)
                        .await?;
                    let health = self.clone();
                    let file = id.to_string();
                    self.repairs.spawn(id, move |cancel| async move {
                        if let Err(e) = health.run_repair(&file, n as i64, &cancel).await {
                            tracing::warn!(file = %file, error = %e, "usenet repair failed");
                        }
                    });
                    return self.current(id).await;
                }
                let (state, next) = if misses >= 2 {
                    (state::UNHEALTHY, schedule(target.posted_at, now))
                } else {
                    (state::SUSPECT, now + SUSPECT_RECHECK_MS)
                };
                self.db
                    .query(
                        "UPDATE usenet_health SET state = ?, misses = ?, missing_count = ?, \
                         last_error = NULL, last_check_at = ?, next_check_at = ?, updated_at = ? \
                         WHERE file_id = ?",
                    )
                    .bind(state)
                    .bind(misses)
                    .bind(n as i64)
                    .bind(now)
                    .bind(next)
                    .bind(now)
                    .bind(id)
                    .execute(&self.db)
                    .await?;
                // One event per failure: a file kept as unhealthy (`nothing`)
                // does not act again on later misses.
                if state == state::UNHEALTHY && !was_unhealthy {
                    self.act(&target, action, n as i64).await?;
                }
            }
        }
        self.current(id).await
    }

    /// Whether the file's release kept PAR2 volumes.
    async fn has_par2(&self, target: &Target) -> Result<bool, db::Error> {
        let Some(job) = &target.job_id else {
            return Ok(false);
        };
        Ok(self
            .db
            .query("SELECT 1 AS one FROM usenet_par2_volumes WHERE download_id = ? LIMIT 1")
            .bind(job.as_str())
            .fetch_optional(&self.db)
            .await?
            .is_some())
    }

    /// Repairs file `id` from PAR2 (one at a time, see `usenet_repair`),
    /// then checks it again. `missing` is the article count the check found.
    /// Boxed: it checks again, and a check spawns it.
    fn run_repair<'a>(
        &'a self,
        id: &'a str,
        missing: i64,
        cancel: &'a CancellationToken,
    ) -> futures_util::future::BoxFuture<'a, Result<(), CheckError>> {
        Box::pin(self.run_repair_inner(id, missing, cancel))
    }

    async fn run_repair_inner(
        &self,
        id: &str,
        missing: i64,
        cancel: &CancellationToken,
    ) -> Result<(), CheckError> {
        use super::usenet_repair::{self as repair, Outcome};
        let Some(target) = self.target(id).await? else {
            return Ok(());
        };
        let outcome = match self.repair_input(&target).await? {
            Ok((release, file, job, serving)) => {
                let action = serving.action;
                let o = repair::repair(
                    &self.usenet,
                    &serving.runtime,
                    &release,
                    &file.layout,
                    &file.name,
                    &job,
                    cancel,
                )
                .await;
                (o, action, job)
            }
            Err(why) => {
                self.repair_later(id, &why).await?;
                return Ok(());
            }
        };
        let now = Timestamp::now().0;
        match outcome {
            (Outcome::Cancelled, _, _) => {
                // Due at the next start; the repair starts over.
                self.db
                    .query("UPDATE usenet_health SET next_check_at = ?, updated_at = ? WHERE file_id = ?")
                    .bind(now)
                    .bind(now)
                    .bind(id)
                    .execute(&self.db)
                    .await?;
            }
            (Outcome::Retry(why), _, _) => self.repair_later(id, &why).await?,
            (Outcome::Unrepairable(why), action, _) => {
                tracing::info!(file = %id, reason = %why, "usenet repair: cannot repair");
                self.db
                    .query(
                        "UPDATE usenet_health SET state = ?, last_error = ?, next_check_at = ?, \
                         updated_at = ? WHERE file_id = ?",
                    )
                    .bind(state::UNHEALTHY)
                    .bind(why.as_str())
                    .bind(schedule(target.posted_at, now))
                    .bind(now)
                    .bind(id)
                    .execute(&self.db)
                    .await?;
                self.act(&target, action, missing).await?;
            }
            (Outcome::Repaired(patches), _, job) => {
                repair::save_patches(&self.db, &job, &patches).await?;
                // The check that queued the repair may still hold its claim.
                let health = match Checking::wait(&self.claims, id, CLAIM_WAIT).await {
                    Some(_claim) => self.check_claimed(id, false).await,
                    None => Err(CheckError::Busy),
                };
                let repaired = matches!(health, Ok(Some(ref h)) if h.state == state::REPAIRED);
                if repaired && !patches.is_empty() {
                    if let Some(facts) = history::file_facts(&self.db, id).await? {
                        let (title, grab) = self.release_of(&target).await?;
                        history::health_check_repaired(
                            &self.db,
                            &facts,
                            title.as_deref(),
                            grab.as_ref().map(|g| g.id.as_str()),
                            patches.len() as i64,
                        )
                        .await;
                    }
                }
                health?;
            }
        }
        Ok(())
    }

    /// What a repair of `target` needs, or why it cannot start now.
    async fn repair_input(
        &self,
        target: &Target,
    ) -> Result<
        Result<(engine_usenet::UsenetRelease, UsenetFile, String, Serving), String>,
        db::Error,
    > {
        let file = match usenet_layout(&self.db, &self.usenet, &target.file_id).await? {
            Some(Ok(found)) => found,
            None => return Ok(Err("not a Usenet file".into())),
            Some(Err(e)) => return Ok(Err(e)),
        };
        let Some(job) = target.job_id.clone() else {
            return Ok(Err("the file has no engine job".into()));
        };
        let Some(stored) = super::usenet_release::UsenetReleases::new(self.db.clone())
            .get(&job)
            .await?
        else {
            return Ok(Err("the release is not stored".into()));
        };
        let serving = match self.provider(file.client.as_deref()).await {
            Ok(p) => p,
            Err(e) => return Ok(Err(e)),
        };
        Ok(Ok((stored.release, file, job, serving)))
    }

    /// The repair could not run now: stays `repairing`, due again in 30
    /// minutes.
    async fn repair_later(&self, id: &str, why: &str) -> Result<(), db::Error> {
        let now = Timestamp::now().0;
        tracing::info!(file = %id, reason = %why, "usenet repair: trying again later");
        self.db
            .query(
                "UPDATE usenet_health SET last_error = ?, next_check_at = ?, updated_at = ? \
                 WHERE file_id = ?",
            )
            .bind(why)
            .bind(now + INCONCLUSIVE_RECHECK_MS)
            .bind(now)
            .bind(id)
            .execute(&self.db)
            .await
            .map(|_| ())
    }

    async fn current(&self, id: &str) -> Result<Option<Health>, CheckError> {
        let row = self
            .db
            .query(
                "SELECT state, last_check_at, next_check_at, missing_count \
                 FROM usenet_health WHERE file_id = ?",
            )
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        Ok(row.as_ref().map(health_of_row).transpose()?)
    }

    async fn drop_row(&self, id: &str) -> Result<(), db::Error> {
        self.db
            .query("DELETE FROM usenet_health WHERE file_id = ?")
            .bind(id)
            .execute(&self.db)
            .await
            .map(|_| ())
    }

    async fn inconclusive(&self, target: &Target, why: &str) -> Result<(), db::Error> {
        let now = Timestamp::now().0;
        self.db
            .query(
                "UPDATE usenet_health SET state = ?, last_error = ?, last_check_at = ?, \
                 next_check_at = ?, updated_at = ? WHERE file_id = ?",
            )
            .bind(state::INCONCLUSIVE)
            .bind(why)
            .bind(now)
            .bind(now + INCONCLUSIVE_RECHECK_MS)
            .bind(now)
            .bind(target.file_id.as_str())
            .execute(&self.db)
            .await
            .map(|_| ())
    }

    async fn target(&self, id: &str) -> Result<Option<Target>, db::Error> {
        let Some(row) = self
            .db
            .query(
                "SELECT h.file_id, h.job_id, h.posted_at, h.state, h.misses, v.rel_path, \
                 v.owner_kind, v.owner_id, v.release_title, v.added_at, l.root_path \
                 FROM usenet_health h JOIN video_files v ON v.id = h.file_id \
                 JOIN libraries l ON l.id = v.library_id \
                 WHERE h.file_id = ? AND v.removed_at IS NULL",
            )
            .bind(id)
            .fetch_optional(&self.db)
            .await?
        else {
            return Ok(None);
        };
        let posted: Option<i64> = row.get("posted_at")?;
        Ok(Some(Target {
            file_id: row.get("file_id")?,
            job_id: row.get("job_id")?,
            posted_at: match posted {
                Some(p) => p,
                None => row.get("added_at")?,
            },
            state: row.get("state")?,
            misses: row.get("misses")?,
            rel_path: row.get("rel_path")?,
            root_path: row.get("root_path")?,
            owner_kind: row.get("owner_kind")?,
            owner_id: row.get("owner_id")?,
            release_title: row.get("release_title")?,
        }))
    }

    /// The downloader that serves a file of client `client`
    /// ([`downloaders::for_stream`](crate::downloaders::for_stream)), with that
    /// client's unhealthy action and repair switch.
    async fn provider(&self, client: Option<&str>) -> Result<Serving, String> {
        let (runtime, stored) = crate::downloaders::for_stream(&self.db, &self.usenet, client)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Serving {
            runtime,
            action: stored.settings.on_unhealthy.unwrap_or_default(),
            repair: stored.settings.repair.unwrap_or_default(),
        })
    }

    /// The file failed twice: blocklist, remove and search per `action`,
    /// with one history event.
    async fn act(
        &self,
        target: &Target,
        action: OnUnhealthy,
        missing: i64,
    ) -> Result<(), db::Error> {
        let facts = history::file_facts(&self.db, &target.file_id).await?;
        let (title, grab) = self.release_of(target).await?;
        let mut removed = false;
        if action != OnUnhealthy::Nothing {
            if let Some(title) = &title {
                let blocked = super::blocklist::Blocklist::new(self.db.clone())
                    .add(
                        title,
                        grab.as_ref().and_then(|g| g.info_hash.as_deref()),
                        grab.as_ref().map_or(Protocol::Usenet, |g| g.protocol),
                        grab.as_ref().and_then(|g| g.indexer_id.as_deref()),
                        grab.as_ref().and_then(|g| g.info_url.as_deref()),
                        grab.as_ref().map(|g| g.id.as_str()),
                        REASON,
                        Timestamp::now(),
                    )
                    .await;
                if let Err(e) = blocked {
                    tracing::warn!(file = %target.file_id, error = %e, "usenet health: cannot blocklist the release");
                }
            }
            let result = delete_catalog_file(
                &self.catalog,
                self.invalidator.as_ref(),
                &target.root_path,
                &target.file_id,
                &target.rel_path,
            )
            .await;
            match result {
                Removed::Failed(e) => {
                    tracing::warn!(file = %target.file_id, error = %e, "usenet health: cannot remove the file");
                }
                Removed::Deleted | Removed::Missing => {
                    removed = true;
                    self.drop_row(&target.file_id).await?;
                    super::usenet_repair::drop_orphans(&self.db, Some(&self.usenet)).await?;
                }
            }
        }
        if let Some(facts) = &facts {
            history::health_check_failed(
                &self.db,
                facts,
                title.as_deref(),
                grab.as_ref().map(|g| g.id.as_str()),
                missing,
                action.key(),
                removed,
            )
            .await;
        }
        if action == OnUnhealthy::Research && removed {
            if let (Some(research), Some(owner)) = (&self.research, self.monitored(target).await?) {
                research.search(&owner).await;
            }
        }
        Ok(())
    }

    /// The release name and grab of a file: through the marker's job, else
    /// the name stored on the file.
    async fn release_of(
        &self,
        target: &Target,
    ) -> Result<(Option<String>, Option<super::grab::GrabRecord>), db::Error> {
        let mut title = None;
        let mut grab = None;
        if let Some(job) = &target.job_id {
            let row = self
                .db
                .query("SELECT grab_id, release_title FROM usenet_downloads WHERE download_id = ?")
                .bind(job.as_str())
                .fetch_optional(&self.db)
                .await?;
            if let Some(row) = row {
                title = Some(row.get::<String>("release_title")?);
                if let Some(id) = row.get::<Option<String>>("grab_id")? {
                    grab = super::grab::GrabStore::new(self.db.clone())
                        .get(&id)
                        .await?;
                }
            }
        }
        if let Some(g) = &grab {
            title = Some(g.release_title.clone());
        }
        Ok((title.or_else(|| target.release_title.clone()), grab))
    }

    /// The owner of a file when it is monitored (an episode: with its
    /// season and series).
    async fn monitored(&self, target: &Target) -> Result<Option<Owner>, db::Error> {
        monitored_owner(&self.db, &target.owner_kind, &target.owner_id).await
    }
}

/// The owner `owner_kind`/`owner_id` of a file when it is monitored (an
/// episode: with its season and series).
pub async fn monitored_owner(
    db: &Db,
    owner_kind: &str,
    id: &str,
) -> Result<Option<Owner>, db::Error> {
    let on = match owner_kind {
        moss_catalog::OWNER_MOVIE => db
            .query("SELECT monitored FROM movies WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?
            .map(|r| r.get::<bool>("monitored"))
            .transpose()?
            .unwrap_or(false)
            .then(|| Owner::Movie(id.to_string())),
        moss_catalog::OWNER_EPISODE => {
            let row = db
                .query(
                    "SELECT e.monitored AS e, s.monitored AS s, t.monitored AS t \
                     FROM episodes e JOIN seasons s ON s.id = e.season_id \
                     JOIN series t ON t.id = e.series_id WHERE e.id = ?",
                )
                .bind(id)
                .fetch_optional(db)
                .await?;
            match row {
                Some(r) if r.get::<bool>("e")? && r.get::<bool>("s")? && r.get::<bool>("t")? => {
                    Some(Owner::Episode(id.to_string()))
                }
                _ => None,
            }
        }
        _ => None,
    };
    Ok(on)
}

/// Adds the job's task kind to `scheduler`. Call it before the scheduler
/// runs.
pub fn register(scheduler: &Arc<Scheduler>, health: &Arc<UsenetHealth>) -> tasks::Result<()> {
    let db = health.db().clone();
    let health_for_check = Arc::clone(health);
    let health = Arc::clone(health);
    let kind = Kind {
        max_attempts: 1,
        no_progress: Duration(10 * MINUTE.0),
        ..Kind::new(KIND, move |_task, rt| {
            let health = Arc::clone(&health);
            Box::pin(async move {
                let report = {
                    let rt = rt.clone();
                    move |r: &TickResult| rt.report(tasks::to_raw(r))
                };
                let result = health
                    .tick(BUDGET, &report)
                    .await
                    .map_err(|e| TaskFailure::plain(format!("usenet health: {e}")))?;
                rt.report(tasks::to_raw(&result));
                rt.set_result(|_| tasks::to_raw(&result)).await;
                // A run that found every file it checked healthy leaves no
                // history ([`Scheduler::start_timed`]).
                if result.missing + result.inconclusive > 0 {
                    rt.log(
                        tasks::Level::Info,
                        "found files that are not healthy",
                        vec![
                            ("missing", serde_json::json!(result.missing)),
                            ("inconclusive", serde_json::json!(result.inconclusive)),
                        ],
                    );
                }
                Ok(())
            })
        })
    };
    register_check(scheduler, &health_for_check)?;
    scheduler.register(kind.with_work_check(move |_| {
        let db = db.clone();
        Box::pin(async move {
            due(&db, Timestamp::now().0, 1)
                .await
                .map(|due| !due.is_empty())
                .map_err(|e| format!("usenet health: cannot read due files: {e}"))
        })
    }))
}

/// Adds [`KIND_CHECK`]: the first check of one file, in the `health_now`
/// lane. A file that is gone or is being checked already ends the task
/// without a result.
fn register_check(scheduler: &Arc<Scheduler>, health: &Arc<UsenetHealth>) -> tasks::Result<()> {
    let health = Arc::clone(health);
    scheduler.register(Kind {
        max_attempts: 1,
        lanes: vec![tasks::LANE_HEALTH_NOW.to_string()],
        ..Kind::new(KIND_CHECK, move |task, rt| {
            let health = Arc::clone(&health);
            Box::pin(async move {
                let id = task
                    .payload
                    .as_ref()
                    .and_then(|p| p.get("file_id"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .ok_or_else(|| TaskFailure::plain("usenet health: the task has no file"))?;
                match health.check_if_due(&id).await {
                    Ok(Some(h)) => {
                        rt.set_result(|_| tasks::to_raw(&h.state)).await;
                        if h.state != state::HEALTHY {
                            rt.log(
                                tasks::Level::Info,
                                "the first check found a file that is not healthy",
                                vec![
                                    ("file", serde_json::json!(id)),
                                    ("state", serde_json::json!(h.state)),
                                ],
                            );
                        }
                        Ok(())
                    }
                    Ok(None) | Err(CheckError::NotFound | CheckError::Busy) => Ok(()),
                    Err(CheckError::Db(e)) => {
                        Err(TaskFailure::plain(format!("usenet health: {e}")))
                    }
                }
            })
        })
    })
}

/// The job: one check task.
const JOB_RUN: moss_jobs::schedules::OneTaskJob = moss_jobs::schedules::OneTaskJob {
    job: JOB,
    key: JOB,
    task: KIND,
    level: Priority::Background,
};

/// What a timer's start did.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    /// A job started. It still leaves no history when every file it
    /// checked was healthy.
    Started,
    /// The last job still runs.
    Running,
    /// No file is due: no job was created.
    Idle,
}

/// The timer's start of the job, unless one is active.
pub async fn start(scheduler: &Arc<Scheduler>) -> tasks::Result<Start> {
    if scheduler.store().active_job(JOB, JOB).await?.is_some() {
        return Ok(Start::Running);
    }
    Ok(match JOB_RUN.start_timed(scheduler).await? {
        Some(_) => Start::Started,
        None => Start::Idle,
    })
}

/// One timed pass after seeding: starts the job when a file is due. "Last
/// run" on the Schedules page means the last pass that checked for work,
/// whether or not it found any (as for every timer); a pass left out
/// because the last job still runs is not one.
pub(crate) async fn pass(scheduler: &Arc<Scheduler>, schedules: &moss_jobs::schedules::Registry) {
    match start(scheduler).await {
        Ok(Start::Started | Start::Idle) => schedules.ran(SCHEDULE_ID),
        Ok(Start::Running) => tracing::debug!("usenet health: the last job still runs"),
        Err(e) => tracing::warn!(error = %e, "usenet health: cannot start the job"),
    }
}

/// Seeds the health rows, then queues the first check of every file that was
/// never checked.
async fn seed_and_queue(health: &UsenetHealth, scheduler: &Arc<Scheduler>) {
    let now = Timestamp::now().0;
    if let Err(e) = health.seed(now).await {
        tracing::warn!(error = %e, "usenet health: cannot seed");
        return;
    }
    if let Err(e) = health.queue_first_checks(scheduler, now).await {
        tracing::warn!(error = %e, "usenet health: cannot read the files to check");
    }
}

/// The timer: seeds at start and when `wake` fires (after a scan; the new
/// files get their first check queued); every
/// [`EVERY`] takes the playback misses, seeds, and starts the job when a
/// file is due. Runs on `background` until it is cancelled.
pub fn start_timer(
    scheduler: Arc<Scheduler>,
    schedules: Arc<moss_jobs::schedules::Registry>,
    health: Arc<UsenetHealth>,
    wake: Arc<Notify>,
    background: &moss_platform::background::Background,
) -> tokio::task::JoinHandle<()> {
    let cancel = background.token();
    schedules.register(
        SCHEDULE_ID,
        "Usenet Health Check",
        &moss_platform::schedule::Schedule::Every(EVERY),
        true,
    );
    schedules.set_runner(SCHEDULE_ID, JOB_RUN.runner(Arc::clone(&scheduler)));
    background.spawn("usenet.health", async move {
        seed_and_queue(&health, &scheduler).await;
        let mut next = Timestamp::now().add(EVERY);
        loop {
            schedules.planned(SCHEDULE_ID, next);
            let wait = Duration((next.0 - Timestamp::now().0).max(0) * 1_000_000);
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = wake.notified() => {
                    seed_and_queue(&health, &scheduler).await;
                    continue;
                }
                _ = tokio::time::sleep(wait.std()) => {}
            }
            next = Timestamp::now().add(EVERY);
            let now = Timestamp::now().0;
            let seeded = async {
                drain_misses(health.db(), &health.usenet, now).await?;
                health.seed(now).await
            }
            .await;
            if let Err(e) = seeded {
                tracing::warn!(error = %e, "usenet health: cannot seed");
                continue;
            }
            pass(&scheduler, &schedules).await;
        }
    })
}

#[cfg(test)]
impl UsenetHealth {
    /// The repair queue.
    pub(crate) fn repairs(&self) -> &Arc<super::usenet_repair::Repairs> {
        &self.repairs
    }

    /// Sets the requests in flight per check (tests).
    pub(crate) fn with_in_flight(mut self, n: usize) -> UsenetHealth {
        self.in_flight = n;
        self
    }
}
