//! The wanted engine (`docs/title-management.md`, section 3): three timed
//! scheduler jobs that search and grab without an administrator.
//!
//! - `wanted-missing` (every [`MISSING_EVERY`]) searches every monitored film
//!   and episode with no file.
//! - `wanted-cutoff` (every [`CUTOFF_EVERY`]) searches every monitored film
//!   and episode whose file is below the cutoff of a profile that allows
//!   upgrades; a grab must be an upgrade (the upgrade rules of
//!   `crates/release`).
//! - `rss-sync` (`KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES`, off at 0) reads
//!   the newest releases of every
//!   indexer with `rss` on, matches each to a monitored title and grabs the
//!   best release per wanted item.
//!
//! The rules both search jobs share:
//!
//! - An episode is searched only when it, its season and its series are
//!   monitored, and it aired. A film is searched only once its
//!   `minimum_availability` is reached ([`available`]).
//! - An item searched less than [`RESEARCH_AFTER`] ago is skipped, and so is
//!   an item an open grab (grabbed, downloading or completed) is for.
//! - A season with `titles::SEASON_PACK_MIN` or more items to search is
//!   searched as a pack first; the episodes a grabbed pack does not cover
//!   are searched alone (`TitleSearch::search_items`).
//! - The indexer back-off and limits, and the tag rule, are those of every
//!   automatic search (`super::search`, `super::tags`).
//!
//! A release found may wait for the delay profile or the minimum age before it
//! is downloaded (`super::holds`).
//!
//! The jobs run one at a time per kind: a timer does not start a job while
//! one of the kind is active.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::grab::{GrabRecord, GrabStore};
use super::holds::{How, Source, Want};
use super::search::{Recent, Searcher};
use super::titles::{Error, Item, JobResult, OutcomeKind, Title, TitleKind, TitleSearch};
use crate::clients::store::{Store as AcquisitionStore, StoredIndexer};
use moss_catalog::tables::TitleTable;
use moss_catalog::{TITLE_MOVIE, TITLE_SERIES};
use moss_download::indexer::IndexerRelease;
use moss_jobs::tasks::{self, Kind, Priority, Runtime, Scheduler, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_platform::db::{self, Db};
use moss_platform::schedule::{Live, Schedule, ServerZone};
use moss_platform::timestamp::{Duration, Timestamp, DAY, HOUR, MINUTE};
use moss_release::{Profile, Release};

/// The job kind of the missing search; its key is the kind.
pub const JOB_MISSING: &str = "wanted-missing";
/// The job kind of the cutoff search.
pub const JOB_CUTOFF: &str = "wanted-cutoff";
/// The job kind of the RSS sync.
pub const JOB_RSS: &str = "rss-sync";
/// The one task of a missing search job.
pub const KIND_MISSING: &str = "wanted-missing.run";
/// The one task of a cutoff search job.
pub const KIND_CUTOFF: &str = "wanted-cutoff.run";
/// The one task of an RSS sync job.
pub const KIND_RSS: &str = "rss-sync.run";

/// How often the missing search runs.
pub const MISSING_EVERY: Duration = Duration(6 * HOUR.0);
/// How often the cutoff search runs.
pub const CUTOFF_EVERY: Duration = Duration(DAY.0);
/// The setting of how often the RSS sync runs.
pub const RSS_SETTING: &str = "KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES";
/// The RSS sync's id on the Schedules page.
pub const RSS_SCHEDULE: &str = "wanted.rss";
/// An item searched less than this long ago is not searched again.
pub const RESEARCH_AFTER: Duration = Duration(DAY.0);
/// The wait before a timer's first job when the job never ran.
pub const FIRST_RUN_AFTER: Duration = Duration(2 * MINUTE.0);
/// With `released` availability and no digital or physical date, a film is
/// available this many days after its theatrical date.
pub const RELEASED_AFTER_CINEMAS_DAYS: i64 = 90;
/// Ends a job that has not moved on for this long (one indexer round per
/// search).
pub const NO_PROGRESS: Duration = Duration(10 * MINUTE.0);

// --- film availability -------------------------------------------------------

/// When a film may be searched (`movies.minimum_availability`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// As soon as it is known.
    Announced,
    /// From its theatrical date.
    InCinemas,
    /// From its digital or physical date (else the theatrical date plus
    /// [`RELEASED_AFTER_CINEMAS_DAYS`]).
    Released,
}

impl Availability {
    /// The stored key; an unknown key is `released`, the column default.
    pub fn from_key(key: &str) -> Availability {
        match key {
            "announced" => Availability::Announced,
            "in_cinemas" => Availability::InCinemas,
            _ => Availability::Released,
        }
    }
}

/// A film's known release dates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReleaseDates {
    /// The theatrical date (the provider's earliest cinema release, else the
    /// film's release date).
    pub in_cinemas: Option<NaiveDate>,
    /// The earliest digital release.
    pub digital: Option<NaiveDate>,
    /// The earliest physical release.
    pub physical: Option<NaiveDate>,
}

/// Whether a film with `dates` has reached `minimum` on `today`. A film
/// whose needed dates are all unknown is not available (except
/// `announced`).
pub fn available(minimum: Availability, dates: &ReleaseDates, today: NaiveDate) -> bool {
    match minimum {
        Availability::Announced => true,
        Availability::InCinemas => dates.in_cinemas.is_some_and(|d| d <= today),
        Availability::Released => {
            let home = match (dates.digital, dates.physical) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            match home {
                Some(d) => d <= today,
                None => dates.in_cinemas.is_some_and(|d| {
                    d + chrono::Duration::days(RELEASED_AFTER_CINEMAS_DAYS) <= today
                }),
            }
        }
    }
}

/// An ISO date (`YYYY-MM-DD`, any time part ignored).
pub(super) fn parse_date(text: &str) -> Option<NaiveDate> {
    let text = text.trim();
    NaiveDate::parse_from_str(text.get(..10).unwrap_or(text), "%Y-%m-%d").ok()
}

// --- results -----------------------------------------------------------------

/// One grab a job made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantedGrab {
    /// `movie` or `series`.
    pub title_kind: TitleKind,
    /// The film or series id.
    pub title_id: String,
    /// The title's name.
    pub title: String,
    /// `movie`, `episode` or `season` (a season pack).
    pub kind: String,
    /// The season (episodes and packs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<u32>,
    /// The episodes it is for (episodes and packs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub episode_ids: Vec<String>,
    /// The grab.
    pub grab_id: String,
    /// The release grabbed.
    pub release_title: String,
}

/// The progress and result of a `wanted-missing` or `wanted-cutoff` job.
/// Counts are of items (films and episodes): `grabbed + held + nothing_found +
/// failed = searched`; `searched` reaches `wanted` unless a title fails.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantedResult {
    /// Monitored titles looked at.
    pub titles: usize,
    /// Items to search, once the skips below are taken out.
    pub wanted: usize,
    /// Items searched so far (each episode of a grabbed pack counts).
    pub searched: usize,
    /// Items a grab covers.
    pub grabbed: usize,
    /// Items with a release that waits before it is downloaded.
    #[serde(default)]
    pub held: usize,
    /// Items searched with nothing accepted or no results.
    pub nothing_found: usize,
    /// Items whose accepted releases all failed to grab.
    pub failed: usize,
    /// Items skipped: searched less than 24 hours ago.
    pub skipped_recent: usize,
    /// Items skipped: an open grab is for them.
    pub skipped_in_flight: usize,
    /// Titles that could not be searched (no quality profile, a store
    /// error); each is a job warning.
    pub titles_failed: usize,
    /// The grabs, in order.
    pub grabs: Vec<WantedGrab>,
}

impl WantedResult {
    /// This result with one title's search added.
    fn with(&self, title: &Title, part: &JobResult) -> WantedResult {
        let mut out = self.clone();
        out.searched += part.searched;
        out.grabbed += part.grabbed;
        out.held += part.held;
        out.nothing_found += part.nothing_found;
        out.failed += part.failed;
        out.grabs.extend(
            part.searches
                .iter()
                .filter(|s| s.outcome == OutcomeKind::Grabbed)
                .map(|s| WantedGrab {
                    title_kind: title.kind,
                    title_id: title.id.clone(),
                    title: title.title.clone(),
                    kind: s.kind.to_string(),
                    season: s.season,
                    episode_ids: s.episode_ids.clone(),
                    grab_id: s.grab_id.clone().unwrap_or_default(),
                    release_title: s.release_title.clone().unwrap_or_default(),
                }),
        );
        out
    }
}

/// What came of one indexer in an RSS sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RssIndexer {
    /// The indexer's id.
    pub indexer_id: String,
    /// Its name.
    pub name: String,
    /// `read`, `skipped` (back-off or a limit) or `failed`.
    pub outcome: String,
    /// Items it listed.
    pub items: usize,
    /// Items newer than the newest one read before.
    pub new_items: usize,
    /// Why it was skipped or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The progress and result of an `rss-sync` job.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RssResult {
    /// One entry per indexer with `rss` on.
    pub indexers: Vec<RssIndexer>,
    /// Items listed, over every indexer.
    pub items: usize,
    /// Items newer than the newest one read before.
    pub new_items: usize,
    /// Items skipped: read by an earlier sync.
    pub skipped_read: usize,
    /// New items that name no monitored title (or name one ambiguously).
    pub unmatched: usize,
    /// New items for a monitored title but no wanted item (not monitored,
    /// not aired or available, has a file at the cutoff, or a pack with an
    /// episode not wanted).
    pub not_wanted: usize,
    /// New items for a wanted item.
    pub matched: usize,
    /// Wanted items (a film, an episode or a season) judged.
    pub searched: usize,
    /// Of those, items a release was grabbed for.
    pub grabbed: usize,
    /// Of those, items with a release that waits before it is downloaded.
    #[serde(default)]
    pub held: usize,
    /// Of those, items no release was accepted for.
    pub nothing_accepted: usize,
    /// Of those, items whose accepted releases all failed to grab.
    pub failed: usize,
    /// Wanted items skipped because an open grab is for them.
    pub skipped_in_flight: usize,
    /// The grabs, in order.
    pub grabs: Vec<WantedGrab>,
}

// --- open grabs --------------------------------------------------------------

/// The films, episodes and seasons open grabs are for.
#[derive(Debug, Default)]
pub(super) struct InFlight {
    movies: HashSet<String>,
    episodes: HashSet<String>,
    /// `(series id, season)` of a grab naming a season but no episode in
    /// the library.
    seasons: HashSet<(String, u32)>,
}

impl InFlight {
    pub(super) async fn load(db: &Db) -> Result<InFlight, db::Error> {
        let mut out = InFlight::default();
        for grab in GrabStore::new(db.clone()).active().await? {
            out.add(db, &grab).await?;
        }
        Ok(out)
    }

    async fn add(&mut self, db: &Db, grab: &GrabRecord) -> Result<(), db::Error> {
        let Some(target) = &grab.target else {
            return Ok(());
        };
        for r in moss_catalog::history::targets(db, target).await? {
            match (r.kind.as_str(), r.episode_id) {
                (TITLE_MOVIE, _) => {
                    self.movies.insert(r.id);
                }
                (TITLE_SERIES, Some(episode)) => {
                    self.episodes.insert(episode);
                }
                (TITLE_SERIES, None) => {
                    if let Some(season) = target
                        .get("season")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|s| u32::try_from(s).ok())
                    {
                        self.seasons.insert((r.id, season));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn holds(&self, title: &Title, item: &Item) -> bool {
        match title.kind {
            TitleKind::Movie => self.movies.contains(&item.id),
            TitleKind::Series => {
                self.episodes.contains(&item.id)
                    || item
                        .season
                        .is_some_and(|s| self.seasons.contains(&(title.id.clone(), s)))
            }
        }
    }

    fn mark(&mut self, title: &Title, items: &[&Item]) {
        for item in items {
            match title.kind {
                TitleKind::Movie => self.movies.insert(item.id.clone()),
                TitleKind::Series => self.episodes.insert(item.id.clone()),
            };
        }
    }
}

// --- the engine --------------------------------------------------------------

/// Which search job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Items with no file.
    Missing,
    /// Items with a file below the cutoff.
    Cutoff,
}

/// Whether the search job of `mode` wants `item` (before the recent and
/// in-flight skips).
fn eligible(mode: Mode, profile: &Profile, item: &Item) -> bool {
    item.monitored
        && item.aired
        && match (mode, item.held) {
            (Mode::Missing, held) => held.is_none(),
            (Mode::Cutoff, Some(h)) => {
                profile.upgrade_allowed && !profile.cutoff_met(h.quality, h.format_score)
            }
            (Mode::Cutoff, None) => false,
        }
}

/// Runs the wanted jobs.
pub struct Wanted {
    titles: Arc<TitleSearch>,
    indexers: AcquisitionStore,
}

impl Wanted {
    /// The engine over the title search (its stores, searcher and grabber).
    pub fn new(titles: Arc<TitleSearch>) -> Wanted {
        Wanted {
            indexers: AcquisitionStore::new(titles.db().clone()),
            titles,
        }
    }

    fn db(&self) -> &Db {
        self.titles.db()
    }

    fn searcher(&self) -> &Searcher {
        self.titles.searcher()
    }

    async fn monitored_titles(&self) -> Result<Vec<(TitleKind, String)>, Error> {
        let mut out = Vec::new();
        for (kind, table) in [
            (TitleKind::Movie, TitleTable::Movies),
            (TitleKind::Series, TitleTable::Series),
        ] {
            let rows = self
                .db()
                .query(&format!(
                    "SELECT id FROM {} WHERE monitored = ? ORDER BY sort_title, id",
                    table.as_sql()
                ))
                .bind(true)
                .fetch_all(self.db())
                .await?;
            for r in rows {
                out.push((kind, r.get::<String>("id")?));
            }
        }
        Ok(out)
    }

    async fn items(&self, title: &Title) -> Result<Vec<Item>, Error> {
        match title.kind {
            TitleKind::Movie => Ok(vec![self.titles.movie_item(title).await?]),
            TitleKind::Series => self.titles.episode_items(title, None).await,
        }
    }

    /// Whether a job of `mode` (`None`: the RSS sync) has anything to do,
    /// asked before a timer creates the job: both searches need a monitored
    /// title, and the RSS sync also needs an indexer with `rss` on.
    async fn has_work(&self, mode: Option<Mode>) -> Result<bool, Error> {
        let mut monitored = false;
        for table in [TitleTable::Movies, TitleTable::Series] {
            let row = self
                .db()
                .query(&format!(
                    "SELECT 1 FROM {} WHERE monitored = ? LIMIT 1",
                    table.as_sql()
                ))
                .bind(true)
                .fetch_optional(self.db())
                .await?;
            if row.is_some() {
                monitored = true;
                break;
            }
        }
        if !monitored || mode.is_some() {
            return Ok(monitored);
        }
        Ok(self
            .indexers
            .list_indexers()
            .await
            .map_err(|e| Error::Store(e.to_string()))?
            .iter()
            .any(reads_rss))
    }

    /// The `wanted-missing` job's work.
    pub async fn missing(
        &self,
        progress: &(dyn Fn(&WantedResult) + Send + Sync),
        warn: &(dyn Fn(String) + Send + Sync),
    ) -> Result<WantedResult, Error> {
        self.search(Mode::Missing, progress, warn).await
    }

    /// The `wanted-cutoff` job's work.
    pub async fn cutoff(
        &self,
        progress: &(dyn Fn(&WantedResult) + Send + Sync),
        warn: &(dyn Fn(String) + Send + Sync),
    ) -> Result<WantedResult, Error> {
        self.search(Mode::Cutoff, progress, warn).await
    }

    async fn search(
        &self,
        mode: Mode,
        progress: &(dyn Fn(&WantedResult) + Send + Sync),
        warn: &(dyn Fn(String) + Send + Sync),
    ) -> Result<WantedResult, Error> {
        let in_flight = InFlight::load(self.db()).await?;
        let cutoff_ms = Timestamp::now().sub(RESEARCH_AFTER).0;
        let mut result = WantedResult::default();
        // First every title's items, so `wanted` is known before searching.
        let mut work: Vec<(Title, Vec<Item>)> = Vec::new();
        for (kind, id) in self.monitored_titles().await? {
            result.titles += 1;
            let loaded = match self.titles.title(kind, &id).await {
                Ok(title) => match self.items(&title).await {
                    Ok(items) => Ok((title, items)),
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            };
            let (title, items) = match loaded {
                Ok(v) => v,
                Err(e) => {
                    result.titles_failed += 1;
                    warn(format!("{} {id}: {e}", kind.key()));
                    continue;
                }
            };
            // The cutoff job looks only at profiles that allow upgrades.
            if mode == Mode::Cutoff && !title.profile.upgrade_allowed {
                continue;
            }
            let mut wanted = Vec::new();
            for item in items {
                if !eligible(mode, &title.profile, &item) {
                    continue;
                }
                if item.searched_at.is_some_and(|at| at > cutoff_ms) {
                    result.skipped_recent += 1;
                } else if in_flight.holds(&title, &item) {
                    result.skipped_in_flight += 1;
                } else {
                    wanted.push(item);
                }
            }
            if !wanted.is_empty() {
                result.wanted += wanted.len();
                work.push((title, wanted));
            }
        }
        progress(&result);
        for (title, items) in work {
            let mut part = JobResult::default();
            let base = result.clone();
            let report = |r: &JobResult| progress(&base.with(&title, r));
            let outcome = self
                .titles
                .search_items(&title, &items, How::Automatic, &mut part, &report)
                .await;
            result = result.with(&title, &part);
            if let Err(e) = outcome {
                result.titles_failed += 1;
                warn(format!("{} \"{}\": {e}", title.kind.key(), title.title));
            }
            progress(&result);
        }
        Ok(result)
    }

    // --- RSS -----------------------------------------------------------------

    async fn last_published(&self, indexer_id: &str) -> Result<Option<i64>, db::Error> {
        Ok(self
            .db()
            .query("SELECT last_published FROM indexer_rss WHERE indexer_id = ?")
            .bind(indexer_id)
            .fetch_optional(self.db())
            .await?
            .map(|r| r.get::<Option<i64>>("last_published"))
            .transpose()?
            .flatten())
    }

    async fn save_read(
        &self,
        indexer_id: &str,
        last_published: Option<i64>,
    ) -> Result<(), db::Error> {
        self.db()
            .query(
                "INSERT INTO indexer_rss (indexer_id, last_published, read_at) VALUES (?, ?, ?) \
                 ON CONFLICT (indexer_id) DO UPDATE SET last_published = excluded.last_published, \
                 read_at = excluded.read_at",
            )
            .bind(indexer_id)
            .bind(last_published)
            .bind(Timestamp::now().0)
            .execute(self.db())
            .await?;
        Ok(())
    }

    /// The `rss-sync` job's work.
    pub async fn rss(
        &self,
        progress: &(dyn Fn(&RssResult) + Send + Sync),
        warn: &(dyn Fn(String) + Send + Sync),
    ) -> Result<RssResult, Error> {
        let mut result = RssResult::default();
        let indexers: Vec<StoredIndexer> = self
            .indexers
            .list_indexers()
            .await
            .map_err(|e| Error::Store(e.to_string()))?
            .into_iter()
            .filter(reads_rss)
            .collect();
        // The new items of each indexer read, by indexer index.
        let mut fresh: Vec<(usize, IndexerRelease)> = Vec::new();
        let mut reads: Vec<(String, Option<i64>)> = Vec::new();
        for (n, indexer) in indexers.iter().enumerate() {
            let settings = &indexer.row.settings;
            let mut entry = RssIndexer {
                indexer_id: indexer.row.id.clone(),
                name: settings.name.clone(),
                outcome: "read".into(),
                items: 0,
                new_items: 0,
                message: None,
            };
            match self.searcher().recent(indexer).await {
                Recent::Items(items) => {
                    let last = self.last_published(&indexer.row.id).await?;
                    entry.items = items.len();
                    let mut newest = last;
                    for item in items {
                        let published = item.published.map(|t| t.0);
                        if let (Some(p), Some(l)) = (published, last) {
                            if p <= l {
                                result.skipped_read += 1;
                                continue;
                            }
                        }
                        if let Some(p) = published {
                            newest = Some(newest.map_or(p, |l| l.max(p)));
                        }
                        entry.new_items += 1;
                        fresh.push((n, item));
                    }
                    reads.push((indexer.row.id.clone(), newest));
                }
                Recent::Failed(e) => {
                    entry.outcome = "failed".into();
                    entry.message = Some(e.to_string());
                    warn(format!("indexer \"{}\": {e}", settings.name));
                }
                Recent::Skipped(reason, _) => {
                    entry.outcome = "skipped".into();
                    entry.message = Some(reason.text().to_string());
                }
            }
            result.items += entry.items;
            result.new_items += entry.new_items;
            result.indexers.push(entry);
        }
        progress(&result);

        if !fresh.is_empty() {
            self.rss_grab(&indexers, fresh, &mut result, progress, warn)
                .await?;
        }
        for (id, newest) in reads {
            self.save_read(&id, newest).await?;
        }
        progress(&result);
        Ok(result)
    }

    /// Matches the new items to wanted items and grabs the best release of
    /// each, season packs first.
    async fn rss_grab(
        &self,
        indexers: &[StoredIndexer],
        fresh: Vec<(usize, IndexerRelease)>,
        result: &mut RssResult,
        progress: &(dyn Fn(&RssResult) + Send + Sync),
        warn: &(dyn Fn(String) + Send + Sync),
    ) -> Result<(), Error> {
        let index = TitleIndex::load(self.db()).await?;
        let mut in_flight = InFlight::load(self.db()).await?;
        // Each matched title's facts and items, loaded once.
        let mut loaded: HashMap<(TitleKind, String), Option<Loaded>> = HashMap::new();
        // The releases per wanted item: (title, item ids, pack season).
        let mut groups: BTreeMap<GroupKey, Vec<(usize, IndexerRelease)>> = BTreeMap::new();
        for (n, item) in fresh {
            let protocol = indexers[n].row.settings.indexer_kind().protocol();
            let release = Release::new(&item.title, protocol);
            let Some((kind, id)) = index.find(&item, &release) else {
                result.unmatched += 1;
                continue;
            };
            let key = (kind, id.clone());
            if !loaded.contains_key(&key) {
                let facts = match self.titles.title(kind, &id).await {
                    Ok(title) => match self.items(&title).await {
                        Ok(items) => Some((title, items)),
                        Err(e) => {
                            warn(format!("{} {id}: {e}", kind.key()));
                            None
                        }
                    },
                    Err(e) => {
                        warn(format!("{} {id}: {e}", kind.key()));
                        None
                    }
                };
                loaded.insert(key.clone(), facts);
            }
            let Some((title, items)) = loaded.get(&key).and_then(Option::as_ref) else {
                result.not_wanted += 1;
                continue;
            };
            // The title's tags must allow the indexer, as for a search.
            if !super::tags::applies(&title.tags, &indexers[n].row.settings.tags) {
                result.not_wanted += 1;
                continue;
            }
            match wanted_of(title, items, &release) {
                Some(group) => {
                    result.matched += 1;
                    groups
                        .entry(GroupKey {
                            pack: group.pack.is_none(),
                            kind,
                            title_id: id,
                            season: group.pack,
                            item_ids: group.ids,
                        })
                        .or_default()
                        .push((n, item));
                }
                None => result.not_wanted += 1,
            }
        }
        progress(result);

        // Packs sort first (`pack` false before true).
        for (key, releases) in groups {
            let Some((title, items)) = loaded
                .get(&(key.kind, key.title_id.clone()))
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let chosen: Vec<&Item> = key
                .item_ids
                .iter()
                .filter_map(|id| items.iter().find(|i| &i.id == id))
                .collect();
            if chosen.is_empty() {
                continue;
            }
            if chosen.iter().any(|i| in_flight.holds(title, i)) {
                result.skipped_in_flight += 1;
                continue;
            }
            let pack = key.season;
            let mut by_indexer: BTreeMap<usize, Vec<IndexerRelease>> = BTreeMap::new();
            for (n, item) in releases {
                by_indexer.entry(n).or_default().push(item);
            }
            let read = by_indexer
                .into_iter()
                .map(|(n, items)| (indexers[n].clone(), items))
                .collect();
            let season = chosen[0].season;
            let wanted: Vec<Item> = chosen.iter().map(|i| (*i).clone()).collect();
            let want = Want {
                title,
                items: &wanted,
                pack,
            };
            let outcome = match self
                .titles
                .take(want, Source::Read(read), How::Automatic)
                .await
            {
                Ok(o) => o,
                Err(e) => {
                    warn(format!("{} \"{}\": {e}", title.kind.key(), title.title));
                    continue;
                }
            };
            result.searched += 1;
            match (outcome.grab, outcome.grab_error) {
                (Some(record), _) => {
                    result.grabbed += 1;
                    in_flight.mark(title, &chosen);
                    result.grabs.push(WantedGrab {
                        title_kind: title.kind,
                        title_id: title.id.clone(),
                        title: title.title.clone(),
                        kind: match (title.kind, pack) {
                            (TitleKind::Movie, _) => "movie",
                            (TitleKind::Series, Some(_)) => "season",
                            (TitleKind::Series, None) => "episode",
                        }
                        .to_string(),
                        season: if title.kind == TitleKind::Series {
                            season
                        } else {
                            None
                        },
                        episode_ids: if title.kind == TitleKind::Series {
                            key.item_ids.clone()
                        } else {
                            Vec::new()
                        },
                        grab_id: record.id,
                        release_title: record.release_title,
                    });
                }
                (None, Some((e, _))) => {
                    result.failed += 1;
                    warn(format!("{} \"{}\": {e}", title.kind.key(), title.title));
                }
                (None, None) if outcome.kind == OutcomeKind::Held => result.held += 1,
                (None, None) => result.nothing_accepted += 1,
            }
            progress(result);
        }
        Ok(())
    }
}

/// A title the RSS sync loaded, with its items; `None` in the map when it
/// could not load.
type Loaded = (Title, Vec<Item>);

/// One wanted item of the RSS sync. Packs sort first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    /// False for a season pack, so packs sort first.
    pack: bool,
    kind: TitleKind,
    title_id: String,
    season: Option<u32>,
    item_ids: Vec<String>,
}

/// The wanted item a release is for.
struct Wanted1 {
    /// The film's id or the episodes' ids.
    ids: Vec<String>,
    /// The season of a season pack.
    pack: Option<u32>,
}

/// The wanted item of `title` that `release` is for, if any: the film; one
/// or more episodes by season and number (or their place in the other
/// episode order, or by absolute number for anime and absolute order);
/// or a season pack when every aired, monitored episode of the season is
/// wanted.
fn wanted_of(title: &Title, items: &[Item], release: &Release) -> Option<Wanted1> {
    let profile = &title.profile;
    let e = &release.parsed.episodes;
    match title.kind {
        TitleKind::Movie => {
            let item = items.first()?;
            (e.is_empty() && item.wanted_by(profile)).then(|| Wanted1 {
                ids: vec![item.id.clone()],
                pack: None,
            })
        }
        TitleKind::Series => {
            if e.full_season {
                let [season] = e.seasons[..] else {
                    return None;
                };
                // A pack names the aired season (in absolute order, not the
                // episodes' own).
                let in_season: Vec<&Item> = items
                    .iter()
                    .filter(|i| i.named(title).0 == Some(season) && i.monitored && i.aired)
                    .collect();
                if in_season.is_empty() || !in_season.iter().all(|i| i.wanted_by(profile)) {
                    return None;
                }
                return Some(Wanted1 {
                    ids: in_season.iter().map(|i| i.id.clone()).collect(),
                    pack: Some(season),
                });
            }
            let named: Vec<&Item> = if !e.episodes.is_empty() {
                let season = match e.seasons[..] {
                    [s] => s,
                    [] => 1,
                    _ => return None,
                };
                // By the episode's own place, else by its place in the
                // other episode order.
                e.episodes
                    .iter()
                    .map(|n| {
                        items
                            .iter()
                            .find(|i| i.season == Some(season) && i.number == Some(*n))
                            .or_else(|| items.iter().find(|i| i.alt == Some((season, *n))))
                    })
                    .collect::<Option<Vec<_>>>()?
            } else if (title.anime || title.absolute_order) && !e.absolute.is_empty() {
                e.absolute
                    .iter()
                    .map(|a| items.iter().find(|i| i.absolute == Some(*a)))
                    .collect::<Option<Vec<_>>>()?
            } else {
                return None;
            };
            // One season per grab target.
            let season = named.first()?.season;
            if named
                .iter()
                .any(|i| i.season != season || !i.wanted_by(profile))
            {
                return None;
            }
            Some(Wanted1 {
                ids: named.iter().map(|i| i.id.clone()).collect(),
                pack: None,
            })
        }
    }
}

impl Item {
    /// Monitored, aired (a film: available) and missing, or below the
    /// cutoff of a profile that allows upgrades.
    fn wanted_by(&self, profile: &Profile) -> bool {
        eligible(Mode::Missing, profile, self) || eligible(Mode::Cutoff, profile, self)
    }
}

// --- the RSS title index -----------------------------------------------------

/// A title name reduced for matching: lower case, `&` read as `and`,
/// letters and digits only, a leading `the` dropped.
pub(super) fn normalize(name: &str) -> String {
    let lower = name.to_lowercase().replace('&', " and ");
    let words: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let words = match words.first().map(String::as_str) {
        Some("the") if words.len() > 1 => &words[1..],
        _ => &words[..],
    };
    words.concat()
}

/// A monitored title as the RSS sync matches it.
#[derive(Debug, Default)]
struct Candidate {
    kind: Option<TitleKind>,
    id: String,
    names: HashSet<String>,
    year: Option<u16>,
    tmdb: Option<u32>,
    tvdb: Option<u32>,
    imdb: Option<String>,
}

/// Every monitored title, by name and id.
#[derive(Debug, Default)]
struct TitleIndex {
    titles: Vec<Candidate>,
}

impl TitleIndex {
    async fn load(db: &Db) -> Result<TitleIndex, Error> {
        let rows = db
            .query(&format!(
                "SELECT '{movie}' AS kind, t.id, t.title, t.year, t.metadata_id, \
                 m.title AS meta_title, m.year AS meta_year, m.provider, m.provider_id \
                 FROM movies t LEFT JOIN titles_metadata m ON m.id = t.metadata_id \
                 WHERE t.monitored = ? \
                 UNION ALL \
                 SELECT '{series}' AS kind, t.id, t.title, t.year, t.metadata_id, \
                 m.title AS meta_title, m.year AS meta_year, m.provider, m.provider_id \
                 FROM series t LEFT JOIN titles_metadata m ON m.id = t.metadata_id \
                 WHERE t.monitored = ? \
                 ORDER BY 1, 2",
                movie = TITLE_MOVIE,
                series = TITLE_SERIES,
            ))
            .bind(true)
            .bind(true)
            .fetch_all(db)
            .await?;

        let mut aliases: HashMap<String, Vec<String>> = HashMap::new();
        for a in db
            .query(
                "SELECT title_id, text FROM title_aliases WHERE title_id IN ( \
                 SELECT metadata_id FROM movies WHERE monitored = ? AND metadata_id IS NOT NULL \
                 UNION SELECT metadata_id FROM series WHERE monitored = ? \
                 AND metadata_id IS NOT NULL)",
            )
            .bind(true)
            .bind(true)
            .fetch_all(db)
            .await?
        {
            aliases
                .entry(a.get("title_id")?)
                .or_default()
                .push(a.get("text")?);
        }

        let mut external: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();
        for e in db
            .query(&format!(
                "SELECT owner_kind, owner_id, provider, external_id FROM external_ids \
                 WHERE (owner_kind = '{movie}' AND owner_id IN ( \
                   SELECT id FROM movies WHERE monitored = ? \
                   UNION SELECT metadata_id FROM movies WHERE monitored = ? \
                   AND metadata_id IS NOT NULL)) \
                 OR (owner_kind = '{series}' AND owner_id IN ( \
                   SELECT id FROM series WHERE monitored = ? \
                   UNION SELECT metadata_id FROM series WHERE monitored = ? \
                   AND metadata_id IS NOT NULL))",
                movie = TITLE_MOVIE,
                series = TITLE_SERIES,
            ))
            .bind(true)
            .bind(true)
            .bind(true)
            .bind(true)
            .fetch_all(db)
            .await?
        {
            external
                .entry((e.get("owner_kind")?, e.get("owner_id")?))
                .or_default()
                .push((e.get("provider")?, e.get("external_id")?));
        }

        let mut titles = Vec::with_capacity(rows.len());
        for r in rows {
            let kind_label: String = r.get("kind")?;
            let kind = if kind_label == TITLE_MOVIE {
                TitleKind::Movie
            } else {
                TitleKind::Series
            };
            let id: String = r.get("id")?;
            let metadata_id: Option<String> = r.get("metadata_id")?;
            let metadata_id = metadata_id.filter(|m| !m.is_empty());
            let mut c = Candidate {
                kind: Some(kind),
                id: id.clone(),
                ..Candidate::default()
            };
            for col in ["title", "meta_title"] {
                if let Some(name) = r.get::<Option<String>>(col)? {
                    let name = normalize(&name);
                    if !name.is_empty() {
                        c.names.insert(name);
                    }
                }
            }
            let year: Option<i64> = r.get("year")?;
            let meta_year: Option<i64> = r.get("meta_year")?;
            c.year = year
                .filter(|y| *y > 0)
                .or(meta_year.filter(|y| *y > 0))
                .and_then(|y| u16::try_from(y).ok());
            let provider: Option<String> = r.get("provider")?;
            let provider_id: Option<String> = r.get("provider_id")?;
            if let (Some(p), Some(v)) = (provider, provider_id) {
                c.set_id(&p, &v);
            }
            if let Some(names) = metadata_id.as_ref().and_then(|mid| aliases.get(mid)) {
                for alias in names {
                    let name = normalize(alias);
                    if !name.is_empty() {
                        c.names.insert(name);
                    }
                }
            }
            let mut ids: Vec<&(String, String)> = Vec::new();
            for owner in std::iter::once(&id).chain(metadata_id.as_ref()) {
                if let Some(found) = external.get(&(kind_label.clone(), owner.clone())) {
                    ids.extend(found);
                }
            }
            ids.sort();
            for (p, v) in ids {
                c.set_id(p, v);
            }
            titles.push(c);
        }
        Ok(TitleIndex { titles })
    }

    /// The monitored title `item` is for: by an id the indexer gives, else
    /// by name (and year when both are known). A release naming seasons or
    /// episodes is for a series, any other for a film. `None` when no title,
    /// or more than one, fits.
    fn find(&self, item: &IndexerRelease, release: &Release) -> Option<(TitleKind, String)> {
        let parsed = &release.parsed;
        let kind = if parsed.episodes.is_empty() {
            TitleKind::Movie
        } else {
            TitleKind::Series
        };
        let of_kind = || self.titles.iter().filter(|c| c.kind == Some(kind));
        let by_id: Vec<&Candidate> = of_kind()
            .filter(|c| match kind {
                TitleKind::Movie => {
                    (item.tmdb_id.is_some() && c.tmdb == item.tmdb_id)
                        || (item.imdb_id.is_some() && c.imdb == item.imdb_id)
                }
                TitleKind::Series => item.tvdb_id.is_some() && c.tvdb == item.tvdb_id,
            })
            .collect();
        if let [one] = by_id[..] {
            return Some((kind, one.id.clone()));
        }
        let names: Vec<String> = std::iter::once(&parsed.title)
            .chain(parsed.alt_titles.iter())
            .map(|n| normalize(n))
            .filter(|n| !n.is_empty())
            .collect();
        let mut by_name: Vec<&Candidate> = of_kind()
            .filter(|c| names.iter().any(|n| c.names.contains(n)))
            .collect();
        // A film's year must match when both are known; a series' year
        // only breaks a tie.
        match kind {
            TitleKind::Movie => {
                by_name.retain(|c| match (c.year, parsed.year) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                });
            }
            TitleKind::Series => {
                if by_name.len() > 1 {
                    if let Some(year) = parsed.year {
                        by_name.retain(|c| c.year == Some(year));
                    }
                }
            }
        }
        match by_name[..] {
            [one] => Some((kind, one.id.clone())),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "wanted_index_tests.rs"]
mod index_tests;

impl Candidate {
    fn set_id(&mut self, provider: &str, value: &str) {
        match provider {
            "tmdb" if self.tmdb.is_none() => self.tmdb = value.parse().ok(),
            "tvdb" if self.tvdb.is_none() => self.tvdb = value.parse().ok(),
            "imdb" if self.imdb.is_none() && value.starts_with("tt") => {
                self.imdb = Some(value.to_string())
            }
            _ => {}
        }
    }
}

// --- the jobs ----------------------------------------------------------------

/// Runs `work` with a warning callback whose messages become job warnings
/// as they come; every one is written before this returns.
async fn with_warnings<T, F, Fut>(rt: &Runtime, work: F) -> T
where
    F: FnOnce(Box<dyn Fn(String) + Send + Sync>) -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let warn: Box<dyn Fn(String) + Send + Sync> = Box::new(move |message| {
        let _ = tx.send(message);
    });
    let write = async {
        while let Some(message) = rx.recv().await {
            rt.warn(&message).await;
        }
    };
    let (out, ()) = tokio::join!(work(warn), write);
    out
}

/// Adds the three task kinds to `scheduler`. One attempt only: a retry
/// would grab again what the first run grabbed. Call it before the
/// scheduler runs.
pub fn register(scheduler: &Arc<Scheduler>, wanted: &Arc<Wanted>) -> tasks::Result<()> {
    for (name, mode) in [
        (KIND_MISSING, Some(Mode::Missing)),
        (KIND_CUTOFF, Some(Mode::Cutoff)),
        (KIND_RSS, None),
    ] {
        let check = Arc::clone(wanted);
        let wanted = Arc::clone(wanted);
        let kind = Kind {
            max_attempts: 1,
            no_progress: NO_PROGRESS,
            ..Kind::new(name, move |_task, rt| {
                let wanted = Arc::clone(&wanted);
                Box::pin(async move {
                    let fail = |e: Error| TaskFailure::plain(e.to_string());
                    match mode {
                        Some(mode) => {
                            let report = {
                                let rt = rt.clone();
                                move |r: &WantedResult| rt.report(tasks::to_raw(r))
                            };
                            let result = with_warnings(&rt, |warn| async move {
                                wanted.search(mode, &report, &*warn).await
                            })
                            .await
                            .map_err(fail)?;
                            rt.report(tasks::to_raw(&result));
                            rt.set_result(|_| tasks::to_raw(&result)).await;
                            note_grabs(&rt, result.grabbed);
                        }
                        None => {
                            let report = {
                                let rt = rt.clone();
                                move |r: &RssResult| rt.report(tasks::to_raw(r))
                            };
                            let result = with_warnings(&rt, |warn| async move {
                                wanted.rss(&report, &*warn).await
                            })
                            .await
                            .map_err(fail)?;
                            rt.report(tasks::to_raw(&result));
                            rt.set_result(|_| tasks::to_raw(&result)).await;
                            note_grabs(&rt, result.grabbed);
                        }
                    }
                    Ok(())
                })
            })
        };
        scheduler.register(kind.with_work_check(move |_| {
            let wanted = Arc::clone(&check);
            Box::pin(async move { wanted.has_work(mode).await.map_err(|e| e.to_string()) })
        }))?;
    }
    Ok(())
}

/// Whether the RSS sync reads `indexer`. An indexer has no on switch of its
/// own: `rss` is the one the sync obeys, so the work check and the run share
/// this rule.
fn reads_rss(indexer: &StoredIndexer) -> bool {
    indexer.row.settings.rss
}

/// Writes the grabs to the job log: a timed run that grabbed nothing leaves
/// no history ([`Scheduler::start_timed`]).
fn note_grabs(rt: &Runtime, grabbed: usize) {
    if grabbed > 0 {
        rt.log(
            tasks::Level::Info,
            "grabbed releases",
            vec![("grabbed", serde_json::json!(grabbed))],
        );
    }
}

/// The task kind of job kind `job`.
fn task_kind(job: &str) -> &'static str {
    match job {
        JOB_MISSING => KIND_MISSING,
        JOB_CUTOFF => KIND_CUTOFF,
        _ => KIND_RSS,
    }
}

/// The one-task job of kind `job` (one of [`JOB_MISSING`], [`JOB_CUTOFF`],
/// [`JOB_RSS`]); its key is the kind.
pub fn job(job: &'static str) -> moss_jobs::schedules::OneTaskJob {
    moss_jobs::schedules::OneTaskJob {
        job,
        key: job,
        task: task_kind(job),
        level: Priority::Background,
    }
}

/// What a timer's start of a wanted job did.
#[derive(Debug)]
pub enum Start {
    /// A job started, by id. It still leaves no history when it grabbed
    /// nothing.
    Started(String),
    /// The last job of the kind still runs; it is left alone, not promoted.
    Running,
    /// Nothing to do (no monitored title, or for the RSS sync no indexer
    /// with `rss` on): no job was created.
    Idle,
}

/// The timer's start of the wanted job of kind `job`.
pub async fn start(scheduler: &Arc<Scheduler>, job: &'static str) -> tasks::Result<Start> {
    if scheduler.store().active_job(job, job).await?.is_some() {
        return Ok(Start::Running);
    }
    Ok(match self::job(job).start_timed(scheduler).await? {
        Some((job, _)) => Start::Started(job.id),
        None => Start::Idle,
    })
}

/// The timers of the two searches: `(job kind, schedule id, label, interval)`.
pub const TIMERS: [(&str, &str, &str, Duration); 2] = [
    (
        JOB_MISSING,
        "wanted.missing",
        "Missing Search",
        MISSING_EVERY,
    ),
    (
        JOB_CUTOFF,
        "wanted.cutoff",
        "Cutoff Unmet Search",
        CUTOFF_EVERY,
    ),
];

/// The RSS sync's schedule for `minutes` ([`RSS_SETTING`]): never at 0.
pub fn rss_schedule(minutes: i64) -> Schedule {
    if minutes <= 0 {
        Schedule::Manual
    } else {
        Schedule::Every(Duration(minutes.saturating_mul(MINUTE.0)))
    }
}

/// When the RSS sync runs, changed without a restart.
pub struct RssTimer {
    live: Arc<Live>,
    schedules: Arc<moss_jobs::schedules::Registry>,
}

impl RssTimer {
    /// Runs the sync every `minutes` from now on; 0 turns it off.
    pub fn set_minutes(&self, minutes: i64) {
        let schedule = rss_schedule(minutes);
        self.schedules.set_schedule(RSS_SCHEDULE, &schedule);
        self.live.set(schedule);
    }
}

/// Starts the three timers: each starts its job every interval (the first
/// one an interval after the last job of the kind was created, else after
/// [`FIRST_RUN_AFTER`]), and records its passes in `schedules`. The RSS sync
/// runs every `rss_minutes`, and the answer changes that. Runs on `background`
/// until it is cancelled.
pub fn start_timers(
    scheduler: Arc<Scheduler>,
    schedules: Arc<moss_jobs::schedules::Registry>,
    rss_minutes: i64,
    background: &moss_platform::background::Background,
) -> RssTimer {
    let rss = rss_schedule(rss_minutes);
    schedules.register(RSS_SCHEDULE, "RSS Sync", &rss, true);
    schedules.set_setting(RSS_SCHEDULE, RSS_SETTING);
    if matches!(rss, Schedule::Manual) {
        // Says why there is no next run.
        schedules.set_schedule(RSS_SCHEDULE, &rss);
    }
    schedules.set_runner(
        RSS_SCHEDULE,
        self::job(JOB_RSS).runner(Arc::clone(&scheduler)),
    );
    let live = Live::new(rss, Arc::new(ServerZone::default()));
    let mut timers = vec![(
        JOB_RSS,
        RSS_SCHEDULE,
        Duration(rss_minutes.saturating_mul(MINUTE.0)),
        When::Planned(Arc::clone(&live)),
    )];
    for (job, id, label, every) in TIMERS {
        schedules.register(id, label, &Schedule::Every(every), true);
        schedules.set_runner(id, self::job(job).runner(Arc::clone(&scheduler)));
        timers.push((job, id, every, When::Every(every.std())));
    }
    let token = background.token();
    let timer = RssTimer {
        live,
        schedules: Arc::clone(&schedules),
    };
    let background = background.clone();
    background.clone().spawn("wanted.timers", async move {
        for (job, id, every, when) in timers {
            let now = Timestamp::now();
            let first = match scheduler.store().latest_job(job, job).await {
                Ok(Some(last)) => last.created_at.add(every).max(now.add(FIRST_RUN_AFTER)),
                _ => now.add(FIRST_RUN_AFTER),
            };
            if token.is_cancelled() {
                return;
            }
            let scheduler = Arc::clone(&scheduler);
            let records = Arc::clone(&schedules);
            let delay = std::time::Duration::from_millis((first.0 - now.0).max(0) as u64);
            Timer::new(id, when)
                .first(First::After(delay))
                .run_records_ran()
                .spawn(&background, Some(Arc::clone(&schedules)), move |_| {
                    let scheduler = Arc::clone(&scheduler);
                    let schedules = Arc::clone(&records);
                    async move {
                        match start(&scheduler, job).await {
                            Ok(Start::Started(_) | Start::Idle) => schedules.ran(id),
                            Ok(Start::Running) => {
                                tracing::debug!(job, "wanted: the last job still runs")
                            }
                            Err(e) => {
                                tracing::warn!(job, error = %e, "wanted: cannot start the job")
                            }
                        }
                    }
                });
        }
    });
    timer
}
