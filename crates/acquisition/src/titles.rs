//! Title searches (`docs/title-management.md`, section 6): search a film or
//! an episode found in the library and grab the best accepted release.
//!
//! - [`TitleSearch::search_title`] is the `title-search` job behind
//!   `POST /admin/series/{id}/search` and `POST /admin/movies/{id}/search`.
//!   For a series it searches every wanted episode: monitored (episode,
//!   season and series), aired, and with no live file, or with a file below
//!   the profile cutoff when the profile allows upgrades. A season with
//!   [`SEASON_PACK_MIN`] or more wanted episodes is searched as a season
//!   pack first; episodes a grabbed pack covers are not searched again. A
//!   film is searched by hand, whatever its monitored flag.
//! - [`TitleSearch::search_episode`] searches one episode now, whatever its
//!   flags (`POST /admin/episodes/{id}/search`).
//! - [`TitleSearch::episode_input`] and [`TitleSearch::movie_input`] fill the
//!   input of an administrator's release search from the title.
//!
//! A grab for an item that has a file must be an upgrade under the upgrade
//! rules of `crates/release` (the file is the search's `held`). Grabs write
//! `grabbed` history with `manual` false. The wanted engine
//! (`super::wanted`) reuses the facts and [`TitleSearch::search_items`].

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::grab::{GrabError, GrabRecord, GrabRequest, Grabber};
use super::holds::{How, Source, Want};
use super::import::{Target, TargetEpisode};
use super::search::{Found, Outcome, SearchInput, Searcher};
use crate::clients::store::Store as AcquisitionStore;
use crate::quality::{original_language, scoring, Error as QualityError, Store as QualityStore};
use moss_catalog::tables::TitleTable;
use moss_catalog::{OWNER_EPISODE, OWNER_MOVIE, TITLE_MOVIE, TITLE_SERIES};
use moss_download::indexer::Query;
use moss_jobs::tasks::{self, Job, JobSpec, Kind, NewTask, Priority, Scheduler, TaskFailure};
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::{Duration, Timestamp, MINUTE};
use moss_release::{score_of, FormatSet, Held, Profile, Protocol, Quality, Release};

/// The values of `series.series_type`.
pub const SERIES_TYPES: &[&str] = &["standard", "daily", "anime"];
/// The values of `series.monitor_new_seasons`.
pub const MONITOR_NEW_SEASONS: &[&str] = &["all", "none"];
/// The values of `movies.minimum_availability`.
pub const MINIMUM_AVAILABILITY: &[&str] = &["announced", "in_cinemas", "released"];

/// The scheduler job kind of a title search; its key is `series:<id>` or
/// `movie:<id>`.
pub const JOB_KIND: &str = "title-search";
/// The one task of a title search job.
pub const KIND_RUN: &str = "title-search.run";
/// A season with this many wanted episodes is searched as a pack first.
pub const SEASON_PACK_MIN: usize = 3;
/// The most rejection reasons an outcome lists.
pub const MAX_REASONS: usize = 5;
/// The refusal code of an accepted release that is for another episode, or
/// is not the season pack a pack search asked for.
pub const WRONG_ITEM: &str = "wrong_item";

/// A title search failure.
#[derive(Debug, Error)]
pub enum Error {
    /// No such film, series or episode.
    #[error("title search: not found")]
    NotFound,
    /// No quality profile exists to judge releases.
    #[error("title search: no quality profile")]
    NoProfile,
    /// Every accepted release failed to grab; the last error and the
    /// protocol of that release.
    #[error("{0}")]
    Grab(GrabError, Protocol),
    /// A store failed.
    #[error("title search: {0}")]
    Store(String),
}

fn store_err(e: impl std::fmt::Display) -> Error {
    Error::Store(e.to_string())
}

impl From<db::Error> for Error {
    fn from(e: db::Error) -> Error {
        store_err(e)
    }
}

/// A film or a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleKind {
    /// A row of `series`.
    Series,
    /// A row of `movies`.
    Movie,
}

impl TitleKind {
    pub(super) fn key(self) -> &'static str {
        match self {
            TitleKind::Series => "series",
            TitleKind::Movie => "movie",
        }
    }
}

/// What came of searching one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeKind {
    /// A release went to a download client.
    Grabbed,
    /// Releases were found, none was accepted.
    NothingAccepted,
    /// No indexer listed anything (or none is enabled for automatic search).
    NoResults,
    /// Releases were accepted but every grab failed (job only; the episode
    /// route answers with the grab error).
    GrabFailed,
    /// Releases were accepted and wait: the delay profile or the minimum age
    /// holds them (`super::holds`).
    Held,
}

/// A rejection reason and how many releases it refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reason {
    /// The refusal code.
    pub code: String,
    /// The refusal text.
    pub text: String,
    /// Releases it refused.
    pub count: usize,
}

/// What came of searching one item.
#[derive(Debug)]
pub struct ItemOutcome {
    /// Grabbed, nothing accepted or no results.
    pub kind: OutcomeKind,
    /// The grab, when grabbed.
    pub grab: Option<GrabRecord>,
    /// The top rejection reasons, most common first, when nothing was
    /// accepted.
    pub reasons: Vec<Reason>,
    /// Releases the indexers listed.
    pub releases: usize,
    /// Indexers asked.
    pub indexers_asked: usize,
    /// The last grab error and its release's protocol, for
    /// [`OutcomeKind::GrabFailed`].
    pub grab_error: Option<(GrabError, Protocol)>,
    /// When a held release may be downloaded, for [`OutcomeKind::Held`].
    pub held_until: Option<Timestamp>,
}

/// One search of a job.
#[derive(Debug, Clone, Serialize)]
pub struct SearchRecord {
    /// `movie`, `episode` or `season` (a season pack).
    pub kind: &'static str,
    /// The film or episode id; `None` for a season pack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The season (episodes and packs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<u32>,
    /// The episode number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode: Option<u32>,
    /// The episodes it was for (episodes and packs).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub episode_ids: Vec<String>,
    /// What came of it.
    pub outcome: OutcomeKind,
    /// The grab id, when grabbed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grab_id: Option<String>,
    /// The grabbed release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_title: Option<String>,
    /// Why the grab failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// When a held release may be downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_until: Option<Timestamp>,
}

/// A job's progress and result. Counts are of items (films or episodes):
/// `grabbed + held + nothing_found + failed = wanted` once the job is done.
#[derive(Debug, Clone, Default, Serialize)]
pub struct JobResult {
    /// Items wanted when the job started.
    pub wanted: usize,
    /// Items searched so far.
    pub searched: usize,
    /// Items a grab covers (each episode of a grabbed pack counts).
    pub grabbed: usize,
    /// Items with a release that waits (each episode of a held pack counts).
    pub held: usize,
    /// Items searched with nothing accepted or no results.
    pub nothing_found: usize,
    /// Items whose accepted releases all failed to grab.
    pub failed: usize,
    /// Every search, packs first, in order.
    pub searches: Vec<SearchRecord>,
}

/// A title in words, as a job's subject names it: a film with its year
/// ("Dune (2021)"), a series by its name alone.
pub fn title_subject(title: &str, year: Option<i64>, film: bool) -> String {
    let title = title.trim();
    match year.filter(|y| *y > 0) {
        Some(year) if film => format!("{title} ({year})"),
        _ => title.to_string(),
    }
}

/// The facts of a film or series that every item shares.
#[derive(Debug, Clone)]
pub(super) struct Title {
    pub(super) kind: TitleKind,
    pub(super) id: String,
    pub(super) library_id: String,
    pub(super) title: String,
    pub(super) year: Option<u16>,
    pub(super) tmdb_id: Option<u32>,
    pub(super) tvdb_id: Option<u32>,
    pub(super) imdb_id: Option<String>,
    pub(super) runtime_minutes: Option<f64>,
    /// A series: how many episodes of each season aired, by the season that
    /// releases name ([`Item::named`]).
    pub(super) season_episodes: BTreeMap<u32, u32>,
    pub(super) monitored: bool,
    pub(super) anime: bool,
    /// The series numbers its episodes in absolute order (every numbered
    /// episode in season 1): releases name them by their aired place.
    pub(super) absolute_order: bool,
    /// The profile in effect: the title's, else the library default, else
    /// the first profile by name.
    pub(super) profile_id: String,
    pub(super) profile: Profile,
    /// The custom formats as they apply to this title.
    pub(super) formats: FormatSet,
    /// Its original language, as custom formats name it.
    pub(super) original_language: Option<String>,
    /// The title's tags: only indexers with no tags or a shared tag are
    /// asked (the grab applies the same rule to clients, from the target).
    pub(super) tags: Vec<String>,
    /// The request a search is for, when it is a request's: its grabs carry
    /// the request's id, folder, tags and client.
    pub(super) request: Option<RequestTarget>,
}

/// What a request adds to the grabs of its search: its id (the grab keeps
/// it in `grabs.request_id`) and the folder, tags and client it picked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct RequestTarget {
    pub(super) request_id: String,
    pub(super) folder: Option<String>,
    pub(super) tags: Vec<String>,
    pub(super) client_id: Option<String>,
}

/// What a request search covers: the library title, the request's profile
/// and series type, and its season and episodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct RequestScope {
    pub(super) kind: TitleKind,
    /// The library row (`movies.id` or `series.id`).
    pub(super) title_id: String,
    pub(super) profile_id: String,
    /// The request's series type is anime; `None` keeps the title's.
    pub(super) anime: Option<bool>,
    /// The season (series); `None` is every season.
    pub(super) season: Option<u32>,
    /// The episode numbers of the season; empty is all of them.
    pub(super) episodes: Vec<u32>,
    pub(super) target: RequestTarget,
}

/// One film or episode.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub(super) id: String,
    pub(super) season: Option<u32>,
    pub(super) number: Option<u32>,
    pub(super) absolute: Option<u32>,
    /// An episode: its season and number in the series' other episode order
    /// (its aired place in absolute order, its place in season 1 in seasons
    /// order). A release may name it either way.
    pub(super) alt: Option<(u32, u32)>,
    pub(super) runtime_minutes: Option<f64>,
    /// Itself, its season and its series are monitored (a film: itself).
    pub(super) monitored: bool,
    /// An episode: aired (an air date not after today). A film: its
    /// `minimum_availability` is reached (`super::wanted::available`); the
    /// title search ignores it for films.
    pub(super) aired: bool,
    /// The best live file, as the upgrade rules see it.
    pub(super) held: Option<Held>,
    /// When the item was last searched (milliseconds); `None` never.
    pub(super) searched_at: Option<i64>,
}

impl Item {
    /// The season and number a search asks for: in absolute order the
    /// aired place (releases follow it), else the episode's own.
    pub(super) fn named(&self, title: &Title) -> (Option<u32>, Option<u32>) {
        match self.alt {
            Some((season, number)) if title.absolute_order => (Some(season), Some(number)),
            _ => (self.season, self.number),
        }
    }

    /// The fit of a release for this one episode.
    pub(super) fn fit(&self) -> Fit {
        Fit::Episode {
            season: self.season.unwrap_or_default(),
            number: self.number.unwrap_or_default(),
            absolute: self.absolute,
            alt: self.alt,
        }
    }

    /// This episode as a grab target names it.
    pub(super) fn target_episode(&self) -> Option<TargetItem> {
        self.number.map(|n| TargetItem {
            id: self.id.clone(),
            number: n,
            absolute: self.absolute,
            alt: self.alt,
        })
    }

    /// Whether the job searches it: monitored, aired, and missing or below
    /// the cutoff of a profile that allows upgrades.
    pub(super) fn wanted(&self, profile: &Profile) -> bool {
        self.monitored
            && self.aired
            && match &self.held {
                None => true,
                Some(h) => {
                    profile.upgrade_allowed && !profile.cutoff_met(h.quality, h.format_score)
                }
            }
    }
}

/// Today in UTC as `YYYY-MM-DD`.
fn today() -> String {
    Timestamp::now().rfc3339().chars().take(10).collect()
}

fn aired(air_date: Option<&str>, today: &str) -> bool {
    match air_date.map(str::trim) {
        Some(d) if !d.is_empty() => d.get(..10).unwrap_or(d) <= today,
        _ => false,
    }
}

fn to_u32(v: Option<i64>) -> Option<u32> {
    v.and_then(|n| u32::try_from(n).ok())
}

fn minutes(runtime_s: Option<i64>) -> Option<f64> {
    runtime_s.filter(|s| *s > 0).map(|s| s as f64 / 60.0)
}

/// A live file as the upgrade rules see it: the stored quality (else the
/// one read from the name), the revision and format score of the release it
/// was imported from (else of the file name). An import renames the file
/// (and a stream marker is only a name), so the file name has lost the
/// group and tags the custom formats match: scored by it, the same release
/// would beat its own file.
pub(super) fn held_of(
    profile: &Profile,
    formats: &FormatSet,
    rel_path: &str,
    release_title: Option<&str>,
    quality: Option<&str>,
) -> Held {
    let name = match release_title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(title) => title,
        None => rel_path.rsplit('/').next().unwrap_or(rel_path),
    };
    let release = Release::new(name, Protocol::Usenet);
    let (format_score, _) = score_of(profile, formats, &release);
    Held {
        quality: quality
            .and_then(Quality::from_key)
            .unwrap_or(release.parsed.quality),
        revision: release.parsed.revision,
        format_score,
    }
}

/// The better of two files under `profile` (quality rank, then score).
fn better(profile: &Profile, a: Held, b: Held) -> Held {
    if (profile.rank(b.quality), b.format_score) > (profile.rank(a.quality), a.format_score) {
        b
    } else {
        a
    }
}

/// The worse of two files under `profile`.
pub(super) fn worse(profile: &Profile, a: Held, b: Held) -> Held {
    if (profile.rank(b.quality), b.format_score) < (profile.rank(a.quality), a.format_score) {
        b
    } else {
        a
    }
}

/// One episode of a grab target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TargetItem {
    /// The episode row.
    pub(super) id: String,
    pub(super) number: u32,
    pub(super) absolute: Option<u32>,
    pub(super) alt: Option<(u32, u32)>,
}

/// What a search was for: which accepted releases fit it.
#[derive(Debug, Clone, Copy)]
pub(super) enum Fit {
    /// A film: any release.
    Movie,
    /// One episode: a release naming it (by season and number, by its
    /// place in the other episode order, or by absolute number).
    Episode {
        season: u32,
        number: u32,
        absolute: Option<u32>,
        alt: Option<(u32, u32)>,
    },
    /// A season pack of `season`.
    Pack(u32),
}

impl Fit {
    /// `None` when `release` fits; else why not.
    pub(super) fn check(self, release: &Release) -> Option<&'static str> {
        let e = &release.parsed.episodes;
        match self {
            Fit::Movie => None,
            Fit::Episode {
                season,
                number,
                absolute,
                alt,
            } => {
                let by_number = (e.seasons.is_empty() || e.seasons.contains(&season))
                    && e.episodes.contains(&number);
                let by_alt =
                    alt.is_some_and(|(s, n)| e.seasons.contains(&s) && e.episodes.contains(&n));
                let by_absolute = absolute.is_some_and(|a| e.absolute.contains(&a));
                (!(by_number || by_alt || by_absolute))
                    .then_some("The release is for another episode.")
            }
            Fit::Pack(season) => (!(e.full_season && e.seasons == [season]))
                .then_some("The release is not a pack of the season."),
        }
    }
}

/// Grabs the best accepted release of `found` (best first; a link or client
/// that fails moves on to the next) for `target`. `Ok(None)` when nothing
/// was accepted; `Err` with the last error (and the protocol of that
/// release) when every grab failed.
pub(crate) async fn grab_best<'a>(
    grabber: &Grabber,
    found: impl Iterator<Item = &'a Found>,
    target: &serde_json::Value,
    manual: bool,
) -> Result<Option<GrabRecord>, (GrabError, Protocol)> {
    let mut last = None;
    for found in found.filter(|f| f.accepted()) {
        let grab = GrabRequest {
            indexer_id: Some(found.indexer_id.clone()),
            title: found.item.title.clone(),
            guid: found.item.guid.clone(),
            protocol: found.protocol,
            download_url: found.item.download_url.clone(),
            magnet_url: found.item.magnet_url.clone(),
            info_hash: found.item.info_hash.clone(),
            info_url: found.item.info_url.clone(),
            size: found.item.size,
            quality: Some(found.decision.quality.key().to_string()),
            custom_formats: found.custom_formats.clone(),
            languages: found
                .release
                .parsed
                .languages
                .iter()
                .map(|l| l.to_string())
                .collect(),
            target: Some(target.clone()),
        };
        match grabber.grab_as(&grab, manual).await {
            Ok(record) => return Ok(Some(record)),
            // The same release is already coming, or the request is closed: do
            // not take another one for the same thing.
            Err(e @ (GrabError::AlreadyGrabbed { .. } | GrabError::RequestClosed)) => {
                return Err((e, found.protocol))
            }
            Err(e) => last = Some((e, found.protocol)),
        }
    }
    match last {
        Some(e) => Err(e),
        None => Ok(None),
    }
}

/// Marks the accepted releases that do not fit refused with [`WRONG_ITEM`],
/// so neither the grab nor the outcome counts them.
pub(super) fn apply_fit(outcome: &mut Outcome, fit: Fit) {
    for f in &mut outcome.found {
        if !f.accepted() {
            continue;
        }
        if let Some(text) = fit.check(&f.release) {
            f.refusals.push(super::search::Refusal {
                code: WRONG_ITEM,
                text: text.to_string(),
            });
            f.rank = None;
        }
    }
}

/// The top reasons the releases of `outcome` were refused.
pub(super) fn reasons(outcome: &Outcome) -> Vec<Reason> {
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for f in &outcome.found {
        for r in &f.refusals {
            *counts.entry((r.code, r.text.as_str())).or_default() += 1;
        }
    }
    let mut list: Vec<Reason> = counts
        .into_iter()
        .map(|((code, text), count)| Reason {
            code: code.to_string(),
            text: text.to_string(),
            count,
        })
        .collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.text.cmp(&b.text)));
    list.truncate(MAX_REASONS);
    list
}

/// Searches titles and grabs.
pub struct TitleSearch {
    db: Db,
    quality: QualityStore,
    defaults: AcquisitionStore,
    searcher: Searcher,
    grabber: Grabber,
}

impl TitleSearch {
    /// A title search over `db` with the real indexer and client HTTP
    /// clients.
    pub fn from_db(db: Db, waker: super::poll::PollWaker) -> TitleSearch {
        let acquisition = AcquisitionStore::new(db.clone());
        let quality = QualityStore::new(db.clone());
        TitleSearch {
            searcher: Searcher::new(
                acquisition.clone(),
                quality.clone(),
                moss_download::indexer::Outbound::new(),
            ),
            grabber: Grabber::new(
                acquisition.clone(),
                super::grab::GrabStore::new(db.clone()),
                waker,
            ),
            defaults: acquisition,
            quality,
            db,
        }
    }

    /// A title search over `db` with `searcher` and `grabber` (requests
    /// share theirs).
    pub fn new(db: Db, searcher: Searcher, grabber: Grabber) -> TitleSearch {
        let acquisition = AcquisitionStore::new(db.clone());
        TitleSearch {
            searcher,
            grabber,
            defaults: acquisition,
            quality: QualityStore::new(db.clone()),
            db,
        }
    }

    /// Attaches the built-in Usenet downloaders to this search's grabber.
    pub fn with_usenet(
        mut self,
        usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    ) -> TitleSearch {
        self.grabber = self.grabber.with_usenet(usenet);
        self
    }

    /// Judges releases by the limits in `rules`.
    pub fn with_rules(mut self, rules: super::live_rules::LiveRules) -> TitleSearch {
        self.searcher = self.searcher.with_rules(rules);
        self
    }

    /// The searcher, for the release search routes.
    pub fn searcher(&self) -> &Searcher {
        &self.searcher
    }

    /// The grabber.
    pub(super) fn grabber(&self) -> &Grabber {
        &self.grabber
    }

    /// The database.
    pub(super) fn db(&self) -> &Db {
        &self.db
    }

    // --- facts -----------------------------------------------------------

    /// The profile in effect for a title in `library_id` that names
    /// `profile_id`: that one when it exists, else the library default,
    /// else the server default.
    async fn profile(
        &self,
        library_id: &str,
        profile_id: Option<&str>,
    ) -> Result<(String, Profile), Error> {
        if let Some(id) = profile_id {
            match self.quality.get_profile(id).await {
                Ok(p) => return Ok((p.id, p.profile)),
                Err(QualityError::NotFound) => {}
                Err(e) => return Err(store_err(e)),
            }
        }
        let id =
            super::requests::default_profile_id(&self.quality, Some(&self.defaults), library_id)
                .await
                .map_err(Error::Store)?
                .ok_or(Error::NoProfile)?;
        let p = self.quality.get_profile(&id).await.map_err(store_err)?;
        Ok((p.id, p.profile))
    }

    /// The title row `id` of `kind`, with its ids, profile and tags.
    pub(super) async fn title(&self, kind: TitleKind, id: &str) -> Result<Title, Error> {
        self.title_judged_by(kind, id, None).await
    }

    /// The title row `id` of `kind` as [`Self::title`] reads it, judged by
    /// the profile `profile_id` (a request's) in place of the title's own
    /// when one is given: the title's own profile then plays no part, so a
    /// title with none is searched in the profile it was asked for.
    async fn title_judged_by(
        &self,
        kind: TitleKind,
        id: &str,
        profile_id: Option<&str>,
    ) -> Result<Title, Error> {
        let sql = match kind {
            TitleKind::Movie => {
                "SELECT id, library_id, title, year, runtime_s, metadata_id, monitored, profile_id, \
                 original_language, 'standard' AS series_type, 'seasons' AS episode_order FROM movies WHERE id = ?"
            }
            TitleKind::Series => {
                "SELECT id, library_id, title, year, NULL AS runtime_s, metadata_id, monitored, \
                 profile_id, original_language, series_type, episode_order FROM series WHERE id = ?"
            }
        };
        let row = self
            .db
            .query(sql)
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let title_kind = match kind {
            TitleKind::Movie => TITLE_MOVIE,
            TitleKind::Series => TITLE_SERIES,
        };
        let library_id: String = row.get("library_id")?;
        let metadata_id: Option<String> = row.get("metadata_id")?;
        let mut title: String = row.get("title")?;
        let mut year: Option<i64> = row.get("year")?;
        let mut runtime_s: Option<i64> = row.get("runtime_s")?;
        let mut language: Option<String> = row.get("original_language")?;
        let profile_id: Option<String> = match profile_id {
            Some(id) => Some(id.to_string()),
            None => row.get("profile_id")?,
        };
        let series_type: String = row.get("series_type")?;
        let episode_order: String = row.get("episode_order")?;
        let mut tmdb_id = None;
        let mut tvdb_id = None;
        let mut imdb_id = None;
        if let Some(mid) = metadata_id.as_deref().filter(|m| !m.is_empty()) {
            if let Some(m) = self
                .db
                .query("SELECT title, year, provider, provider_id, runtime_s, original_language FROM titles_metadata WHERE id = ?")
                .bind(mid)
                .fetch_optional(&self.db)
                .await?
            {
                if title.trim().is_empty() {
                    title = m.get("title")?;
                }
                if year.unwrap_or(0) <= 0 {
                    year = m.get("year")?;
                }
                if runtime_s.unwrap_or(0) <= 0 {
                    runtime_s = m.get("runtime_s")?;
                }
                if language.as_deref().unwrap_or_default().is_empty() {
                    language = m.get("original_language")?;
                }
                let provider: String = m.get("provider")?;
                let provider_id: String = m.get("provider_id")?;
                match provider.as_str() {
                    "tmdb" => tmdb_id = provider_id.parse().ok(),
                    "tvdb" => tvdb_id = provider_id.parse().ok(),
                    _ => {}
                }
            }
        }
        // The ids the metadata refresh kept, for the guide row and the
        // title row; the guide's own provider id goes first.
        let rows = self
            .db
            .query(
                "SELECT provider, external_id FROM external_ids WHERE owner_kind = ? \
                 AND owner_id IN (?, ?) ORDER BY provider, external_id",
            )
            .bind(title_kind)
            .bind(metadata_id.clone().unwrap_or_default())
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        for r in &rows {
            let provider: String = r.get("provider")?;
            let value: String = r.get("external_id")?;
            match provider.as_str() {
                "tmdb" if tmdb_id.is_none() => tmdb_id = value.parse().ok(),
                "tvdb" if tvdb_id.is_none() => tvdb_id = value.parse().ok(),
                "imdb" if imdb_id.is_none() && value.starts_with("tt") => imdb_id = Some(value),
                _ => {}
            }
        }
        let tags = super::tags::of_title(&self.db, title_kind, id).await?;
        let (profile_id, profile) = self.profile(&library_id, profile_id.as_deref()).await?;
        let original_language = language.as_deref().and_then(original_language);
        let formats = self.quality.formats().await.map_err(store_err)?;
        let absolute_order = episode_order == moss_metadata::episode_order::ORDER_ABSOLUTE;
        let season_episodes = match kind {
            TitleKind::Movie => BTreeMap::new(),
            TitleKind::Series => self.season_episodes(id, absolute_order).await?,
        };
        Ok(Title {
            kind,
            id: id.to_string(),
            library_id,
            title,
            year: year.and_then(|y| u16::try_from(y).ok()).filter(|y| *y > 0),
            tmdb_id,
            tvdb_id,
            imdb_id,
            runtime_minutes: minutes(runtime_s),
            season_episodes,
            monitored: row.get("monitored")?,
            anime: series_type == "anime",
            absolute_order,
            profile_id,
            profile,
            formats: formats.compiled.for_title(original_language.as_deref()),
            original_language,
            tags,
            request: None,
        })
    }

    /// How many episodes of each season of series `id` aired.
    async fn season_episodes(
        &self,
        id: &str,
        absolute_order: bool,
    ) -> Result<BTreeMap<u32, u32>, Error> {
        let rows = self
            .db
            .query(
                "SELECT s.number AS season, e.alt_season, e.air_date \
                 FROM episodes e JOIN seasons s ON s.id = e.season_id WHERE e.series_id = ?",
            )
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        let today = today();
        let mut out = BTreeMap::new();
        for r in &rows {
            let air_date: Option<String> = r.get("air_date")?;
            let alt = to_u32(r.get("alt_season")?).filter(|s| absolute_order && *s > 0);
            if let (true, Some(season)) = (
                aired(air_date.as_deref(), &today),
                alt.or(to_u32(r.get("season")?)),
            ) {
                *out.entry(season).or_default() += 1;
            }
        }
        Ok(out)
    }

    /// The best live file of each owner in `rows` (`owner_id`, `rel_path`,
    /// `release_title`, `quality`).
    async fn held_by_owner(title: &Title, rows: &[Row]) -> Result<BTreeMap<String, Held>, Error> {
        if rows.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut files: Vec<(String, String, Option<String>, Option<String>)> = Vec::new();
        for r in rows {
            files.push((
                r.get("owner_id")?,
                r.get("rel_path")?,
                r.get("release_title")?,
                r.get("quality")?,
            ));
        }
        let (profile, formats) = (title.profile.clone(), title.formats.clone());
        Ok(scoring(move || {
            let mut out: BTreeMap<String, Held> = BTreeMap::new();
            for (owner, rel, release_title, quality) in files {
                let held = held_of(
                    &profile,
                    &formats,
                    &rel,
                    release_title.as_deref(),
                    quality.as_deref(),
                );
                let held = match out.get(&owner) {
                    Some(have) => better(&profile, *have, held),
                    None => held,
                };
                out.insert(owner, held);
            }
            out
        })
        .await)
    }

    /// The film `id` as an item.
    pub(super) async fn movie_item(&self, title: &Title) -> Result<Item, Error> {
        let movie = self
            .db
            .query(
                "SELECT searched_at, minimum_availability, release_date, in_cinemas_date, \
                 digital_release_date, physical_release_date FROM movies WHERE id = ?",
            )
            .bind(title.id.clone())
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let date = |col: &str| -> Result<Option<chrono::NaiveDate>, Error> {
            Ok(movie
                .get::<Option<String>>(col)?
                .and_then(|d| super::wanted::parse_date(&d)))
        };
        let dates = super::wanted::ReleaseDates {
            in_cinemas: date("in_cinemas_date")?.or(date("release_date")?),
            digital: date("digital_release_date")?,
            physical: date("physical_release_date")?,
        };
        let minimum: String = movie.get("minimum_availability")?;
        let available = super::wanted::available(
            super::wanted::Availability::from_key(&minimum),
            &dates,
            chrono::Utc::now().date_naive(),
        );
        let rows = self
            .db
            .query(
                "SELECT owner_id, rel_path, release_title, quality FROM video_files \
                 WHERE owner_kind = ? AND owner_id = ? AND removed_at IS NULL ORDER BY added_at, id",
            )
            .bind(OWNER_MOVIE)
            .bind(title.id.clone())
            .fetch_all(&self.db)
            .await?;
        let held = Self::held_by_owner(title, &rows).await?;
        Ok(Item {
            id: title.id.clone(),
            season: None,
            number: None,
            absolute: None,
            alt: None,
            runtime_minutes: title.runtime_minutes,
            monitored: title.monitored,
            aired: available,
            held: held.get(&title.id).copied(),
            searched_at: movie.get("searched_at")?,
        })
    }

    /// The episodes of series `title`, by season and number; only `only`
    /// when set.
    pub(super) async fn episode_items(
        &self,
        title: &Title,
        only: Option<&str>,
    ) -> Result<Vec<Item>, Error> {
        let mut sql = String::from(
            "SELECT e.id, e.number, e.absolute_number, e.alt_season, e.alt_number, e.air_date, \
             e.runtime_s, e.monitored, e.searched_at, \
             s.number AS season, s.monitored AS season_monitored \
             FROM episodes e JOIN seasons s ON s.id = e.season_id WHERE e.series_id = ?",
        );
        if only.is_some() {
            sql.push_str(" AND e.id = ?");
        }
        sql.push_str(" ORDER BY s.number, e.number");
        let mut q = self.db.query(&sql).bind(title.id.clone());
        if let Some(id) = only {
            q = q.bind(id);
        }
        let rows = q.fetch_all(&self.db).await?;
        let mut files_sql = String::from(
            "SELECT f.owner_id, f.rel_path, f.release_title, f.quality FROM owned_files f \
             WHERE f.owner_kind = ? AND f.owner_id IN (SELECT id FROM episodes WHERE series_id = ?) \
             AND f.removed_at IS NULL",
        );
        if only.is_some() {
            files_sql.push_str(" AND f.owner_id = ?");
        }
        files_sql.push_str(" ORDER BY f.added_at, f.id");
        let mut q = self
            .db
            .query(&files_sql)
            .bind(OWNER_EPISODE)
            .bind(title.id.clone());
        if let Some(id) = only {
            q = q.bind(id);
        }
        let held = Self::held_by_owner(title, &q.fetch_all(&self.db).await?).await?;
        let today = today();
        let mut items = Vec::with_capacity(rows.len());
        for r in &rows {
            let id: String = r.get("id")?;
            let air_date: Option<String> = r.get("air_date")?;
            let monitored: bool = r.get("monitored")?;
            let season_monitored: bool = r.get("season_monitored")?;
            items.push(Item {
                season: to_u32(r.get("season")?),
                number: to_u32(r.get("number")?),
                // Absolute numbers name anime releases, and every release
                // of a series in absolute order.
                absolute: if title.anime || title.absolute_order {
                    to_u32(r.get("absolute_number")?).filter(|n| *n > 0)
                } else {
                    None
                },
                alt: to_u32(r.get("alt_season")?)
                    .zip(to_u32(r.get("alt_number")?))
                    .filter(|(s, n)| *s > 0 && *n > 0),
                runtime_minutes: minutes(r.get("runtime_s")?).or(title.runtime_minutes),
                monitored: monitored && season_monitored && title.monitored,
                aired: aired(air_date.as_deref(), &today),
                held: held.get(&id).copied(),
                searched_at: r.get("searched_at")?,
                id,
            });
        }
        Ok(items)
    }

    /// The series and episode of episode `id`.
    async fn episode(&self, id: &str) -> Result<(Title, Item), Error> {
        let series_id: String = self
            .db
            .query("SELECT series_id FROM episodes WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?
            .get("series_id")?;
        let title = self.title(TitleKind::Series, &series_id).await?;
        let item = self
            .episode_items(&title, Some(id))
            .await?
            .into_iter()
            .next()
            .ok_or(Error::NotFound)?;
        Ok((title, item))
    }

    // --- inputs ----------------------------------------------------------

    fn query(title: &Title, item: &Item, pack: bool) -> Query {
        match title.kind {
            TitleKind::Movie => Query::Movie {
                title: title.title.clone(),
                year: title.year.map(i32::from),
                imdb_id: title.imdb_id.clone(),
                tmdb_id: title.tmdb_id,
            },
            TitleKind::Series => {
                let (season, number) = item.named(title);
                Query::Episode {
                    title: title.title.clone(),
                    tvdb_id: title.tvdb_id,
                    tmdb_id: title.tmdb_id,
                    imdb_id: title.imdb_id.clone(),
                    season,
                    episode: if pack { None } else { number },
                    absolute: if pack { None } else { item.absolute },
                }
            }
        }
    }

    pub(super) fn input(
        title: &Title,
        item: &Item,
        interactive: bool,
        held: Option<Held>,
        pack: bool,
    ) -> SearchInput {
        SearchInput {
            query: Self::query(title, item, pack),
            profile_id: title.profile_id.clone(),
            runtime_minutes: item.runtime_minutes,
            season_episodes: title.season_episodes.clone(),
            original_language: title.original_language.clone(),
            anime: title.anime,
            interactive,
            blocklist: Vec::new(),
            refresh: false,
            held,
            tags: Some(title.tags.clone()),
        }
    }

    pub(super) fn target(
        title: &Title,
        season: Option<u32>,
        episodes: &[TargetItem],
    ) -> serde_json::Value {
        let request = title.request.clone().unwrap_or_default();
        let target = match title.kind {
            TitleKind::Movie => Target::Movie {
                library_id: title.library_id.clone(),
                title: title.title.clone(),
                year: title.year,
                imdb_id: title.imdb_id.clone(),
                tmdb_id: title.tmdb_id,
                folder: request.folder.clone(),
                tags: request.tags.clone(),
                client_id: request.client_id.clone(),
                title_id: Some(title.id.clone()),
            },
            TitleKind::Series => Target::Episode {
                library_id: title.library_id.clone(),
                title: title.title.clone(),
                year: title.year,
                imdb_id: title.imdb_id.clone(),
                tmdb_id: title.tmdb_id,
                tvdb_id: title.tvdb_id,
                season: season.unwrap_or(1),
                episodes: episodes
                    .iter()
                    .map(|e| TargetEpisode {
                        number: e.number,
                        season: None,
                        title: String::new(),
                        absolute: e.absolute,
                        alt: e.alt.map(|(s, n)| [s, n]),
                        id: Some(e.id.clone()),
                    })
                    .collect(),
                folder: request.folder.clone(),
                tags: request.tags.clone(),
                client_id: request.client_id.clone(),
                title_id: Some(title.id.clone()),
            },
        };
        let mut value = serde_json::to_value(&target).expect("a target is JSON");
        // The grab moves the request id to `grabs.request_id`.
        if let (Some(r), Some(map)) = (&title.request, value.as_object_mut()) {
            map.insert(
                super::grab::REQUEST_KEY.into(),
                serde_json::Value::String(r.request_id.clone()),
            );
        }
        value
    }

    /// The release search input of episode `id`, as an administrator's
    /// release search takes it (interactive indexers), with the held file
    /// so upgrade refusals show.
    pub async fn episode_input(&self, id: &str) -> Result<SearchInput, Error> {
        let (title, item) = self.episode(id).await?;
        Ok(Self::input(&title, &item, true, item.held, false))
    }

    /// The release search input of film `id`.
    pub async fn movie_input(&self, id: &str) -> Result<SearchInput, Error> {
        let title = self.title(TitleKind::Movie, id).await?;
        let item = self.movie_item(&title).await?;
        Ok(Self::input(&title, &item, true, item.held, false))
    }

    // --- searching -------------------------------------------------------

    pub(super) async fn mark_searched(&self, kind: TitleKind, ids: &[String]) -> Result<(), Error> {
        let table = match kind {
            TitleKind::Movie => TitleTable::Movies,
            TitleKind::Series => TitleTable::Episodes,
        };
        let now = Timestamp::now();
        for id in ids {
            self.db
                .query(&format!(
                    "UPDATE {} SET searched_at = ? WHERE id = ?",
                    table.as_sql()
                ))
                .bind(now.0)
                .bind(id.clone())
                .execute(&self.db)
                .await?;
        }
        Ok(())
    }

    /// Searches one item of `title` now and grabs the best accepted release,
    /// or holds it ([`Self::take`]). A file it has must be beaten under the
    /// upgrade rules. Sets `searched_at`.
    async fn search_item(
        &self,
        title: &Title,
        item: &Item,
        how: How,
    ) -> Result<ItemOutcome, Error> {
        let want = Want {
            title,
            items: std::slice::from_ref(item),
            pack: None,
        };
        let outcome = self.take(want, Source::Ask, how).await?;
        self.mark_searched(title.kind, std::slice::from_ref(&item.id))
            .await?;
        Ok(outcome)
    }

    /// `POST /admin/episodes/{id}/search` and the search after a failed
    /// download: searches episode `id` now, whatever its monitored flags and
    /// when it was last searched. Every accepted release failing to grab is
    /// [`Error::Grab`].
    pub async fn search_episode(&self, id: &str, how: How) -> Result<ItemOutcome, Error> {
        let (title, item) = self.episode(id).await?;
        let mut outcome = self.search_item(&title, &item, how).await?;
        if let Some(e) = outcome.grab_error.take() {
            return Err(Error::Grab(e.0, e.1));
        }
        Ok(outcome)
    }

    /// Checks that title `id` of `kind` exists ([`Error::NotFound`]) and
    /// that a quality profile is in effect for it ([`Error::NoProfile`]),
    /// and returns the subject of its search job ([`title_subject`]).
    pub async fn check(&self, kind: TitleKind, id: &str) -> Result<String, Error> {
        let title = self.title(kind, id).await?;
        Ok(title_subject(
            &title.title,
            title.year.map(i64::from),
            kind == TitleKind::Movie,
        ))
    }

    /// The job's work: searches every wanted item of title `id`, season
    /// packs first. `progress` sees the result after each search.
    pub async fn search_title(
        &self,
        kind: TitleKind,
        id: &str,
        how: How,
        progress: &(dyn Fn(&JobResult) + Send + Sync),
    ) -> Result<JobResult, Error> {
        let title = self.title(kind, id).await?;
        let items = match kind {
            TitleKind::Movie => vec![self.movie_item(&title).await?],
            TitleKind::Series => self.episode_items(&title, None).await?,
        };
        // A film is searched by hand: whatever its monitored flag, and with
        // a held file only an upgrade can be grabbed. Episodes follow the
        // monitored rule.
        let wanted: Vec<Item> = items
            .into_iter()
            .filter(|i| kind == TitleKind::Movie || i.wanted(&title.profile))
            .collect();
        let mut result = JobResult {
            wanted: wanted.len(),
            ..JobResult::default()
        };
        progress(&result);
        self.search_items(&title, &wanted, how, &mut result, progress)
            .await?;
        Ok(result)
    }

    /// A request's search (`super::requests`): the items of `scope` that
    /// [`Item::wanted`] keeps (the request asks for them, so they count as
    /// monitored; a film ignores its availability, as in
    /// [`Self::search_title`]), less those an open grab already covers,
    /// searched with [`Self::search_items`] (a season pack first when
    /// [`SEASON_PACK_MIN`] or more are wanted). The search uses the
    /// request's profile and series type, adds its tags to the title's, and
    /// its grabs carry the request (see [`RequestTarget`]).
    pub(super) async fn search_request(
        &self,
        scope: &RequestScope,
        how: How,
        progress: &(dyn Fn(&JobResult) + Send + Sync),
    ) -> Result<JobResult, Error> {
        let title = self.scoped_title(scope).await?;
        let items: Vec<Item> = match scope.kind {
            TitleKind::Movie => vec![self.movie_item(&title).await?],
            TitleKind::Series => self
                .episode_items(&title, None)
                .await?
                .into_iter()
                .filter(|i| scope.season.is_none() || i.season == scope.season)
                .filter(|i| {
                    scope.episodes.is_empty()
                        || i.number.is_some_and(|n| scope.episodes.contains(&n))
                })
                .collect(),
        };
        let covered = self.covered(&title, &items).await?;
        let movie = scope.kind == TitleKind::Movie;
        let wanted: Vec<Item> = items
            .into_iter()
            .filter(|i| !covered.contains(&i.id))
            .filter(|i| {
                Item {
                    monitored: true,
                    aired: i.aired || movie,
                    ..i.clone()
                }
                .wanted(&title.profile)
            })
            .collect();
        let mut result = JobResult {
            wanted: wanted.len(),
            ..JobResult::default()
        };
        progress(&result);
        match self
            .search_items(&title, &wanted, how, &mut result, progress)
            .await
        {
            // It was closed meanwhile: the rest is not wanted either.
            Err(Error::Grab(GrabError::RequestClosed, _)) => {}
            done => done?,
        }
        Ok(result)
    }

    /// The title of `scope` as its request wants it: the request's profile and
    /// series type, its tags with the title's own, and its target.
    pub(super) async fn scoped_title(&self, scope: &RequestScope) -> Result<Title, Error> {
        let mut title = self
            .title_judged_by(scope.kind, &scope.title_id, Some(&scope.profile_id))
            .await?;
        if let Some(anime) = scope.anime {
            title.anime = anime;
        }
        for tag in &scope.target.tags {
            if !title.tags.contains(tag) {
                title.tags.push(tag.clone());
            }
        }
        title.request = Some(scope.target.clone());
        Ok(title)
    }

    /// The ids of `items` (of `title`) an open grab covers: a grab for the
    /// film, for a listed episode, or for a whole season.
    pub(super) async fn covered(
        &self,
        title: &Title,
        items: &[Item],
    ) -> Result<std::collections::HashSet<String>, Error> {
        let mut out = std::collections::HashSet::new();
        for grab in super::grab::GrabStore::new(self.db.clone()).open().await? {
            let Some(target) = &grab.target else {
                continue;
            };
            let refs = moss_catalog::history::targets(&self.db, target).await?;
            for r in refs.iter().filter(|r| r.id == title.id) {
                match (&r.episode_id, title.kind) {
                    (Some(episode), _) => {
                        out.insert(episode.clone());
                    }
                    (None, TitleKind::Movie) => {
                        out.insert(title.id.clone());
                    }
                    (None, TitleKind::Series) => {
                        let listed = target
                            .get("episodes")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|a| !a.is_empty());
                        if listed {
                            continue;
                        }
                        let season = target
                            .get("season")
                            .and_then(serde_json::Value::as_u64)
                            .and_then(|s| u32::try_from(s).ok());
                        out.extend(
                            items
                                .iter()
                                .filter(|i| i.season == season)
                                .map(|i| i.id.clone()),
                        );
                    }
                }
            }
        }
        Ok(out)
    }

    /// Searches `wanted` (items of `title` the caller chose) and grabs: for
    /// a series, a season with [`SEASON_PACK_MIN`] or more of them is
    /// searched as a pack first (it must beat the worst file when every
    /// episode has one), then every item a grabbed or held pack does not cover
    /// is searched alone. Adds to `result` (not `wanted`); `progress` sees it
    /// after each search. Sets `searched_at` on each item searched.
    pub(super) async fn search_items(
        &self,
        title: &Title,
        wanted: &[Item],
        how: How,
        result: &mut JobResult,
        progress: &(dyn Fn(&JobResult) + Send + Sync),
    ) -> Result<(), Error> {
        let kind = title.kind;
        let mut covered: Vec<String> = Vec::new();
        if kind == TitleKind::Series {
            // Packs go by the season releases name: the aired season in
            // absolute order.
            let mut seasons: BTreeMap<u32, Vec<&Item>> = BTreeMap::new();
            for item in wanted {
                if let Some(s) = item.named(title).0.filter(|s| *s > 0) {
                    seasons.entry(s).or_default().push(item);
                }
            }
            for (season, episodes) in seasons {
                if episodes.len() < SEASON_PACK_MIN {
                    continue;
                }
                let pack: Vec<Item> = episodes.iter().map(|e| (*e).clone()).collect();
                let want = Want {
                    title,
                    items: &pack,
                    pack: Some(season),
                };
                let outcome = self.take(want, Source::Ask, how).await?;
                let ids: Vec<String> = episodes.iter().map(|e| e.id.clone()).collect();
                result.searches.push(record(
                    "season",
                    None,
                    Some(season),
                    None,
                    ids.clone(),
                    &outcome,
                ));
                if matches!(outcome.kind, OutcomeKind::Grabbed | OutcomeKind::Held) {
                    self.mark_searched(kind, &ids).await?;
                    result.searched += ids.len();
                    if outcome.kind == OutcomeKind::Held {
                        result.held += ids.len();
                    } else {
                        result.grabbed += ids.len();
                    }
                    covered.extend(ids);
                }
                progress(result);
            }
        }
        for item in wanted.iter().filter(|i| !covered.contains(&i.id)) {
            let outcome = self.search_item(title, item, how).await?;
            result.searched += 1;
            match outcome.kind {
                OutcomeKind::Grabbed => result.grabbed += 1,
                OutcomeKind::GrabFailed => result.failed += 1,
                OutcomeKind::Held => result.held += 1,
                OutcomeKind::NothingAccepted | OutcomeKind::NoResults => result.nothing_found += 1,
            }
            let (kind_key, episode_ids) = match kind {
                TitleKind::Movie => ("movie", Vec::new()),
                TitleKind::Series => ("episode", vec![item.id.clone()]),
            };
            result.searches.push(record(
                kind_key,
                Some(item.id.clone()),
                item.season,
                item.number,
                episode_ids,
                &outcome,
            ));
            progress(result);
        }
        Ok(())
    }
}

fn record(
    kind: &'static str,
    id: Option<String>,
    season: Option<u32>,
    episode: Option<u32>,
    episode_ids: Vec<String>,
    outcome: &ItemOutcome,
) -> SearchRecord {
    SearchRecord {
        kind,
        id,
        season,
        episode,
        episode_ids,
        outcome: outcome.kind,
        grab_id: outcome.grab.as_ref().map(|g| g.id.clone()),
        release_title: outcome.grab.as_ref().map(|g| g.release_title.clone()),
        message: outcome.grab_error.as_ref().map(|(e, _)| e.to_string()),
        held_until: outcome.held_until,
    }
}

// --- the job ---------------------------------------------------------------

/// The payload of a [`KIND_RUN`] task.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Payload {
    kind: TitleKind,
    id: String,
}

/// Ends a search that has not moved on for this long (one indexer round
/// per item).
pub const NO_PROGRESS: Duration = Duration(10 * MINUTE.0);

/// Adds the [`KIND_RUN`] kind to `scheduler`. One attempt only: a retry
/// would grab again what the first run grabbed. Call it before the
/// scheduler runs.
pub fn register(scheduler: &Arc<Scheduler>, search: &Arc<TitleSearch>) -> tasks::Result<()> {
    let search = Arc::clone(search);
    scheduler.register(Kind {
        max_attempts: 1,
        no_progress: NO_PROGRESS,
        ..Kind::new(KIND_RUN, move |task, rt| {
            let search = Arc::clone(&search);
            Box::pin(async move {
                let payload: Payload = task
                    .payload
                    .clone()
                    .and_then(|p| serde_json::from_value(p).ok())
                    .ok_or_else(|| TaskFailure::plain("title search: the task has no title"))?;
                let report = {
                    let rt = rt.clone();
                    move |r: &JobResult| rt.report(tasks::to_raw(r))
                };
                let result = search
                    .search_title(payload.kind, &payload.id, How::ByHand, &report)
                    .await
                    .map_err(|e| TaskFailure::plain(e.to_string()))?;
                rt.report(tasks::to_raw(&result));
                rt.set_result(|_| tasks::to_raw(&result)).await;
                Ok(())
            })
        })
    })
}

/// Starts title searches as scheduler jobs.
#[derive(Clone)]
pub struct Starter {
    sched: Arc<Scheduler>,
}

impl std::fmt::Debug for Starter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("titles::Starter").finish_non_exhaustive()
    }
}

impl Starter {
    /// A starter over `sched`.
    pub fn new(sched: Arc<Scheduler>) -> Starter {
        Starter { sched }
    }

    /// The scheduler.
    pub fn scheduler(&self) -> &Arc<Scheduler> {
        &self.sched
    }

    /// Starts a search of title `id` at the requested level; `subject` is
    /// the title in words ([`TitleSearch::check`]). One already active for
    /// the title is raised and returned with `promoted` true.
    pub async fn start(
        &self,
        kind: TitleKind,
        id: &str,
        subject: &str,
        created_by: &str,
    ) -> tasks::Result<(Job, bool)> {
        let key = format!("{}:{id}", kind.key());
        let payload = serde_json::to_value(Payload {
            kind,
            id: id.to_string(),
        })
        .expect("a payload is JSON");
        self.sched
            .start_job(
                &JobSpec {
                    kind: JOB_KIND.to_string(),
                    key: key.clone(),
                    subject: Some(subject.to_string()),
                    priority: Priority::Requested,
                    created_by: created_by.to_string(),
                    params: Some(payload.clone()),
                },
                vec![NewTask {
                    payload: Some(payload),
                    ..NewTask::new(KIND_RUN, &key)
                }],
            )
            .await
    }
}
