//! Requests: someone asks for a film or for episodes; moss searches, grabs
//! the best release, follows it and imports it.
//!
//! Life of a request:
//! - `pending`: asked by a user who is not an administrator; waits for one.
//! - `wanted`: approved (an administrator's own request starts here). A
//!   search runs at once, and the sweep repeats it every
//!   [`RESEARCH_AFTER`] while nothing was grabbed.
//! - `grabbed`: a release went to a client (`grab_id`).
//! - `available`: the download was imported.
//! - `declined`, `cancelled`: closed.
//!
//! A failed download sends the request back to `wanted` and searches again
//! (the failed release is on the blocklist by then).

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use serde::{Deserialize, Serialize};

use super::grab::{GrabRecord, GrabStore, Grabber};
use super::holds::How;
use super::import::{Libraries, LibraryInfo, Target, TargetEpisode};
use super::poll::{GrabEvents, Removed};
use super::search::{Found, SearchInput, Searcher};
use super::titles::{JobResult, OutcomeKind, RequestScope, RequestTarget, TitleKind, TitleSearch};
use crate::quality::Store as QualityStore;
use moss_catalog::tables::TitleTable;
use moss_download::indexer::Query;
use moss_jobs::tasks::{self, JobSpec, Kind, NewTask, Priority, Scheduler, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_platform::changes::Change;
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::Timestamp;
use moss_release::delay::{verdict, Candidate, Patience, Verdict};

/// How long a wanted request waits before the sweep searches it again.
pub const RESEARCH_AFTER: Duration = Duration::from_secs(6 * 3600);

/// How long a request waits before the sweep searches it again after a
/// grab failed because the Usenet providers were unavailable, by retry in a
/// row: 10 minutes, 30 minutes, 1 hour, then 6 hours.
pub const RETRY_BACKOFF: [Duration; 4] = [
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
    Duration::from_secs(3600),
    Duration::from_secs(6 * 3600),
];

/// The scheduler job kind of a request search; its key is the request id
/// and it is made by the requester.
pub const JOB_KIND: &str = "request-search";

/// The task kind of a [`JOB_KIND`] job.
pub const KIND_RUN: &str = "request-search.run";

/// Ends a request search that has not moved on for this long.
pub const NO_PROGRESS: moss_platform::timestamp::Duration = super::titles::NO_PROGRESS;

/// How long [`Requests::run_search`] waits for the job before it answers
/// with the request as it is.
const JOB_WAIT: Duration = Duration::from_secs(15 * 60);

/// How long a search that raised an active job waits for that job's task to
/// take it, or for the job to end so a new one can, before it gives up.
const START_WAIT: Duration = Duration::from_secs(5);

/// A request search of this process, from when it is asked for until its
/// job ends (see [`Requests::run_search`]).
#[derive(Default)]
struct JobState {
    /// The job's task runs.
    started: bool,
    /// Told when `started` is set.
    on_start: Arc<tokio::sync::Notify>,
    /// A search was asked for while the task ran: it searches once more.
    rerun: bool,
    /// A person asked for the next search, so no delay holds its release.
    by_hand: bool,
    /// Callers waiting for the job to end.
    waiters: Vec<tokio::sync::oneshot::Sender<()>>,
}

/// The searches of one request service: its `request-search` jobs by
/// request id, and the requests being searched now with how many searches
/// hold each (a sweep and a manual search can overlap). The API shows the
/// latter as a request's `searching`.
#[derive(Default)]
struct Searches {
    jobs: std::sync::Mutex<std::collections::HashMap<String, JobState>>,
    searching: std::sync::Mutex<std::collections::HashMap<String, usize>>,
}

impl Searches {
    fn jobs(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, JobState>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn searching(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, usize>> {
        self.searching
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks `ids` as searched until the guard drops.
    fn mark<I: IntoIterator<Item = S>, S: Into<String>>(self: &Arc<Self>, ids: I) -> Searching {
        let ids: Vec<String> = ids.into_iter().map(Into::into).collect();
        let mut set = self.searching();
        for id in &ids {
            *set.entry(id.clone()).or_default() += 1;
        }
        Searching {
            searches: Arc::clone(self),
            ids,
        }
    }
}

/// Answers the waiters of request `id`'s search and forgets it, when the
/// job's task ends in any way (also cancelled or failed).
struct JobDone {
    searches: Arc<Searches>,
    id: String,
}

impl Drop for JobDone {
    fn drop(&mut self) {
        let waiters = self
            .searches
            .jobs()
            .remove(&self.id)
            .map(|s| s.waiters)
            .unwrap_or_default();
        for w in waiters {
            let _ = w.send(());
        }
    }
}

/// Marks requests as searched until dropped, also when the search fails or
/// its task is cancelled.
#[must_use]
pub struct Searching {
    searches: Arc<Searches>,
    ids: Vec<String>,
}

impl Drop for Searching {
    fn drop(&mut self) {
        let mut set = self.searches.searching();
        for id in &self.ids {
            if let Some(n) = set.get_mut(id) {
                *n -= 1;
                if *n == 0 {
                    set.remove(id);
                }
            }
        }
    }
}

/// The payload of a [`KIND_RUN`] task.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct JobPayload {
    request_id: String,
}

/// How often the sweep looks for wanted requests.
pub const SWEEP_EVERY: Duration = Duration::from_secs(15 * 60);

/// The sweep timer: at once, then [`SWEEP_EVERY`] after each sweep ends.
pub fn sweep_timer() -> Timer {
    Timer::new(SWEEP.job, When::Every(SWEEP_EVERY)).first(First::Now)
}

/// The sweep as a job: one sweep per run.
pub const SWEEP: moss_jobs::schedules::OneTaskJob = moss_jobs::schedules::OneTaskJob {
    job: "requests.sweep",
    key: "requests.sweep",
    task: "requests.sweep",
    level: Priority::Background,
};

/// The result of a [`SWEEP`] job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SweepResult {
    /// Requests searched again.
    pub searched: usize,
    /// Of those, requests a release was downloaded for.
    pub grabbed: usize,
}

/// The SQL condition of a request that still waits for downloads (wanted or
/// grabbed, see [`state`]).
const WANTS_DOWNLOADS: &str = " AND state IN ('wanted', 'grabbed')";

/// Request states.
pub mod state {
    /// Waits for an administrator.
    pub const PENDING: &str = "pending";
    /// Approved; searching.
    pub const WANTED: &str = "wanted";
    /// A download is open.
    pub const GRABBED: &str = "grabbed";
    /// Imported.
    pub const AVAILABLE: &str = "available";
    /// Declined by an administrator.
    pub const DECLINED: &str = "declined";
    /// Cancelled by the requester or an administrator; or, from
    /// `available`, because an administrator deleted what it had (see
    /// `cancel_deleted`).
    pub const CANCELLED: &str = "cancelled";
    /// Every state, in the order a request moves through them.
    pub const ALL: [&str; 6] = [PENDING, WANTED, GRABBED, AVAILABLE, DECLINED, CANCELLED];
}

/// The `monitor` values of a series request. Each picks episodes with the
/// rule of the series preset of the same name (`first` is `first_season`,
/// `latest` is `last_season`), inside the seasons the request names.
pub const MONITOR_VALUES: &[&str] = &[
    "all", "future", "missing", "existing", "first", "latest", "none",
];
/// The options a request carries besides what it asks for, kept as JSON in
/// `requests.options`. A field left `None` takes the default (see
/// [`Requests::options`]). The catalog reads the title settings from the
/// same JSON (`moss_catalog::monitoring::RequestSettings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleOptions {
    /// The download client the grab goes to; `None` picks by the tag rule
    /// and priority.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Tags added to the title (normalized).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The title folder under the library root; `None` takes the naming
    /// engine's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// One of [`MONITOR_VALUES`] (series).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// One of [`MONITOR_NEW_SEASONS`](super::titles::MONITOR_NEW_SEASONS) (series).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_new_seasons: Option<String>,
    /// One of [`SERIES_TYPES`](super::titles::SERIES_TYPES) (series).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_type: Option<String>,
    /// One of [`MINIMUM_AVAILABILITY`](super::titles::MINIMUM_AVAILABILITY) (film).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_availability: Option<String>,
    /// The `monitor_new_seasons` of a series the request adds, when
    /// `monitor_new_seasons` is left out (set by the server): `all` when it
    /// asks for every season, else `none`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_seasons_default: Option<String>,
    /// For some seasons of a series that was in no library (set by the
    /// server): the seasons the guide listed then, but the specials.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub listed_seasons: Vec<u32>,
    /// Whether to search when the request is made or approved; when false
    /// the sweep searches it after [`RESEARCH_AFTER`].
    pub search: bool,
    /// Whether the catalog wrote the title settings (set by the catalog).
    pub applied: bool,
}

impl Default for TitleOptions {
    fn default() -> TitleOptions {
        TitleOptions {
            client_id: None,
            tags: Vec::new(),
            folder: None,
            monitor: None,
            monitor_new_seasons: None,
            series_type: None,
            minimum_availability: None,
            new_seasons_default: None,
            listed_seasons: Vec::new(),
            search: true,
            applied: false,
        }
    }
}

/// One season of a series, from its stored guide.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeasonFacts {
    /// The season number (0 is specials).
    pub number: u32,
    /// Its name, when the guide has one.
    pub name: String,
    /// How many episodes the guide lists.
    pub episode_count: u32,
    /// How many of them aired.
    #[serde(skip)]
    pub aired_count: u32,
    /// How many of them have a file in the library; 0 when the title is
    /// not in it.
    pub available_count: u32,
    /// When it first aired (`YYYY-MM-DD`), when known.
    pub air_date: Option<String>,
}

/// A title as a request needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct TitleFacts {
    /// `movie` or `series`.
    pub kind: String,
    /// The title.
    pub title: String,
    /// The year.
    pub year: Option<u16>,
    /// The TMDB id.
    pub tmdb_id: Option<u32>,
    /// The runtime of the film or of one episode, in minutes.
    pub runtime_minutes: Option<f64>,
    /// The IMDb id (`tt0133093`), when known.
    pub imdb_id: Option<String>,
    /// The TVDB id (shows), when known.
    pub tvdb_id: Option<u32>,
    /// Whether the row holds the provider's full details (false for a title
    /// only seen in a search).
    pub detailed: bool,
    /// Its original language, as custom formats name it
    /// ([`crate::quality::original_language`]).
    pub original_language: Option<String>,
    /// A Japanese animation: the original language is Japanese and the
    /// genres include Animation.
    pub anime: bool,
}

impl TitleFacts {
    /// The `series_type` a request gets when it names none.
    pub fn default_series_type(&self) -> &'static str {
        if self.anime {
            "anime"
        } else {
            "standard"
        }
    }

    /// Whether the provider's details should be fetched before a search:
    /// the row is a search hit, or it lacks the id indexers search by (the
    /// IMDb id of a film, the TVDB id of a series).
    pub fn needs_details(&self) -> bool {
        !self.detailed
            || match self.kind.as_str() {
                moss_catalog::TITLE_MOVIE => self.imdb_id.is_none(),
                moss_catalog::TITLE_SERIES => self.tvdb_id.is_none(),
                _ => false,
            }
    }
}

/// Where titles come from.
#[async_trait]
pub trait Titles: Send + Sync {
    /// The title `id`, `None` when there is none.
    async fn title(&self, id: &str) -> Result<Option<TitleFacts>, String>;
    /// Marks the title as wanted, so the metadata sweep keeps it.
    async fn set_wanted(&self, id: &str, wanted: bool) -> Result<(), String>;
    /// Monitors what an approved request asks for when its title is in the
    /// request's library (see `moss_catalog::Store::monitor_wanted`).
    /// A title not in the library yet is left alone.
    async fn monitor(&self, _r: &RequestRecord) -> Result<(), String> {
        Ok(())
    }
    /// The seasons of the series `id` as a request into `library_id` names
    /// them: the library series' own seasons (in its episode order) when
    /// the title is in that library, else the stored guide (in seasons
    /// order, the order a series added to a library starts in). Empty when
    /// neither is stored.
    async fn seasons(
        &self,
        _id: &str,
        _library_id: Option<&str>,
    ) -> Result<Vec<SeasonFacts>, String> {
        Ok(Vec::new())
    }
    /// The folder (relative to the library root) the title `metadata_id`
    /// has in `library_id`, when it is there with files.
    async fn library_folder(
        &self,
        _metadata_id: &str,
        _library_id: &str,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// The film or series row of `metadata_id` in `library_id`, when the
    /// library has it. Reads only the database.
    async fn library_title(
        &self,
        _metadata_id: &str,
        _library_id: &str,
    ) -> Result<Option<LibraryTitle>, String> {
        Ok(None)
    }
    /// Adds the title `metadata_id` to `library_id` (a film or series row
    /// linked to it, with no files) when the library does not have it yet.
    /// Returns the row and whether this call made it; `None` when this
    /// source cannot add titles. Makes no provider call.
    async fn add_to_library(
        &self,
        _metadata_id: &str,
        _library_id: &str,
    ) -> Result<Option<(LibraryTitle, bool)>, String> {
        Ok(None)
    }
    /// Sets the `series_type` of the series row of `metadata_id` in
    /// `library_id`.
    async fn set_series_type(
        &self,
        _metadata_id: &str,
        _library_id: &str,
        _series_type: &str,
    ) -> Result<(), String> {
        Ok(())
    }
    /// The request art kinds (poster, backdrop, logo) stored for each of
    /// the titles `ids`, read at once. A title with none is absent.
    async fn stored_art(
        &self,
        _ids: &[&str],
    ) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
        Ok(std::collections::HashMap::new())
    }
}

/// A film or series row of a library.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryTitle {
    /// The row id (`movies.id` or `series.id`): the title page's id.
    pub id: String,
    /// The series' `series_type`; `None` for a film.
    pub series_type: Option<String>,
}

#[async_trait]
impl Titles for moss_catalog::Store {
    async fn title(&self, id: &str) -> Result<Option<TitleFacts>, String> {
        let t = match self.get_title_metadata(id).await {
            Ok(t) => t,
            Err(moss_catalog::Error::NotFound) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let owner = if t.kind == moss_catalog::TITLE_MOVIE {
            moss_catalog::OWNER_MOVIE
        } else {
            moss_catalog::OWNER_SERIES
        };
        // The ids the metadata refresh kept for the guide row (none for a
        // title only seen in a search).
        let ids = self.external_ids(owner, id).await.unwrap_or_default();
        Ok(Some(TitleFacts {
            imdb_id: ids.get("imdb").filter(|v| v.starts_with("tt")).cloned(),
            tvdb_id: ids.get("tvdb").and_then(|v| v.parse().ok()),
            kind: t.kind.clone(),
            title: t.title.clone(),
            year: u16::try_from(t.year).ok().filter(|y| *y > 0),
            tmdb_id: (t.provider == "tmdb")
                .then(|| t.provider_id.parse().ok())
                .flatten(),
            runtime_minutes: (t.runtime_s > 0).then(|| t.runtime_s as f64 / 60.0),
            detailed: t.detailed,
            original_language: crate::quality::original_language(&t.original_language),
            anime: t.original_language == "ja" && t.genres.iter().any(|g| g == "Animation"),
        }))
    }

    async fn set_wanted(&self, id: &str, wanted: bool) -> Result<(), String> {
        self.set_title_wanted(id, wanted)
            .await
            .map_err(|e| e.to_string())
    }

    async fn monitor(&self, r: &RequestRecord) -> Result<(), String> {
        let options = serde_json::to_string(&r.options).expect("options are JSON");
        let wanted = moss_catalog::monitoring::Wanted {
            kind: r.kind.clone(),
            season: r.season.map(i64::from),
            episodes: r.episodes.iter().map(|n| i64::from(*n)).collect(),
            request_id: r.id.clone(),
            profile_id: r.profile_id.clone(),
            settings: moss_catalog::monitoring::RequestSettings::parse(Some(&options)),
        };
        self.monitor_wanted(&r.metadata_id, &r.library_id, &wanted)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn seasons(
        &self,
        id: &str,
        library_id: Option<&str>,
    ) -> Result<Vec<SeasonFacts>, String> {
        let library = match library_id {
            Some(library_id) => self
                .library_seasons(id, library_id)
                .await
                .map_err(|e| e.to_string())?,
            None => None,
        };
        let rows = match library {
            Some(rows) => rows,
            None => self
                .title_guide_seasons(id)
                .await
                .map_err(|e| e.to_string())?,
        };
        Ok(rows
            .into_iter()
            .filter_map(|(number, name, count, date, available, aired)| {
                Some(SeasonFacts {
                    number: u32::try_from(number).ok()?,
                    name,
                    episode_count: u32::try_from(count).unwrap_or(0),
                    aired_count: u32::try_from(aired).unwrap_or(0),
                    available_count: u32::try_from(available).unwrap_or(0),
                    air_date: (!date.is_empty()).then(|| date.chars().take(10).collect()),
                })
            })
            .collect())
    }

    async fn library_folder(
        &self,
        metadata_id: &str,
        library_id: &str,
    ) -> Result<Option<String>, String> {
        for (table, series) in [(TitleTable::Movies, false), (TitleTable::Series, true)] {
            let rows = self
                .db()
                .query(&format!(
                    "SELECT id FROM {} WHERE metadata_id = ? AND library_id = ?",
                    table.as_sql()
                ))
                .bind(metadata_id)
                .bind(library_id)
                .fetch_all(self.db())
                .await
                .map_err(|e| e.to_string())?;
            for row in &rows {
                let id: String = row.get("id").map_err(|e| e.to_string())?;
                let files = self
                    .title_live_files(series, &id)
                    .await
                    .map_err(|e| e.to_string())?;
                let rels: Vec<String> = files.files.into_iter().map(|f| f.rel_path).collect();
                if let Some(folder) = moss_catalog::title_remove::title_folder(&rels, series) {
                    return Ok(Some(folder));
                }
            }
        }
        Ok(None)
    }

    async fn library_title(
        &self,
        metadata_id: &str,
        library_id: &str,
    ) -> Result<Option<LibraryTitle>, String> {
        let row = self
            .db()
            .query(
                "SELECT id, NULL AS series_type FROM movies WHERE metadata_id = ? AND library_id = ? \
                 UNION ALL SELECT id, series_type FROM series WHERE metadata_id = ? AND library_id = ? \
                 ORDER BY id LIMIT 1",
            )
            .bind(metadata_id)
            .bind(library_id)
            .bind(metadata_id)
            .bind(library_id)
            .fetch_optional(self.db())
            .await
            .map_err(|e| e.to_string())?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(LibraryTitle {
            id: row.get("id").map_err(|e| e.to_string())?,
            series_type: row.get("series_type").map_err(|e| e.to_string())?,
        }))
    }

    async fn add_to_library(
        &self,
        metadata_id: &str,
        library_id: &str,
    ) -> Result<Option<(LibraryTitle, bool)>, String> {
        if let Some(have) = self.library_title(metadata_id, library_id).await? {
            return Ok(Some((have, false)));
        }
        let t = self
            .get_title_metadata(metadata_id)
            .await
            .map_err(|e| e.to_string())?;
        let movie = t.kind == moss_catalog::TITLE_MOVIE;
        let owner = if movie {
            moss_catalog::OWNER_MOVIE
        } else {
            moss_catalog::OWNER_SERIES
        };
        let id = if movie {
            let mut row = moss_catalog::Movie {
                library_id: library_id.to_string(),
                title: t.title.clone(),
                sort_title: moss_catalog::parse::sort_title(&t.title),
                year: t.year,
                match_status: moss_catalog::MATCH_MATCHED.to_string(),
                original_title: t.original_title.clone(),
                original_language: t.original_language.clone(),
                ..moss_catalog::Movie::default()
            };
            self.create_movie(&mut row)
                .await
                .map_err(|e| e.to_string())?;
            row.id
        } else {
            let mut row = moss_catalog::Series {
                library_id: library_id.to_string(),
                title: t.title.clone(),
                sort_title: moss_catalog::parse::sort_title(&t.title),
                year: t.year,
                match_status: moss_catalog::MATCH_MATCHED.to_string(),
                original_title: t.original_title.clone(),
                original_language: t.original_language.clone(),
                ..moss_catalog::Series::default()
            };
            self.create_series(&mut row)
                .await
                .map_err(|e| e.to_string())?;
            row.id
        };
        // The provider ids, so the metadata refresh finds the title.
        let mut ids = self
            .external_ids(owner, metadata_id)
            .await
            .map_err(|e| e.to_string())?;
        if !t.provider.is_empty() && !t.provider_id.is_empty() {
            ids.entry(t.provider.clone())
                .or_insert(t.provider_id.clone());
        }
        let ids: Vec<(&str, &str)> = ids
            .iter()
            .map(|(provider, external)| (provider.as_str(), external.as_str()))
            .collect();
        // Linking applies the open requests' title settings. A row of the
        // title that another writer (a scan) added meanwhile is older: the
        // new row merges into it, and the title was not added here.
        let holder = self
            .link_metadata(owner, &id, metadata_id, &ids)
            .await
            .map_err(|e| e.to_string())?;
        let created = holder == id;
        let added = self
            .library_title(metadata_id, library_id)
            .await?
            .unwrap_or(LibraryTitle {
                id: holder,
                series_type: (!movie).then(|| "standard".to_string()),
            });
        Ok(Some((added, created)))
    }

    async fn set_series_type(
        &self,
        metadata_id: &str,
        library_id: &str,
        series_type: &str,
    ) -> Result<(), String> {
        self.db()
            .query("UPDATE series SET series_type = ? WHERE metadata_id = ? AND library_id = ?")
            .bind(series_type)
            .bind(metadata_id)
            .bind(library_id)
            .execute(self.db())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn stored_art(
        &self,
        ids: &[&str],
    ) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
        self.metadata_image_kinds(ids, &REQUEST_ART)
            .await
            .map_err(|e| e.to_string())
    }
}

/// The image kinds a request shows, as its image route names them.
pub const REQUEST_ART: [&str; 3] = [
    moss_catalog::IMAGE_POSTER,
    moss_catalog::IMAGE_BACKDROP,
    moss_catalog::IMAGE_LOGO,
];

/// Fetches a title's full details from its metadata provider.
#[async_trait]
pub trait TitleDetails: Send + Sync {
    /// Fetches the details of the titles_metadata row `id` and stores them
    /// (a detailed row and its external ids), so [`Titles::title`] then
    /// returns the IMDb id, TVDB id and runtime the provider knows.
    async fn fetch_details(&self, id: &str) -> Result<(), String>;
    /// Fetches and stores the guide (seasons, episodes) of the series row
    /// `id`, so [`Titles::seasons`] then lists its seasons.
    async fn fetch_guide(&self, _id: &str) -> Result<(), String> {
        Ok(())
    }
    /// Refreshes the metadata of the library row `id` (a film when `movie`,
    /// else a series), so a series just added gets its season and episode
    /// rows.
    async fn refresh_library_title(&self, _movie: bool, _id: &str) -> Result<(), String> {
        Ok(())
    }
}

#[async_trait]
impl TitleDetails for moss_metadata::Service {
    async fn fetch_details(&self, id: &str) -> Result<(), String> {
        self.fetch_title_details(id)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// Stores the guide rows and returns. The episode stills download in the
    /// background: nothing that asks for the seasons waits for them.
    async fn fetch_guide(&self, id: &str) -> Result<(), String> {
        let stills = self
            .fetch_title_guide_deferred(id, &CancellationToken::new())
            .await
            .map_err(|e| e.to_string())?;
        if !stills.is_empty() {
            let service = self.clone();
            let id = id.to_string();
            tokio::spawn(async move {
                if let Err(e) = service
                    .download_title_stills(stills, &CancellationToken::new())
                    .await
                {
                    tracing::warn!(title = %id, error = %e, "requests: cannot download the episode stills");
                }
            });
        }
        Ok(())
    }

    async fn refresh_library_title(&self, movie: bool, id: &str) -> Result<(), String> {
        let cancel = CancellationToken::new();
        let (_, error) = if movie {
            self.refresh_movie(id, &cancel).await
        } else {
            self.refresh_series(id, &cancel).await
        };
        match error {
            Some(e) => Err(e.to_string()),
            None => Ok(()),
        }
    }
}

/// Fetches the art of a requested title in the background.
#[async_trait]
pub trait TitleArt: Send + Sync {
    /// Queues the download of the poster, backdrop and logo of the
    /// titles_metadata row `id` onto that row. Returns once the work is
    /// queued, not done.
    async fn queue(&self, id: &str) -> Result<(), String>;
}

#[async_trait]
impl TitleArt for moss_metadata::Tasks {
    async fn queue(&self, id: &str) -> Result<(), String> {
        self.queue_title_art(id).await.map_err(|e| e.to_string())
    }
}

/// A request in words, as its job's subject names it: a film with its
/// year; a series with the season, the episode, the number of episodes, or
/// "All seasons" for a request not yet split by season.
pub fn request_subject(title: &str, year: Option<u16>, r: &RequestRecord) -> String {
    let film = r.kind == "movie";
    let name = super::titles::title_subject(title, year.map(i64::from), film);
    if film {
        return name;
    }
    let scope = match (r.season, r.episodes.as_slice()) {
        (None, _) => "All seasons".to_string(),
        (Some(0), []) => "Specials".to_string(),
        (Some(s), []) => format!("Season {s}"),
        (Some(s), [e]) => format!("S{s:02}E{e:02}"),
        (Some(0), many) => format!("Specials · {} episodes", many.len()),
        (Some(s), many) => format!("Season {s} · {} episodes", many.len()),
    };
    format!("{name} · {scope}")
}

/// A stored request.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestRecord {
    /// The id.
    pub id: String,
    /// Who asked.
    pub user_id: String,
    /// The titles_metadata row.
    pub metadata_id: String,
    /// `movie` or `episode`.
    pub kind: String,
    /// The library it goes into.
    pub library_id: String,
    /// The quality profile.
    pub profile_id: String,
    /// The season, for episodes.
    pub season: Option<u32>,
    /// The episode numbers; empty is the whole season.
    pub episodes: Vec<u32>,
    /// One of [`state`].
    pub state: String,
    /// Why it is in its state (no release found, declined because...).
    pub reason: Option<String>,
    /// The open or last grab.
    pub grab_id: Option<String>,
    /// The administrator who approved it.
    pub approved_by: Option<String>,
    /// When it was last searched.
    pub searched_at: Option<Timestamp>,
    /// When it was asked.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
    /// The options picked when it was made.
    pub options: TitleOptions,
    /// The `request-search` job that searched it last (or searches it now).
    pub job_id: Option<String>,
    /// When the sweep searches it again after a provider outage failed its
    /// grab (`None`: the plain [`RESEARCH_AFTER`] wait).
    pub retry_at: Option<Timestamp>,
    /// How many provider-outage retries in a row it had (picks the next
    /// wait in [`RETRY_BACKOFF`]).
    pub retry_count: u32,
}

impl RequestRecord {
    /// Whether the request is still open.
    pub fn is_open(&self) -> bool {
        matches!(
            self.state.as_str(),
            state::PENDING | state::WANTED | state::GRABBED
        )
    }

    /// Whether a show request asks for the episode `number` of `season`. One
    /// with no season stands for every season but the specials.
    fn asks_for(&self, season: u32, number: u32) -> bool {
        match self.season {
            Some(s) => s == season && (self.episodes.is_empty() || self.episodes.contains(&number)),
            None => season > 0,
        }
    }
}

/// Keeps requests.
#[derive(Clone)]
pub struct RequestStore {
    db: Db,
}

impl RequestStore {
    /// The database (tests also set up rows beside it).
    pub fn db(&self) -> Db {
        self.db.clone()
    }
}

const COLUMNS: &str = "id, user_id, metadata_id, kind, library_id, profile_id, season, episodes, \
     state, reason, grab_id, approved_by, searched_at, created_at, updated_at, options, job_id, \
     retry_at, retry_count";

fn scan(row: &Row) -> Result<RequestRecord, db::Error> {
    let season: Option<i64> = row.get("season")?;
    let episodes: Option<String> = row.get("episodes")?;
    let searched: Option<i64> = row.get("searched_at")?;
    Ok(RequestRecord {
        id: row.get("id")?,
        user_id: row.get("user_id")?,
        metadata_id: row.get("metadata_id")?,
        kind: row.get("kind")?,
        library_id: row.get("library_id")?,
        profile_id: row.get("profile_id")?,
        season: season.and_then(|s| u32::try_from(s).ok()),
        episodes: episodes
            .and_then(|e| serde_json::from_str(&e).ok())
            .unwrap_or_default(),
        state: row.get("state")?,
        reason: row.get("reason")?,
        grab_id: row.get("grab_id")?,
        approved_by: row.get("approved_by")?,
        searched_at: searched.map(Timestamp),
        created_at: Timestamp(row.get("created_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
        options: row
            .get::<Option<String>>("options")?
            .filter(|o| !o.is_empty())
            .and_then(|o| serde_json::from_str(&o).ok())
            .unwrap_or_default(),
        job_id: row.get("job_id")?,
        retry_at: row.get::<Option<i64>>("retry_at")?.map(Timestamp),
        retry_count: u32::try_from(row.get::<i64>("retry_count")?).unwrap_or(0),
    })
}

impl RequestStore {
    /// A store over `db`.
    pub fn new(db: Db) -> RequestStore {
        RequestStore { db }
    }

    /// Records a request.
    pub async fn insert(&self, r: &RequestRecord) -> Result<(), db::Error> {
        let sql = format!(
            "INSERT INTO requests ({COLUMNS}) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        );
        self.db
            .query(&sql)
            .bind(r.id.as_str())
            .bind(r.user_id.as_str())
            .bind(r.metadata_id.as_str())
            .bind(r.kind.as_str())
            .bind(r.library_id.as_str())
            .bind(r.profile_id.as_str())
            .bind(r.season.map(i64::from))
            .bind(
                (!r.episodes.is_empty())
                    .then(|| serde_json::to_string(&r.episodes).expect("numbers are JSON")),
            )
            .bind(r.state.as_str())
            .bind(r.reason.clone())
            .bind(r.grab_id.clone())
            .bind(r.approved_by.clone())
            .bind(r.searched_at.map(|t| t.0))
            .bind(r.created_at.0)
            .bind(r.updated_at.0)
            .bind(serde_json::to_string(&r.options).expect("options are JSON"))
            .bind(r.job_id.clone())
            .bind(r.retry_at.map(|t| t.0))
            .bind(i64::from(r.retry_count))
            .execute(&self.db)
            .await?;
        self.announce(r);
        self.db.announce(vec![Change::asked(r.library_id.as_str())]);
        Ok(())
    }

    /// Publishes that request `r` changed.
    fn announce(&self, r: &RequestRecord) {
        self.db
            .announce(vec![Change::request(r.id.as_str(), r.user_id.as_str())]);
    }

    /// Runs `query`, an `UPDATE requests ... RETURNING user_id`, and
    /// publishes that request `id` changed; how many rows it changed.
    async fn update_returning_owner(&self, id: &str, query: db::Query) -> Result<u64, db::Error> {
        let rows = query.fetch_all(&self.db).await?;
        let mut changes = Vec::with_capacity(rows.len());
        for row in &rows {
            changes.push(Change::request(id, row.get::<String>("user_id")?));
        }
        self.db.announce(changes);
        Ok(rows.len() as u64)
    }

    /// One request.
    pub async fn get(&self, id: &str) -> Result<Option<RequestRecord>, db::Error> {
        let sql = format!("SELECT {COLUMNS} FROM requests WHERE id = ?");
        let row = self
            .db
            .query(&sql)
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        row.as_ref().map(scan).transpose()
    }

    /// The requests `filter` picks, with how many there are before its
    /// limit. Only pending requests (the approval queue) come oldest first,
    /// by creation; any other pick comes most recently changed first.
    pub async fn list(&self, filter: &ListFilter<'_>) -> Result<Listed, db::Error> {
        let mut conds: Vec<String> = Vec::new();
        if filter.user_id.is_some() {
            conds.push("user_id = ?".into());
        }
        if !filter.states.is_empty() {
            conds.push(format!(
                "state IN ({})",
                vec!["?"; filter.states.len()].join(", ")
            ));
        }
        let clause = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        let order = if filter.states == [state::PENDING] {
            "created_at, id"
        } else {
            "updated_at DESC, id"
        };
        let limit = if filter.limit.is_some() {
            " LIMIT ?"
        } else {
            ""
        };
        let bind = |sql: &str| {
            let mut q = self.db.query(sql);
            if let Some(user) = filter.user_id {
                q = q.bind(user.to_string());
            }
            for s in filter.states {
                q = q.bind(s.to_string());
            }
            q
        };
        let count = bind(&format!("SELECT COUNT(*) AS n FROM requests{clause}"))
            .fetch_one(&self.db)
            .await?;
        let total: i64 = count.get("n")?;
        let sql = format!("SELECT {COLUMNS} FROM requests{clause} ORDER BY {order}{limit}");
        let mut q = bind(&sql);
        if let Some(limit) = filter.limit {
            q = q.bind(i64::from(limit));
        }
        let rows = q.fetch_all(&self.db).await?;
        Ok(Listed {
            items: rows.iter().map(scan).collect::<Result<_, _>>()?,
            total,
        })
    }

    /// The open requests (pending, wanted, grabbed) for the title
    /// `metadata_id`, oldest first.
    pub async fn open_for_title(&self, metadata_id: &str) -> Result<Vec<RequestRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM requests WHERE metadata_id = ? \
             AND state IN ('pending', 'wanted', 'grabbed') ORDER BY created_at, id"
        );
        let rows = self
            .db
            .query(&sql)
            .bind(metadata_id)
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan).collect()
    }

    /// The `available` requests for the title `metadata_id` whose grab is
    /// one of `grab_ids`, oldest first.
    pub async fn available_for_grabs(
        &self,
        metadata_id: &str,
        grab_ids: &[&str],
    ) -> Result<Vec<RequestRecord>, db::Error> {
        if grab_ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {COLUMNS} FROM requests WHERE metadata_id = ? AND state = ? \
             AND grab_id IN ({}) ORDER BY created_at, id",
            vec!["?"; grab_ids.len()].join(", ")
        );
        let mut query = self.db.query(&sql).bind(metadata_id).bind(state::AVAILABLE);
        for id in grab_ids {
            query = query.bind(*id);
        }
        let rows = query.fetch_all(&self.db).await?;
        rows.iter().map(scan).collect()
    }

    /// The grabs that open requests point to.
    pub async fn open_grab_ids(&self) -> Result<std::collections::HashSet<String>, db::Error> {
        let rows = self
            .db
            .query(
                "SELECT grab_id FROM requests WHERE grab_id IS NOT NULL \
                 AND state IN ('pending', 'wanted', 'grabbed')",
            )
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(|row| row.get("grab_id")).collect()
    }

    /// The name shown for each user who made a request: the display name,
    /// else the user name.
    pub async fn user_names(&self) -> Result<std::collections::HashMap<String, String>, db::Error> {
        let rows = self
            .db
            .query(
                "SELECT id, username, display_name FROM users \
                 WHERE id IN (SELECT DISTINCT user_id FROM requests)",
            )
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| {
                let display: String = row.get("display_name")?;
                let name = if display.trim().is_empty() {
                    row.get("username")?
                } else {
                    display
                };
                Ok((row.get("id")?, name))
            })
            .collect()
    }

    /// The library title (`movies.id` or `series.id`, the title page's id)
    /// of each of the requests `ids` whose title is in the request's library,
    /// by request id, in one read. The rule is [`Titles::library_title`]'s:
    /// the row of the request's library with the request's `metadata_id`
    /// (the lowest id when there are several). A request whose title no
    /// such row holds is left out.
    pub async fn title_ids(
        &self,
        ids: &[&str],
    ) -> Result<std::collections::HashMap<String, String>, db::Error> {
        if ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let sql = format!(
            "SELECT r.id, CASE WHEN r.kind = 'movie' \
             THEN (SELECT MIN(m.id) FROM movies m \
                   WHERE m.metadata_id = r.metadata_id AND m.library_id = r.library_id) \
             ELSE (SELECT MIN(s.id) FROM series s \
                   WHERE s.metadata_id = r.metadata_id AND s.library_id = r.library_id) \
             END AS title_id FROM requests r WHERE r.id IN ({})",
            vec!["?"; ids.len()].join(", ")
        );
        let mut q = self.db.query(&sql);
        for id in ids {
            q = q.bind(id.to_string());
        }
        let mut out = std::collections::HashMap::new();
        for row in q.fetch_all(&self.db).await? {
            if let Some(title) = row.get::<Option<String>>("title_id")? {
                out.insert(row.get("id")?, title);
            }
        }
        Ok(out)
    }

    /// The open request that holds `grab_id`, if any: the request the grab
    /// names (`grabs.request_id`), else the request whose latest grab it is
    /// (`requests.grab_id`, for grabs made before the column).
    pub async fn by_grab(&self, grab_id: &str) -> Result<Option<RequestRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM requests WHERE state IN ('pending', 'wanted', 'grabbed') AND (\
             id = (SELECT request_id FROM grabs WHERE id = ?) \
             OR (grab_id = ? AND NOT EXISTS (\
                 SELECT 1 FROM grabs WHERE id = ? AND request_id IS NOT NULL))) \
             ORDER BY created_at, id LIMIT 1"
        );
        let row = self
            .db
            .query(&sql)
            .bind(grab_id)
            .bind(grab_id)
            .bind(grab_id)
            .fetch_optional(&self.db)
            .await?;
        row.as_ref().map(scan).transpose()
    }

    /// Whether a request holds `grab_id` (made it, or points to it). A grab
    /// a request holds is the request's to search again after a failure.
    pub async fn holds_grab(&self, grab_id: &str) -> Result<bool, db::Error> {
        let row = self
            .db
            .query(
                "SELECT (EXISTS (SELECT 1 FROM grabs WHERE id = ? AND request_id IS NOT NULL) \
                 OR EXISTS (SELECT 1 FROM requests WHERE grab_id = ? \
                     AND state IN ('pending', 'wanted', 'grabbed'))) AS held",
            )
            .bind(grab_id)
            .bind(grab_id)
            .fetch_optional(&self.db)
            .await?;
        Ok(match row {
            Some(row) => row.get::<bool>("held")?,
            None => false,
        })
    }

    /// Sets the job that searches request `id`.
    pub async fn set_job(&self, id: &str, job_id: &str) -> Result<(), db::Error> {
        let query = self
            .db
            .query("UPDATE requests SET job_id = ? WHERE id = ? RETURNING user_id")
            .bind(job_id)
            .bind(id);
        self.update_returning_owner(id, query).await?;
        Ok(())
    }

    /// Sets (or clears) the provider-outage retry of request `id`.
    pub async fn set_retry(
        &self,
        id: &str,
        retry_at: Option<Timestamp>,
        retry_count: u32,
    ) -> Result<(), db::Error> {
        let query = self
            .db
            .query(
                "UPDATE requests SET retry_at = ?, retry_count = ? WHERE id = ? RETURNING user_id",
            )
            .bind(retry_at.map(|t| t.0))
            .bind(i64::from(retry_count))
            .bind(id);
        self.update_returning_owner(id, query).await?;
        Ok(())
    }

    /// Wanted requests due a search, oldest first: those with a
    /// provider-outage retry whose time (`retry_at`) is before `now`, and
    /// those with none not searched since `before`.
    pub async fn due(&self, before: Timestamp) -> Result<Vec<RequestRecord>, db::Error> {
        self.due_at(before, Timestamp::now()).await
    }

    /// As [`Self::due`], with the clock given.
    pub async fn due_at(
        &self,
        before: Timestamp,
        now: Timestamp,
    ) -> Result<Vec<RequestRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM requests WHERE state = ? AND (\
             (retry_at IS NOT NULL AND retry_at <= ?) \
             OR (retry_at IS NULL AND (searched_at IS NULL OR searched_at < ?))) \
             ORDER BY created_at, id"
        );
        let rows = self
            .db
            .query(&sql)
            .bind(state::WANTED)
            .bind(now.0)
            .bind(before.0)
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan).collect()
    }

    /// Whether another open request wants `metadata_id`.
    pub async fn others_open(&self, metadata_id: &str, except: &str) -> Result<bool, db::Error> {
        let row = self
            .db
            .query(
                "SELECT COUNT(*) AS n FROM requests WHERE metadata_id = ? AND id <> ? \
                 AND state IN (?, ?, ?)",
            )
            .bind(metadata_id)
            .bind(except)
            .bind(state::PENDING)
            .bind(state::WANTED)
            .bind(state::GRABBED)
            .fetch_optional(&self.db)
            .await?;
        let n: i64 = match row {
            Some(row) => row.get("n")?,
            None => 0,
        };
        Ok(n > 0)
    }

    /// Updates the season, episodes and options (what the request covers).
    pub async fn save_scope(&self, r: &RequestRecord) -> Result<(), db::Error> {
        self.db
            .query(
                "UPDATE requests SET season = ?, episodes = ?, options = ?, updated_at = ? \
                 WHERE id = ?",
            )
            .bind(r.season.map(i64::from))
            .bind(
                (!r.episodes.is_empty())
                    .then(|| serde_json::to_string(&r.episodes).expect("numbers are JSON")),
            )
            .bind(serde_json::to_string(&r.options).expect("options are JSON"))
            .bind(r.updated_at.0)
            .bind(r.id.as_str())
            .execute(&self.db)
            .await?;
        self.announce(r);
        self.db.announce(vec![Change::asked(r.library_id.as_str())]);
        Ok(())
    }

    /// Sets the episodes of `id` to `episodes` only while they are still
    /// `old` (a compare and swap, so two requests that widen one record at
    /// once do not lose an episode). False when they changed in between.
    pub async fn widen_episodes(
        &self,
        id: &str,
        old: &[u32],
        episodes: &[u32],
        updated_at: Timestamp,
    ) -> Result<bool, db::Error> {
        let json = |e: &[u32]| {
            (!e.is_empty()).then(|| serde_json::to_string(e).expect("numbers are JSON"))
        };
        let query = self
            .db
            .query(
                "UPDATE requests SET episodes = ?, updated_at = ? \
                 WHERE id = ? AND COALESCE(episodes, '') = ? RETURNING user_id, library_id",
            )
            .bind(json(episodes))
            .bind(updated_at.0)
            .bind(id)
            .bind(json(old).unwrap_or_default());
        let rows = query.fetch_all(&self.db).await?;
        for row in &rows {
            // A widened request can now ask for a whole season.
            self.db.announce(vec![
                Change::request(id, row.get::<String>("user_id")?),
                Change::asked(row.get::<String>("library_id")?),
            ]);
        }
        Ok(!rows.is_empty())
    }

    /// Updates the options only.
    pub async fn save_options(&self, r: &RequestRecord) -> Result<(), db::Error> {
        self.db
            .query("UPDATE requests SET options = ?, updated_at = ? WHERE id = ?")
            .bind(serde_json::to_string(&r.options).expect("options are JSON"))
            .bind(r.updated_at.0)
            .bind(r.id.as_str())
            .execute(&self.db)
            .await?;
        self.announce(r);
        Ok(())
    }

    /// Updates the state, reason, grab, approver and search time.
    pub async fn save(&self, r: &RequestRecord) -> Result<(), db::Error> {
        self.save_where(r, "").await.map(|_| ())
    }

    /// Whether request `id` still waits for downloads: it is wanted or
    /// grabbed, and so not closed.
    pub async fn wants_downloads(&self, id: &str) -> Result<bool, db::Error> {
        let sql = format!("SELECT 1 FROM requests WHERE id = ?{WANTS_DOWNLOADS}");
        let row = self.db.query(&sql).bind(id);
        Ok(row.fetch_optional(&self.db).await?.is_some())
    }

    /// [`Self::save`] of what a search or a download did to `r`, and the
    /// request as it then is: one that was closed meanwhile stays closed.
    async fn save_progress(&self, r: RequestRecord) -> Result<RequestRecord, db::Error> {
        if self.save_where(&r, WANTS_DOWNLOADS).await? {
            return Ok(r);
        }
        Ok(self.get(&r.id).await?.unwrap_or(r))
    }

    async fn save_where(&self, r: &RequestRecord, and: &'static str) -> Result<bool, db::Error> {
        let sql = format!(
            "UPDATE requests SET state = ?, reason = ?, grab_id = ?, approved_by = ?, \
             searched_at = ?, updated_at = ? WHERE id = ?{and}"
        );
        let was_open = self.get(&r.id).await?.map(|old| old.is_open());
        let saved = self
            .db
            .query(&sql)
            .bind(r.state.as_str())
            .bind(r.reason.clone())
            .bind(r.grab_id.clone())
            .bind(r.approved_by.clone())
            .bind(r.searched_at.map(|t| t.0))
            .bind(r.updated_at.0)
            .bind(r.id.as_str())
            .execute(&self.db)
            .await?
            > 0;
        if saved {
            self.announce(r);
            // A search saves often; others hear only of a request that came
            // or went.
            if was_open != Some(r.is_open()) {
                self.db.announce(vec![Change::asked(r.library_id.as_str())]);
            }
        }
        Ok(saved)
    }
}

/// What one open season request covers after a regroup: the new season
/// and its episodes (`None`: the whole season).
type Remapped = Vec<(u32, Option<Vec<u32>>)>;

/// Where the episodes of `r` went in `moves`, by new season. A whole-season
/// request stays whole for each new season it fills completely.
fn remap_request(r: &RequestRecord, moves: &[moss_catalog::EpisodeMove]) -> Option<Remapped> {
    let season = i64::from(r.season?);
    let mut to_of = std::collections::HashMap::new();
    let mut new_sizes: std::collections::BTreeMap<i64, usize> = Default::default();
    for m in moves {
        to_of.insert(m.from, m.to);
        *new_sizes.entry(m.to.0).or_default() += 1;
    }
    let old: Vec<(i64, i64)> = if r.episodes.is_empty() {
        moves
            .iter()
            .filter(|m| m.from.0 == season)
            .map(|m| m.from)
            .collect()
    } else {
        r.episodes.iter().map(|e| (season, i64::from(*e))).collect()
    };
    if old.is_empty() {
        return None;
    }
    let mut groups: std::collections::BTreeMap<i64, Vec<u32>> = Default::default();
    for place in old {
        let (s, n) = to_of.get(&place).copied().unwrap_or(place);
        if let (Ok(s), Ok(n)) = (u32::try_from(s), u32::try_from(n)) {
            groups.entry(i64::from(s)).or_default().push(n);
        }
    }
    Some(
        groups
            .into_iter()
            .map(|(s, mut episodes)| {
                episodes.sort_unstable();
                episodes.dedup();
                let whole = r.episodes.is_empty()
                    && new_sizes.get(&s).copied().unwrap_or(0) == episodes.len();
                (s as u32, (!whole).then_some(episodes))
            })
            .collect(),
    )
}

impl RequestStore {
    /// Moves the open season requests of library series `series_id` after
    /// its episode rows moved (`moves`, every numbered row): each request
    /// then names the seasons and numbers its episodes have now. A request
    /// whose episodes now span seasons is split (copies with new ids); two
    /// requests that now name one season merge into the older one and the
    /// other is cancelled as a duplicate. The grab targets of the series
    /// follow too (see [`super::grab_regroup::remap_grabs`]). One
    /// transaction; the regroup itself runs the same work in its own
    /// transaction (the [`moss_catalog::RegroupHook`]).
    pub async fn remap_series(
        &self,
        series_id: &str,
        moves: &[moss_catalog::EpisodeMove],
        now: Timestamp,
    ) -> Result<(), db::Error> {
        let mut tx = self.db.begin().await?;
        remap_requests(&mut tx, series_id, moves, now).await?;
        super::grab_regroup::remap_grabs(&mut tx, series_id, moves).await?;
        tx.commit().await
    }
}

/// The request half of [`RequestStore::remap_series`], in `tx`. A request
/// merged into another and cancelled hands its grabs, its grab link and its
/// issues to the request that holds its episodes now.
async fn remap_requests(
    tx: &mut db::Tx,
    series_id: &str,
    moves: &[moss_catalog::EpisodeMove],
    now: Timestamp,
) -> Result<(), db::Error> {
    let Some(series) = tx
        .query("SELECT metadata_id, library_id FROM series WHERE id = ?")
        .bind(series_id)
        .fetch_optional_tx(tx)
        .await?
    else {
        return Ok(());
    };
    let metadata_id: Option<String> = series.get("metadata_id")?;
    let Some(metadata_id) = metadata_id.filter(|m| !m.is_empty()) else {
        return Ok(());
    };
    let library_id: String = series.get("library_id")?;
    let sql = format!(
        "SELECT {COLUMNS} FROM requests WHERE metadata_id = ? AND library_id = ? \
         AND season IS NOT NULL AND state IN ('pending', 'wanted', 'grabbed') \
         ORDER BY created_at, id"
    );
    let open: Vec<RequestRecord> = tx
        .query(&sql)
        .bind(metadata_id.as_str())
        .bind(library_id.as_str())
        .fetch_all_tx(tx)
        .await?
        .iter()
        .map(scan)
        .collect::<Result<_, _>>()?;
    // The final record of each season: the request that holds it, else
    // the oldest that names it (or a copy of that one when it already
    // holds another season).
    struct Final {
        from: usize,
        id: String,
        /// A new request, a copy of `from`.
        copy: bool,
        episodes: Option<Vec<u32>>,
        /// Every request merged into it asked for whole seasons.
        whole: bool,
    }
    // How many episodes each season holds after the moves.
    let mut sizes: std::collections::BTreeMap<u32, usize> = Default::default();
    for m in moves {
        if let Ok(season) = u32::try_from(m.to.0) {
            *sizes.entry(season).or_default() += 1;
        }
    }
    let mut finals: std::collections::BTreeMap<u32, Final> = Default::default();
    let mut kept: std::collections::HashSet<usize> = Default::default();
    // The request that now holds the episodes of each request, by index:
    // the first season its episodes went to.
    let mut heir: std::collections::HashMap<usize, String> = Default::default();
    let mut changed = false;
    // Where each request's episodes go, by new season.
    let mut placed: Vec<(usize, u32, Option<Vec<u32>>)> = Vec::new();
    for (k, r) in open.iter().enumerate() {
        let groups = match remap_request(r, moves) {
            Some(groups) => groups,
            None => vec![(
                r.season.unwrap_or(0),
                (!r.episodes.is_empty()).then(|| r.episodes.clone()),
            )],
        };
        let same = groups.len() == 1
            && groups[0].0 == r.season.unwrap_or(0)
            && groups[0].1.clone().unwrap_or_default() == r.episodes;
        changed |= !same;
        placed.extend(groups.into_iter().map(|(s, e)| (k, s, e)));
    }
    // The request that holds a season keeps it; else the oldest that
    // names it takes it.
    placed.sort_by_key(|(k, s, _)| (open[*k].season != Some(*s), *k));
    for (k, season, episodes) in placed {
        let r = &open[k];
        match finals.get_mut(&season) {
            Some(f) => {
                changed = true;
                heir.entry(k).or_insert_with(|| f.id.clone());
                f.whole &= r.episodes.is_empty();
                f.episodes = match (f.episodes.take(), episodes) {
                    (Some(mut a), Some(b)) => {
                        a.extend(b);
                        a.sort_unstable();
                        a.dedup();
                        // Whole seasons that join into one ask for
                        // the whole of it.
                        let full = sizes.get(&season).copied() == Some(a.len());
                        (!(f.whole && full)).then_some(a)
                    }
                    _ => None,
                };
            }
            None => {
                let copy = !kept.insert(k);
                let id = if copy {
                    moss_catalog::new_id()
                } else {
                    r.id.clone()
                };
                heir.entry(k).or_insert_with(|| id.clone());
                finals.insert(
                    season,
                    Final {
                        from: k,
                        id,
                        copy,
                        episodes,
                        whole: r.episodes.is_empty(),
                    },
                );
            }
        }
    }
    if !changed {
        return Ok(());
    }
    tx.announce(Change::asked(library_id.as_str()));
    for r in &open {
        tx.announce(Change::request(r.id.as_str(), r.user_id.as_str()));
    }
    for f in finals.values().filter(|f| f.copy) {
        tx.announce(Change::request(
            f.id.as_str(),
            open[f.from].user_id.as_str(),
        ));
    }
    let json = |e: &Option<Vec<u32>>| {
        e.as_ref()
            .filter(|e| !e.is_empty())
            .map(|e| serde_json::to_string(e).expect("numbers are JSON"))
    };
    // Copies first, so a cancelled request has its heir to hand over to.
    for (season, f) in finals.iter().filter(|(_, f)| f.copy) {
        let mut copy = open[f.from].clone();
        copy.id = f.id.clone();
        copy.season = Some(*season);
        copy.episodes = f.episodes.clone().unwrap_or_default();
        copy.grab_id = None;
        copy.job_id = None;
        copy.updated_at = now;
        // Out of the open-season index until every request is in place.
        let insert = format!(
            "INSERT INTO requests ({COLUMNS}) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        );
        tx.query(&insert)
            .bind(copy.id.as_str())
            .bind(copy.user_id.as_str())
            .bind(copy.metadata_id.as_str())
            .bind(copy.kind.as_str())
            .bind(copy.library_id.as_str())
            .bind(copy.profile_id.as_str())
            .bind(-1 - i64::from(*season))
            .bind(json(&f.episodes))
            .bind(copy.state.as_str())
            .bind(copy.reason.clone())
            .bind(copy.grab_id.clone())
            .bind(copy.approved_by.clone())
            .bind(copy.searched_at.map(|t| t.0))
            .bind(copy.created_at.0)
            .bind(copy.updated_at.0)
            .bind(serde_json::to_string(&copy.options).expect("options are JSON"))
            .bind(copy.job_id.clone())
            .bind(copy.retry_at.map(|t| t.0))
            .bind(i64::from(copy.retry_count))
            .execute_tx(tx)
            .await?;
    }
    for (k, r) in open.iter().enumerate() {
        if kept.contains(&k) {
            continue;
        }
        if let Some(heir) = heir.get(&k) {
            hand_over(tx, r, heir).await?;
        }
        tx.query(
            "UPDATE requests SET state = ?, reason = 'duplicate', updated_at = ? WHERE id = ?",
        )
        .bind(state::CANCELLED)
        .bind(now.0)
        .bind(r.id.as_str())
        .execute_tx(tx)
        .await?;
    }
    // Out of the open-season index first, then into place.
    for (n, k) in kept.iter().enumerate() {
        tx.query("UPDATE requests SET season = ? WHERE id = ?")
            .bind(-1_000_000 - n as i64)
            .bind(open[*k].id.as_str())
            .execute_tx(tx)
            .await?;
    }
    for (season, f) in &finals {
        tx.query("UPDATE requests SET season = ?, episodes = ?, updated_at = ? WHERE id = ?")
            .bind(i64::from(*season))
            .bind(json(&f.episodes))
            .bind(now.0)
            .bind(f.id.as_str())
            .execute_tx(tx)
            .await?;
    }
    Ok(())
}

/// Hands what links to request `r` (its grabs, its grab, the issues that
/// name it) to request `heir`, before `r` is cancelled as its duplicate.
async fn hand_over(tx: &mut db::Tx, r: &RequestRecord, heir: &str) -> Result<(), db::Error> {
    let moved = tx
        .query("UPDATE grabs SET request_id = ? WHERE request_id = ? RETURNING id")
        .bind(heir)
        .bind(r.id.as_str())
        .fetch_all_tx(tx)
        .await?;
    for row in &moved {
        tx.announce(Change::grab(row.get::<String>("id")?));
    }
    if let Some(grab) = &r.grab_id {
        tx.query("UPDATE requests SET grab_id = ? WHERE id = ? AND grab_id IS NULL")
            .bind(grab.as_str())
            .bind(heir)
            .execute_tx(tx)
            .await?;
        tx.query("UPDATE grabs SET request_id = ? WHERE id = ? AND request_id IS NULL")
            .bind(heir)
            .bind(grab.as_str())
            .execute_tx(tx)
            .await?;
        tx.announce(Change::grab(grab.as_str()));
    }
    tx.query("UPDATE issues SET request_id = ? WHERE request_id = ?")
        .bind(heir)
        .bind(r.id.as_str())
        .execute_tx(tx)
        .await?;
    Ok(())
}

#[async_trait::async_trait]
impl moss_catalog::RegroupHook for RequestStore {
    async fn regrouped(
        &self,
        tx: &mut db::Tx,
        series_id: &str,
        moves: &[moss_catalog::EpisodeMove],
    ) -> Result<(), db::Error> {
        remap_requests(tx, series_id, moves, Timestamp::now()).await?;
        super::grab_regroup::remap_grabs(tx, series_id, moves).await
    }
}

#[async_trait::async_trait]
impl moss_catalog::DeleteHook for RequestStore {
    async fn deleted(
        &self,
        tx: &mut db::Tx,
        deletion: &moss_catalog::Deletion,
    ) -> Result<(), db::Error> {
        cancel_deleted(tx, deletion).await
    }

    async fn purged(&self, tx: &mut db::Tx, purge: &moss_catalog::Purge) -> Result<(), db::Error> {
        reopen_purged(tx, purge).await
    }
}

/// What the purge of files that are gone from disk does to requests, in the
/// purge's transaction `tx`: an `available` request that no longer has what
/// it asked for goes back to `wanted`, with a reason that says what is gone,
/// and the sweep searches it. Its imported grabs that brought the lost files
/// no longer count as its own ([`Requests::coverage`] would still see the
/// files in them). An import made after the files were gone still counts: a
/// scan may not have seen its files yet.
///
/// When another open request of the title asks for the same season (or the
/// film), that one takes the lost episodes and this one is cancelled as its
/// duplicate, as when a regroup puts two requests on one season.
async fn reopen_purged(tx: &mut db::Tx, purge: &moss_catalog::Purge) -> Result<(), db::Error> {
    use moss_catalog::Deleted;
    let (metadata_id, kind, lost): (_, _, &[(u32, u32)]) = match &purge.gone {
        Deleted::FilmFiles { metadata_id, .. } => (metadata_id, "movie", &[]),
        Deleted::Episodes {
            metadata_id,
            episodes,
            ..
        } => (metadata_id, "episode", episodes),
        Deleted::Film { .. } | Deleted::Show { .. } | Deleted::Library { .. } => return Ok(()),
    };
    let sql = format!(
        "SELECT {COLUMNS} FROM requests WHERE library_id = ? AND metadata_id = ? AND kind = ? \
         AND state IN ('pending', 'wanted', 'grabbed', 'available') ORDER BY created_at, id"
    );
    let rows = tx
        .query(&sql)
        .bind(purge.library_id.as_str())
        .bind(metadata_id.as_str())
        .bind(kind)
        .fetch_all_tx(tx)
        .await?;
    let records = rows.iter().map(scan).collect::<Result<Vec<_>, _>>()?;
    let (mut open, available): (Vec<RequestRecord>, Vec<RequestRecord>) =
        records.into_iter().partition(RequestRecord::is_open);
    let lost = aired(tx, purge, metadata_id, lost).await?;
    for mut r in available {
        let grabs = imported_grabs(tx, &r).await?;
        let (old, newer): (Vec<_>, Vec<_>) = grabs
            .into_iter()
            .partition(|(_, _, at)| *at <= purge.removed_at);
        let hit: Vec<(u32, u32)> = lost
            .iter()
            .copied()
            .filter(|&(season, number)| r.asks_for(season, number))
            .filter(|&place| !newer.iter().any(|(_, target, _)| names(target, place)))
            .collect();
        let gone = if kind == "movie" {
            newer.is_empty()
        } else {
            !hit.is_empty()
        };
        if !gone {
            continue;
        }
        r.updated_at = purge.at;
        let holder = open.iter_mut().find(|o| {
            o.season == r.season || (o.season.is_none() && r.season.is_some_and(|s| s > 0))
        });
        if let Some(holder) = holder {
            let numbers: Vec<u32> = hit.iter().map(|&(_, number)| number).collect();
            if holder.season == r.season && !holder.episodes.is_empty() && !numbers.is_empty() {
                holder.episodes = widen(&holder.episodes, &numbers);
                tx.query("UPDATE requests SET episodes = ?, updated_at = ? WHERE id = ?")
                    .bind(serde_json::to_string(&holder.episodes).expect("numbers are JSON"))
                    .bind(purge.at.0)
                    .bind(holder.id.as_str())
                    .execute_tx(tx)
                    .await?;
                tx.announce(Change::request(holder.id.as_str(), holder.user_id.as_str()));
            }
            r.state = state::CANCELLED.into();
            r.reason = Some("duplicate".into());
        } else {
            for (id, _, _) in &old {
                tx.query("UPDATE grabs SET request_id = NULL WHERE id = ?")
                    .bind(id.as_str())
                    .execute_tx(tx)
                    .await?;
                tx.announce(Change::grab(id.as_str()));
            }
            r.grab_id = r.grab_id.filter(|g| !old.iter().any(|(id, _, _)| id == g));
            r.state = state::WANTED.into();
            r.reason = Some(gone_reason(&r, &hit));
        }
        tx.query(
            "UPDATE requests SET state = ?, reason = ?, grab_id = ?, updated_at = ? WHERE id = ?",
        )
        .bind(r.state.as_str())
        .bind(r.reason.clone())
        .bind(r.grab_id.clone())
        .bind(r.updated_at.0)
        .bind(r.id.as_str())
        .execute_tx(tx)
        .await?;
        tx.announce(Change::request(r.id.as_str(), r.user_id.as_str()));
        // An available request that waits again, or one that went.
        tx.announce(Change::asked(r.library_id.as_str()));
        if r.is_open() {
            open.push(r);
        }
    }
    Ok(())
}

/// Why a request is wanted again: `the film's file is gone from disk`, or
/// `E3–E5 are gone from disk` (with the season when `r` names none).
fn gone_reason(r: &RequestRecord, hit: &[(u32, u32)]) -> String {
    if r.kind == "movie" {
        return "the film's file is gone from disk".into();
    }
    let verb = if hit.len() == 1 { "is" } else { "are" };
    let mut seasons: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
    for &(season, number) in hit {
        seasons.entry(season).or_default().push(number);
    }
    let what: Vec<String> = seasons
        .iter()
        .map(|(season, numbers)| match r.season {
            Some(_) => episode_ranges(numbers),
            None => format!("Season {season} {}", episode_ranges(numbers)),
        })
        .collect();
    format!("{} {verb} gone from disk", what.join(", "))
}

/// The `lost` episodes of the purged show that have aired: a request does
/// not wait for the others ([`Coverage`]).
async fn aired(
    tx: &mut db::Tx,
    purge: &moss_catalog::Purge,
    metadata_id: &str,
    lost: &[(u32, u32)],
) -> Result<Vec<(u32, u32)>, db::Error> {
    if lost.is_empty() {
        return Ok(Vec::new());
    }
    let rows = tx
        .query(
            "SELECT se.number AS season, e.number FROM episodes e \
             JOIN seasons se ON se.id = e.season_id JOIN series s ON s.id = e.series_id \
             WHERE s.library_id = ? AND s.metadata_id = ? \
             AND e.air_date <> '' AND SUBSTR(e.air_date, 1, 10) <= ?",
        )
        .bind(purge.library_id.as_str())
        .bind(metadata_id)
        .bind(purge.at.rfc3339().chars().take(10).collect::<String>())
        .fetch_all_tx(tx)
        .await?;
    let mut aired = std::collections::HashSet::new();
    for row in &rows {
        aired.insert((row.get::<i64>("season")?, row.get::<i64>("number")?));
    }
    Ok(lost
        .iter()
        .copied()
        .filter(|&(s, n)| aired.contains(&(i64::from(s), i64::from(n))))
        .collect())
}

/// The imported grabs `r` holds (see [`Requests::grabs_of`]): id, target and
/// when each was imported.
async fn imported_grabs(
    tx: &mut db::Tx,
    r: &RequestRecord,
) -> Result<Vec<(String, serde_json::Value, Timestamp)>, db::Error> {
    let rows = tx
        .query(
            "SELECT id, target, updated_at FROM grabs WHERE state = ? \
             AND (request_id = ? OR (id = ? AND request_id IS NULL))",
        )
        .bind(super::grab::state::IMPORTED)
        .bind(r.id.as_str())
        .bind(r.grab_id.clone().unwrap_or_default())
        .fetch_all_tx(tx)
        .await?;
    rows.iter()
        .map(|row| {
            let target: Option<String> = row.get("target")?;
            Ok((
                row.get("id")?,
                target
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_default(),
                Timestamp(row.get("updated_at")?),
            ))
        })
        .collect()
}

/// Whether a grab `target` of a show names the episode `(season, number)`:
/// in its list, or by its whole season.
fn names(target: &serde_json::Value, (season, number): (u32, u32)) -> bool {
    let of = |v: &serde_json::Value, key: &str| v.get(key).and_then(serde_json::Value::as_u64);
    let whole = of(target, "season");
    match target.get("episodes").and_then(serde_json::Value::as_array) {
        Some(listed) if !listed.is_empty() => listed.iter().any(|e| {
            of(e, "season").or(whole) == Some(u64::from(season))
                && of(e, "number") == Some(u64::from(number))
        }),
        _ => whole == Some(u64::from(season)),
    }
}

/// What an administrator's delete does to requests, in the delete's
/// transaction `tx`: an `available` request no longer has what it asked
/// for, so it becomes `cancelled`, with a reason that says what was deleted,
/// by whom and when ([`deleted_reason`]). It is not searched again, and the
/// title can be requested again. A request in another state is left as it
/// is: an open one goes on searching for what it still misses.
async fn cancel_deleted(
    tx: &mut db::Tx,
    deletion: &moss_catalog::Deletion,
) -> Result<(), db::Error> {
    use moss_catalog::Deleted;
    let title = match &deletion.deleted {
        Deleted::Film { metadata_id } | Deleted::FilmFiles { metadata_id, .. } => {
            Some((metadata_id, "movie"))
        }
        Deleted::Show { metadata_id } | Deleted::Episodes { metadata_id, .. } => {
            Some((metadata_id, "episode"))
        }
        Deleted::Library { .. } => None,
    };
    let mut sql = format!("SELECT {COLUMNS} FROM requests WHERE library_id = ? AND state = ?");
    if title.is_some() {
        sql.push_str(" AND metadata_id = ? AND kind = ?");
    }
    sql.push_str(" ORDER BY created_at, id");
    let mut query = tx
        .query(&sql)
        .bind(deletion.library_id.as_str())
        .bind(state::AVAILABLE);
    if let Some((metadata_id, kind)) = title {
        query = query.bind(metadata_id.as_str()).bind(kind);
    }
    let rows = query.fetch_all_tx(tx).await?;
    for row in &rows {
        let r = scan(row)?;
        let Some(reason) = deleted_reason(&r, deletion) else {
            continue;
        };
        tx.query(
            "UPDATE requests SET state = ?, reason = ?, updated_at = ? WHERE id = ? AND state = ?",
        )
        .bind(state::CANCELLED)
        .bind(reason)
        .bind(deletion.by.at.0)
        .bind(r.id.as_str())
        .bind(state::AVAILABLE)
        .execute_tx(tx)
        .await?;
        tx.announce(Change::request(r.id.as_str(), r.user_id.as_str()));
    }
    Ok(())
}

/// The reason an `available` request `r` is cancelled by `deletion`, such as
/// `the film was deleted from the library by Alice on 2026-12-17` or
/// `E3–E5 were deleted from the library by Alice on 2026-12-17`; `None`
/// when the deleted episodes are none that `r` asks for.
fn deleted_reason(r: &RequestRecord, deletion: &moss_catalog::Deletion) -> Option<String> {
    use moss_catalog::Deleted;
    let rfc = deletion.by.at.rfc3339();
    let by = format!(
        "by {} on {}",
        deletion.by.name,
        rfc.get(..10).unwrap_or(&rfc)
    );
    Some(match &deletion.deleted {
        Deleted::Film { .. } => format!("the film was deleted from the library {by}"),
        Deleted::FilmFiles { files: 1, .. } => format!("the film's file was deleted {by}"),
        Deleted::FilmFiles { files, .. } => format!("the film's {files} files were deleted {by}"),
        Deleted::Show { .. } => format!("the show was deleted from the library {by}"),
        Deleted::Library { name } => format!("the library {name} was deleted {by}"),
        Deleted::Episodes {
            episodes,
            emptied_seasons,
            ..
        } => {
            let hit: Vec<(u32, u32)> = episodes
                .iter()
                .copied()
                .filter(|&(s, e)| r.asks_for(s, e))
                .collect();
            if hit.is_empty() {
                return None;
            }
            let mut verb = if hit.len() == 1 { "was" } else { "were" };
            let what = match r.season {
                Some(0) if r.episodes.is_empty() && emptied_seasons.contains(&0) => {
                    return Some(format!("the specials were deleted from the library {by}"));
                }
                Some(s) if r.episodes.is_empty() && emptied_seasons.contains(&s) => {
                    return Some(format!("Season {s} was deleted from the library {by}"));
                }
                Some(_) => {
                    let numbers: Vec<u32> = hit.iter().map(|&(_, e)| e).collect();
                    episode_ranges(&numbers)
                }
                None => {
                    let mut parts = Vec::new();
                    let mut seasons: Vec<u32> = hit.iter().map(|&(s, _)| s).collect();
                    seasons.dedup();
                    if let [season] = seasons[..] {
                        if emptied_seasons.contains(&season) {
                            verb = "was";
                        }
                    }
                    for season in seasons {
                        if emptied_seasons.contains(&season) {
                            parts.push(format!("Season {season}"));
                        } else {
                            let numbers: Vec<u32> = hit
                                .iter()
                                .filter(|&&(s, _)| s == season)
                                .map(|&(_, e)| e)
                                .collect();
                            parts.push(format!("Season {season} {}", episode_ranges(&numbers)));
                        }
                    }
                    parts.join(", ")
                }
            };
            format!("{what} {verb} deleted from the library {by}")
        }
    })
}

/// What someone asks for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewRequest {
    /// The titles_metadata row of a film or a series.
    pub metadata_id: String,
    /// The library it goes into; empty takes the default library of the
    /// title's kind (see [`Requests::default_library`]).
    pub library_id: String,
    /// The quality profile; `None` takes the library's default profile,
    /// else the server's default profile.
    pub profile_id: Option<String>,
    /// One season (series only), with `episodes`.
    pub season: Option<u32>,
    /// Episode numbers of `season`; empty asks for the whole season.
    pub episodes: Vec<u32>,
    /// Several whole seasons (series only); one request is made per season.
    /// With neither `season` nor `seasons`, every season but the specials.
    pub seasons: Vec<u32>,
    /// The other options; their defaults when left out.
    pub options: TitleOptions,
}

/// Who acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    /// The user id.
    pub id: String,
    /// Whether the user is an administrator.
    pub is_admin: bool,
}

/// What [`Requests::store_request`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Created {
    /// The records that answer the request, by season: made, widened, or
    /// already open and covering what was asked.
    pub records: Vec<RequestRecord>,
    /// The wanted records made or widened, which the later step
    /// ([`Requests::follow_up`]) takes.
    pub follow: Vec<String>,
    /// The records made or widened (any state).
    pub changed: Vec<String>,
    /// Whether this request added the title to the library.
    pub title_added: bool,
    /// Whether a later step runs (search, and the split of a request with
    /// no season).
    pub searching: bool,
}

impl Created {
    /// Whether this call stored or widened a record (false: open requests
    /// already covered everything asked).
    pub fn changed_any(&self) -> bool {
        !self.changed.is_empty()
    }
}

/// How [`Requests::place`] answered a season.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// A new record.
    Made,
    /// An open record, with more episodes now.
    Widened,
    /// An open record that already covered it.
    Covered,
}

/// A request that cannot be made or changed.
#[derive(Debug, Error, PartialEq)]
pub enum RequestError {
    /// No such title.
    #[error("request: no such title")]
    NoTitle,
    /// No such library.
    #[error("request: no such library")]
    NoLibrary,
    /// No such quality profile, or none exists.
    #[error("request: no quality profile")]
    NoProfile,
    /// The title does not fit the library or the fields (a season for a
    /// film, a film for a show library).
    #[error("request: {0}")]
    Mismatch(String),
    /// No such request, or not the caller's.
    #[error("request: not found")]
    NotFound,
    /// The request is not in a state that allows this.
    #[error("request: it is {0}")]
    WrongState(String),
    /// A field that breaks a rule: the field and why.
    #[error("request: {1}")]
    Invalid(&'static str, String),
    /// The picked folder already holds files that are not the title's: the
    /// folder.
    #[error("request: the folder {0:?} is taken")]
    FolderTaken(String),
    /// The film already has an open request in the library: the request and
    /// whose it is. Only its owner and an administrator learn which.
    #[error("request: the film already has an open request")]
    Exists { id: String, owner: String },
    /// A store failed.
    #[error("request: {0}")]
    Store(String),
}

/// What an open request of another user asks for, without who asked or which
/// request it is: the caller cannot ask for it again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct AskedByOthers {
    /// The titles_metadata row.
    pub metadata_id: String,
    /// The library it goes into.
    pub library_id: String,
    /// The season of a series; `None` for a film, or for every season but the
    /// specials.
    pub season: Option<u32>,
}

/// What a caller may pick when requesting a title, with the defaults: the
/// `GET /api/v1/requests/options` answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RequestOptions {
    /// The titles_metadata row.
    pub metadata_id: String,
    /// `movie` or `series`.
    pub kind: String,
    /// Whether the caller may pick the options beyond the library and the
    /// seasons (`request_advanced`). Without it the lists below are empty.
    pub advanced: bool,
    /// Whether the caller's request waits for an administrator. Else it is
    /// searched at once.
    pub needs_approval: bool,
    /// The libraries of the title's kind the caller may see, by name.
    pub libraries: Vec<LibraryChoice>,
    /// The quality profiles, by name.
    pub profiles: Vec<NamedChoice>,
    /// The enabled download clients the title's tags allow, by priority
    /// then name. `default` marks the one an unpinned grab picks for each
    /// protocol.
    pub clients: Vec<ClientChoice>,
    /// Every tag in use on a title, an indexer or a client, sorted.
    pub tags: Vec<String>,
    /// The seasons of a series in the default library (see
    /// [`LibraryChoice::seasons`]; empty for a film).
    pub seasons: Vec<SeasonFacts>,
    /// The values a request that leaves a field out gets.
    pub defaults: OptionDefaults,
}

/// A library a request may go into.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LibraryChoice {
    /// The library id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The profile a request into it gets by default.
    pub profile_id: Option<String>,
    /// Whether it is the default library.
    pub default: bool,
    /// The seasons of a series as a request into this library names them:
    /// the library series' own seasons, in its episode order, when the
    /// title is in it, else the guide's (empty for a film).
    pub seasons: Vec<SeasonFacts>,
}

/// A quality profile.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NamedChoice {
    /// The id.
    pub id: String,
    /// The name.
    pub name: String,
    /// Whether it is the default (of the default library).
    pub default: bool,
}

/// A download client a request may pin.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClientChoice {
    /// The id.
    pub id: String,
    /// The name.
    pub name: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
    /// Whether an unpinned grab of this protocol picks it.
    pub default: bool,
}

/// The defaults of a request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OptionDefaults {
    /// The default library; `None` when the caller may see none of the kind.
    pub library_id: Option<String>,
    /// The default library's profile.
    pub profile_id: Option<String>,
    /// Always `None`: the client is picked per release by the tag rule and
    /// priority (`clients[].default`).
    pub client_id: Option<String>,
    /// No tags are added.
    pub tags: Vec<String>,
    /// `None`: the naming engine's folder.
    pub folder: Option<String>,
    /// Search when the request is made.
    pub search: bool,
    /// Series: `all`.
    pub monitor: Option<String>,
    /// Always `None`: left out, it follows the seasons asked for (see
    /// [`TitleOptions::new_seasons_default`]).
    pub monitor_new_seasons: Option<String>,
    /// Series: `standard`.
    pub series_type: Option<String>,
    /// Film: `released`.
    pub minimum_availability: Option<String>,
    /// Series: every season but the specials.
    pub seasons: Vec<u32>,
}

/// The profile of a request or title that names none: the library's
/// default (`defaults`), else the server's default profile. `None` when
/// there is no profile at all. Never chosen by name, so a rename changes
/// nothing.
pub async fn default_profile_id(
    quality: &QualityStore,
    defaults: Option<&crate::clients::store::Store>,
    library_id: &str,
) -> Result<Option<String>, String> {
    if let Some(store) = defaults {
        if let Some(id) = store
            .library_profile(library_id)
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok(Some(id));
        }
    }
    quality.default_profile().await.map_err(|e| e.to_string())
}

/// The ids of the open requests (pending, wanted or grabbed) whose
/// options pin the download client `client_id`. A delete of the client, or
/// a change of its protocol, is refused while there are some: their grabs
/// would fail.
pub async fn requests_pinning(
    db: &moss_platform::db::Db,
    client_id: &str,
) -> Result<Vec<String>, moss_platform::db::Error> {
    let rows = db
        .query(
            "SELECT id, options FROM requests WHERE state IN (?, ?, ?) AND options IS NOT NULL \
             ORDER BY created_at, id",
        )
        .bind(state::PENDING)
        .bind(state::WANTED)
        .bind(state::GRABBED)
        .fetch_all(db)
        .await?;
    let mut out = Vec::new();
    for row in &rows {
        let options: String = row.get("options")?;
        let pinned = serde_json::from_str::<TitleOptions>(&options)
            .ok()
            .and_then(|o| o.client_id)
            .is_some_and(|c| c == client_id);
        if pinned {
            out.push(row.get("id")?);
        }
    }
    Ok(out)
}

/// Whether `err` is a unique-index violation (here: a second open request
/// for one title, library and season).
fn is_unique_violation(err: &db::Error) -> bool {
    let m = err.to_string().to_lowercase();
    m.contains("unique") || m.contains("duplicate key")
}

/// The union of two episode lists of one season; an empty list is the whole
/// season and wins.
fn widen(have: &[u32], more: &[u32]) -> Vec<u32> {
    if have.is_empty() || more.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<u32> = have.iter().chain(more).copied().collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn store_err(e: impl std::fmt::Display) -> RequestError {
    RequestError::Store(e.to_string())
}

/// What a request has of what it asks for: its aired episodes (a film
/// counts as one), and how many have a live file or an imported grab of
/// the request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Coverage {
    /// Aired episodes asked for.
    pub total: u32,
    /// Those with a live file or an imported grab of the request.
    pub covered: u32,
    /// The numbers of the others, in order.
    pub missing: Vec<u32>,
}

impl Coverage {
    /// Every aired episode is covered (and one has aired).
    pub fn complete(&self) -> bool {
        self.total > 0 && self.covered >= self.total
    }

    /// The reason of a request that still misses episodes, such as
    /// `No release found yet for 4 of 12 episodes (E2–E5)`.
    pub fn missing_text(&self) -> String {
        if self.total == 0 {
            return "none of the requested episodes has aired yet".into();
        }
        if self.missing.is_empty() {
            return "no release found yet".into();
        }
        let n = self.missing.len();
        let noun = if self.total == 1 {
            "episode"
        } else {
            "episodes"
        };
        format!(
            "No release found yet for {n} of {} {noun} ({})",
            self.total,
            episode_ranges(&self.missing)
        )
    }
}

/// `2, 3, 4, 5, 7` as `E2–E5, E7`.
fn episode_ranges(numbers: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < numbers.len() {
        let start = numbers[i];
        let mut end = start;
        while i + 1 < numbers.len() && numbers[i + 1] == end + 1 {
            i += 1;
            end = numbers[i];
        }
        parts.push(if end == start {
            format!("E{start}")
        } else {
            format!("E{start}\u{2013}E{end}")
        });
        i += 1;
    }
    parts.join(", ")
}

/// The note of a request whose release waits (`super::holds`).
const HELD_NOTE: &str = "a release was found and waits before it is downloaded";

/// Why a request search grabbed nothing, from its last search.
fn search_note(result: &JobResult) -> Option<String> {
    if result.held > 0 {
        return Some(HELD_NOTE.into());
    }
    let last = result.searches.last()?;
    Some(match last.outcome {
        OutcomeKind::NoResults => "no releases were found".into(),
        OutcomeKind::NothingAccepted => "no release was accepted".into(),
        OutcomeKind::GrabFailed => last
            .message
            .clone()
            .unwrap_or_else(|| "the grab failed".into()),
        OutcomeKind::Held => HELD_NOTE.into(),
        OutcomeKind::Grabbed => return None,
    })
}

/// What a search of a title that is not in a library did.
enum Took {
    /// It sent a release to a client; the grab's id.
    Grabbed(String),
    /// A release waits until then.
    Held(Timestamp),
}

/// Which requests [`RequestStore::list`] reads.
#[derive(Debug, Default, Clone, Copy)]
pub struct ListFilter<'a> {
    /// Only this user's; `None` reads everyone's.
    pub user_id: Option<&'a str>,
    /// Only requests in these states (see [`state`]); empty reads all.
    pub states: &'a [&'a str],
    /// At most this many.
    pub limit: Option<u32>,
}

/// What [`RequestStore::list`] read.
#[derive(Debug)]
pub struct Listed {
    /// The requests, at most the filter's limit.
    pub items: Vec<RequestRecord>,
    /// How many requests the filter picks, before its limit.
    pub total: i64,
}

/// Runs requests.
pub struct Requests {
    store: RequestStore,
    /// Whether a user's request waits for an administrator.
    approval: std::sync::atomic::AtomicBool,
    titles: Arc<dyn Titles>,
    libraries: Arc<dyn Libraries>,
    quality: QualityStore,
    searcher: Searcher,
    grabber: Grabber,
    /// Libraries' default profiles.
    defaults: Option<crate::clients::store::Store>,
    /// Fetches the details of a title only seen in a search.
    details: Option<Arc<dyn TitleDetails>>,
    /// Fetches a requested title's art, so the request shows it.
    art: Option<Arc<dyn TitleArt>>,
    /// The titles whose details were fetched, so each is fetched once.
    detailed: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Which libraries a user may see; `None` lets everyone see all.
    access: Option<Arc<dyn moss_platform::identity::Access>>,
    /// Runs searches as `request-search` jobs; `None` searches inline.
    jobs: Option<Arc<Scheduler>>,
    /// Where the follow-up steps and queued searches run.
    background: moss_platform::background::Background,
    /// This service's searches.
    searches: Arc<Searches>,
    /// Serializes the adds of titles to libraries, so two requests made at
    /// once do not make two rows for one title.
    add_title: tokio::sync::Mutex<()>,
}

impl Requests {
    /// A request service.
    pub fn new(
        store: RequestStore,
        titles: Arc<dyn Titles>,
        libraries: Arc<dyn Libraries>,
        quality: QualityStore,
        searcher: Searcher,
        grabber: Grabber,
        background: moss_platform::background::Background,
    ) -> Requests {
        Requests {
            store,
            approval: std::sync::atomic::AtomicBool::new(true),
            titles,
            libraries,
            quality,
            searcher,
            grabber,
            defaults: None,
            details: None,
            art: None,
            detailed: std::sync::Mutex::new(std::collections::HashSet::new()),
            access: None,
            jobs: None,
            background,
            searches: Arc::default(),
            add_title: tokio::sync::Mutex::new(()),
        }
    }

    /// Whether request `id` is being searched now (also while its
    /// `request-search` job waits to run).
    pub fn is_searching(&self, id: &str) -> bool {
        self.searches.jobs().contains_key(id)
            || self.searches.searching().get(id).is_some_and(|n| *n > 0)
    }

    /// Marks `ids` as searched until the guard drops.
    pub fn mark_searching<I: IntoIterator<Item = S>, S: Into<String>>(&self, ids: I) -> Searching {
        self.searches.mark(ids)
    }

    /// Every request id being searched now, for tests.
    #[cfg(test)]
    pub fn searching_ids(&self) -> Vec<String> {
        self.searches.searching().keys().cloned().collect()
    }

    /// Adds title `metadata_id` to library `library_id` through
    /// [`Titles::add_to_library`], one add at a time.
    async fn add_to_library(
        &self,
        metadata_id: &str,
        library_id: &str,
    ) -> Result<Option<(LibraryTitle, bool)>, String> {
        let _held = self.add_title.lock().await;
        self.titles.add_to_library(metadata_id, library_id).await
    }

    /// Runs searches as `request-search` jobs on `scheduler`. Call
    /// [`Self::register_jobs`] once the service is in an `Arc`, before the
    /// scheduler runs.
    pub fn with_jobs(mut self, scheduler: Arc<Scheduler>) -> Requests {
        self.jobs = Some(scheduler);
        self
    }

    /// Adds the [`KIND_RUN`] kind to the scheduler of [`Self::with_jobs`].
    /// One attempt only: a retry would grab again what the first run
    /// grabbed. The scheduler refuses it once it runs.
    pub fn register_jobs(self: &Arc<Self>) -> tasks::Result<()> {
        let Some(scheduler) = &self.jobs else {
            return Err(tasks::Error::message(
                "requests: no scheduler to run jobs on",
            ));
        };
        let me = Arc::downgrade(self);
        scheduler.register(Kind {
            max_attempts: 1,
            no_progress: NO_PROGRESS,
            ..Kind::new(KIND_RUN, move |task, rt| {
                let me = me.clone();
                Box::pin(async move {
                    let payload: JobPayload = task
                        .payload
                        .clone()
                        .and_then(|p| serde_json::from_value(p).ok())
                        .ok_or_else(|| {
                            TaskFailure::plain("request search: the task has no request")
                        })?;
                    let requests = me.upgrade().ok_or_else(|| {
                        TaskFailure::plain("request search: requests are not running")
                    })?;
                    if let Err(e) = requests.store.set_job(&payload.request_id, &task.job_id).await {
                        tracing::warn!(request = %payload.request_id, error = %e, "requests: cannot save the job");
                    }
                    let report = {
                        let rt = rt.clone();
                        move |r: &JobResult| rt.report(tasks::to_raw(r))
                    };
                    let result = requests.job(&payload.request_id, &report).await;
                    rt.report(tasks::to_raw(&result));
                    rt.set_result(|_| tasks::to_raw(&result)).await;
                    Ok(())
                })
            })
        })
    }

    /// Limits the libraries a user who is not an administrator may request
    /// into to those `access` lets them see.
    pub fn with_access(mut self, access: Arc<dyn moss_platform::identity::Access>) -> Requests {
        self.access = Some(access);
        self
    }

    /// Judges releases by the limits in `rules`.
    pub fn with_rules(mut self, rules: super::live_rules::LiveRules) -> Requests {
        self.searcher = self.searcher.with_rules(rules);
        self
    }

    /// Follows what came of a release that waited for request `id`: the
    /// request's state follows its grabs, with `note` as the reason while
    /// something is missing.
    pub(super) async fn hold_settled(&self, id: &str, note: Option<String>) {
        match self.store.get(id).await {
            Ok(Some(r)) => {
                self.recompute(r, None, note).await;
            }
            Ok(None) => {}
            Err(e) => {
                tracing::error!(request = %id, error = %e, "requests: cannot read the request");
            }
        }
    }

    /// Attaches the built-in Usenet downloaders to this service's grabber.
    pub fn with_usenet(
        mut self,
        usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    ) -> Requests {
        self.grabber = self.grabber.with_usenet(usenet);
        self
    }

    /// The grabber (its client store).
    pub fn grabber(&self) -> &Grabber {
        &self.grabber
    }

    /// Fetches a title's details from `details` before its first search
    /// when the row lacks them.
    pub fn with_title_details(mut self, details: Arc<dyn TitleDetails>) -> Requests {
        self.details = Some(details);
        self
    }

    /// Queues the download of a title's art on `art` when it is requested.
    pub fn with_title_art(mut self, art: Arc<dyn TitleArt>) -> Requests {
        self.art = Some(art);
        self
    }

    /// Reads libraries' default profiles from `store`.
    pub fn with_library_defaults(mut self, store: crate::clients::store::Store) -> Requests {
        self.defaults = Some(store);
        self
    }

    /// The service over one database and the catalog, with the real
    /// indexer and client HTTP clients. Its background work runs on
    /// `background`.
    pub fn from_db(
        db: Db,
        catalog: Arc<moss_catalog::Store>,
        background: moss_platform::background::Background,
        waker: super::poll::PollWaker,
    ) -> Requests {
        let clients = crate::clients::store::Store::new(db.clone());
        let quality = QualityStore::new(db.clone());
        Requests::new(
            RequestStore::new(db.clone()),
            Arc::clone(&catalog) as Arc<dyn Titles>,
            catalog as Arc<dyn Libraries>,
            quality.clone(),
            Searcher::new(
                clients.clone(),
                quality,
                moss_download::indexer::Outbound::new(),
            ),
            Grabber::new(clients.clone(), super::grab::GrabStore::new(db), waker),
            background,
        )
        .with_library_defaults(clients)
    }

    /// Sets whether a user's request waits for an administrator
    /// (`KOWNIP_ACQUISITION_REQUIRE_APPROVAL`).
    pub fn set_approval(&self, on: bool) {
        self.approval
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    fn approval(&self) -> bool {
        self.approval.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether a request that `actor` makes now waits for an administrator.
    fn needs_approval(&self, actor: &Actor) -> bool {
        !actor.is_admin && self.approval()
    }

    /// The request art kinds (see [`REQUEST_ART`]) stored for each of the
    /// titles `ids`, in one read.
    pub async fn title_art(
        &self,
        ids: &[&str],
    ) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        self.titles.stored_art(&ids).await
    }

    /// The store, for the routes.
    pub fn store(&self) -> &RequestStore {
        &self.store
    }

    /// The facts of the title `metadata_id`; `None` when there is none.
    pub async fn title_facts(&self, metadata_id: &str) -> Result<Option<TitleFacts>, String> {
        self.titles.title(metadata_id).await
    }

    /// The title and year of each of `metadata_ids` that still exists. A
    /// title that cannot be read is left out.
    pub async fn title_names(
        &self,
        metadata_ids: &[&str],
    ) -> std::collections::HashMap<String, (String, Option<u16>)> {
        let mut out = std::collections::HashMap::new();
        for id in metadata_ids {
            if out.contains_key(*id) {
                continue;
            }
            if let Ok(Some(t)) = self.titles.title(id).await {
                out.insert(id.to_string(), (t.title, t.year));
            }
        }
        out
    }

    /// Whether a library of `library_kind` takes a title of `title_kind`.
    fn fits(title_kind: &str, library_kind: &str) -> bool {
        if title_kind == moss_catalog::TITLE_MOVIE {
            library_kind == "movies"
        } else {
            library_kind != "movies"
        }
    }

    /// The ids of the libraries `actor` may see; `None` is every library
    /// (an administrator, or no access rules).
    async fn visible(
        &self,
        actor: &Actor,
    ) -> Result<Option<std::collections::HashSet<String>>, RequestError> {
        match &self.access {
            Some(access) if !actor.is_admin => Ok(Some(
                access
                    .libraries(&actor.id)
                    .await
                    .map_err(store_err)?
                    .into_iter()
                    .collect(),
            )),
            _ => Ok(None),
        }
    }

    /// The default library of a title of `title_kind` among `libraries`
    /// (the ones `actor` may see, from [`Self::libraries_for`]): the stored
    /// default of that kind when it is among them, else the only one. `None`
    /// when there is no such library or the choice is not clear: the
    /// request must then name one. Never chosen by name, so a rename changes
    /// nothing.
    async fn default_library(
        &self,
        title_kind: &str,
        libraries: &[LibraryInfo],
    ) -> Result<Option<String>, RequestError> {
        let kind = if title_kind == moss_catalog::TITLE_MOVIE {
            "movies"
        } else {
            "shows"
        };
        if let Some(store) = &self.defaults {
            let stored = store.default_library(kind).await.map_err(store_err)?;
            if let Some(id) = stored.filter(|id| libraries.iter().any(|l| &l.id == id)) {
                return Ok(Some(id));
            }
        }
        Ok(match libraries {
            [only] => Some(only.id.clone()),
            _ => None,
        })
    }

    /// What the open requests of users other than `actor` ask for in the
    /// libraries `actor` may see, each once. A request for some episodes of a
    /// season is not listed: the season can still be asked for, and that
    /// widens it (see [`Self::place`]).
    pub async fn asked_by_others(&self, actor: &Actor) -> Result<Vec<AskedByOthers>, RequestError> {
        let visible = self.visible(actor).await?;
        let listed = self
            .store
            .list(&ListFilter {
                user_id: None,
                states: &[state::PENDING, state::WANTED, state::GRABBED],
                limit: None,
            })
            .await
            .map_err(store_err)?;
        let asked: std::collections::BTreeSet<AskedByOthers> = listed
            .items
            .into_iter()
            .filter(|r| r.user_id != actor.id && r.episodes.is_empty())
            .filter(|r| visible.as_ref().is_none_or(|v| v.contains(&r.library_id)))
            .map(|r| AskedByOthers {
                metadata_id: r.metadata_id,
                library_id: r.library_id,
                season: r.season,
            })
            .collect();
        Ok(asked.into_iter().collect())
    }

    /// The libraries of a title of `title_kind` that `actor` may see, by
    /// name (for display only; [`Self::default_library`] picks the default).
    async fn libraries_for(
        &self,
        actor: &Actor,
        title_kind: &str,
    ) -> Result<Vec<LibraryInfo>, RequestError> {
        let visible = self.visible(actor).await?;
        let mut out: Vec<LibraryInfo> = self
            .libraries
            .libraries()
            .await
            .map_err(store_err)?
            .into_iter()
            .filter(|l| Self::fits(title_kind, &l.kind))
            .filter(|l| visible.as_ref().is_none_or(|v| v.contains(&l.id)))
            .collect();
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    }

    /// The seasons of the series `metadata_id` as a request into
    /// `library_id` names them (see [`Titles::seasons`]), from what is
    /// stored only (no provider call); empty when nothing is stored.
    pub async fn stored_seasons(
        &self,
        metadata_id: &str,
        library_id: Option<&str>,
    ) -> Result<Vec<SeasonFacts>, RequestError> {
        self.titles
            .seasons(metadata_id, library_id)
            .await
            .map_err(store_err)
    }

    /// The seasons of the series `metadata_id` as a request into
    /// `library_id` names them: from what is stored, else from its guide
    /// fetched from its provider once (a failure is logged).
    async fn known_seasons(
        &self,
        metadata_id: &str,
        library_id: Option<&str>,
    ) -> Result<Vec<SeasonFacts>, RequestError> {
        let seasons = self.stored_seasons(metadata_id, library_id).await?;
        if !seasons.is_empty() {
            return Ok(seasons);
        }
        let Some(details) = &self.details else {
            return Ok(seasons);
        };
        if let Err(e) = details.fetch_guide(metadata_id).await {
            tracing::warn!(title = %metadata_id, error = %e, "requests: cannot fetch the guide");
            return Ok(seasons);
        }
        self.stored_seasons(metadata_id, library_id).await
    }

    /// A grab target naming the title in `library_id`, for its tags.
    fn tag_target(title: &TitleFacts, library_id: &str) -> serde_json::Value {
        serde_json::json!({
            "kind": if title.kind == moss_catalog::TITLE_MOVIE { "movie" } else { "episode" },
            "library_id": library_id,
            "tmdb_id": title.tmdb_id,
            "tvdb_id": title.tvdb_id,
            "imdb_id": title.imdb_id,
        })
    }

    /// Refuses `folder` under `root` when something is there that is not
    /// the title's own folder (`own`): a file, a link, or a folder with
    /// entries. An empty folder is free.
    async fn check_folder(root: &str, folder: &str, own: Option<&str>) -> Result<(), RequestError> {
        if own == Some(folder) {
            return Ok(());
        }
        let path = std::path::Path::new(root).join(folder);
        let taken = tokio::task::spawn_blocking(move || match std::fs::symlink_metadata(&path) {
            Err(_) => false,
            Ok(meta) if meta.is_dir() => std::fs::read_dir(&path)
                .map(|mut entries| entries.next().is_some())
                .unwrap_or(true),
            Ok(_) => true,
        })
        .await
        .map_err(store_err)?;
        if taken {
            return Err(RequestError::FolderTaken(folder.to_string()));
        }
        Ok(())
    }

    /// Makes a request and runs its later step before it returns; see
    /// [`Self::create_all`]. Returns the first record (the lowest season).
    pub async fn create(
        &self,
        actor: &Actor,
        new: NewRequest,
    ) -> Result<RequestRecord, RequestError> {
        let mut all = self.create_all(actor, new).await?;
        Ok(all.remove(0))
    }

    /// Makes a request (see [`Self::store_request`]) and runs its later step
    /// ([`Self::follow_up`]) before it returns: the synchronous form, for
    /// tests and callers that want the search done. Returns the records by
    /// season (a film's one record; a series request with no season comes
    /// back split into one record per season).
    pub async fn create_all(
        &self,
        actor: &Actor,
        new: NewRequest,
    ) -> Result<Vec<RequestRecord>, RequestError> {
        let made = self.store_request(actor, new).await?;
        let mut out = Vec::with_capacity(made.records.len());
        if !made.follow.is_empty() {
            out = self.follow_up(&made.follow, made.title_added, false).await;
        }
        for r in made.records {
            if !made.follow.contains(&r.id) {
                out.push(r);
            }
        }
        out.sort_by(|a, b| {
            a.season
                .cmp(&b.season)
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
        Ok(out)
    }

    /// Makes a request (see [`Self::store_request`]) and starts its later
    /// step ([`Self::follow_up`]) in the background: the POST's form. The
    /// answer is ready once the records are stored and the title is in the
    /// library. The handle is the later step's task (`None` when there is
    /// nothing to do), for tests that wait for it.
    pub async fn create_now(
        self: &Arc<Self>,
        actor: &Actor,
        new: NewRequest,
    ) -> Result<(Created, Option<tokio::task::JoinHandle<()>>), RequestError> {
        let made = self.store_request(actor, new).await?;
        let task = self.spawn_follow_up(made.follow.clone(), made.title_added);
        Ok((made, task))
    }

    fn spawn_follow_up(
        self: &Arc<Self>,
        ids: Vec<String>,
        title_added: bool,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if ids.is_empty() {
            return None;
        }
        // Marked before the task starts, so the answer that made the
        // request already shows it as searched.
        let marked = self.searches.mark(ids.iter().cloned());
        let this = Arc::clone(self);
        Some(self.background.spawn("requests.follow_up", async move {
            let _marked = marked;
            this.follow_up(&ids, title_added, false).await;
        }))
    }

    /// Places one record for `season` like `template`: the one open request
    /// per title, library and season. A film with an open request is
    /// [`RequestError::Exists`]. A numbered season (not the specials) that
    /// an open request with no season covers is answered with that request.
    /// A season with an open request widens it (the union of the episodes;
    /// an empty list is the whole season and wins). Otherwise a new record
    /// is stored. `except` is a record left out of the check (the one being
    /// split). Returns the record and whether it was made or widened (false:
    /// covered as it was).
    async fn place(
        &self,
        template: &RequestRecord,
        season: Option<u32>,
        except: Option<&str>,
    ) -> Result<(RequestRecord, Placed), RequestError> {
        let movie = template.kind == "movie";
        // A unique violation means a concurrent request made the row in
        // between: read again and widen it.
        for _ in 0..5 {
            let open: Vec<RequestRecord> = self
                .store
                .open_for_title(&template.metadata_id)
                .await
                .map_err(store_err)?
                .into_iter()
                .filter(|r| r.library_id == template.library_id && Some(r.id.as_str()) != except)
                .collect();
            if movie {
                if let Some(o) = open.into_iter().next() {
                    return Err(RequestError::Exists {
                        id: o.id,
                        owner: o.user_id,
                    });
                }
            } else {
                if season.is_some_and(|s| s > 0) {
                    if let Some(o) = open.iter().find(|r| r.season.is_none()) {
                        return Ok((o.clone(), Placed::Covered));
                    }
                }
                if let Some(o) = open.into_iter().find(|r| r.season == season) {
                    let episodes = widen(&o.episodes, &template.episodes);
                    if episodes == o.episodes {
                        return Ok((o, Placed::Covered));
                    }
                    let now = Timestamp::now();
                    if !self
                        .store
                        .widen_episodes(&o.id, &o.episodes, &episodes, now)
                        .await
                        .map_err(store_err)?
                    {
                        continue; // widened by another request in between
                    }
                    let mut o = o;
                    o.episodes = episodes;
                    o.updated_at = now;
                    return Ok((o, Placed::Widened));
                }
            }
            let mut record = template.clone();
            record.id = moss_catalog::new_id();
            record.season = season;
            match self.store.insert(&record).await {
                Ok(()) => return Ok((record, Placed::Made)),
                Err(e) if is_unique_violation(&e) => continue,
                Err(e) => return Err(store_err(e)),
            }
        }
        Err(RequestError::Store(
            "request: another request for the same season kept changing".into(),
        ))
    }

    /// Stores a request; makes no provider call and no search.
    ///
    /// An empty library takes the default library of the title's kind. A
    /// user who is not an administrator requests only into a library they
    /// may see. The options are checked (the folder is free, the pinned
    /// client exists, is enabled and the tags allow it) and kept on every
    /// record. A film gets one record, a series one per season named
    /// (`season`, or `seasons`); a series request with neither is one record
    /// with no season, which stands for every season but the specials until
    /// the later step splits it. Each record goes through [`Self::place`]
    /// (one open request per title, library and season).
    ///
    /// An administrator's records start `wanted` (a user's too when
    /// approval is off): the title is added to the library at once and
    /// what is asked for is monitored. A user's records wait as `pending`
    /// when approval is on, and nothing is added. With no `series_type`, a
    /// series already in the library keeps its own; one just added gets
    /// its type from the details in the later step.
    pub async fn store_request(
        &self,
        actor: &Actor,
        new: NewRequest,
    ) -> Result<Created, RequestError> {
        let title = self
            .titles
            .title(&new.metadata_id)
            .await
            .map_err(store_err)?
            .ok_or(RequestError::NoTitle)?;
        let movie = match title.kind.as_str() {
            moss_catalog::TITLE_MOVIE => true,
            moss_catalog::TITLE_SERIES => false,
            _ => {
                return Err(RequestError::Mismatch(
                    "ask for a film or a series, not a season or an episode".into(),
                ))
            }
        };
        let library_id = if new.library_id.is_empty() {
            let libraries = self.libraries_for(actor, &title.kind).await?;
            if libraries.is_empty() {
                return Err(RequestError::Invalid(
                    "library_id",
                    "no library of the title's kind is open to you".into(),
                ));
            }
            self.default_library(&title.kind, &libraries)
                .await?
                .ok_or(RequestError::Invalid(
                    "library_id",
                    "no default library is set for the title's kind; name a library".into(),
                ))?
        } else {
            if let Some(visible) = self.visible(actor).await? {
                if !visible.contains(&new.library_id) {
                    return Err(RequestError::NoLibrary);
                }
            }
            new.library_id.clone()
        };
        let library = self
            .libraries
            .library_root(&library_id)
            .await
            .map_err(store_err)?
            .ok_or(RequestError::NoLibrary)?;
        let mut options = new.options;
        let seasons: Vec<Option<u32>> = if movie {
            if library.kind != "movies" {
                return Err(RequestError::Mismatch(
                    "a film goes into a film library".into(),
                ));
            }
            if new.season.is_some() || !new.episodes.is_empty() || !new.seasons.is_empty() {
                return Err(RequestError::Mismatch("a film has no seasons".into()));
            }
            for (field, set) in [
                ("monitor", options.monitor.is_some()),
                ("monitor_new_seasons", options.monitor_new_seasons.is_some()),
                ("series_type", options.series_type.is_some()),
            ] {
                if set {
                    return Err(RequestError::Invalid(
                        field,
                        format!("a film has no {field}"),
                    ));
                }
            }
            vec![None]
        } else {
            if library.kind == "movies" {
                return Err(RequestError::Mismatch(
                    "a show goes into a show library".into(),
                ));
            }
            if options.minimum_availability.is_some() {
                return Err(RequestError::Invalid(
                    "minimum_availability",
                    "a show has no minimum_availability".into(),
                ));
            }
            match new.season {
                Some(season) => {
                    if !new.seasons.is_empty() {
                        return Err(RequestError::Invalid(
                            "seasons",
                            "name one season with season, or several with seasons, not both".into(),
                        ));
                    }
                    vec![Some(season)]
                }
                None => {
                    if !new.episodes.is_empty() {
                        return Err(RequestError::Invalid(
                            "season",
                            "episodes need their season".into(),
                        ));
                    }
                    let mut list = new.seasons.clone();
                    list.sort_unstable();
                    list.dedup();
                    if list.is_empty() {
                        // Every season: split in the later step.
                        vec![None]
                    } else {
                        list.into_iter().map(Some).collect()
                    }
                }
            }
        };
        let in_library = self
            .titles
            .library_title(&new.metadata_id, &library_id)
            .await
            .map_err(store_err)?;
        // Both are the server's to set, never the caller's.
        options.new_seasons_default = None;
        options.listed_seasons = Vec::new();
        if !movie {
            // A caller that never read the options has no stored guide yet.
            let mut listed: Vec<u32> = self
                .known_seasons(&new.metadata_id, Some(&library_id))
                .await?
                .iter()
                .map(|s| s.number)
                .filter(|n| *n > 0)
                .collect();
            let every = seasons == [None]
                || (new.episodes.is_empty()
                    && !listed.is_empty()
                    && listed.iter().all(|n| seasons.contains(&Some(*n))));
            options.new_seasons_default = Some(if every { "all" } else { "none" }.into());
            if !every && in_library.is_none() {
                listed.sort_unstable();
                options.listed_seasons = listed;
            }
        }
        if !movie && options.series_type.is_none() {
            // A series already in the library keeps its own type.
            options.series_type = in_library.as_ref().and_then(|t| t.series_type.clone());
        }
        if let Some(folder) = &options.folder {
            let own = self
                .titles
                .library_folder(&new.metadata_id, &library_id)
                .await
                .map_err(store_err)?;
            Self::check_folder(&library.root_path, folder, own.as_deref()).await?;
        }
        if let Some(client) = &options.client_id {
            let mut tags =
                super::tags::of_target(&self.store.db(), &Self::tag_target(&title, &library_id))
                    .await
                    .map_err(store_err)?;
            tags.extend(options.tags.iter().cloned());
            tags.sort();
            tags.dedup();
            self.grabber
                .check_request_pin(client, &tags)
                .await
                .map_err(|why| RequestError::Invalid("client_id", why))?;
        }
        let profile_id = match &new.profile_id {
            Some(id) => self
                .quality
                .get_profile(id)
                .await
                .map(|p| p.id)
                .map_err(|_| RequestError::NoProfile)?,
            None => default_profile_id(&self.quality, self.defaults.as_ref(), &library_id)
                .await
                .map_err(RequestError::Store)?
                .ok_or(RequestError::NoProfile)?,
        };
        let mut episodes = new.episodes;
        episodes.sort_unstable();
        episodes.dedup();
        let wanted = !self.needs_approval(actor);
        let now = Timestamp::now();
        let template = RequestRecord {
            id: String::new(),
            user_id: actor.id.clone(),
            metadata_id: new.metadata_id.clone(),
            kind: if movie { "movie" } else { "episode" }.into(),
            library_id: library_id.clone(),
            profile_id,
            season: None,
            episodes,
            state: if wanted {
                state::WANTED.into()
            } else {
                state::PENDING.into()
            },
            reason: None,
            grab_id: None,
            approved_by: actor.is_admin.then(|| actor.id.clone()),
            // (A user's request with approval off has no approver.)
            searched_at: None,
            created_at: now,
            updated_at: now,
            options,
            job_id: None,
            retry_at: None,
            retry_count: 0,
        };
        let mut records: Vec<RequestRecord> = Vec::with_capacity(seasons.len());
        let mut follow = Vec::new();
        let mut changed = Vec::new();
        for season in seasons {
            let (record, placed) = self.place(&template, season, None).await?;
            if records.iter().any(|r| r.id == record.id) {
                continue; // one open request covered several seasons
            }
            if placed != Placed::Covered {
                changed.push(record.id.clone());
                if record.state == state::WANTED {
                    follow.push(record.id.clone());
                }
            }
            records.push(record);
        }
        if let Err(e) = self.titles.set_wanted(&new.metadata_id, true).await {
            tracing::warn!(title = %new.metadata_id, error = %e, "requests: cannot mark the title wanted");
        }
        // The art goes on the metadata row, which the library row (if any)
        // shares: a title already in a library has it, and the task then
        // asks no provider.
        if let Some(art) = &self.art {
            if let Err(e) = art.queue(&new.metadata_id).await {
                tracing::warn!(title = %new.metadata_id, error = %e, "requests: cannot queue the title's art");
            }
        }
        let mut title_added = false;
        if wanted {
            match self.add_to_library(&new.metadata_id, &library_id).await {
                Ok(Some((_, added))) => title_added = added,
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(title = %new.metadata_id, error = %e,
                        "requests: cannot add the title to the library");
                }
            }
            for r in records.iter().filter(|r| follow.contains(&r.id)) {
                self.monitor(r).await;
            }
        }
        Ok(Created {
            searching: !follow.is_empty(),
            records,
            follow,
            changed,
            title_added,
        })
    }

    /// The later step of wanted requests `ids` (one title), in this order:
    /// the title's details are fetched when it needs them; a series just
    /// added (`title_added`) is refreshed so it gets its season and episode
    /// rows; a record with no `series_type` sets the series' type from the
    /// details (anime or standard); a record with no season is split into
    /// one record per season the guide knows but the specials (through
    /// [`Self::place`], so a season with an open request widens it); then
    /// each record is searched, season after season, unless its `search`
    /// is false. `monitor` monitors the records first (approval); split
    /// records are always monitored. A failure is kept as the reason of
    /// the record, which stays `wanted` for the sweep. Returns the records.
    pub async fn follow_up(
        &self,
        ids: &[String],
        title_added: bool,
        monitor: bool,
    ) -> Vec<RequestRecord> {
        let _marked = self.searches.mark(ids.iter().cloned());
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            match self.store.get(id).await {
                Ok(Some(r)) => records.push(r),
                Ok(None) => {}
                Err(e) => {
                    tracing::error!(request = %id, error = %e, "requests: cannot read the request")
                }
            }
        }
        let Some(first) = records.iter().find(|r| r.state == state::WANTED).cloned() else {
            return records;
        };
        let movie = first.kind == "movie";
        let mut title = match self.titles.title(&first.metadata_id).await {
            Ok(Some(t)) => Some(t),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(title = %first.metadata_id, error = %e, "requests: cannot read the title");
                None
            }
        };
        // Only a series needs the details here (its type and its seasons);
        // the search fetches them for the rest.
        let needs_details = !movie
            && records.iter().any(|r| {
                r.state == state::WANTED && (r.season.is_none() || r.options.series_type.is_none())
            });
        if let Some(t) = title.as_ref().filter(|_| needs_details) {
            if self.ensure_details(&first, t).await {
                if let Ok(Some(t)) = self.titles.title(&first.metadata_id).await {
                    title = Some(t);
                }
            }
        }
        if title_added {
            if let (Some(details), Ok(Some(row))) = (
                &self.details,
                self.titles
                    .library_title(&first.metadata_id, &first.library_id)
                    .await,
            ) {
                if let Err(e) = details.refresh_library_title(movie, &row.id).await {
                    tracing::warn!(title = %first.metadata_id, error = %e,
                        "requests: cannot refresh the title just added");
                }
            }
        }
        // The series type from the details, for a request that names none.
        if !movie
            && records
                .iter()
                .any(|r| r.state == state::WANTED && r.options.series_type.is_none())
        {
            if let Some(t) = &title {
                let kind = t.default_series_type();
                if let Err(e) = self
                    .titles
                    .set_series_type(&first.metadata_id, &first.library_id, kind)
                    .await
                {
                    tracing::warn!(title = %first.metadata_id, error = %e,
                        "requests: cannot set the series type");
                }
                for r in records.iter_mut() {
                    if r.state != state::WANTED || r.options.series_type.is_some() {
                        continue;
                    }
                    // The catalog may have changed the options: read again.
                    if let Ok(Some(fresh)) = self.store.get(&r.id).await {
                        *r = fresh;
                    }
                    r.options.series_type = Some(kind.to_string());
                    r.updated_at = Timestamp::now();
                    if let Err(e) = self.store.save_options(r).await {
                        tracing::error!(request = %r.id, error = %e, "requests: cannot save the request");
                    }
                }
            }
        }
        // Split the records with no season.
        let mut out: Vec<RequestRecord> = Vec::new();
        let mut monitored: Vec<String> = Vec::new();
        for mut r in records {
            // The steps before take long: one closed meanwhile is not split.
            if let Ok(Some(fresh)) = self.store.get(&r.id).await {
                r = fresh;
            }
            if r.state != state::WANTED || movie || r.season.is_some() {
                out.push(r);
                continue;
            }
            let (split, made) = self.split(r).await;
            monitored.extend(made);
            out.extend(split);
        }
        out.sort_by(|a, b| {
            a.season
                .cmp(&b.season)
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
        out.dedup_by(|a, b| a.id == b.id);
        let mut done = Vec::with_capacity(out.len());
        for r in out {
            if r.state != state::WANTED || (!movie && r.season.is_none()) {
                done.push(r);
                continue;
            }
            if monitor || monitored.contains(&r.id) {
                self.monitor(&r).await;
            }
            if r.options.search {
                done.push(self.run_search(r).await);
            } else {
                // The settings may have been applied: read the record again.
                done.push(self.get(&r.id).await.unwrap_or(r));
            }
        }
        done
    }

    /// Splits the wanted record `r` with no season into one record per
    /// season the guide knows but the specials. `r` itself becomes the
    /// first season that no other open request covers; other seasons with
    /// an open request widen it to the whole season. When every season has
    /// one, `r` is cancelled. With no season known, `r` keeps the reason
    /// and stays wanted. Returns the records, and the ids of the records
    /// made or widened (to monitor).
    async fn split(&self, mut r: RequestRecord) -> (Vec<RequestRecord>, Vec<String>) {
        let seasons: Vec<u32> = match self
            .known_seasons(&r.metadata_id, Some(&r.library_id))
            .await
        {
            Ok(list) => list
                .into_iter()
                .map(|s| s.number)
                .filter(|n| *n > 0)
                .collect(),
            Err(e) => {
                tracing::warn!(request = %r.id, error = %e, "requests: cannot read the seasons");
                Vec::new()
            }
        };
        if seasons.is_empty() {
            let now = Timestamp::now();
            r.reason = Some(
                "no seasons are known for this show yet; the periodic search tries again".into(),
            );
            r.searched_at = Some(now);
            r.updated_at = now;
            return (vec![self.progressed(r).await], Vec::new());
        }
        let template = r.clone();
        let mut out = Vec::new();
        let mut made = Vec::new();
        let mut reused = false;
        for season in seasons {
            let others = match self.store.open_for_title(&r.metadata_id).await {
                Ok(open) => open.into_iter().any(|o| {
                    o.id != r.id && o.library_id == r.library_id && o.season == Some(season)
                }),
                Err(e) => {
                    tracing::error!(request = %r.id, error = %e, "requests: cannot read the requests");
                    true
                }
            };
            if !reused && !others {
                r.season = Some(season);
                r.updated_at = Timestamp::now();
                match self.store.save_scope(&r).await {
                    Ok(()) => {
                        reused = true;
                        made.push(r.id.clone());
                        out.push(r.clone());
                        continue;
                    }
                    Err(e) if is_unique_violation(&e) => {
                        r.season = None; // a concurrent request took it: place below
                    }
                    Err(e) => {
                        tracing::error!(request = %r.id, error = %e, "requests: cannot save the request");
                        r.season = None;
                    }
                }
            }
            let except = (!reused).then_some(r.id.as_str());
            match self.place(&template, Some(season), except).await {
                Ok((placed, how)) => {
                    if how != Placed::Covered {
                        made.push(placed.id.clone());
                    }
                    out.push(placed);
                }
                Err(e) => {
                    tracing::error!(request = %r.id, season, error = %e, "requests: cannot split the request");
                }
            }
        }
        if !reused {
            r.state = state::CANCELLED.into();
            r.reason = Some("every season already has an open request".into());
            r.updated_at = Timestamp::now();
            if let Err(e) = self.store.save(&r).await {
                tracing::error!(request = %r.id, error = %e, "requests: cannot save the request");
            }
            out.push(r);
        }
        (out, made)
    }

    /// What `actor` may pick when requesting `metadata_id`, with the
    /// defaults. `advanced` (the `request_advanced` permission) adds the
    /// profiles, clients and tags; without it only the libraries and the
    /// seasons are listed.
    pub async fn options(
        &self,
        actor: &Actor,
        advanced: bool,
        metadata_id: &str,
    ) -> Result<RequestOptions, RequestError> {
        let title = self
            .titles
            .title(metadata_id)
            .await
            .map_err(store_err)?
            .ok_or(RequestError::NoTitle)?;
        let movie = match title.kind.as_str() {
            moss_catalog::TITLE_MOVIE => true,
            moss_catalog::TITLE_SERIES => false,
            _ => {
                return Err(RequestError::Mismatch(
                    "ask for a film or a series, not a season or an episode".into(),
                ))
            }
        };
        let mut libraries = Vec::new();
        let open = self.libraries_for(actor, &title.kind).await?;
        let default_library = self.default_library(&title.kind, &open).await?;
        for l in open {
            let profile_id = default_profile_id(&self.quality, self.defaults.as_ref(), &l.id)
                .await
                .map_err(RequestError::Store)?;
            let seasons = if movie {
                Vec::new()
            } else {
                self.known_seasons(metadata_id, Some(&l.id)).await?
            };
            libraries.push(LibraryChoice {
                default: default_library.as_deref() == Some(l.id.as_str()),
                id: l.id,
                name: l.name,
                profile_id,
                seasons,
            });
        }
        let chosen = libraries.iter().find(|l| l.default);
        let default_profile = match chosen {
            Some(l) => l.profile_id.clone(),
            None => self.quality.default_profile().await.map_err(store_err)?,
        };
        let seasons = match chosen {
            Some(l) => l.seasons.clone(),
            None if !movie => self.known_seasons(metadata_id, None).await?,
            None => Vec::new(),
        };
        let (mut profiles, mut clients, mut tags) = (Vec::new(), Vec::new(), Vec::new());
        if advanced {
            profiles = self
                .quality
                .list_profiles()
                .await
                .map_err(store_err)?
                .into_iter()
                .map(|p| NamedChoice {
                    default: default_profile.as_deref() == Some(p.id.as_str()),
                    id: p.id,
                    name: p.profile.name,
                })
                .collect();
            let title_tags = match &default_library {
                Some(library) => {
                    super::tags::of_target(&self.store.db(), &Self::tag_target(&title, library))
                        .await
                        .map_err(store_err)?
                }
                None => Vec::new(),
            };
            let mut seen = Vec::new();
            for c in self
                .grabber
                .eligible_clients(&title_tags)
                .await
                .map_err(store_err)?
            {
                let protocol = super::grab::protocol_key(c.settings.client_kind().protocol());
                let default = !seen.contains(&protocol);
                seen.push(protocol);
                clients.push(ClientChoice {
                    id: c.id,
                    name: c.settings.name,
                    protocol: protocol.to_string(),
                    default,
                });
            }
            tags = self.tags_in_use().await?;
        }
        Ok(RequestOptions {
            metadata_id: metadata_id.to_string(),
            kind: title.kind.clone(),
            advanced,
            needs_approval: self.needs_approval(actor),
            libraries,
            profiles,
            clients,
            tags,
            defaults: OptionDefaults {
                library_id: default_library,
                profile_id: default_profile,
                client_id: None,
                tags: Vec::new(),
                folder: None,
                search: true,
                monitor: (!movie).then(|| "all".into()),
                monitor_new_seasons: None,
                series_type: (!movie).then(|| title.default_series_type().into()),
                minimum_availability: movie.then(|| "released".into()),
                seasons: seasons
                    .iter()
                    .map(|s| s.number)
                    .filter(|n| *n > 0)
                    .collect(),
            },
            seasons,
        })
    }

    /// Every tag in use on a title, an indexer or a download client, sorted.
    async fn tags_in_use(&self) -> Result<Vec<String>, RequestError> {
        let db = self.store.db();
        let mut out: Vec<String> = Vec::new();
        for row in db
            .query("SELECT DISTINCT tag FROM title_tags")
            .fetch_all(&db)
            .await
            .map_err(store_err)?
        {
            out.push(row.get("tag").map_err(store_err)?);
        }
        let clients = self.grabber.client_store();
        for i in clients.list_indexers().await.map_err(store_err)? {
            out.extend(i.row.settings.tags);
        }
        for c in clients.list_clients().await.map_err(store_err)? {
            out.extend(c.settings.tags);
        }
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// Monitors what an approved request asks for (design: a request is a
    /// user asking for monitoring). A failure is logged; the request goes on.
    async fn monitor(&self, r: &RequestRecord) {
        if let Err(e) = self.titles.monitor(r).await {
            tracing::warn!(request = %r.id, error = %e, "requests: cannot monitor the title");
        }
    }

    async fn get(&self, id: &str) -> Result<RequestRecord, RequestError> {
        self.store
            .get(id)
            .await
            .map_err(store_err)?
            .ok_or(RequestError::NotFound)
    }

    /// One request; a user sees only their own.
    pub async fn get_for(&self, actor: &Actor, id: &str) -> Result<RequestRecord, RequestError> {
        let r = self.get(id).await?;
        if !actor.is_admin && r.user_id != actor.id {
            return Err(RequestError::NotFound);
        }
        Ok(r)
    }

    async fn close(
        &self,
        mut r: RequestRecord,
        new_state: &str,
        reason: Option<String>,
    ) -> Result<RequestRecord, RequestError> {
        r.state = new_state.into();
        r.reason = reason;
        r.updated_at = Timestamp::now();
        self.store.save(&r).await.map_err(store_err)?;
        super::holds::HoldStore::new(self.store.db())
            .delete_of_request(&r.id)
            .await
            .map_err(store_err)?;
        let others = self
            .store
            .others_open(&r.metadata_id, &r.id)
            .await
            .map_err(store_err)?;
        if !others {
            if let Err(e) = self.titles.set_wanted(&r.metadata_id, false).await {
                tracing::warn!(request = %r.id, error = %e, "requests: cannot clear the wanted mark");
            }
        }
        Ok(r)
    }

    /// Approves a pending request: it becomes `wanted`, its title is
    /// added to the library and what it asks for is monitored. Returns the
    /// record and whether the title was added.
    async fn approve_store(
        &self,
        admin: &Actor,
        id: &str,
    ) -> Result<(RequestRecord, bool), RequestError> {
        let mut r = self.get(id).await?;
        if r.state != state::PENDING {
            return Err(RequestError::WrongState(r.state));
        }
        r.state = state::WANTED.into();
        r.approved_by = Some(admin.id.clone());
        r.updated_at = Timestamp::now();
        self.store.save(&r).await.map_err(store_err)?;
        let mut added = false;
        match self.add_to_library(&r.metadata_id, &r.library_id).await {
            Ok(Some((_, made))) => added = made,
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(request = %r.id, error = %e, "requests: cannot add the title to the library");
            }
        }
        if r.kind != "movie" && r.options.series_type.is_none() {
            // A series already in the library keeps its own type.
            if !added {
                if let Ok(Some(t)) = self
                    .titles
                    .library_title(&r.metadata_id, &r.library_id)
                    .await
                {
                    if t.series_type.is_some() {
                        r.options.series_type = t.series_type;
                        self.store.save_options(&r).await.map_err(store_err)?;
                    }
                }
            }
        }
        self.monitor(&r).await;
        Ok((r, added))
    }

    /// Approves a pending request and runs its later step (see
    /// [`Self::follow_up`]) before it returns. Returns the record.
    pub async fn approve(&self, admin: &Actor, id: &str) -> Result<RequestRecord, RequestError> {
        let (r, added) = self.approve_store(admin, id).await?;
        let out = self
            .follow_up(std::slice::from_ref(&r.id), added, false)
            .await;
        Ok(out
            .iter()
            .find(|x| x.id == r.id)
            .or(out.first())
            .cloned()
            .unwrap_or(r))
    }

    /// Approves a pending request and starts its later step in the
    /// background. Returns the record (`wanted`) and the later step's task.
    pub async fn approve_now(
        self: &Arc<Self>,
        admin: &Actor,
        id: &str,
    ) -> Result<(RequestRecord, Option<tokio::task::JoinHandle<()>>), RequestError> {
        let (r, added) = self.approve_store(admin, id).await?;
        let task = self.spawn_follow_up(vec![r.id.clone()], added);
        Ok((r, task))
    }

    /// Declines a pending request.
    pub async fn decline(
        &self,
        id: &str,
        reason: Option<String>,
    ) -> Result<RequestRecord, RequestError> {
        let r = self.get(id).await?;
        if r.state != state::PENDING {
            return Err(RequestError::WrongState(r.state));
        }
        self.close(r, state::DECLINED, reason).await
    }

    /// Cancels an open request (the requester's own, or any for an
    /// administrator). An open download is left in its client.
    pub async fn cancel(&self, actor: &Actor, id: &str) -> Result<RequestRecord, RequestError> {
        let r = self.get_for(actor, id).await?;
        if !r.is_open() {
            return Err(RequestError::WrongState(r.state));
        }
        self.close(r, state::CANCELLED, None).await
    }

    /// Searches a wanted request now (a series request with no season is
    /// split first, see [`Self::follow_up`]). A person asked, so the delay
    /// profile does not hold what it finds.
    pub async fn search_now(&self, id: &str) -> Result<RequestRecord, RequestError> {
        let r = self.get(id).await?;
        if r.state != state::WANTED {
            return Err(RequestError::WrongState(r.state));
        }
        if Self::unsplit(&r) {
            let out = self
                .follow_up(std::slice::from_ref(&r.id), false, false)
                .await;
            return Ok(out
                .iter()
                .find(|x| x.id == r.id)
                .or(out.first())
                .cloned()
                .unwrap_or(r));
        }
        Ok(self.search_as(r, How::ByHand).await)
    }

    /// Whether `r` still needs its later step before a plain search: a
    /// series request with no season, or with no series type.
    /// The subject of `r`'s job: the title, and for a series what of it
    /// the request asks for ("Severance · Season 2", "Severance · S02E04",
    /// "Severance · All seasons"). `None` when the title row is gone.
    async fn job_subject(&self, r: &RequestRecord) -> Option<String> {
        match self.titles.title(&r.metadata_id).await {
            Ok(Some(t)) => Some(request_subject(&t.title, t.year, r)),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(request = %r.id, error = %e, "requests: cannot read the title for the job");
                None
            }
        }
    }

    fn unsplit(r: &RequestRecord) -> bool {
        r.kind != "movie" && (r.season.is_none() || r.options.series_type.is_none())
    }

    /// Searches `r` and grabs, and returns the request after the search.
    ///
    /// With jobs (see [`Self::with_jobs`]) the search is the
    /// `request-search` job of the request (key: its id), started at the
    /// requested level or, when one is active, raised; this waits for the job
    /// to end. A search asked for while the job's task runs is not lost: the
    /// request's [`JobState`] gets `rerun`, and the task searches once more
    /// when its pass ends (only what is still missing, as open grabs are
    /// skipped), then answers every caller that waited. A search asked for
    /// while the task is ending (the scheduler drops a seed while the task
    /// still runs) is started again until a new job takes it.
    ///
    /// Without jobs it searches inline. Failures are kept on the request as
    /// its reason.
    pub async fn run_search(&self, r: RequestRecord) -> RequestRecord {
        self.search_as(r, How::Automatic).await
    }

    /// [`Self::run_search`] as `how`.
    async fn search_as(&self, r: RequestRecord, how: How) -> RequestRecord {
        let Some(scheduler) = self.jobs.clone() else {
            return self.search_inline(r, how, &|_| {}).await.0;
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Err(e) = self.begin_search(&scheduler, &r, how, Some(tx)).await {
            tracing::warn!(request = %r.id, error = %e, "requests: cannot start the search job; searching inline");
            return self.search_inline(r, how, &|_| {}).await.0;
        }
        let stop = self.background.token();
        let ended = tokio::select! {
            ended = tokio::time::timeout(JOB_WAIT, rx) => ended.is_ok(),
            () = stop.cancelled() => false,
        };
        if !ended {
            if !stop.is_cancelled() {
                tracing::warn!(request = %r.id, "requests: the search job did not end in time");
            }
            let mut map = self.searches.jobs();
            if map.get(&r.id).is_some_and(|s| !s.started) {
                map.remove(&r.id);
            }
        }
        match self.store.get(&r.id).await {
            Ok(Some(now)) => now,
            _ => r,
        }
    }

    /// Searches `r` without waiting for the search: starts (or joins) its
    /// job when the service has jobs, else searches inline.
    async fn queue_search(&self, r: RequestRecord) {
        let Some(scheduler) = self.jobs.clone() else {
            self.search_inline(r, How::Automatic, &|_| {}).await;
            return;
        };
        if let Err(e) = self
            .begin_search(&scheduler, &r, How::Automatic, None)
            .await
        {
            tracing::warn!(request = %r.id, error = %e, "requests: cannot start the search job; searching inline");
            self.search_inline(r, How::Automatic, &|_| {}).await;
        }
    }

    /// Starts or joins the search job of `r` (see [`Self::run_search`]);
    /// `waiter` is answered when the job ends. On an error nothing of this
    /// call is left in the request's [`JobState`].
    async fn begin_search(
        &self,
        scheduler: &Arc<Scheduler>,
        r: &RequestRecord,
        how: How,
        waiter: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> tasks::Result<()> {
        let own = {
            let mut map = self.searches.jobs();
            match map.get_mut(&r.id) {
                Some(state) => {
                    if state.started {
                        state.rerun = true;
                    }
                    state.by_hand |= how == How::ByHand;
                    state.waiters.extend(waiter);
                    false
                }
                None => {
                    map.insert(
                        r.id.clone(),
                        JobState {
                            waiters: waiter.into_iter().collect(),
                            by_hand: how == How::ByHand,
                            ..JobState::default()
                        },
                    );
                    true
                }
            }
        };
        let started = self.start_job(scheduler, r, own).await;
        if started.is_err() && own {
            self.searches.jobs().remove(&r.id);
        }
        started
    }

    /// Returns once job `id` has ended, its running task (if any) included.
    /// Never returns while the job still has a task to run.
    async fn job_ended(scheduler: &Arc<Scheduler>, id: &str) {
        scheduler.until_job_idle(id).await;
        let ended = scheduler
            .store()
            .get_job(id)
            .await
            .is_ok_and(|job| !job.state.active());
        if !ended {
            std::future::pending::<()>().await;
        }
    }

    /// Starts (or raises) the job of `r`. `own`: this call made the
    /// request's [`JobState`], so no task of this process holds it; a raised
    /// job then either has the task pending (it runs) or is ending (it
    /// dropped the seed), so this tries again until the task starts or a new
    /// job is made.
    async fn start_job(
        &self,
        scheduler: &Arc<Scheduler>,
        r: &RequestRecord,
        own: bool,
    ) -> tasks::Result<()> {
        let payload = serde_json::to_value(JobPayload {
            request_id: r.id.clone(),
        })
        .expect("a payload is JSON");
        let spec = JobSpec {
            kind: JOB_KIND.to_string(),
            key: r.id.clone(),
            subject: self.job_subject(r).await,
            priority: Priority::Requested,
            created_by: r.user_id.clone(),
            params: Some(payload.clone()),
        };
        let deadline = tokio::time::Instant::now() + START_WAIT;
        loop {
            let (job, promoted) = scheduler
                .start_job(
                    &spec,
                    vec![NewTask {
                        payload: Some(payload.clone()),
                        ..NewTask::new(KIND_RUN, &r.id)
                    }],
                )
                .await?;
            if let Err(e) = self.store.set_job(&r.id, &job.id).await {
                tracing::warn!(request = %r.id, error = %e, "requests: cannot save the job");
            }
            if !(own && promoted) {
                return Ok(());
            }
            let Some(on_start) = self
                .searches
                .jobs()
                .get(&r.id)
                .map(|s| Arc::clone(&s.on_start))
            else {
                return Ok(());
            };
            let started = on_start.notified();
            tokio::pin!(started);
            started.as_mut().enable();
            match self.searches.jobs().get(&r.id) {
                Some(state) if !state.started => {}
                _ => return Ok(()),
            }
            tokio::select! {
                () = &mut started => return Ok(()),
                () = tokio::time::sleep_until(deadline) => return Ok(()),
                () = Self::job_ended(scheduler, &job.id) => {}
            }
        }
    }

    /// The work of request `id`'s job: searches it while it is open and
    /// approved, once more for each `rerun`, then answers the waiters.
    async fn job(&self, id: &str, progress: &(dyn Fn(&JobResult) + Send + Sync)) -> JobResult {
        let _done = JobDone {
            searches: Arc::clone(&self.searches),
            id: id.to_string(),
        };
        let _marked = self.searches.mark([id.to_string()]);
        {
            let mut map = self.searches.jobs();
            let state = map.entry(id.to_string()).or_default();
            state.started = true;
            state.rerun = false;
            state.on_start.notify_waiters();
        }
        let mut result = JobResult::default();
        loop {
            let by_hand = self
                .searches
                .jobs()
                .get_mut(id)
                .is_some_and(|state| std::mem::take(&mut state.by_hand));
            let how = if by_hand { How::ByHand } else { How::Automatic };
            match self.store.get(id).await {
                Ok(Some(r))
                    if matches!(r.state.as_str(), state::WANTED | state::GRABBED)
                        && !Self::unsplit(&r) =>
                {
                    result = self.search_inline(r, how, progress).await.1;
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::error!(request = %id, error = %e, "requests: cannot read the request");
                }
            }
            let waiters = {
                let mut map = self.searches.jobs();
                match map.get_mut(id) {
                    Some(state) if state.rerun => {
                        state.rerun = false;
                        continue;
                    }
                    _ => map.remove(id).map(|s| s.waiters).unwrap_or_default(),
                }
            };
            for w in waiters {
                let _ = w.send(());
            }
            return result;
        }
    }

    /// The library title search of `r`, when its title is in its library.
    async fn scope(&self, r: &RequestRecord) -> Option<RequestScope> {
        let title = match self
            .titles
            .library_title(&r.metadata_id, &r.library_id)
            .await
        {
            Ok(t) => t?,
            Err(e) => {
                tracing::warn!(request = %r.id, error = %e, "requests: cannot read the library title");
                return None;
            }
        };
        Some(RequestScope {
            kind: if r.kind == "movie" {
                TitleKind::Movie
            } else {
                TitleKind::Series
            },
            title_id: title.id,
            profile_id: r.profile_id.clone(),
            anime: r.options.series_type.as_deref().map(|t| t == "anime"),
            season: r.season,
            episodes: r.episodes.clone(),
            target: RequestTarget {
                request_id: r.id.clone(),
                folder: r.options.folder.clone(),
                tags: r.options.tags.clone(),
                client_id: r.options.client_id.clone(),
            },
        })
    }

    /// Searches `r` now and grabs, in this task. A title in its library is
    /// searched as the title search does it (see
    /// [`TitleSearch::search_request`]): a season pack first, then one
    /// release per episode still wanted, skipping episodes an open grab
    /// covers; the request's state then follows its grabs and files (see
    /// [`Self::recompute`]). A title not in the library yet is searched
    /// with one query for the whole request. Saves the request.
    async fn search_inline(
        &self,
        mut r: RequestRecord,
        how: How,
        progress: &(dyn Fn(&JobResult) + Send + Sync),
    ) -> (RequestRecord, JobResult) {
        let _marked = self.searches.mark([r.id.clone()]);
        let now = Timestamp::now();
        r.searched_at = Some(now);
        r.updated_at = now;
        // The search the outage retry waited for is this one; the count
        // stays until a download imports.
        if r.retry_at.is_some() {
            r.retry_at = None;
            if let Err(e) = self.store.set_retry(&r.id, None, r.retry_count).await {
                tracing::error!(request = %r.id, error = %e, "requests: cannot save the retry");
            }
        }
        if let Some(scope) = self.scope(&r).await {
            let search =
                TitleSearch::new(self.store.db(), self.searcher.clone(), self.grabber.clone());
            let outcome = match search.search_request(&scope, how, progress).await {
                Ok(result) => {
                    let note = (result.grabbed == 0)
                        .then(|| search_note(&result))
                        .flatten();
                    Some((result, note))
                }
                // The row went away (or the title source does not keep
                // rows): search as for a title not in the library.
                Err(super::titles::Error::NotFound) => None,
                Err(e) => Some((JobResult::default(), Some(e.to_string()))),
            };
            if let Some((result, note)) = outcome {
                let r = self.recompute(r, None, note).await;
                return (r, result);
            }
        }
        let mut result = JobResult {
            wanted: 1,
            searched: 1,
            ..JobResult::default()
        };
        progress(&result);
        if r.state != state::WANTED {
            return (r, JobResult::default());
        }
        match self.search_and_grab(&r, how).await {
            Ok(Took::Held(until)) => {
                // There is no library title to hold a release for, so the
                // request searches again when one may be downloaded.
                r.state = state::WANTED.into();
                r.reason = Some(HELD_NOTE.into());
                r.retry_at = Some(until);
                result.held = 1;
                if let Err(e) = self.store.set_retry(&r.id, r.retry_at, r.retry_count).await {
                    tracing::error!(request = %r.id, error = %e, "requests: cannot save the retry");
                }
            }
            Ok(Took::Grabbed(grab_id)) => {
                r.state = state::GRABBED.into();
                r.grab_id = Some(grab_id);
                r.reason = None;
                result.grabbed = 1;
            }
            Err(reason) => {
                r.state = state::WANTED.into();
                r.reason = Some(reason);
                result.nothing_found = 1;
            }
        }
        (self.progressed(r).await, result)
    }

    /// The grabs `r` holds, newest first: those made for it
    /// (`grabs.request_id`) and its `grab_id` when that grab names no
    /// request (made before the column). `settled` overrides the state of
    /// one grab (an event about it may come before its row changes).
    async fn grabs_of(
        &self,
        r: &RequestRecord,
        settled: Option<(&str, &str)>,
    ) -> Result<Vec<GrabRecord>, db::Error> {
        let store = GrabStore::new(self.store.db());
        let mut grabs = store.of_request(&r.id).await?;
        if let Some(id) = &r.grab_id {
            if !grabs.iter().any(|g| &g.id == id) {
                if let Some(g) = store.get(id).await? {
                    if store.request_of(id).await?.is_none() {
                        grabs.push(g);
                    }
                }
            }
        }
        if let Some((id, grab_state)) = settled {
            for g in grabs.iter_mut().filter(|g| g.id == id) {
                g.state = grab_state.to_string();
            }
        }
        Ok(grabs)
    }

    /// Sets `r`'s state from its grabs and saves it:
    /// - `grabbed` while one of its grabs is open (or waits for an
    ///   administrator after a failed import);
    /// - else `available` when every aired episode it asks for (unaired ones
    ///   do not count) has a live file or an imported grab of the request,
    ///   or a film has a file or an imported grab;
    /// - else `wanted`, with what is missing as the reason (and `note`, the
    ///   last search's or download's failure).
    ///
    /// `settled` is a grab an event just settled, with its new state.
    async fn recompute(
        &self,
        mut r: RequestRecord,
        settled: Option<(&str, &str)>,
        note: Option<String>,
    ) -> RequestRecord {
        if !r.is_open() || r.state == state::PENDING {
            return r;
        }
        let grabs = match self.grabs_of(&r, settled).await {
            Ok(g) => g,
            Err(e) => {
                tracing::error!(request = %r.id, error = %e, "requests: cannot read the request's grabs");
                return r;
            }
        };
        r.updated_at = Timestamp::now();
        if let Some(open) = grabs
            .iter()
            .find(|g| super::grab::state::ACTIVE.contains(&g.state.as_str()))
        {
            r.state = state::GRABBED.into();
            r.grab_id = Some(open.id.clone());
            if !grabs
                .iter()
                .any(|g| g.state == super::grab::state::IMPORT_FAILED)
            {
                r.reason = None;
            }
        } else {
            let imported: Vec<&GrabRecord> = grabs
                .iter()
                .filter(|g| g.state == super::grab::state::IMPORTED)
                .collect();
            if let Some(g) = grabs.first() {
                r.grab_id = Some(g.id.clone());
            }
            match self.coverage_with(&r, &imported).await {
                Ok(Some(c)) if c.complete() => {
                    r.state = state::AVAILABLE.into();
                    r.reason = None;
                }
                Ok(Some(c)) => {
                    r.state = state::WANTED.into();
                    r.reason = Some(match note {
                        // A release was found, so nothing says none was.
                        Some(n) if n == HELD_NOTE => n,
                        Some(n) => format!("{}; {n}", c.missing_text()),
                        None => c.missing_text(),
                    });
                }
                Ok(None) if !imported.is_empty() => {
                    r.state = state::AVAILABLE.into();
                    r.reason = None;
                }
                Ok(None) => {
                    r.state = state::WANTED.into();
                    r.reason = Some(note.unwrap_or_else(|| "no release found yet".into()));
                }
                Err(e) => {
                    tracing::error!(request = %r.id, error = %e, "requests: cannot read what the request has");
                    r.state = state::WANTED.into();
                    r.reason = note.or(r.reason);
                }
            }
        }
        if r.state == state::AVAILABLE && (r.retry_at.is_some() || r.retry_count > 0) {
            r.retry_at = None;
            r.retry_count = 0;
            if let Err(e) = self.store.set_retry(&r.id, None, 0).await {
                tracing::error!(request = %r.id, error = %e, "requests: cannot save the retry");
            }
        }
        self.progressed(r).await
    }

    /// Saves what a search or a download did to `r`
    /// ([`RequestStore::save_progress`]). A failure is logged.
    async fn progressed(&self, r: RequestRecord) -> RequestRecord {
        match self.store.save_progress(r.clone()).await {
            Ok(saved) => saved,
            Err(e) => {
                tracing::error!(request = %r.id, error = %e, "requests: cannot save the request");
                r
            }
        }
    }

    /// What `r` has of what it asks for, for the API: `None` for a film or
    /// a title not in its library.
    pub async fn coverage(&self, r: &RequestRecord) -> Option<Coverage> {
        if r.kind == "movie" {
            return None;
        }
        let grabs = self.grabs_of(r, None).await.ok()?;
        let imported: Vec<&GrabRecord> = grabs
            .iter()
            .filter(|g| g.state == super::grab::state::IMPORTED)
            .collect();
        self.coverage_with(r, &imported).await.ok().flatten()
    }

    /// What `r` has, given its `imported` grabs. `None` when its title is
    /// not in its library, or the library has no episode it asks for yet.
    async fn coverage_with(
        &self,
        r: &RequestRecord,
        imported: &[&GrabRecord],
    ) -> Result<Option<Coverage>, db::Error> {
        let db = self.store.db();
        let movie = r.kind == "movie";
        let table = if movie {
            TitleTable::Movies
        } else {
            TitleTable::Series
        };
        let Some(row) = db
            .query(&format!(
                "SELECT id FROM {} WHERE metadata_id = ? AND library_id = ? ORDER BY id LIMIT 1",
                table.as_sql()
            ))
            .bind(r.metadata_id.as_str())
            .bind(r.library_id.as_str())
            .fetch_optional(&db)
            .await?
        else {
            return Ok(None);
        };
        let title_id: String = row.get("id")?;
        // What the imported grabs cover: episode ids, whole seasons, or the
        // film.
        let mut episodes: std::collections::HashSet<String> = Default::default();
        let mut seasons: std::collections::HashSet<i64> = Default::default();
        let mut film = false;
        for g in imported {
            let Some(target) = &g.target else { continue };
            for t in moss_catalog::history::targets(&db, target).await? {
                if t.id != title_id {
                    continue;
                }
                match t.episode_id {
                    Some(e) => {
                        episodes.insert(e);
                    }
                    None if movie => film = true,
                    None => {
                        let listed = target
                            .get("episodes")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|a| !a.is_empty());
                        if let (false, Some(s)) = (
                            listed,
                            target.get("season").and_then(serde_json::Value::as_i64),
                        ) {
                            seasons.insert(s);
                        }
                    }
                }
            }
        }
        if movie {
            let has_file = db
                .query(
                    "SELECT id FROM video_files WHERE owner_kind = ? AND owner_id = ?                      AND removed_at IS NULL LIMIT 1",
                )
                .bind(moss_catalog::OWNER_MOVIE)
                .bind(title_id.as_str())
                .fetch_optional(&db)
                .await?
                .is_some();
            let have = u32::from(film || has_file);
            return Ok(Some(Coverage {
                total: 1,
                covered: have,
                missing: Vec::new(),
            }));
        }
        let mut sql = String::from(
            "SELECT e.id, e.number, e.air_date, s.number AS season, e.has_file \
             FROM episodes e JOIN seasons s ON s.id = e.season_id WHERE e.series_id = ?",
        );
        if r.season.is_some() {
            sql.push_str(" AND s.number = ?");
        }
        sql.push_str(" ORDER BY s.number, e.number");
        let mut q = db.query(&sql).bind(title_id.as_str());
        if let Some(season) = r.season {
            q = q.bind(i64::from(season));
        }
        let today: String = Timestamp::now().rfc3339().chars().take(10).collect();
        let mut c = Coverage::default();
        let mut known = 0;
        for row in q.fetch_all(&db).await? {
            let number: i64 = row.get("number")?;
            let number = u32::try_from(number).unwrap_or_default();
            if !r.episodes.is_empty() && !r.episodes.contains(&number) {
                continue;
            }
            known += 1;
            let air_date: Option<String> = row.get("air_date")?;
            let aired = air_date
                .as_deref()
                .map(str::trim)
                .is_some_and(|d| !d.is_empty() && d.get(..10).unwrap_or(d) <= today.as_str());
            if !aired {
                continue;
            }
            let id: String = row.get("id")?;
            let season: i64 = row.get("season")?;
            let has_file: bool = row.get("has_file")?;
            c.total += 1;
            if has_file || episodes.contains(&id) || seasons.contains(&season) {
                c.covered += 1;
            } else {
                c.missing.push(number);
            }
        }
        // No guide rows for what it asks for yet: nothing to count.
        if known == 0 {
            return Ok(None);
        }
        Ok(Some(c))
    }

    /// Fetches the details of `title` (the row `metadata_id`) when it lacks
    /// them and they were not fetched before. Returns whether they were
    /// fetched. A provider failure is logged; the search goes on with what
    /// the row has.
    async fn ensure_details(&self, r: &RequestRecord, title: &TitleFacts) -> bool {
        let Some(details) = &self.details else {
            return false;
        };
        if !title.needs_details() || self.detailed.lock().unwrap().contains(&r.metadata_id) {
            return false;
        }
        match details.fetch_details(&r.metadata_id).await {
            Ok(()) => {
                self.detailed.lock().unwrap().insert(r.metadata_id.clone());
                true
            }
            Err(e) => {
                tracing::warn!(request = %r.id, title = %r.metadata_id, error = %e,
                    "requests: cannot fetch the title's details; searching with what is known");
                false
            }
        }
    }

    async fn search_and_grab(&self, r: &RequestRecord, how: How) -> Result<Took, String> {
        let mut title = self
            .titles
            .title(&r.metadata_id)
            .await?
            .ok_or_else(|| "the title is gone".to_string())?;
        if self.ensure_details(r, &title).await {
            match self.titles.title(&r.metadata_id).await {
                Ok(Some(t)) => title = t,
                Ok(None) => return Err("the title is gone".into()),
                Err(e) => {
                    tracing::warn!(request = %r.id, error = %e, "requests: cannot read the title again");
                }
            }
        }
        let (query, target) = if r.kind == "movie" {
            (
                Query::Movie {
                    title: title.title.clone(),
                    year: title.year.map(i32::from),
                    imdb_id: title.imdb_id.clone(),
                    tmdb_id: title.tmdb_id,
                },
                Target::Movie {
                    library_id: r.library_id.clone(),
                    title: title.title.clone(),
                    year: title.year,
                    imdb_id: title.imdb_id.clone(),
                    tmdb_id: title.tmdb_id,
                    folder: r.options.folder.clone(),
                    tags: r.options.tags.clone(),
                    client_id: r.options.client_id.clone(),
                    title_id: None,
                },
            )
        } else {
            let season = r.season.unwrap_or(1);
            (
                Query::Episode {
                    title: title.title.clone(),
                    tvdb_id: title.tvdb_id,
                    tmdb_id: title.tmdb_id,
                    imdb_id: title.imdb_id.clone(),
                    season: Some(season),
                    episode: (r.episodes.len() == 1).then(|| r.episodes[0]),
                    absolute: None,
                },
                Target::Episode {
                    library_id: r.library_id.clone(),
                    title: title.title.clone(),
                    year: title.year,
                    imdb_id: title.imdb_id.clone(),
                    tmdb_id: title.tmdb_id,
                    tvdb_id: title.tvdb_id,
                    season,
                    episodes: r
                        .episodes
                        .iter()
                        .map(|n| TargetEpisode {
                            number: *n,
                            season: None,
                            title: String::new(),
                            absolute: None,
                            alt: None,
                            id: None,
                        })
                        .collect(),
                    folder: r.options.folder.clone(),
                    tags: r.options.tags.clone(),
                    client_id: r.options.client_id.clone(),
                    title_id: None,
                },
            )
        };
        let mut target = serde_json::to_value(&target).expect("a target is JSON");
        // The grab keeps the request id in `grabs.request_id`.
        if let Some(map) = target.as_object_mut() {
            map.insert(
                super::grab::REQUEST_KEY.into(),
                serde_json::Value::String(r.id.clone()),
            );
        }
        // The library title's tags limit the indexers (and, in the grab,
        // the clients); a title not in the library yet has none.
        let tags = super::tags::of_target(&self.store.db(), &target)
            .await
            .map_err(|e| e.to_string())?;
        let seasons = if r.kind == "movie" {
            Vec::new()
        } else {
            self.titles
                .seasons(&r.metadata_id, Some(&r.library_id))
                .await?
        };
        let input = SearchInput {
            query,
            profile_id: r.profile_id.clone(),
            runtime_minutes: title.runtime_minutes,
            season_episodes: seasons
                .iter()
                .filter(|s| s.aired_count > 0)
                .map(|s| (s.number, s.aired_count))
                .collect(),
            original_language: title.original_language.clone(),
            anime: r.options.series_type.as_deref() == Some("anime"),
            interactive: false,
            blocklist: Vec::new(),
            refresh: false,
            held: None,
            tags: Some(tags),
        };
        let outcome = self
            .searcher
            .search(&input)
            .await
            .map_err(|e| e.to_string())?;
        if outcome.asked == 0 {
            return Err(
                "no indexer is enabled for automatic search and allowed by the title's tags".into(),
            );
        }
        if outcome.found.is_empty() {
            // No indexer answered at all: say why, from the first one.
            if outcome.failures.len() + outcome.skipped.len() >= outcome.asked {
                let why = match (outcome.failures.first(), outcome.skipped.first()) {
                    (Some(f), _) => f.error.to_string(),
                    (None, Some(s)) => s.reason.text().to_string(),
                    (None, None) => "no answer".to_string(),
                };
                return Err(format!("every indexer failed: {why}"));
            }
            return Err("no releases were found".into());
        }
        // The delay counts from the request for a release without a date.
        let accepted: Vec<&Found> = outcome.found.iter().filter(|f| f.accepted()).collect();
        let ranked: Vec<Candidate> = accepted
            .iter()
            .map(|f| super::holds::candidate(f, r.created_at.0))
            .collect();
        let patience = if how == How::ByHand {
            Patience::ByHand
        } else {
            Patience::Automatic
        };
        let take = match verdict(
            &outcome.delay,
            outcome.minimum_age_minutes,
            patience,
            &ranked,
            Timestamp::now().0,
        ) {
            Verdict::Wait { until, .. } => return Ok(Took::Held(Timestamp(until))),
            Verdict::Take(take) => take,
        };
        let best = take.iter().map(|&n| accepted[n]);
        match super::titles::grab_best(&self.grabber, best, &target, false).await {
            Ok(Some(record)) => Ok(Took::Grabbed(record.id)),
            Ok(None) => Err("no release was accepted".into()),
            Err((e, _)) => Err(e.to_string()),
        }
    }

    /// Searches every wanted request not searched for [`RESEARCH_AFTER`].
    pub async fn sweep_once(&self) -> SweepResult {
        self.sweep_until(&self.background.token()).await
    }

    /// [`Requests::sweep_once`], stopping between requests once `stop` is
    /// cancelled.
    async fn sweep_until(&self, stop: &CancellationToken) -> SweepResult {
        let mut done = SweepResult::default();
        let before =
            Timestamp::now().sub(moss_platform::timestamp::Duration::from_std(RESEARCH_AFTER));
        let due = match self.store.due(before).await {
            Ok(due) => due,
            Err(e) => {
                tracing::error!(error = %e, "requests: cannot list wanted requests");
                return done;
            }
        };
        // A request made with `search: false` waits one sweep period from
        // when it was made (or approved) before its first search.
        let due: Vec<RequestRecord> = due
            .into_iter()
            .filter(|r| r.options.search || r.searched_at.is_some() || r.updated_at < before)
            .collect();
        // Each request shows as searched while the sweep is on it (marked
        // by `follow_up` and `run_search`), not while it waits its turn.
        for r in due {
            if stop.is_cancelled() {
                break;
            }
            let after = if Self::unsplit(&r) {
                self.follow_up(std::slice::from_ref(&r.id), false, false)
                    .await
            } else {
                vec![self.run_search(r).await]
            };
            done.searched += 1;
            if after.iter().any(|r| r.state == state::GRABBED) {
                done.grabbed += 1;
            }
        }
        done
    }

    /// Registers the [`SWEEP`] kind. Call it before the scheduler runs.
    pub fn register_sweep(self: &Arc<Self>, scheduler: &Scheduler) -> tasks::Result<()> {
        let requests = Arc::clone(self);
        scheduler.register(
            Kind::new(SWEEP.task, move |_, rt| {
                let requests = Arc::clone(&requests);
                Box::pin(async move {
                    let done = requests.sweep_until(&rt.cancel_token()).await;
                    rt.set_result(|_| tasks::to_raw(&done)).await;
                    if done.searched > 0 {
                        rt.log(
                            tasks::Level::Info,
                            "searched wanted requests",
                            vec![
                                ("requests", done.searched.into()),
                                ("grabbed", done.grabbed.into()),
                            ],
                        );
                    }
                    Ok(())
                })
            })
            .upkeep(),
        )
    }

    /// Runs the sweep at once and then [`SWEEP_EVERY`] after each sweep ends,
    /// as the [`SWEEP`] job, until the service's background work is
    /// cancelled.
    pub fn start_sweep(
        self: Arc<Self>,
        scheduler: Arc<Scheduler>,
        schedules: Arc<moss_jobs::schedules::Registry>,
    ) -> tokio::task::JoinHandle<()> {
        schedules.register(
            SWEEP.job,
            "Request Retry Sweep",
            &moss_platform::schedule::Schedule::Every(
                moss_platform::timestamp::Duration::from_std(SWEEP_EVERY),
            ),
            true,
        );
        SWEEP.every(sweep_timer(), scheduler, schedules, &self.background)
    }
}

#[async_trait]
impl GrabEvents for Requests {
    /// The request that holds the grab follows its grabs (see
    /// [`Requests::recompute`]): `available` once everything it asks for is
    /// in, still `grabbed` while another of its grabs is open.
    async fn imported(&self, grab_id: &str) {
        let Ok(Some(r)) = self.store.by_grab(grab_id).await else {
            return;
        };
        self.recompute(r, Some((grab_id, super::grab::state::IMPORTED)), None)
            .await;
    }

    /// The request follows its grabs. A failure that is not the release's
    /// fault (`transient`: the Usenet providers were unavailable) blocks
    /// nothing and waits [`RETRY_BACKOFF`] for the sweep (`retry_at`); any
    /// other failure, with `research`, searches the request again (the
    /// failed release is on the blocklist by then).
    async fn failed(&self, grab_id: &str, reason: &str, research: bool, transient: bool) {
        let Ok(Some(r)) = self.store.by_grab(grab_id).await else {
            return;
        };
        let mut r = self
            .recompute(
                r,
                Some((grab_id, super::grab::state::FAILED)),
                Some(format!("the download failed: {reason}")),
            )
            .await;
        if transient {
            let step = RETRY_BACKOFF[(r.retry_count as usize).min(RETRY_BACKOFF.len() - 1)];
            let at = Timestamp::now().add(moss_platform::timestamp::Duration::from_std(step));
            r.retry_at = Some(at);
            r.retry_count += 1;
            if let Err(e) = self.store.set_retry(&r.id, r.retry_at, r.retry_count).await {
                tracing::error!(request = %r.id, error = %e, "requests: cannot save the retry");
            }
            return;
        }
        if research && r.is_open() {
            self.queue_search(r).await;
        }
    }

    /// The import failed and waits for an administrator: the request keeps
    /// its state and shows why; nothing is searched.
    async fn import_failed(&self, grab_id: &str, reason: &str) {
        let Ok(Some(mut r)) = self.store.by_grab(grab_id).await else {
            return;
        };
        r.reason = Some(format!("the import failed: {reason}"));
        r.updated_at = Timestamp::now();
        self.progressed(r).await;
    }

    /// A removed and blocked release counts as a failure: the next release is
    /// searched for at once, or (`BlockOnly`) by the sweep. A release removed
    /// without blocking cancels the request.
    async fn removed(&self, grab_id: &str, how: Removed) {
        if how.blocked() {
            return self
                .failed(
                    grab_id,
                    "removed by an administrator",
                    how == Removed::BlockAndSearch,
                    false,
                )
                .await;
        }
        let Ok(Some(mut r)) = self.store.by_grab(grab_id).await else {
            return;
        };
        r.state = state::CANCELLED.into();
        r.reason = Some("an administrator removed the download".into());
        r.updated_at = Timestamp::now();
        if let Err(e) = self.store.save(&r).await {
            tracing::error!(request = %r.id, error = %e, "requests: cannot save the request");
        }
    }
}
