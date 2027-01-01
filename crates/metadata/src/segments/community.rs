//! Community sources (design 5.5, step S5): the IntroDB export, TheIntroDB
//! lookups and AniSkip lookups, each with its own setting. The IntroDB
//! export is on by default (one download, nothing about the library is
//! sent); the two lookups send ids and are off by default. With all three
//! off nothing here runs and no request leaves the server.
//!
//! - **IntroDB**: the daily export (`segments.csv.gz`, ODbL), checked against
//!   the sha256 in `manifest.json`. Imported only when the manifest changed,
//!   at most once a day. Its API is never looped (its terms forbid crawling).
//!   The ODbL attribution shows in `GET /api/v1/server` while it is on.
//! - **TheIntroDB**: one request per episode or movie, by TMDB id, with the
//!   file's probed duration (`duration_ms`, `details=true`), so the service
//!   answers with the release group that fits.
//! - **AniSkip**: one request per episode, by MyAnimeList id. moss stores no
//!   MAL ids yet (no provider fills them), so no lookup runs until one does;
//!   the client and checks are ready.
//!
//! Lookups ask for files in scope ([`super::scope`]) that were never asked
//! about, again after [`NONE_MAX_AGE_MS`] when the service had nothing, and
//! after [`FOUND_MAX_AGE_MS`] when it had data, or when the file changed.
//! Each service has a token bucket under its published limit. A 429 empties
//! the bucket for the `Retry-After` time and fails the task as unavailable,
//! which pauses the lane and requeues the task without using an attempt.
//!
//! Every answer lands in `segment_sources` under the service's source; the
//! resolver puts community data below detection and drops it when it fails
//! the file check ([`super::check`]: duration, PAL speed-up, credits gap).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use serde::{Deserialize, Serialize};

use super::introdb;
use super::scope::{self, Scope};
use super::store;
use super::{content_key, Candidate, Kind, Source};
use moss_jobs::tasks::{
    self, JobSpec, Kind as TaskKind, NewTask, Priority, Runtime, Scheduler, Task, TaskFailure,
};
use moss_platform::db::Db;
use moss_platform::timestamp::Timestamp;

/// The community job; one at a time, key [`JOB_KEY`].
pub const JOB_KIND: &str = "segments.community";
/// The key of the community job.
pub const JOB_KEY: &str = "community";
/// Downloads and imports the IntroDB export.
pub const KIND_SYNC: &str = "segments.introdb_sync";
/// Asks one service about one file.
pub const KIND_LOOKUP: &str = "segments.lookup";
/// The lane of community requests: a 429 pauses it, not other work.
pub const LANE: &str = tasks::LANE_SEGMENTS_COMMUNITY;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// A file a service had data for is asked again after this.
pub const FOUND_MAX_AGE_MS: i64 = 30 * DAY_MS;
/// A file a service had nothing for is asked again after this.
pub const NONE_MAX_AGE_MS: i64 = 7 * DAY_MS;
/// The IntroDB export is fetched at most this often.
pub const SYNC_EVERY_MS: i64 = DAY_MS;
/// How often the pass looks for files to ask about.
pub const PASS_EVERY: StdDuration = StdDuration::from_secs(60 * 60);
/// The Schedules page id of the passes.
pub const SCHEDULE_ID: &str = "segments.community";
/// Confidence of a community candidate (below detection's agreement).
const CONFIDENCE: f64 = 0.6;
/// How long a request may take.
const REQUEST_TIMEOUT: StdDuration = StdDuration::from_secs(60);
/// The wait after a 429 that names none.
const DEFAULT_RETRY: StdDuration = StdDuration::from_secs(30);

/// Which community sources are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub introdb: bool,
    pub theintrodb: bool,
    pub aniskip: bool,
}

impl Sources {
    /// Whether any source is on.
    pub fn any(&self) -> bool {
        self.introdb || self.theintrodb || self.aniskip
    }

    /// The sources asked per file.
    pub fn lookups(&self) -> Vec<Source> {
        let mut out = Vec::new();
        if self.theintrodb {
            out.push(Source::Theintrodb);
        }
        if self.aniskip {
            out.push(Source::Aniskip);
        }
        out
    }

    /// The attribution lines the server must show (ODbL for IntroDB).
    pub fn attributions(&self) -> Vec<String> {
        if self.introdb {
            vec![introdb::ATTRIBUTION.to_string()]
        } else {
            Vec::new()
        }
    }
}

/// Where each service lives (tests point these at a stub).
#[derive(Clone, Debug, PartialEq)]
pub struct Endpoints {
    /// The folder of the IntroDB export (`manifest.json`, `segments.csv.gz`).
    pub introdb_data: String,
    pub theintrodb: String,
    pub aniskip: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            introdb_data: "https://data.introdb.app/latest".to_string(),
            theintrodb: "https://api.theintrodb.org".to_string(),
            aniskip: "https://api.aniskip.com".to_string(),
        }
    }
}

/// A token bucket: `capacity` requests at once, refilled evenly over `per`.
#[derive(Debug)]
pub struct Bucket {
    capacity: f64,
    per_ms: f64,
    state: tokio::sync::Mutex<BucketState>,
}

#[derive(Debug)]
struct BucketState {
    tokens: f64,
    at: tokio::time::Instant,
    hold_until: Option<tokio::time::Instant>,
}

impl Bucket {
    /// A full bucket of `n` requests per `per`.
    pub fn new(n: u32, per: StdDuration) -> Bucket {
        let n = f64::from(n.max(1));
        Bucket {
            capacity: n,
            per_ms: n / (per.as_millis().max(1) as f64),
            state: tokio::sync::Mutex::new(BucketState {
                tokens: n,
                at: tokio::time::Instant::now(),
                hold_until: None,
            }),
        }
    }

    /// Waits for a token and takes it.
    pub async fn take(&self) {
        loop {
            let wait = {
                let mut s = self.state.lock().await;
                let now = tokio::time::Instant::now();
                let gained = now.duration_since(s.at).as_millis() as f64 * self.per_ms;
                s.tokens = (s.tokens + gained).min(self.capacity);
                s.at = now;
                match s.hold_until {
                    Some(until) if until > now => until - now,
                    _ if s.tokens >= 1.0 => {
                        s.tokens -= 1.0;
                        return;
                    }
                    _ => StdDuration::from_millis(((1.0 - s.tokens) / self.per_ms).ceil() as u64),
                }
            };
            tokio::time::sleep(wait.max(StdDuration::from_millis(1))).await;
        }
    }

    /// Empties the bucket and gives no token for `d` (after a 429).
    pub async fn hold(&self, d: StdDuration) {
        let mut s = self.state.lock().await;
        let until = tokio::time::Instant::now() + d;
        s.tokens = 0.0;
        s.hold_until = Some(s.hold_until.map_or(until, |u| u.max(until)));
    }
}

/// Why a request gave no answer.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum LookupError {
    /// The service said 429; the bucket holds for the wait.
    #[error("rate limited, retry after {0:?}")]
    RateLimited(StdDuration),
    #[error("{0}")]
    Failed(String),
}

/// What a lookup asks about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub file_id: String,
    pub content_key: String,
    pub duration_ms: i64,
    pub library_id: String,
    /// The series (episodes) or the movie.
    pub owner_id: String,
    pub added_at: i64,
    /// The series' TMDB id (episodes) or the movie's.
    pub tmdb: Option<String>,
    /// The season's MyAnimeList id (or the series' one for season 1).
    pub mal: Option<String>,
    /// Season and episode numbers; `None` for a movie.
    pub season: Option<i64>,
    pub episode: Option<i64>,
}

impl Target {
    /// Whether `source` can be asked about this file.
    pub fn askable(&self, source: Source) -> bool {
        match source {
            Source::Theintrodb => self.tmdb.is_some(),
            Source::Aniskip => self.mal.is_some() && self.episode.is_some(),
            _ => false,
        }
    }
}

/// The last answer a service gave for a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    pub content_key: String,
    pub fetched_at: i64,
    pub found: bool,
}

/// Whether `source` should be asked about `t` now.
pub fn due(source: Source, t: &Target, last: Option<&Lookup>, now: i64) -> bool {
    if !t.askable(source) {
        return false;
    }
    match last {
        None => true,
        Some(l) if l.content_key != t.content_key => true,
        Some(l) => {
            let age = if l.found {
                FOUND_MAX_AGE_MS
            } else {
                NONE_MAX_AGE_MS
            };
            now - l.fetched_at >= age
        }
    }
}

/// The lookups to run now: every file in scope that a turned-on source is
/// due for, as `(file id, source)`.
pub fn plan(
    sources: &Sources,
    targets: &[Target],
    lookups: &HashMap<(String, Source), Lookup>,
    scope: &Scope,
    now: i64,
) -> Vec<(String, Source)> {
    let mut out = Vec::new();
    for t in targets {
        if !scope.wants(&t.library_id, &t.owner_id, t.added_at) {
            continue;
        }
        for source in sources.lookups() {
            let last = lookups.get(&(t.file_id.clone(), source));
            if due(source, t, last, now) {
                out.push((t.file_id.clone(), source));
            }
        }
    }
    out
}

/// The HTTP side: one client and one bucket per service.
#[derive(Debug)]
pub struct Client {
    http: reqwest::Client,
    ends: Endpoints,
    introdb: Bucket,
    theintrodb: Bucket,
    aniskip: Bucket,
}

impl Client {
    /// A client for `ends`. Buckets stay well under each service's limit:
    /// TheIntroDB allows 30 per 10 s, AniSkip 120 per window.
    pub fn new(ends: Endpoints) -> Client {
        Client {
            http: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .user_agent(crate::tmdb::USER_AGENT)
                .build()
                .unwrap_or_default(),
            ends,
            introdb: Bucket::new(1, StdDuration::from_secs(1)),
            theintrodb: Bucket::new(20, StdDuration::from_secs(10)),
            aniskip: Bucket::new(60, StdDuration::from_secs(60)),
        }
    }

    /// GETs `url` under `bucket`. `Ok(None)` for 404 (the service knows
    /// nothing about it).
    async fn get(
        &self,
        bucket: &Bucket,
        url: &str,
        query: &[(&str, String)],
    ) -> Result<Option<Vec<u8>>, LookupError> {
        bucket.take().await;
        let resp = self
            .http
            .get(url)
            .query(query)
            .send()
            .await
            .map_err(|e| LookupError::Failed(format!("{url}: {e}")))?;
        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let wait = retry_after(resp.headers()).unwrap_or(DEFAULT_RETRY);
            bucket.hold(wait).await;
            return Err(LookupError::RateLimited(wait));
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(LookupError::Failed(format!("{url}: HTTP {status}")));
        }
        resp.bytes()
            .await
            .map(|b| Some(b.to_vec()))
            .map_err(|e| LookupError::Failed(format!("{url}: {e}")))
    }

    /// Asks TheIntroDB about a target with a TMDB id.
    pub async fn theintrodb(&self, t: &Target) -> Result<Vec<Candidate>, LookupError> {
        let Some(tmdb) = &t.tmdb else {
            return Ok(Vec::new());
        };
        let mut query = vec![("tmdb_id", tmdb.clone())];
        if let (Some(s), Some(e)) = (t.season, t.episode) {
            query.push(("season", s.to_string()));
            query.push(("episode", e.to_string()));
        }
        query.push(("duration_ms", t.duration_ms.to_string()));
        query.push(("details", "true".to_string()));
        let url = format!("{}/v4/media", self.ends.theintrodb);
        match self.get(&self.theintrodb, &url, &query).await? {
            None => Ok(Vec::new()),
            Some(body) => parse_theintrodb(&body),
        }
    }

    /// Asks AniSkip about a target with a MAL id and an episode number.
    pub async fn aniskip(&self, t: &Target) -> Result<Vec<Candidate>, LookupError> {
        let (Some(mal), Some(ep)) = (&t.mal, t.episode) else {
            return Ok(Vec::new());
        };
        let url = format!("{}/v2/skip-times/{mal}/{ep}", self.ends.aniskip);
        let query = [
            ("types", "op".to_string()),
            ("types", "ed".to_string()),
            ("types", "recap".to_string()),
            ("episodeLength", "0".to_string()),
        ];
        match self.get(&self.aniskip, &url, &query).await? {
            None => Ok(Vec::new()),
            Some(body) => parse_aniskip(&body),
        }
    }

    /// The IntroDB manifest text.
    pub async fn introdb_manifest(&self) -> Result<String, LookupError> {
        let url = format!("{}/manifest.json", self.ends.introdb_data);
        let body = self
            .get(&self.introdb, &url, &[])
            .await?
            .ok_or_else(|| LookupError::Failed(format!("{url}: not found")))?;
        String::from_utf8(body).map_err(|e| LookupError::Failed(format!("{url}: {e}")))
    }

    /// The IntroDB export, gzipped.
    pub async fn introdb_export(&self) -> Result<Vec<u8>, LookupError> {
        let url = format!("{}/{EXPORT_NAME}", self.ends.introdb_data);
        self.get(&self.introdb, &url, &[])
            .await?
            .ok_or_else(|| LookupError::Failed(format!("{url}: not found")))
    }
}

/// The export file the sync imports.
pub const EXPORT_NAME: &str = "segments.csv.gz";

/// The wait a 429 names: `Retry-After` in seconds, else
/// `X-RateLimit-Reset` in seconds (both services send small numbers).
fn retry_after(h: &reqwest::header::HeaderMap) -> Option<StdDuration> {
    ["retry-after", "x-ratelimit-reset"]
        .iter()
        .find_map(|name| {
            let v = h.get(*name)?.to_str().ok()?.trim().parse::<f64>().ok()?;
            (0.0..3600.0)
                .contains(&v)
                .then(|| StdDuration::from_millis((v * 1000.0) as u64))
        })
}

/// The sha256 the manifest lists for the export, the sync's change marker.
pub fn manifest_sha(manifest: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(manifest).ok()?;
    v.get("files")?
        .as_array()?
        .iter()
        .find(|f| f.get("name").and_then(|n| n.as_str()) == Some(EXPORT_NAME))?
        .get("sha256")?
        .as_str()
        .map(str::to_string)
}

/// Parses a TheIntroDB `/v4/media` answer. Each segment field holds a list
/// (or one object) of `{start_ms, end_ms}`; `end_ms` null = to the end. The
/// release duration the answer fits (`group_duration_ms`, else
/// `duration_ms`) goes into the candidates for the file check.
pub fn parse_theintrodb(body: &[u8]) -> Result<Vec<Candidate>, LookupError> {
    let v: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| LookupError::Failed(format!("theintrodb: {e}")))?;
    let reference = ["group_duration_ms", "duration_ms"]
        .iter()
        .find_map(|k| v.get(*k).and_then(serde_json::Value::as_i64))
        .filter(|d| *d > 0);
    let fields = [
        ("intro", Kind::Intro),
        ("recap", Kind::Recap),
        ("credits", Kind::Credits),
        ("post_credits", Kind::PostCredits),
        ("preview", Kind::Preview),
    ];
    let mut out = Vec::new();
    for (field, kind) in fields {
        let spans = match v.get(field) {
            Some(serde_json::Value::Array(a)) => a.clone(),
            Some(o @ serde_json::Value::Object(_)) => vec![o.clone()],
            _ => continue,
        };
        for s in spans {
            let Some(start) = s.get("start_ms").and_then(serde_json::Value::as_i64) else {
                continue;
            };
            let end = s.get("end_ms").and_then(serde_json::Value::as_i64);
            let mut c = Candidate::new(Source::Theintrodb, kind, start, end, CONFIDENCE);
            c.ref_duration_ms = reference;
            c.detail = reference.map(|d| serde_json::json!({ "group_duration_ms": d }).to_string());
            out.push(c);
        }
    }
    mark_final(&mut out);
    Ok(out)
}

/// Parses an AniSkip `/v2/skip-times` answer: `op` is the intro, `ed` the
/// credits, `recap` the recap, in seconds, with the submitting release's
/// `episodeLength` for the file check.
pub fn parse_aniskip(body: &[u8]) -> Result<Vec<Candidate>, LookupError> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| LookupError::Failed(format!("aniskip: {e}")))?;
    if v.get("found").and_then(serde_json::Value::as_bool) != Some(true) {
        return Ok(Vec::new());
    }
    let ms = |x: Option<&serde_json::Value>| {
        x.and_then(serde_json::Value::as_f64)
            .map(|s| (s * 1000.0).round() as i64)
    };
    let mut out = Vec::new();
    for r in v
        .get("results")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let kind = match r.get("skipType").and_then(serde_json::Value::as_str) {
            Some("op") => Kind::Intro,
            Some("ed") => Kind::Credits,
            Some("recap") => Kind::Recap,
            _ => continue,
        };
        let interval = r.get("interval");
        let Some(start) = ms(interval.and_then(|i| i.get("startTime"))) else {
            continue;
        };
        let end = ms(interval.and_then(|i| i.get("endTime")));
        let mut c = Candidate::new(Source::Aniskip, kind, start, end, CONFIDENCE);
        c.ref_duration_ms = ms(r.get("episodeLength")).filter(|d| *d > 0);
        out.push(c);
    }
    mark_final(&mut out);
    Ok(out)
}

/// Marks the last credits candidate final (autoplay waits for it).
fn mark_final(cands: &mut [Candidate]) {
    if let Some(last) = cands
        .iter_mut()
        .filter(|c| c.kind == Kind::Credits)
        .max_by_key(|c| c.start_ms)
    {
        last.is_final = true;
    }
}

// --- storage --------------------------------------------------------------

type DbResult<T> = std::result::Result<T, moss_platform::db::Error>;

const TARGET_EPISODES: &str = "SELECT vf.id AS file_id, vf.size, vf.duration_ms, vf.library_id, \
     e.series_id AS owner_id, vf.added_at, s.number AS season, e.number AS episode, \
     t.external_id AS tmdb, COALESCE(sm.external_id, \
        CASE WHEN s.number = 1 THEN m.external_id END) AS mal \
     FROM video_files vf \
     JOIN episodes e ON e.id = vf.owner_id \
     JOIN seasons s ON s.id = e.season_id \
     LEFT JOIN external_ids t ON t.owner_kind = 'series' AND t.owner_id = e.series_id \
        AND t.provider = 'tmdb' \
     LEFT JOIN external_ids m ON m.owner_kind = 'series' AND m.owner_id = e.series_id \
        AND m.provider = 'mal' \
     LEFT JOIN external_ids sm ON sm.owner_kind = 'season' AND sm.owner_id = s.id \
        AND sm.provider = 'mal' \
     WHERE vf.owner_kind = 'episode' AND vf.removed_at IS NULL \
       AND vf.duration_ms IS NOT NULL AND vf.duration_ms > 0 AND s.number > 0";

const TARGET_MOVIES: &str = "SELECT vf.id AS file_id, vf.size, vf.duration_ms, vf.library_id, \
     vf.owner_id, vf.added_at, t.external_id AS tmdb \
     FROM video_files vf \
     LEFT JOIN external_ids t ON t.owner_kind = 'movie' AND t.owner_id = vf.owner_id \
        AND t.provider = 'tmdb' \
     WHERE vf.owner_kind = 'movie' AND vf.removed_at IS NULL \
       AND vf.duration_ms IS NOT NULL AND vf.duration_ms > 0";

/// Every episode (not specials) and movie file a lookup could ask about, or
/// only `file_id`.
pub async fn targets(db: &Db, file_id: Option<&str>) -> DbResult<Vec<Target>> {
    let filter = if file_id.is_some() {
        " AND vf.id = ?"
    } else {
        ""
    };
    let mut out = Vec::new();
    for (sql, episodes) in [(TARGET_EPISODES, true), (TARGET_MOVIES, false)] {
        let sql = format!("{sql}{filter} ORDER BY vf.id");
        let mut q = db.query(&sql);
        if let Some(id) = file_id {
            q = q.bind(id);
        }
        for r in q.fetch_all(db).await? {
            let size: i64 = r.get("size")?;
            let duration_ms: i64 = r.get("duration_ms")?;
            out.push(Target {
                file_id: r.get("file_id")?,
                content_key: content_key(size, duration_ms),
                duration_ms,
                library_id: r.get("library_id")?,
                owner_id: r.get("owner_id")?,
                added_at: r.get("added_at")?,
                tmdb: r.get("tmdb")?,
                mal: if episodes { r.get("mal")? } else { None },
                season: if episodes {
                    Some(r.get("season")?)
                } else {
                    None
                },
                episode: if episodes {
                    Some(r.get("episode")?)
                } else {
                    None
                },
            });
        }
    }
    Ok(out)
}

/// Every stored lookup, by file and source.
pub async fn lookups(db: &Db) -> DbResult<HashMap<(String, Source), Lookup>> {
    let rows = db
        .query("SELECT file_id, source, content_key, fetched_at, found FROM segment_lookups")
        .fetch_all(db)
        .await?;
    let mut out = HashMap::new();
    for r in rows {
        let source: String = r.get("source")?;
        let Some(source) = Source::parse(&source) else {
            continue;
        };
        let found: i64 = r.get("found")?;
        out.insert(
            (r.get("file_id")?, source),
            Lookup {
                content_key: r.get("content_key")?,
                fetched_at: r.get("fetched_at")?,
                found: found != 0,
            },
        );
    }
    Ok(out)
}

/// Records an answer.
pub async fn set_lookup(
    db: &Db,
    file_id: &str,
    source: Source,
    content_key: &str,
    found: bool,
    now: i64,
) -> DbResult<()> {
    db.query(
        "INSERT INTO segment_lookups (file_id, source, content_key, fetched_at, found) \
         VALUES (?, ?, ?, ?, ?) ON CONFLICT (file_id, source) DO UPDATE SET \
         content_key = excluded.content_key, fetched_at = excluded.fetched_at, \
         found = excluded.found",
    )
    .bind(file_id)
    .bind(source.as_str())
    .bind(content_key)
    .bind(now)
    .bind(i64::from(found))
    .execute(db)
    .await?;
    Ok(())
}

/// The last sync of `source`: when, and the marker of what was imported.
pub async fn sync_state(db: &Db, source: Source) -> DbResult<Option<(i64, String)>> {
    let row = db
        .query("SELECT synced_at, marker FROM segment_syncs WHERE source = ?")
        .bind(source.as_str())
        .fetch_optional(db)
        .await?;
    match row {
        Some(r) => Ok(Some((r.get("synced_at")?, r.get("marker")?))),
        None => Ok(None),
    }
}

/// Records a sync.
pub async fn set_sync_state(db: &Db, source: Source, marker: &str, now: i64) -> DbResult<()> {
    db.query(
        "INSERT INTO segment_syncs (source, synced_at, marker) VALUES (?, ?, ?) \
         ON CONFLICT (source) DO UPDATE SET synced_at = excluded.synced_at, \
         marker = excluded.marker",
    )
    .bind(source.as_str())
    .bind(now)
    .bind(marker)
    .execute(db)
    .await?;
    Ok(())
}

/// Checks the export `gz` against `manifest`, writes its candidates for
/// every matching file, resolves and records the sync. Returns the rows read
/// and the files matched.
pub async fn import_introdb_export(
    db: &Db,
    manifest: &str,
    gz: &[u8],
    now: i64,
) -> Result<(usize, usize), String> {
    let marker = manifest_sha(manifest).ok_or("segments: introdb manifest lists no export")?;
    introdb::verify_sha256(gz, manifest, EXPORT_NAME).map_err(|e| e.to_string())?;
    let rows = introdb::parse_gz(gz).map_err(|e| e.to_string())?;
    let n = rows.len();
    let err = |e: moss_platform::db::Error| format!("segments: introdb import: {e}");
    let files = store::import_introdb(db, &introdb::Index::new(rows))
        .await
        .map_err(err)?;
    store::resolve_all(db).await.map_err(err)?;
    set_sync_state(db, Source::Introdb, &marker, now)
        .await
        .map_err(err)?;
    Ok((n, files))
}

// --- tasks ----------------------------------------------------------------

/// The payload of a [`KIND_LOOKUP`] task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookupPayload {
    pub file_id: String,
    pub source: String,
}

/// The community tasks.
pub struct Community {
    db: Db,
    sched: Arc<Scheduler>,
    client: Client,
    sources: Sources,
}

/// The timer of the community passes: at once, then [`PASS_EVERY`] after
/// each pass ends.
pub(crate) fn timer() -> moss_jobs::timer::Timer {
    use moss_jobs::timer::{First, Timer, When};
    Timer::new(SCHEDULE_ID, When::Every(PASS_EVERY)).first(First::Now)
}

/// Adds the community kinds to `scheduler`. Call it only when a source is
/// on, before the scheduler runs.
pub fn register(
    scheduler: &Arc<Scheduler>,
    db: Db,
    sources: Sources,
    ends: Endpoints,
) -> tasks::Result<Arc<Community>> {
    let c = Arc::new(Community {
        db,
        sched: Arc::clone(scheduler),
        client: Client::new(ends),
        sources,
    });
    let me = Arc::clone(&c);
    scheduler.register(TaskKind {
        lanes: vec![LANE.to_string()],
        max_attempts: 3,
        ..TaskKind::new(KIND_SYNC, move |task, rt| {
            let me = Arc::clone(&me);
            Box::pin(async move { me.run_sync(task, rt).await })
        })
    })?;
    let me = Arc::clone(&c);
    scheduler.register(TaskKind {
        lanes: vec![LANE.to_string()],
        max_attempts: 3,
        ..TaskKind::new(KIND_LOOKUP, move |task, rt| {
            let me = Arc::clone(&me);
            Box::pin(async move { me.run_lookup(task, rt).await })
        })
    })?;
    Ok(c)
}

fn steer(e: LookupError) -> TaskFailure {
    match e {
        LookupError::RateLimited(_) => TaskFailure::unavailable(format!("segments: {e}")),
        LookupError::Failed(m) => TaskFailure::plain(format!("segments: {m}")),
    }
}

fn db_failure(e: moss_platform::db::Error) -> TaskFailure {
    TaskFailure::plain(format!("segments: community: {e}"))
}

impl Community {
    /// The tasks a pass at `now` would start.
    pub async fn pass_tasks(&self, now: i64) -> Result<Vec<NewTask>, String> {
        let err = |e: moss_platform::db::Error| format!("segments: community: {e}");
        let mut out = Vec::new();
        if self.sources.introdb {
            let last = sync_state(&self.db, Source::Introdb).await.map_err(err)?;
            if last.is_none_or(|(at, _)| now - at >= SYNC_EVERY_MS) {
                out.push(NewTask::new(KIND_SYNC, Source::Introdb.as_str()));
            }
        }
        if !self.sources.lookups().is_empty() {
            let targets = targets(&self.db, None).await.map_err(err)?;
            let done = lookups(&self.db).await.map_err(err)?;
            let scope = scope::load(&self.db).await.map_err(err)?;
            for (file_id, source) in plan(&self.sources, &targets, &done, &scope, now) {
                let payload = LookupPayload {
                    file_id: file_id.clone(),
                    source: source.as_str().to_string(),
                };
                out.push(NewTask {
                    payload: serde_json::to_value(&payload).ok(),
                    ..NewTask::new(KIND_LOOKUP, &format!("{}:{file_id}", source.as_str()))
                });
            }
        }
        Ok(out)
    }

    /// Starts (or joins) the community job with what is due. Returns how
    /// many tasks it asked for, and the job when there were any.
    pub async fn pass(&self, now: i64) -> Result<(usize, Option<tasks::Job>), String> {
        let (n, started) = self.pass_as(now, Priority::Background, "").await?;
        Ok((n, started.map(|(job, _)| job)))
    }

    /// [`Community::pass`] at `priority` for `created_by`, with whether the
    /// job was already active and raised.
    pub async fn pass_as(
        &self,
        now: i64,
        priority: Priority,
        created_by: &str,
    ) -> Result<(usize, Option<(tasks::Job, bool)>), String> {
        let seed = self.pass_tasks(now).await?;
        let n = seed.len();
        if n == 0 {
            return Ok((0, None));
        }
        let started = self
            .sched
            .start_job(
                &JobSpec {
                    kind: JOB_KIND.to_string(),
                    key: JOB_KEY.to_string(),
                    subject: None,
                    priority,
                    created_by: created_by.to_string(),
                    params: None,
                },
                seed,
            )
            .await
            .map_err(|e| format!("segments: community: {e}"))?;
        Ok((n, Some(started)))
    }

    /// Runs a pass now and then [`PASS_EVERY`] after each, on the Schedules
    /// page as [`SCHEDULE_ID`] with "Run now" (a pass at `requested`; it
    /// starts no job when nothing is due). Runs on `background` until it is
    /// cancelled.
    pub fn start_timer(
        self: Arc<Self>,
        schedules: Arc<moss_jobs::schedules::Registry>,
        background: &moss_platform::background::Background,
    ) -> tokio::task::JoinHandle<()> {
        use moss_jobs::schedules::RunError;
        schedules.register(
            SCHEDULE_ID,
            "Community Intro and Credits Data",
            &moss_platform::schedule::Schedule::Every(moss_platform::timestamp::Duration(
                PASS_EVERY.as_nanos() as i64,
            )),
            true,
        );
        {
            let me = Arc::clone(&self);
            schedules.set_runner(
                SCHEDULE_ID,
                Arc::new(move |user| {
                    let me = Arc::clone(&me);
                    Box::pin(async move {
                        let (_, started) = me
                            .pass_as(Timestamp::now().0, Priority::Requested, &user)
                            .await
                            .map_err(RunError::Failed)?;
                        Ok(started.into_iter().collect())
                    })
                }),
            );
        }
        timer().spawn(background, Some(schedules), move |_| {
            let me = Arc::clone(&self);
            async move {
                if let Err(e) = me.pass(Timestamp::now().0).await {
                    tracing::warn!(error = %e, "segments: community pass");
                }
            }
        })
    }

    async fn run_sync(&self, _task: Task, rt: Runtime) -> Result<(), TaskFailure> {
        let now = Timestamp::now().0;
        let manifest = self.client.introdb_manifest().await.map_err(steer)?;
        let marker = manifest_sha(&manifest)
            .ok_or_else(|| TaskFailure::plain("segments: introdb manifest lists no export"))?;
        let last = sync_state(&self.db, Source::Introdb)
            .await
            .map_err(db_failure)?;
        if last.is_some_and(|(_, m)| m.eq_ignore_ascii_case(&marker)) {
            set_sync_state(&self.db, Source::Introdb, &marker, now)
                .await
                .map_err(db_failure)?;
            rt.log(
                tasks::Level::Info,
                "segments: introdb export unchanged",
                vec![],
            );
            return Ok(());
        }
        let gz = self.client.introdb_export().await.map_err(steer)?;
        let (rows, files) = import_introdb_export(&self.db, &manifest, &gz, now)
            .await
            .map_err(TaskFailure::plain)?;
        rt.log(
            tasks::Level::Info,
            "segments: introdb export imported",
            vec![("rows", rows.into()), ("files", files.into())],
        );
        Ok(())
    }

    async fn run_lookup(&self, task: Task, rt: Runtime) -> Result<(), TaskFailure> {
        let p: LookupPayload = task
            .payload
            .clone()
            .and_then(|v| serde_json::from_value(v).ok())
            .ok_or_else(|| TaskFailure::permanent("segments: lookup: bad payload"))?;
        let source = Source::parse(&p.source)
            .filter(|s| self.sources.lookups().contains(s))
            .ok_or_else(|| TaskFailure::permanent("segments: lookup: source is off"))?;
        let Some(t) = targets(&self.db, Some(&p.file_id))
            .await
            .map_err(db_failure)?
            .into_iter()
            .next()
        else {
            return Ok(());
        };
        let cands = match source {
            Source::Theintrodb => self.client.theintrodb(&t).await,
            Source::Aniskip => self.client.aniskip(&t).await,
            _ => Ok(Vec::new()),
        }
        .map_err(steer)?;
        store::replace_candidates(&self.db, &t.file_id, &t.content_key, source, &cands)
            .await
            .map_err(db_failure)?;
        set_lookup(
            &self.db,
            &t.file_id,
            source,
            &t.content_key,
            !cands.is_empty(),
            Timestamp::now().0,
        )
        .await
        .map_err(db_failure)?;
        let segments = store::resolve_file(&self.db, &t.file_id)
            .await
            .map_err(db_failure)?
            .len();
        rt.log(
            tasks::Level::Info,
            "segments: community lookup",
            vec![
                ("source", source.as_str().into()),
                ("candidates", cands.len().into()),
                ("segments", segments.into()),
            ],
        );
        super::tasks::add_found(&rt, &[segments]).await;
        Ok(())
    }
}
