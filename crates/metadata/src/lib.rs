//! Finding descriptive information for movies and series from external sources
//! and applying it to the catalog. Port of `internal/catalog/metadata`.
//!
//! Sources implement [`Provider`] and return the provider-neutral [`MovieInfo`]
//! and [`SeriesInfo`], so nothing else depends on the shape of any one
//! source's API. TMDB is the first, in [`tmdb`].
#![deny(unsafe_code)]

pub mod codes;
pub mod segments;
pub mod tmdb;
pub mod tvdb;

pub mod episode_order;
mod images;
mod matcher;
mod merge;
mod routing;
mod series;
mod service;
mod store;
mod tasks;
mod titles;

#[cfg(test)]
mod images_tests;
#[cfg(test)]
mod mock_tmdb_tests;
#[cfg(test)]
mod service_tests;
#[cfg(test)]
mod tasks_tests;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;

use moss_platform::timestamp::Timestamp;

pub use images::{CleanStats, StillDownloads};
pub use matcher::{choose_candidate, normalize_title};
pub use routing::{Choice, Kind, Routing};
pub use service::{Config as ServiceConfig, Service};

/// Live retention and download policy for episode stills.
#[derive(Clone, Default)]
pub struct StillPolicy {
    /// Disable full-size still downloads.
    pub off: bool,
    /// Maximum storage in bytes; zero means unlimited.
    pub max_bytes: i64,
    /// Maximum time since last view; zero means unlimited.
    pub max_age: moss_platform::timestamp::Duration,
}
pub use store::{StaleStore, Store, TitleStore};
pub use tasks::{
    hand_off, register, Counts, Deps, JobEnqueuer, Tasks, TitleRef, DEFAULT_TICK, JOB_KIND,
    KIND_CHANGES, KIND_MOVIE, KIND_MOVIE_DETAILS, KIND_SERIES, KIND_SERIES_DETAILS, KIND_TITLE_ART,
    SYNC_SCOPE,
};
pub use titles::{SweepResult, TitleDetails, MAX_TITLE_AGE};

/// The library-refresh result, Go's `metadata.Result`.
pub type RefreshResult = LibraryRefreshResult;

/// A metadata error. The three named ones are Go's sentinel errors.
#[derive(Debug, Error)]
pub enum Error {
    /// The provider has no such movie.
    #[error("{0}")]
    NotFound(String),
    /// The provider cannot work, for example because no API key is set.
    #[error("metadata: provider not configured")]
    NotConfigured,
    /// The provider could not be reached or is failing.
    #[error("{0}")]
    Unavailable(String),
    /// The catalog failed.
    #[error(transparent)]
    Catalog(#[from] moss_catalog::Error),
    /// The refresh was cancelled. Go's `context.Canceled`; a refresh that had
    /// already written some changes reports it together with `Matched`.
    #[error("context canceled")]
    Canceled,
    /// Anything else, with Go's message text.
    #[error("{0}")]
    Message(String),
}

impl Error {
    /// A plain error with Go's message.
    pub fn message(text: impl Into<String>) -> Error {
        Error::Message(text.into())
    }

    /// [`Error::NotFound`] with Go's message.
    pub fn not_found(text: impl Into<String>) -> Error {
        Error::NotFound(text.into())
    }

    /// Whether this is Go's `metadata.ErrNotFound` after wrapping.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Error::NotFound(_))
            || matches!(self, Error::Catalog(moss_catalog::Error::NotFound))
    }

    /// Whether this is Go's `metadata.ErrNotConfigured`.
    pub fn is_not_configured(&self) -> bool {
        matches!(self, Error::NotConfigured)
    }

    /// Whether this is Go's `metadata.ErrUnavailable`.
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Error::Unavailable(_))
    }

    /// Whether the refresh was cancelled.
    pub fn is_canceled(&self) -> bool {
        matches!(self, Error::Canceled)
    }

    /// Wraps `self` with Go's `fmt.Errorf(prefix+": %w")`, keeping the sentinel.
    pub fn context(self, prefix: &str) -> Error {
        let message = format!("{prefix}: {self}");
        match self {
            Error::NotFound(_) => Error::NotFound(message),
            Error::NotConfigured => Error::Message(message),
            Error::Unavailable(_) => Error::Unavailable(message),
            Error::Canceled => Error::Canceled,
            Error::Catalog(moss_catalog::Error::NotFound) => Error::NotFound(message),
            Error::Catalog(e) => Error::Catalog(moss_catalog::Error::Message(format!("{e}"))),
            Error::Message(_) => Error::Message(message),
        }
    }
}

/// The result of a metadata operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Go's `(Outcome, error)` pair: a refresh that had already written some of
/// its changes reports `Matched` together with the error that stopped it, so a
/// cancelled library refresh counts it (handoff O15).
pub type RefreshOutcome = (Option<Outcome>, Option<Error>);

/// The result of refreshing one movie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A provider matched and its data was applied.
    Matched,
    /// Every configured provider was asked and none matched.
    Unmatched,
    /// No provider is configured, or the title is a manual match.
    Skipped,
}

/// How many titles of a library refresh are done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Progress {
    /// Titles processed.
    pub done: i64,
    /// Titles in the library.
    pub total: i64,
}

/// Caps `Result::errors` so one refresh over a broken library cannot produce an
/// unbounded response.
pub const MAX_ERRORS: usize = 100;

/// Summarises a library refresh.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibraryRefreshResult {
    /// Titles that matched.
    pub matched: i64,
    /// Titles no provider matched.
    pub unmatched: i64,
    /// Titles left alone.
    pub skipped: i64,
    /// Titles whose refresh failed.
    pub failed: i64,
    /// At most [`MAX_ERRORS`] messages.
    pub errors: Vec<String>,
    /// Every error, including those beyond the cap.
    pub errors_total: i64,
}

impl serde::Serialize for LibraryRefreshResult {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("Result", 6)?;
        out.serialize_field("matched", &self.matched)?;
        out.serialize_field("unmatched", &self.unmatched)?;
        out.serialize_field("skipped", &self.skipped)?;
        out.serialize_field("failed", &self.failed)?;
        // An empty error list is written as [] rather than null.
        out.serialize_field("errors", &self.errors)?;
        out.serialize_field("errors_total", &self.errors_total)?;
        out.end()
    }
}

impl LibraryRefreshResult {
    /// Records one failure, counting it in `errors_total` and keeping its
    /// message only while `errors` has room.
    pub fn add_error(&mut self, message: String) {
        self.errors_total += 1;
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(message);
        }
    }
}

/// Implemented by providers with a changes feed: what moved at the provider
/// since a date.
#[async_trait]
pub trait ChangesProvider: Send + Sync {
    /// The provider's name.
    fn name(&self) -> &str;

    /// How far back the feed reaches (TMDB: 14 days).
    fn changes_window(&self) -> moss_platform::timestamp::Duration;

    /// The movie ids that changed in `[since, until]`.
    async fn movie_changes(&self, since: Timestamp, until: Timestamp) -> Result<Vec<String>>;

    /// The series ids that changed in `[since, until]`.
    async fn series_changes(&self, since: Timestamp, until: Timestamp) -> Result<Vec<String>>;
}

/// One external metadata source.
#[async_trait]
pub trait Provider: Send + Sync {
    /// The stable id used in external ids and provider data ("tmdb").
    fn name(&self) -> &str;

    /// Candidates, best first; an empty result is not an error.
    async fn search_movie(&self, q: &Query) -> Result<Vec<Candidate>>;

    /// Full details for the provider's id, or [`Error::NotFound`].
    async fn movie(&self, external_id: &str) -> Result<MovieInfo>;

    /// The series half, when the provider describes TV.
    fn as_series(&self) -> Option<&dyn SeriesProvider> {
        None
    }

    /// The changes feed, when the provider has one.
    fn as_changes(&self) -> Option<&dyn ChangesProvider> {
        None
    }

    /// Turns a search result's poster path into an absolute URL.
    fn as_poster_resolver(&self) -> Option<&dyn PosterResolver> {
        None
    }
}

/// Implemented by providers that also describe TV series.
#[async_trait]
pub trait SeriesProvider: Send + Sync {
    /// Candidates, best first, with `year` being the first air year.
    async fn search_series(&self, q: &Query) -> Result<Vec<Candidate>>;

    /// Full details for the provider's id, or [`Error::NotFound`].
    async fn series(&self, external_id: &str) -> Result<SeriesInfo>;

    /// One season, including its episodes and images, or [`Error::NotFound`].
    async fn season(&self, external_id: &str, season_number: i64) -> Result<SeasonInfo>;

    /// Credjts for one episode, when the provider can serve them.
    fn as_episode_credits(&self) -> Option<&dyn EpisodeCreditsProvider> {
        None
    }

    /// Aired-order seasons, when the provider keeps them apart from its own
    /// season list.
    fn as_season_groups(&self) -> Option<&dyn SeasonGroupsProvider> {
        None
    }
}

/// Seasons as a provider's editors grouped them, for shows whose own season
/// list does not match how they aired.
#[async_trait]
pub trait SeasonGroupsProvider: Send + Sync {
    /// The numbered seasons of a grouping that splits the provider's own
    /// `listed` numbered seasons into more, or `None`.
    async fn season_groups(
        &self,
        series_id: &str,
        listed: i64,
    ) -> Result<Option<Vec<moss_catalog::GuideSeason>>>;
}

/// A source of a series' seasons and episodes in aired order, keyed by that
/// provider's own series id. It supplies the episode guide only.
#[async_trait]
pub trait GuideProvider: Send + Sync {
    /// The provider's name, as in `external_ids` ("tvdb").
    fn name(&self) -> &str;

    /// Every season (specials as 0) with its episodes, or [`Error::NotFound`].
    async fn guide(&self, external_id: &str) -> Result<Vec<moss_catalog::GuideSeason>>;
}

/// Fetches complete credits for a single episode.
#[async_trait]
pub trait EpisodeCreditsProvider: Send + Sync {
    /// The episode's credits.
    async fn episode_credits(
        &self,
        series_id: &str,
        season: i64,
        episode: i64,
    ) -> Result<Vec<moss_catalog::Credit>>;
}

/// Describes what to look for, as parsed from a file or folder name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// The title.
    pub title: String,
    /// The release year for a movie, the first air year for a series; 0
    /// unknown.
    pub year: i64,
}

/// One search hit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Candidate {
    /// The provider's id.
    pub external_id: String,
    /// The title.
    pub title: String,
    /// The year; 0 unknown.
    pub year: i64,
    /// The provider's popularity score.
    pub popularity: f64,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
    /// The release or first air date, ISO.
    pub date: String,
    /// The overview.
    pub overview: String,
    /// The provider-relative poster path.
    pub poster_path: String,
}

/// Turns a [`Candidate`]'s `poster_path` into an absolute image URL.
#[async_trait]
pub trait PosterResolver: Send + Sync {
    /// The absolute URL, or an empty string for no poster.
    async fn poster_url(&self, path: &str) -> Result<String>;
}

/// The provider-neutral description of a movie.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MovieInfo {
    /// Trailers and teasers, the best first.
    pub trailers: Vec<Trailer>,
    /// `None` when the provider did not supply credits.
    pub credits: Option<Vec<moss_catalog::Credit>>,
    /// The provider's name.
    pub provider: String,
    /// The movie's id at that provider.
    pub external_id: String,
    /// Ids of the same movie at other providers, keyed by provider name.
    pub other_ids: std::collections::BTreeMap<String, String>,
    /// The provider’s popularity score, or zero when unavailable.
    pub popularity: f64,
    /// The title.
    pub title: String,
    /// The original title.
    pub original_title: String,
    /// The original language, ISO 639-1.
    pub original_language: String,
    /// The release year.
    pub year: i64,
    /// The release date, ISO 8601.
    pub release_date: String,
    /// The earliest theatrical release (limited or wide) in any country,
    /// ISO 8601 date; empty when unknown.
    pub in_cinemas_date: String,
    /// The earliest digital release in any country, ISO 8601 date.
    pub digital_release_date: String,
    /// The earliest physical release in any country, ISO 8601 date.
    pub physical_release_date: String,
    /// The runtime in seconds.
    pub runtime_s: i64,
    /// The production status.
    pub status: String,
    /// The overview.
    pub overview: String,
    /// The tagline.
    pub tagline: String,
    /// The homepage.
    pub homepage: String,
    /// The certification for the configured region.
    pub content_rating: String,
    /// Whether the movie is adult.
    pub adult: bool,
    /// The ratings.
    pub ratings: Vec<Rating>,
    /// The genres.
    pub genres: Vec<String>,
    /// The keywords.
    pub keywords: Vec<String>,
    /// The production companies.
    pub production_companies: Vec<String>,
    /// The production countries.
    pub production_countries: Vec<String>,
    /// The spoken languages.
    pub spoken_languages: Vec<String>,
    /// The collection name.
    pub collection_name: String,
    /// The collection the movie belongs to, if any.
    pub collection: Option<CollectionRef>,
    /// Alternative titles and translations.
    pub aliases: Vec<Alias>,
    /// Candidate images, best first.
    pub posters: Vec<ImageRef>,
    /// Candidate backdrops, best first.
    pub backdrops: Vec<ImageRef>,
    /// Candidate logos, best first.
    pub logos: Vec<ImageRef>,
}

/// A trailer or a teaser on YouTube.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trailer {
    /// Its name, as the provider has it.
    pub name: String,
    /// The id in its YouTube address: letters, digits, `-` and `_`.
    pub youtube_id: String,
}

/// An alternative title (country set) or a translated title (language set).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Alias {
    /// ISO 639-1.
    pub language: String,
    /// ISO 3166-1.
    pub country: String,
    /// The provider's type tag.
    pub r#type: String,
    /// The title text.
    pub title: String,
}

/// One provider rating.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rating {
    /// `tmdb`, `imdb`, ...
    pub source: String,
    /// The value.
    pub value: f64,
    /// How many votes.
    pub votes: i64,
}

/// A provider's collection, by the provider's own id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionRef {
    /// The provider's name.
    pub provider: String,
    /// The provider's collection id.
    pub provider_id: String,
    /// The name.
    pub name: String,
    /// The overview; empty when unknown.
    pub overview: String,
}

/// One candidate image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageRef {
    /// An absolute URL, downloadable without credentials.
    pub url: String,
    /// The width in pixels.
    pub width: i64,
    /// The height in pixels.
    pub height: i64,
    /// ISO 639-1; empty when the image has no text.
    pub language: String,
    /// How many people voted for it; 0 when nobody did or the provider does
    /// not say.
    pub votes: i64,
}

/// The provider-neutral description of a TV series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesInfo {
    /// Trailers and teasers, the best first.
    pub trailers: Vec<Trailer>,
    /// `None` when the provider did not supply credits.
    pub credits: Option<Vec<moss_catalog::Credit>>,
    /// The provider's name.
    pub provider: String,
    /// The series' id at that provider.
    pub external_id: String,
    /// Ids of the same series at other providers.
    pub other_ids: std::collections::BTreeMap<String, String>,
    /// The provider’s popularity score, or zero when unavailable.
    pub popularity: f64,
    /// The title.
    pub title: String,
    /// The original title.
    pub original_title: String,
    /// The original language, ISO 639-1.
    pub original_language: String,
    /// The first air year.
    pub year: i64,
    /// The first air date, ISO 8601.
    pub first_air_date: String,
    /// The production status.
    pub status: String,
    /// The overview.
    pub overview: String,
    /// The tagline.
    pub tagline: String,
    /// The homepage.
    pub homepage: String,
    /// The content rating for the configured region.
    pub content_rating: String,
    /// Whether the show is adult.
    pub adult: bool,
    /// The ratings.
    pub ratings: Vec<Rating>,
    /// The genres.
    pub genres: Vec<String>,
    /// The keywords.
    pub keywords: Vec<String>,
    /// The production companies.
    pub production_companies: Vec<String>,
    /// The production countries.
    pub production_countries: Vec<String>,
    /// The spoken languages.
    pub spoken_languages: Vec<String>,
    /// The networks.
    pub networks: Vec<String>,
    /// Alternative titles and translations.
    pub aliases: Vec<Alias>,
    /// Candidate images, best first.
    pub posters: Vec<ImageRef>,
    /// Candidate backdrops, best first.
    pub backdrops: Vec<ImageRef>,
    /// Candidate logos, best first.
    pub logos: Vec<ImageRef>,
    /// The season list as the series endpoint reports it.
    pub seasons: Vec<SeasonInfo>,
}

/// One season of a series, including its episodes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeasonInfo {
    /// `None` when the provider did not supply credits.
    pub credits: Option<Vec<moss_catalog::Credit>>,
    /// The provider's name.
    pub provider: String,
    /// The series' id at that provider.
    pub series_id: String,
    /// The season number.
    pub number: i64,
    /// The title.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date, ISO 8601.
    pub air_date: String,
    /// How many episodes the provider counts; 0 unknown.
    pub episode_count: i64,
    /// Candidate posters, best first.
    pub posters: Vec<ImageRef>,
    /// The episodes.
    pub episodes: Vec<EpisodeInfo>,
}

/// One episode of a season.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpisodeInfo {
    /// The episode's id at that provider.
    pub external_id: String,
    /// The season number.
    pub season_number: i64,
    /// The number within the season.
    pub number: i64,
    /// The show-wide number; 0 unknown.
    pub absolute_number: i64,
    /// The title.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date, ISO 8601.
    pub air_date: String,
    /// The runtime in seconds.
    pub runtime_s: i64,
    /// Candidate stills, best first, small enough for lists.
    pub stills: Vec<ImageRef>,
    /// The same stills at full size, for the episode details; empty when the
    /// provider has one size only.
    pub large_stills: Vec<ImageRef>,
}

/// Marks the current task as background task traffic, which a rate limiter
/// holds to the task share of the limit (Go's `WithTaskTraffic`).
pub async fn task_traffic<F: std::future::Future>(future: F) -> F::Output {
    TRAFFIC.scope(true, future).await
}

/// Whether the current task marked itself as background traffic.
pub fn is_task_traffic() -> bool {
    TRAFFIC.try_with(|value| *value).unwrap_or(false)
}

/// Marks the current task as background traffic that gives way to all other
/// traffic: the limiter does not count it in [`tmdb::Client::is_busy`], and the
/// task asks that before it asks TMDB.
pub async fn yielding_traffic<F: std::future::Future>(future: F) -> F::Output {
    YIELDS.scope((), task_traffic(future)).await
}

/// Whether the current task marked itself as traffic that gives way.
pub(crate) fn is_yielding_traffic() -> bool {
    YIELDS.try_with(|()| ()).is_ok()
}

tokio::task_local! {
    static TRAFFIC: bool;
    static YIELDS: ();
    static CANCEL: tokio_util::sync::CancellationToken;
}

/// Runs `future` with `cancel` as the context providers observe: the TMDB
/// client holds its requests, retry delays and limiter waits to it, as Go's
/// `ctx` did.
pub async fn with_cancel<F: std::future::Future>(
    cancel: tokio_util::sync::CancellationToken,
    future: F,
) -> F::Output {
    CANCEL.scope(cancel, future).await
}

/// The cancellation token of the current refresh, when there is one.
pub fn current_cancel() -> Option<tokio_util::sync::CancellationToken> {
    CANCEL.try_with(|cancel| cancel.clone()).ok()
}

/// Whether a provider call should stop.
pub fn cancellation_requested() -> bool {
    current_cancel().is_some_and(|cancel| cancel.is_cancelled())
}

/// A shared provider list in priority order: earlier providers win field
/// conflicts.
pub type Providers = Arc<Vec<Arc<dyn Provider>>>;
