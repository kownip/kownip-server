//! Libraries, movies, shows, video files and tracks, and the title lists built
//! from them. Port of `internal/catalog` (the store half; metadata and scan come
//! with their own steps).
#![deny(unsafe_code)]

pub mod art_files;
pub mod badges;
pub mod browse;
pub mod calendar;
pub mod codes;
pub mod collections;
pub mod deletion;
mod episode_list;
mod episodes_of;
pub mod file_quality;
pub mod folderimport;
pub mod fs;
mod guide_rows;
pub mod history;
pub mod image_owner;
pub mod image_sizes;
pub mod libraries;
pub mod metadata_store;
pub mod monitoring;
pub mod parse;
pub mod probe;
pub mod progress_time;
pub mod reads;
pub mod signin_art;
pub mod tables;
mod title_delete;
mod title_merge;
mod title_move;
pub mod title_remove;
pub mod titles_store;

mod store;
pub mod suggest;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;
mod titles;

use async_trait::async_trait;
use thiserror::Error;

use moss_platform::db;
use moss_platform::timestamp::Timestamp;

pub use deletion::{DeleteHook, Deleted, DeletedBy, Deletion, Purge};
pub use episode_list::{EpisodeQuery, EpisodeRow, EpisodeSort};
pub use episodes_of::{episode_files_sql, twins_in, twins_on, UnreadFile};
pub use guide_rows::{
    aired_season, at_absolute_in_season, at_place, EpisodeMove, EpisodePlace, GuideEpisodeRow,
    GuideLinks, Regroup, RegroupHook, Regrouped,
};
pub use store::*;
pub use title_delete::{DeletedTitle, TitleFile, TitleFiles};

/// Downloads a full-size still that is not on disk.
pub trait StillFetcher: Send + Sync {
    /// Starts the download at once, in the background. The future ends when it
    /// has ended, also when it failed. A dropped future does not stop it.
    fn fetch(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;
}

/// A row that does not exist.
#[derive(Debug, Error)]
pub enum Error {
    /// The row does not exist.
    #[error("catalog: not found")]
    NotFound,
    /// A cursor that does not decode, or names another sort.
    #[error("catalog: bad cursor")]
    BadCursor,
    /// The database failed.
    #[error(transparent)]
    Db(#[from] db::Error),
    /// The search index failed.
    #[error("catalog: search index: {0}")]
    Index(String),
    /// Anything else.
    #[error("catalog: {0}")]
    Message(String),
    /// The file's source (a download engine or provider) cannot be read
    /// now; nothing is wrong with the file itself.
    #[error("catalog: {0}")]
    SourceUnavailable(moss_vodengine::storage::stream::Unavailable),
}

/// The result of a catalog operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Video file extensions an import takes.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "wmv", "webm", "ts", "m2ts", "mts", "mpg", "mpeg",
];

/// A library kind.
pub const KIND_MOVIES: &str = "movies";
/// A library kind.
pub const KIND_SHOWS: &str = "shows";

/// An owner kind.
pub const OWNER_MOVIE: &str = "movie";
/// An owner kind.
pub const OWNER_SERIES: &str = "series";
/// An owner kind.
pub const OWNER_SEASON: &str = "season";
/// A `titles_metadata` row, for the images of a guide episode.
pub const OWNER_METADATA: &str = "metadata";
/// An owner kind.
pub const OWNER_EPISODE: &str = "episode";
/// A `people` row, for a cast or crew member's photo.
pub const OWNER_PERSON: &str = "person";

/// A title kind.
pub const TITLE_MOVIE: &str = "movie";
/// A title kind.
pub const TITLE_SERIES: &str = "series";
/// A title kind.
pub const TITLE_SEASON: &str = "season";
/// A title kind.
pub const TITLE_EPISODE: &str = "episode";

/// No provider match yet.
pub const MATCH_UNMATCHED: &str = "unmatched";
/// Matched automatically.
pub const MATCH_MATCHED: &str = "matched";
/// Set by an admin; automatic refreshes must leave it alone.
pub const MATCH_MANUAL: &str = "manual";

/// A poster image.
pub const IMAGE_POSTER: &str = "poster";
/// A backdrop image.
pub const IMAGE_BACKDROP: &str = "backdrop";
/// A logo image.
pub const IMAGE_LOGO: &str = "logo";
/// A thumbnail image. For an episode, the small still that lists show.
pub const IMAGE_THUMB: &str = "thumb";
/// An episode's still at full size, for the episode details. Lists use the
/// smaller [`IMAGE_THUMB`].
pub const IMAGE_STILL: &str = "still";
/// A person's profile photo.
pub const IMAGE_PROFILE: &str = "profile";

/// The index kind of a library.
pub const INDEX_LIBRARY: &str = "library";
/// The index kind of a titles_metadata row.
pub const INDEX_TITLE: &str = "title";

/// A library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    /// The library id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// [`KIND_MOVIES`] or [`KIND_SHOWS`].
    pub kind: String,
    /// `"local"`.
    pub storage_type: String,
    /// The folder on disk.
    pub root_path: String,
    /// Seconds between scans; 0 for manual scans or a cron schedule.
    pub scan_interval_s: i64,
    /// When scans run, as text: an interval, a cron schedule, or `manual`.
    /// Empty means the interval in `scan_interval_s`.
    pub scan_schedule: String,
    /// The automatic metadata-lookup switch.
    pub auto_metadata: bool,
    /// Whether Watch Party room members may watch this library's titles through a
    /// room pass.
    pub watch_party_sharing: bool,
    /// When the library was last scanned; zero if never.
    pub last_scan_at: Timestamp,
    /// When the library was created.
    pub created_at: Timestamp,
}

impl Library {
    /// When this library is scanned on its own.
    pub fn schedule(&self) -> moss_platform::schedule::Schedule {
        use moss_platform::schedule::Schedule;
        if !self.scan_schedule.is_empty() {
            if let Ok(schedule) = Schedule::parse(&self.scan_schedule, true) {
                return schedule;
            }
        }
        match self.scan_interval_s {
            n if n > 0 => Schedule::Every(moss_platform::timestamp::Duration(
                n * moss_platform::timestamp::SECOND.0,
            )),
            _ => Schedule::Manual,
        }
    }
}

/// A movie.
#[derive(Debug, Clone, Default)]
pub struct Movie {
    /// The movie id.
    pub id: String,
    /// The linked titles_metadata row.
    pub metadata_id: String,
    /// The library the movie belongs to.
    pub library_id: String,
    /// The title.
    pub title: String,
    /// The sort title.
    pub sort_title: String,
    /// The release year; 0 unknown.
    pub year: i64,
    /// [`MATCH_UNMATCHED`], [`MATCH_MATCHED`] or [`MATCH_MANUAL`].
    pub match_status: String,
    /// When the row was added.
    pub added_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
    /// The release date, ISO 8601.
    pub release_date: String,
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
    /// The content rating.
    pub content_rating: String,
    /// Whether the movie is adult.
    pub adult: bool,
    /// The ratings JSON array of `{source, value, votes}`.
    pub ratings: String,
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
    /// The collection id, empty for none.
    pub collection_id: String,
    /// Columns a metadata refresh must not overwrite.
    pub locked_fields: Vec<String>,
    /// When metadata last refreshed the row; zero if never.
    pub metadata_updated_at: Timestamp,
}

/// A movie plus flags computed in the same query.
#[derive(Debug, Clone)]
pub struct MovieListing {
    /// The movie.
    pub movie: Movie,
    /// At least one live file has been probed.
    pub playable: bool,
    /// At least one live file exists (a monitored title may have none yet).
    pub available: bool,
    /// The id of the poster image, when it has one.
    pub poster: Option<String>,
    /// The id of the backdrop image, when it has one.
    pub backdrop: Option<String>,
}

/// A show.
#[derive(Debug, Clone, Default)]
pub struct Series {
    /// The series id.
    pub id: String,
    /// The linked titles_metadata row.
    pub metadata_id: String,
    /// The library the series belongs to.
    pub library_id: String,
    /// The title.
    pub title: String,
    /// The sort title.
    pub sort_title: String,
    /// The first-air year; 0 unknown.
    pub year: i64,
    /// The match status.
    pub match_status: String,
    /// When the row was added.
    pub added_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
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
    /// The content rating.
    pub content_rating: String,
    /// Whether the show is adult.
    pub adult: bool,
    /// The ratings JSON array.
    pub ratings: String,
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
    /// Columns a metadata refresh must not overwrite.
    pub locked_fields: Vec<String>,
    /// When metadata last refreshed the row.
    pub metadata_updated_at: Timestamp,
}

/// A series plus flags computed in the same query.
#[derive(Debug, Clone)]
pub struct SeriesListing {
    /// The series.
    pub series: Series,
    /// At least one live episode file has been probed.
    pub playable: bool,
    /// At least one live file exists (a monitored title may have none yet).
    pub available: bool,
    /// The id of the poster image, when it has one.
    pub poster: Option<String>,
    /// The id of the backdrop image, when it has one.
    pub backdrop: Option<String>,
}

/// What saving a guide left for the caller to do.
#[derive(Debug, Default)]
pub struct GuideStored {
    /// Each episode row's id with its still URLs, to download.
    pub stills: Vec<GuideStill>,
    /// Data-directory paths of the images of guide rows the new guide dropped;
    /// their rows are gone and the files stay until the caller removes them.
    pub removed_paths: Vec<String>,
}

/// The stills of one stored guide episode, to download.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GuideStill {
    /// The episode's `titles_metadata` row.
    pub id: String,
    /// The small still, for lists.
    pub thumb_url: String,
    /// The still at full size; empty when the provider has one size only.
    pub large_url: String,
}

/// A season as the provider's guide lists it, owned or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuideSeason {
    /// The season number; 0 is specials.
    pub number: i64,
    /// The title; empty when the provider has none.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date, ISO 8601; empty when unknown.
    pub air_date: String,
    /// How many episodes the provider lists.
    pub episode_count: i64,
    /// The episodes, by number.
    pub episodes: Vec<GuideEpisode>,
}

/// An episode as the provider's guide lists it, owned or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuideEpisode {
    /// The number within the season.
    pub number: i64,
    /// The show-wide number; 0 unknown.
    pub absolute_number: i64,
    /// The title.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date, ISO 8601; empty when unknown.
    pub air_date: String,
    /// The runtime in seconds; 0 unknown.
    pub runtime_s: i64,
    /// The provider's still for the episode; empty when it has none.
    pub still_url: String,
    /// The provider's still at full size; empty when it has none or has one
    /// size only.
    pub large_still_url: String,
    /// The `titles_metadata` row of a stored guide episode; empty before it is
    /// saved.
    pub id: String,
    /// Whether a stored guide episode has a downloaded thumbnail.
    pub has_thumb: bool,
    /// Whether a stored guide episode has a downloaded full-size still.
    pub has_still: bool,
}

/// A season of a series.
#[derive(Debug, Clone, Default)]
pub struct Season {
    /// The season id.
    pub id: String,
    /// The series it belongs to.
    pub series_id: String,
    /// The season number.
    pub number: i64,
    /// The title.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date.
    pub air_date: String,
    /// When the row was added.
    pub added_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

/// An episode of a season.
#[derive(Debug, Clone, Default)]
pub struct Episode {
    /// The episode id.
    pub id: String,
    /// The season it belongs to.
    pub season_id: String,
    /// The series it belongs to.
    pub series_id: String,
    /// The episode number within the season.
    pub number: i64,
    /// The show-wide number; 0 unknown.
    pub absolute_number: i64,
    /// The title.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date.
    pub air_date: String,
    /// The runtime in seconds.
    pub runtime_s: i64,
    /// The match status.
    pub match_status: String,
    /// Columns a metadata refresh must not overwrite.
    pub locked_fields: Vec<String>,
    /// When metadata last refreshed the row.
    pub metadata_updated_at: Timestamp,
    /// Whether the episode has a live file. The store keeps it in step with
    /// the files; saving an episode never writes it.
    pub has_file: bool,
    /// When the row was added.
    pub added_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

/// A downloaded picture belonging to a movie, series, season or episode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Image {
    /// The image id.
    pub id: String,
    /// The owner kind.
    pub owner_kind: String,
    /// The owner id.
    pub owner_id: String,
    /// [`IMAGE_POSTER`], [`IMAGE_BACKDROP`], [`IMAGE_LOGO`], [`IMAGE_THUMB`] or
    /// [`IMAGE_STILL`].
    pub kind: String,
    /// The path relative to the data directory.
    pub file_path: String,
    /// The provider URL it came from.
    pub source_url: String,
    /// When it was downloaded.
    pub created_at: Timestamp,
    /// When the full-size image was last viewed.
    pub last_viewed_at: Option<Timestamp>,
    /// File length in bytes, when known.
    pub size_bytes: Option<i64>,
}

/// One file on disk. Its id is the id handed to vod.
#[derive(Debug, Clone, Default)]
pub struct VideoFile {
    /// The file id.
    pub id: String,
    /// The owner kind.
    pub owner_kind: String,
    /// The owner id.
    pub owner_id: String,
    /// The library id.
    pub library_id: String,
    /// The path relative to the library root.
    pub rel_path: String,
    /// The size in bytes.
    pub size: i64,
    /// The modification time.
    pub mtime: Timestamp,
    /// The scan version that last saw the file.
    pub version: String,
    /// The edition.
    pub edition: String,
    /// The container.
    pub container: String,
    /// The duration in milliseconds.
    pub duration_ms: i64,
    /// The vodengine media info as JSON.
    pub media_info: String,
    /// When the file was probed; zero if never.
    pub probed_at: Timestamp,
    /// When the row was added.
    pub added_at: Timestamp,
    /// When the file was removed; zero while present.
    pub removed_at: Timestamp,
    /// For a write: the episodes the file holds after its first one, the owner
    /// (`S01E01E02`). `None` keeps what is stored. A read leaves it `None`.
    pub later: Option<Vec<String>>,
}

impl VideoFile {
    /// Whether the file has been removed from disk.
    pub fn removed(&self) -> bool {
        !self.removed_at.is_zero()
    }
}

/// The queryable copy of one vod track.
#[derive(Debug, Clone, Default)]
pub struct Track {
    /// The track id.
    pub id: String,
    /// The file it belongs to.
    pub video_file_id: String,
    /// `video`, `audio` or `subtitle`.
    pub r#type: String,
    /// The per-type, 1-based number.
    pub number: i64,
    /// The codec.
    pub codec: String,
    /// The language tag.
    pub language: String,
    /// The track title.
    pub title: String,
    /// Whether it is the default track.
    pub default: bool,
    /// Whether it is forced.
    pub forced: bool,
    /// Audio channels.
    pub channels: i64,
    /// Video width.
    pub width: i64,
    /// Video height.
    pub height: i64,
    /// The HDR format: `hdr10`, `hlg`, `dolby_vision`, or Dolby Vision with
    /// its base layer's format (see [`probe::hdr_format`]).
    pub hdr_format: String,
    /// The codec profile.
    pub profile: String,
}

/// A provider collection within one library.
#[derive(Debug, Clone, Default)]
pub struct Collection {
    /// The collection id.
    pub id: String,
    /// The library it belongs to.
    pub library_id: String,
    /// The provider.
    pub provider: String,
    /// The provider's id.
    pub provider_id: String,
    /// The name.
    pub name: String,
    /// The overview.
    pub overview: String,
    /// The poster URL.
    pub poster_url: String,
    /// The backdrop URL.
    pub backdrop_url: String,
    /// The number of movies in it.
    pub item_count: i64,
}

/// A movie in a collection, as the collection detail lists it.
#[derive(Debug, Clone, Default)]
pub struct CollectionMember {
    /// The movie id.
    pub id: String,
    /// The title.
    pub title: String,
    /// The year; 0 unknown.
    pub year: i64,
    /// The release date.
    pub release_date: String,
}

/// A library's `updated_at`. It moves on every change a title list can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryStamp {
    /// The library id.
    pub id: String,
    /// Epoch milliseconds.
    pub updated_at: i64,
}

/// Item counts for one library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryCounts {
    /// The library id.
    pub library_id: String,
    /// Movies that the library's own list shows, 0 in a shows library.
    pub movies: i64,
    /// Series that the library's own list shows.
    pub series: i64,
    /// Seasons.
    pub seasons: i64,
    /// Episodes.
    pub episodes: i64,
    /// Live video files.
    pub files: i64,
    /// Live files not yet probed.
    pub unprobed: i64,
    /// Movies plus series with `match_status = 'unmatched'`.
    pub unmatched: i64,
    /// The live files' sizes added up.
    pub size_bytes: i64,
}

/// A user's saved title filter.
#[derive(Debug, Clone, Default)]
pub struct Shortcut {
    /// The shortcut id.
    pub id: String,
    /// The user that owns it.
    pub user_id: String,
    /// The name.
    pub name: String,
    /// The JSON filter document.
    pub filter: String,
    /// Whether it is pinned.
    pub pinned: bool,
    /// The position in the user's list.
    pub position: i64,
    /// When the row was added.
    pub created_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

/// A database row whose search entry must be brought up to date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexRef {
    /// [`INDEX_LIBRARY`], an owner kind or [`INDEX_TITLE`].
    pub kind: String,
    /// The row id.
    pub id: String,
    /// Also refresh a series' episodes. Only meaningful for [`OWNER_SERIES`].
    pub tree: bool,
}

/// Keeps a search index in step with the catalog. Every method runs in the
/// caller's transaction, so the index never lags a write and a rolled back write
/// leaves no trace in it.
#[async_trait]
pub trait Indexer: Send + Sync {
    /// Rewrites the entries of `refs` from the rows they name.
    async fn reindex(&self, tx: &mut db::Tx, refs: &[IndexRef]) -> Result<()>;
    /// Deletes every entry of the library.
    async fn drop_library(&self, tx: &mut db::Tx, library_id: &str) -> Result<()>;
    /// Deletes the library's entries whose rows are gone.
    async fn prune_library(&self, tx: &mut db::Tx, library_id: &str) -> Result<()>;
    /// A subquery selecting the ids of the library's titles of `owner_kind`
    /// whose title matches `search`, for use as `id IN (...)`.
    fn title_match(
        &self,
        owner_kind: &str,
        library_id: &str,
        search: &str,
    ) -> (String, Vec<String>);
}

/// The order of a title list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleSort {
    /// Newest added first.
    AddedDesc,
    /// Newest release first.
    ReleaseDesc,
    /// Best rated first.
    RatingDesc,
    /// By sort title.
    Title,
    /// Newest arrival first: a movie's first file, a series' newest episode.
    EpisodeAddedDesc,
    /// Newest air date first: a movie's release, a series' newest episode.
    EpisodeAiredDesc,
}

impl TitleSort {
    /// The sort a query value names.
    pub fn parse(value: &str) -> Option<TitleSort> {
        match value {
            "added_desc" => Some(TitleSort::AddedDesc),
            "release_desc" => Some(TitleSort::ReleaseDesc),
            "rating_desc" => Some(TitleSort::RatingDesc),
            "title" => Some(TitleSort::Title),
            "episode_added_desc" => Some(TitleSort::EpisodeAddedDesc),
            "episode_aired_desc" => Some(TitleSort::EpisodeAiredDesc),
            _ => None,
        }
    }

    /// The query value of the sort.
    pub fn as_str(self) -> &'static str {
        match self {
            TitleSort::AddedDesc => "added_desc",
            TitleSort::ReleaseDesc => "release_desc",
            TitleSort::RatingDesc => "rating_desc",
            TitleSort::Title => "title",
            TitleSort::EpisodeAddedDesc => "episode_added_desc",
            TitleSort::EpisodeAiredDesc => "episode_aired_desc",
        }
    }

    fn desc(self) -> bool {
        self != TitleSort::Title
    }
}

/// Whether a timestamp is the not-set value, for `omitzero`.
pub fn is_zero_timestamp(value: &Timestamp) -> bool {
    value.is_zero()
}

/// Registers every catalog route on `mux`. `data_dir` is where artwork lives.
pub fn routes(
    mux: &mut moss_platform::api::Mux,
    store: std::sync::Arc<Store>,
    access: Option<std::sync::Arc<dyn moss_platform::identity::Access>>,
    data_dir: &str,
) {
    routes_with(mux, store, access, data_dir, Default::default());
}

/// What the app composition adds to the catalog routes beyond the store: the
/// library delete goes through the busy check and vod's cache invalidation,
/// and a library created without an interval takes the live default.
#[derive(Clone, Default)]
pub struct RouteOptions {
    /// The scan/metadata busy check (`App`).
    pub still_fetcher: Option<std::sync::Arc<dyn StillFetcher>>,
    /// The library busy tracker.
    pub busy: Option<std::sync::Arc<dyn libraries::Busy>>,
    /// Drops vod's cache for a deleted file (the engine).
    pub invalidator: Option<std::sync::Arc<dyn libraries::Invalidator>>,
    /// The scan interval a new library gets when its create request names
    /// none.
    pub default_scan_schedule: Option<std::sync::Arc<dyn Fn() -> String + Send + Sync>>,
    /// Watch Party, told when a library changes or goes.
    pub watch_party: Option<std::sync::Arc<dyn libraries::WatchPartyRooms>>,
}

/// [`routes`] with the app's extras. Go's `libraries.New(...).WithDelete(a,
/// a.Engine, a.Config.DataDir)`.
pub fn routes_with(
    mux: &mut moss_platform::api::Mux,
    store: std::sync::Arc<Store>,
    access: Option<std::sync::Arc<dyn moss_platform::identity::Access>>,
    data_dir: &str,
    options: RouteOptions,
) {
    std::sync::Arc::new(
        browse::Handler::new(std::sync::Arc::clone(&store), data_dir)
            .with_access(access.clone())
            .with_still_fetcher(options.still_fetcher),
    )
    .routes(mux);
    std::sync::Arc::new(
        collections::Handler::new(std::sync::Arc::clone(&store)).with_access(access.clone()),
    )
    .routes(mux);
    std::sync::Arc::new(calendar::Handler::new(
        std::sync::Arc::clone(&store),
        access.clone(),
    ))
    .routes(mux);
    let mut libraries_handler = libraries::Handler::new(std::sync::Arc::clone(&store))
        .with_access(access)
        .with_data_dir(data_dir)
        .with_watch_party(options.watch_party.clone());
    if options.busy.is_some() || options.invalidator.is_some() {
        libraries_handler =
            libraries_handler.with_delete(options.busy, options.invalidator, data_dir);
    }
    if let Some(default) = options.default_scan_schedule {
        libraries_handler = libraries_handler.with_default_scan_schedule(default);
    }
    std::sync::Arc::new(libraries_handler).routes(mux);
}

/// A flat AND of title filters.
#[derive(Debug, Clone, Default)]
pub struct TitleFilter {
    /// `""`, [`TITLE_MOVIE`] or [`TITLE_SERIES`].
    pub kind: String,
    /// The libraries to read; empty means every library in the scope.
    pub library_ids: Vec<String>,
    /// A tag to match.
    pub tag: String,
    /// A genre to match.
    pub genre: String,
    /// The release year.
    pub year: i64,
    /// A movie's collection; series never match.
    pub collection_id: String,
    /// Also list titles with no live file while they are monitored (a library's own list; a request makes the row and monitors it).
    pub include_wanted: bool,
    /// Leave out unmatched titles that metadata has not looked up yet, so a new title waits for its first lookup
    /// (Home). A title of a library whose automatic lookup is off never waits.
    pub looked_up: bool,
}

/// The libraries a caller may see.
#[derive(Debug, Clone, Default)]
pub struct TitleScope {
    /// Every library.
    pub all: bool,
    /// The visible libraries when `all` is false.
    pub libraries: Vec<String>,
}

/// A position in the order of one sort.
#[derive(Debug, Clone, Default)]
pub struct TitleCursor {
    /// The sort the cursor was made for.
    pub sort: String,
    /// The key of the last row, as text.
    pub key: String,
    /// The id of the last row.
    pub id: String,
}

impl TitleCursor {
    /// Whether the key reads back as the sort's key type.
    pub fn valid(&self) -> Result<()> {
        let Some(sort) = TitleSort::parse(&self.sort) else {
            return Err(Error::BadCursor);
        };
        parse_title_key(sort, &self.key)
            .map(|_| ())
            .ok_or(Error::BadCursor)
    }
}

/// A movie or a series with its sort key.
#[derive(Debug, Clone)]
pub struct TitleListing {
    /// [`TITLE_MOVIE`] or [`TITLE_SERIES`].
    pub kind: String,
    /// The movie, when `kind` is a movie.
    pub movie: MovieListing,
    /// The series, when `kind` is a series.
    pub series: SeriesListing,
    /// The sort key as text, for the cursor.
    pub key: String,
    value: TitleKey,
}

impl TitleListing {
    /// The listed title's id.
    pub fn id(&self) -> &str {
        if self.kind == TITLE_SERIES {
            &self.series.series.id
        } else {
            &self.movie.movie.id
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TitleKey {
    Int(i64),
    Float(f64),
    Text(String),
}

/// One page of a title list.
#[derive(Debug, Clone, Default)]
pub struct TitleQuery {
    /// The libraries the caller may see.
    pub scope: TitleScope,
    /// The filters.
    pub filter: TitleFilter,
    /// The sort.
    pub sort: String,
    /// A title search; needs exactly one library in the query.
    pub search: String,
    /// Where the page starts.
    pub after: Option<TitleCursor>,
    /// Rows skipped after the cursor.
    pub offset: i64,
    /// Rows returned at most; `None` returns every row.
    pub limit: Option<i64>,
}

/// Which columns a [`SortKey`] carries.
pub(crate) fn title_sort_key(sort: TitleSort, kind: &str) -> String {
    match sort {
        TitleSort::AddedDesc => "added_at".to_string(),
        TitleSort::RatingDesc => "COALESCE(rating, -1)".to_string(),
        TitleSort::Title => "sort_title".to_string(),
        TitleSort::ReleaseDesc => {
            if kind == TITLE_SERIES {
                "COALESCE(first_air_date, '')".to_string()
            } else {
                "COALESCE(release_date, '')".to_string()
            }
        }
        // An episode arrives with its first file. Every file counts, removed
        // ones too, so a quality upgrade that replaces the file keeps the
        // first arrival. Only episodes with a live file count. The owner kinds
        // are literals, not bind parameters, because the key text appears
        // three times in the query (select, cursor and order).
        TitleSort::EpisodeAddedDesc => {
            if kind == TITLE_SERIES {
                format!(
                    "COALESCE((SELECT MAX((SELECT MIN(f.added_at) FROM {files} f)) \
                     FROM episodes e WHERE e.series_id = series.id AND e.has_file = TRUE), 0)",
                    files = episode_files_sql("e.id"),
                )
            } else {
                format!(
                    "COALESCE((SELECT MIN(f.added_at) FROM video_files f \
                     WHERE f.owner_kind = '{OWNER_MOVIE}' AND f.owner_id = movies.id), 0)"
                )
            }
        }
        TitleSort::EpisodeAiredDesc => {
            if kind == TITLE_SERIES {
                "COALESCE((SELECT MAX(e.air_date) FROM episodes e \
                 WHERE e.series_id = series.id AND e.has_file = TRUE), '')"
                    .to_string()
            } else {
                "COALESCE(release_date, '')".to_string()
            }
        }
    }
}

pub(crate) fn parse_title_sort(value: &str) -> Option<TitleSort> {
    TitleSort::parse(value)
}

pub(crate) fn sort_as_str(sort: TitleSort) -> &'static str {
    sort.as_str()
}

pub(crate) fn sort_is_desc(sort: TitleSort) -> bool {
    sort.desc()
}

pub(crate) fn parse_title_key(sort: TitleSort, text: &str) -> Option<TitleKey> {
    match sort {
        TitleSort::AddedDesc | TitleSort::EpisodeAddedDesc => {
            text.parse::<i64>().ok().map(TitleKey::Int)
        }
        TitleSort::RatingDesc => text.parse::<f64>().ok().map(TitleKey::Float),
        _ => Some(TitleKey::Text(text.to_string())),
    }
}

pub(crate) fn title_key_text(key: &TitleKey) -> String {
    match key {
        TitleKey::Int(value) => value.to_string(),
        TitleKey::Float(value) => value.to_string(),
        TitleKey::Text(value) => value.clone(),
    }
}

pub(crate) fn normalize_title_key(
    sort: TitleSort,
    row: &db::Row,
    column: &str,
) -> Result<TitleKey> {
    Ok(match sort {
        TitleSort::AddedDesc | TitleSort::EpisodeAddedDesc => {
            TitleKey::Int(row.get::<i64>(column).unwrap_or(0))
        }
        TitleSort::RatingDesc => {
            // SQLite returns a COALESCE of an integer and a real as either.
            row.get::<f64>(column)
                .map(TitleKey::Float)
                .unwrap_or(TitleKey::Float(-1.0))
        }
        _ => TitleKey::Text(row.get::<String>(column).unwrap_or_default()),
    })
}

pub(crate) fn compare_title_listings(
    sort: TitleSort,
    a: &TitleListing,
    b: &TitleListing,
) -> std::cmp::Ordering {
    let mut ordering = match (&a.value, &b.value) {
        (TitleKey::Int(x), TitleKey::Int(y)) => x.cmp(y),
        (TitleKey::Float(x), TitleKey::Float(y)) => {
            x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
        }
        (TitleKey::Text(x), TitleKey::Text(y)) => x.cmp(y),
        _ => std::cmp::Ordering::Equal,
    };
    if ordering == std::cmp::Ordering::Equal {
        ordering = a.id().cmp(b.id());
    }
    if sort.desc() {
        ordering.reverse()
    } else {
        ordering
    }
}

/// What a metadata refresh writes over a movie's provider-derived columns.
/// Empty strings and zero numbers become NULL, as Go's `strOrNil`/`intOrNil`
/// do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MovieUpdate {
    /// The title.
    pub title: String,
    /// The sort title.
    pub sort_title: String,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
    /// The release year; 0 unknown.
    pub year: i64,
    /// The release date, ISO 8601.
    pub release_date: String,
    /// The earliest theatrical release date, ISO 8601; empty unknown.
    pub in_cinemas_date: String,
    /// The earliest digital release date, ISO 8601; empty unknown.
    pub digital_release_date: String,
    /// The earliest physical release date, ISO 8601; empty unknown.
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
    /// The content rating.
    pub content_rating: String,
    /// Whether the movie is adult.
    pub adult: bool,
    /// The ratings JSON array; empty for none.
    pub ratings: String,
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
    /// The provider's collection; `None` when the provider names none.
    pub collection: Option<CollectionRef>,
    /// The match status to store; empty means [`MATCH_MATCHED`].
    pub match_status: String,
}

/// A provider's collection, by the provider's own id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionRef {
    /// The provider.
    pub provider: String,
    /// The provider's collection id.
    pub provider_id: String,
    /// The name.
    pub name: String,
    /// The overview; empty when there is none.
    pub overview: String,
}

/// What a metadata refresh writes over a series' provider-derived columns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesUpdate {
    /// The title.
    pub title: String,
    /// The sort title.
    pub sort_title: String,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
    /// The first-air year; 0 unknown.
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
    /// The content rating.
    pub content_rating: String,
    /// Whether the show is adult.
    pub adult: bool,
    /// The ratings JSON array; empty for none.
    pub ratings: String,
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
    /// The match status to store; empty means [`MATCH_MATCHED`].
    pub match_status: String,
}

/// What a metadata refresh writes over an episode's provider-derived columns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EpisodeUpdate {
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
    /// The match status to store; empty means [`MATCH_MATCHED`].
    pub match_status: String,
}

/// One `titles_metadata` row: a title as a remote provider describes it, held
/// by no library.
#[derive(Debug, Clone, Default)]
pub struct TitleMetadata {
    /// The row id.
    pub id: String,
    /// [`TITLE_MOVIE`], [`TITLE_SERIES`], [`TITLE_SEASON`] or [`TITLE_EPISODE`].
    pub kind: String,
    /// The provider.
    pub provider: String,
    /// The provider's id.
    pub provider_id: String,
    /// The series (or season) row; empty for movies and series.
    pub parent_id: String,
    /// The title.
    pub title: String,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
    /// The year; 0 unknown.
    pub year: i64,
    /// The release, first-air or air date, ISO 8601.
    pub date: String,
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
    /// The content rating.
    pub content_rating: String,
    /// Whether the title is adult.
    pub adult: bool,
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
    /// The collection name.
    pub collection_name: String,
    /// The season number, for season and episode rows.
    pub season_number: i64,
    /// The episode number, for episode rows.
    pub episode_number: i64,
    /// The provider's image URL.
    pub poster_url: String,
    /// The provider's popularity score.
    pub popularity: f64,
    /// Whether the row came from a details call. A search result never
    /// overwrites a detailed row.
    pub detailed: bool,
    /// When the provider's data was fetched.
    pub fetched_at: Timestamp,
    /// Alternative titles and translations.
    pub aliases: Vec<TitleAlias>,
}

/// An alternative title or a translation of a title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleAlias {
    /// ISO 639-1; set for translations.
    pub language: String,
    /// ISO 3166-1; set for alternative titles.
    pub country: String,
    /// The provider's type tag.
    pub r#type: String,
    /// The title text.
    pub text: String,
}

/// SQL that is true when the film has a live file: something to play. `kind`
/// and `id` are SQL expressions for the file's owner. Search and the title's
/// library links read the same rule.
pub fn has_live_file_sql(kind: &str, id: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM video_files f \
         WHERE f.owner_kind = {kind} AND f.owner_id = {id} AND f.removed_at IS NULL)"
    )
}

/// [`has_live_file_sql`] for an episode, whose file can hold others too.
pub fn episode_has_live_file_sql(id: &str) -> String {
    let files = episode_files_sql(id);
    format!("EXISTS (SELECT 1 FROM {files} f WHERE f.removed_at IS NULL)")
}

/// [`has_live_file_sql`] for a series: true when one of its episodes has one.
pub fn series_has_live_file_sql(series_id: &str) -> String {
    let file = episode_has_live_file_sql("le.id");
    format!("EXISTS (SELECT 1 FROM episodes le WHERE le.series_id = {series_id} AND {file})")
}

/// A library item linked to a [`TitleMetadata`] row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleLink {
    /// The owner kind.
    pub owner_kind: String,
    /// The owner id.
    pub owner_id: String,
    /// The library the item belongs to.
    pub library_id: String,
    /// Whether it has something to play ([`has_live_file_sql`]).
    pub playable: bool,
}
