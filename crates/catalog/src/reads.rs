//! Catalog reads for any client: title lists, and movie, series, season and
//! episode details with their art, files and credits. Every call applies the
//! caller's library grants itself: an item in a library the caller may not see
//! reads as not found, and a list never holds one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use moss_platform::db::DbRef;
use moss_platform::identity::{self, User};
use moss_platform::timestamp::Timestamp;

use super::badges::TitleBadges;
use super::*;

/// The most cast, and the most crew, one item is read with.
pub const MAX_CREDITS: usize = 50;

/// Why a read failed.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The item does not exist, or the caller may not see it. `resource` and
    /// `id` name what the caller asked for, never a hidden library.
    #[error("{resource} not found")]
    NotFound {
        /// What was asked for: `movie`, `series`, `season` or `episode`.
        resource: &'static str,
        /// The id (or the season number) that was asked for.
        id: String,
    },
    /// A list cursor that does not decode, or was made for another sort.
    #[error("catalog: bad cursor")]
    BadCursor,
    /// The store failed.
    #[error(transparent)]
    Catalog(#[from] Error),
    /// The library grants could not be read.
    #[error("catalog: library access: {0}")]
    Access(identity::Error),
}

/// The result of a read.
pub type ReadResult<T> = std::result::Result<T, ReadError>;

fn not_found(resource: &'static str, id: &str) -> ReadError {
    ReadError::NotFound {
        resource,
        id: id.to_string(),
    }
}

/// A stored image. Its row id changes when the picture does, so it can tag
/// the bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    /// The image row id.
    pub id: String,
    /// [`IMAGE_POSTER`], [`IMAGE_BACKDROP`], [`IMAGE_LOGO`], [`IMAGE_THUMB`]
    /// or [`IMAGE_STILL`].
    pub kind: String,
}

/// The poster, backdrop and logo of a title; `None` when it has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Art {
    /// The poster.
    pub poster: Option<ImageRef>,
    /// The backdrop.
    pub backdrop: Option<ImageRef>,
    /// The logo.
    pub logo: Option<ImageRef>,
}

/// One rating of a title.
#[derive(Debug, Clone, PartialEq)]
pub struct Rating {
    /// Who rated it.
    pub source: String,
    /// The score.
    pub value: f64,
    /// The number of votes.
    pub votes: i64,
}

/// A live file with its tracks.
#[derive(Debug, Clone)]
pub struct FileDetail {
    /// The file; its id is the id playback takes.
    pub file: VideoFile,
    /// Its tracks.
    pub tracks: Vec<Track>,
}

impl FileDetail {
    /// Whether the file has been probed, so it can play.
    pub fn playable(&self) -> bool {
        !self.file.probed_at.is_zero()
    }
}

/// The cast and crew of an item, each at most [`MAX_CREDITS`] long.
#[derive(Debug, Clone, Default)]
pub struct Credits {
    /// The cast.
    pub cast: Vec<StoredCredit>,
    /// The crew.
    pub crew: Vec<StoredCredit>,
}

/// A movie with everything its detail shows.
#[derive(Debug, Clone)]
pub struct MovieDetail {
    /// The movie row.
    pub movie: Movie,
    /// The ratings.
    pub ratings: Vec<Rating>,
    /// Provider ids by provider (`tmdb`, `imdb`, ...).
    pub external_ids: BTreeMap<String, String>,
    /// The art.
    pub art: Art,
    /// The live files.
    pub files: Vec<FileDetail>,
    /// The credits.
    pub credits: Credits,
}

/// A series with everything its detail shows. Seasons carry no credits; read
/// one season for those.
#[derive(Debug, Clone)]
pub struct SeriesDetail {
    /// The series row.
    pub series: Series,
    /// The ratings.
    pub ratings: Vec<Rating>,
    /// Provider ids by provider.
    pub external_ids: BTreeMap<String, String>,
    /// The art.
    pub art: Art,
    /// The stored seasons, by number.
    pub seasons: Vec<SeasonSummary>,
    /// The credits.
    pub credits: Credits,
}

/// A stored season with its poster and episode counts.
#[derive(Debug, Clone)]
pub struct SeasonSummary {
    /// The season row; `series_id` is its parent.
    pub season: Season,
    /// The poster.
    pub poster: Option<ImageRef>,
    /// Episodes of the season, with or without a file.
    pub episode_count: i64,
    /// Episodes of the season with a file.
    pub available_count: i64,
}

/// One stored season with its credits.
#[derive(Debug, Clone)]
pub struct SeasonDetail {
    /// The series it belongs to.
    pub series: Series,
    /// The season.
    pub season: SeasonSummary,
    /// The season's credits.
    pub credits: Credits,
}

/// An episode with everything its detail shows.
#[derive(Debug, Clone)]
pub struct EpisodeDetail {
    /// The episode row; `season_id` and `series_id` are its parents.
    pub episode: Episode,
    /// The season it belongs to.
    pub season: Season,
    /// The series it belongs to.
    pub series: Series,
    /// Provider ids by provider.
    pub external_ids: BTreeMap<String, String>,
    /// The small still.
    pub thumb: Option<ImageRef>,
    /// The full-size still; the thumb when there is none.
    pub still: Option<ImageRef>,
    /// The live files.
    pub files: Vec<FileDetail>,
    /// The credits.
    pub credits: Credits,
}

/// Whether an episode can be watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// It has a file.
    Available,
    /// No file, and it has not aired (or its air date is unknown).
    Unaired,
    /// No file, and it has aired.
    Missing,
}

impl Availability {
    fn of(has_file: bool, unaired: bool) -> Availability {
        if has_file {
            Availability::Available
        } else if unaired {
            Availability::Unaired
        } else {
            Availability::Missing
        }
    }

    /// `available`, `unaired` or `missing`.
    pub fn as_str(self) -> &'static str {
        match self {
            Availability::Available => "available",
            Availability::Unaired => "unaired",
            Availability::Missing => "missing",
        }
    }
}

/// Where an episode's picture comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpisodeArt {
    /// An image of the episode row.
    Own(ImageRef),
    /// The provider guide's picture of this kind ([`IMAGE_THUMB`] or
    /// [`IMAGE_STILL`]), for the series, season and episode number.
    Guide(&'static str),
}

/// One season of a series, stored or only in the provider guide.
#[derive(Debug, Clone)]
pub struct SeasonEntry {
    /// The stored season's id; `None` when only the guide lists it.
    pub id: Option<String>,
    /// The number; 0 is specials.
    pub number: i64,
    /// The title.
    pub title: String,
    /// The overview.
    pub overview: String,
    /// The air date, ISO 8601; empty when unknown.
    pub air_date: String,
    /// The stored season's poster.
    pub poster: Option<ImageRef>,
    /// Episodes the season lists, owned or not.
    pub episode_count: i64,
    /// Episodes of the season with a file.
    pub available_count: i64,
}

/// One episode of a series, stored or only in the provider guide.
#[derive(Debug, Clone)]
pub struct EpisodeEntry {
    /// The stored episode's id; `None` when only the guide lists it.
    pub id: Option<String>,
    /// The stored season's id, when there is one.
    pub season_id: Option<String>,
    /// The series id.
    pub series_id: String,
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
    /// The air date, ISO 8601; empty when unknown.
    pub air_date: String,
    /// The runtime in seconds; 0 unknown.
    pub runtime_s: i64,
    /// Whether it can be watched.
    pub availability: Availability,
    /// The stored episode's match status.
    pub match_status: Option<String>,
    /// The small still.
    pub thumb: Option<EpisodeArt>,
    /// The full-size still; the thumb when there is none.
    pub still: Option<EpisodeArt>,
    /// Whether a file has been probed.
    pub playable: bool,
    /// The live files.
    pub files: Vec<FileDetail>,
    /// When the episode got its file; `None` while it has none.
    pub added_at: Option<Timestamp>,
}

/// Every season and episode of a series, merged from the stored rows and the
/// provider guide. Specials (season 0) come after the numbered seasons.
#[derive(Debug, Clone)]
pub struct SeriesEpisodes {
    /// The series.
    pub series: Series,
    /// Every season.
    pub seasons: Vec<SeasonEntry>,
    /// The episodes of every season, or of the one season asked for.
    pub episodes: Vec<EpisodeEntry>,
}

/// The titles a caller may list: every library they may see, or one
/// library's own list. Only [`Reads`] makes one, so its scope is always the
/// caller's.
#[derive(Debug, Clone)]
pub struct TitleSet {
    scope: TitleScope,
    library: Option<Library>,
}

impl TitleSet {
    /// The library of a library's own list.
    pub fn library(&self) -> Option<&Library> {
        self.library.as_ref()
    }
}

/// Where a page of titles starts.
#[derive(Debug, Clone)]
pub enum TitleStart {
    /// After the row a cursor names.
    After(TitleCursor),
    /// After skipping this many rows from the top.
    Offset(i64),
}

impl Default for TitleStart {
    fn default() -> TitleStart {
        TitleStart::Offset(0)
    }
}

/// One page of a title list to read.
#[derive(Debug, Clone)]
pub struct TitleRequest {
    /// The filters. A library's own list sets the kind, the library and
    /// `include_wanted` itself.
    pub filter: TitleFilter,
    /// The order.
    pub sort: TitleSort,
    /// A title search; it needs one library (a library's own list, or one
    /// `library_ids` entry).
    pub search: String,
    /// Where the page starts.
    pub start: TitleStart,
    /// Rows at most; `None` reads every row. `Some(0)` reads none, for a
    /// count.
    pub limit: Option<i64>,
    /// Whether to count every title of the list.
    pub total: bool,
}

/// One page of a title list.
#[derive(Debug, Clone)]
pub struct TitlePage {
    /// The titles, in order.
    pub items: Vec<TitleListing>,
    /// Whether rows follow the page.
    pub has_more: bool,
    /// The cursor after the last row, when rows follow.
    pub next: Option<TitleCursor>,
    /// Every title of the list, when the request asked for it.
    pub total: Option<i64>,
}

/// Reads catalog items for a signed-in caller.
#[derive(Clone)]
pub struct Reads {
    store: Arc<Store>,
    access: Option<Arc<dyn identity::Access>>,
}

impl Reads {
    /// Reads from `store`; `access` decides which libraries a user may see.
    /// Without it every library is visible (tests and tools).
    pub fn new(store: Arc<Store>, access: Option<Arc<dyn identity::Access>>) -> Reads {
        Reads { store, access }
    }

    async fn acquire(&self) -> ReadResult<moss_platform::db::DbConn> {
        Ok(self.store.db().acquire().await.map_err(Error::Db)?)
    }

    /// A page of the titles of every library the caller may see (`library`
    /// `None`) or of one library's own list, on a connection of its own.
    pub async fn titles(
        &self,
        user: Option<&User>,
        library: Option<&str>,
        request: TitleRequest,
    ) -> ReadResult<TitlePage> {
        let mut conn = self.acquire().await?;
        let mut db = DbRef::Conn(&mut conn);
        let set = match library {
            Some(id) => self.library_titles_on(&mut db, user, id).await?,
            None => self.visible_titles_on(&mut db, user).await?,
        };
        self.titles_on(&mut db, &set, request).await
    }

    /// The titles of every library the caller may see.
    pub async fn visible_titles_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
    ) -> ReadResult<TitleSet> {
        let (all, libraries) =
            identity::visible_libraries_on(Some(db), user, self.access.as_deref())
                .await
                .map_err(ReadError::Access)?;
        Ok(TitleSet {
            scope: TitleScope { all, libraries },
            library: None,
        })
    }

    /// A library's own list: its titles, monitored ones without a file too.
    /// Not found when the library does not exist or the caller may not see
    /// it.
    pub async fn library_titles_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        library_id: &str,
    ) -> ReadResult<TitleSet> {
        let library = match self.store.get_library_on(db, library_id).await {
            Ok(library) => library,
            Err(Error::NotFound) => return Err(not_found("library", library_id)),
            Err(e) => return Err(e.into()),
        };
        self.see_library(db, user, library_id, "library", library_id)
            .await?;
        library_title_kind(&library)?;
        Ok(TitleSet {
            scope: TitleScope {
                all: false,
                libraries: vec![library.id.clone()],
            },
            library: Some(library),
        })
    }

    /// The genres of a library's titles, by name, each with how many titles
    /// have it. `requested` counts monitored titles without a file too.
    pub async fn library_genres(
        &self,
        user: Option<&User>,
        library_id: &str,
        requested: bool,
    ) -> ReadResult<BTreeMap<String, i64>> {
        let mut conn = self.store.db().acquire().await.map_err(Error::from)?;
        let mut db = DbRef::Conn(&mut conn);
        let query = self
            .library_query_on(&mut db, user, library_id, requested)
            .await?;
        Ok(self.store.count_genres_on(&mut db, &query).await?)
    }

    /// The release years of a library's titles, each with how many titles have
    /// it. `requested` as in [`Self::library_genres`].
    pub async fn library_years(
        &self,
        user: Option<&User>,
        library_id: &str,
        requested: bool,
    ) -> ReadResult<BTreeMap<i64, i64>> {
        let mut conn = self.store.db().acquire().await.map_err(Error::from)?;
        let mut db = DbRef::Conn(&mut conn);
        let query = self
            .library_query_on(&mut db, user, library_id, requested)
            .await?;
        Ok(self.store.count_years_on(&mut db, &query).await?)
    }

    /// Every title of one library that `user` may see.
    async fn library_query_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        library_id: &str,
        requested: bool,
    ) -> ReadResult<TitleQuery> {
        let set = self.library_titles_on(db, user, library_id).await?;
        let filter = TitleFilter {
            library_ids: set.scope.libraries.clone(),
            include_wanted: requested,
            ..TitleFilter::default()
        };
        Ok(TitleQuery {
            scope: set.scope,
            filter,
            ..TitleQuery::default()
        })
    }

    /// The stamps of the libraries in `set`. They move on every change its
    /// list can show, so they make a cache tag.
    pub async fn title_stamps_on(
        &self,
        db: &mut DbRef<'_>,
        set: &TitleSet,
    ) -> ReadResult<Vec<LibraryStamp>> {
        Ok(self
            .store
            .library_stamps_on(db, set.scope.all, &set.scope.libraries)
            .await?)
    }

    /// One page of `set`.
    pub async fn titles_on(
        &self,
        db: &mut DbRef<'_>,
        set: &TitleSet,
        request: TitleRequest,
    ) -> ReadResult<TitlePage> {
        let mut filter = request.filter;
        if let Some(library) = &set.library {
            filter.kind = library_title_kind(library)?.to_string();
            filter.library_ids = vec![library.id.clone()];
            filter.include_wanted = true;
        }
        let (after, offset) = match request.start {
            TitleStart::After(cursor) => {
                if cursor.sort != request.sort.as_str() || cursor.valid().is_err() {
                    return Err(ReadError::BadCursor);
                }
                (Some(cursor), 0)
            }
            TitleStart::Offset(offset) => (None, offset.max(0)),
        };
        let limit = request.limit.map(|limit| limit.max(0));
        let query = TitleQuery {
            scope: set.scope.clone(),
            filter,
            sort: request.sort.as_str().to_string(),
            search: request.search,
            after,
            offset,
            // One more row says whether another page follows.
            limit: limit.map(|limit| limit.saturating_add(1)),
        };
        let mut items = match self.store.list_titles_on(db, &query).await {
            Ok(items) => items,
            Err(Error::BadCursor) => return Err(ReadError::BadCursor),
            Err(e) => return Err(e.into()),
        };
        let has_more = limit.is_some_and(|limit| items.len() as i64 > limit);
        if let Some(limit) = limit {
            items.truncate(limit as usize);
        }
        let next = match items.last() {
            Some(last) if has_more => Some(TitleCursor {
                sort: query.sort.clone(),
                key: last.key.clone(),
                id: last.id().to_string(),
            }),
            _ => None,
        };
        let total = if request.total {
            Some(self.store.count_titles_on(db, &query).await?)
        } else {
            None
        };
        Ok(TitlePage {
            items,
            has_more,
            next,
            total,
        })
    }

    /// The badges of the titles of a page, by title id, with what `user`
    /// watched.
    pub async fn badges_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        items: &[TitleListing],
    ) -> ReadResult<HashMap<String, TitleBadges>> {
        let (series, movies): (Vec<&TitleListing>, Vec<&TitleListing>) =
            items.iter().partition(|item| item.kind == TITLE_SERIES);
        let ids = |items: &[&TitleListing]| -> Vec<String> {
            items.iter().map(|item| item.id().to_string()).collect()
        };
        let (movies, series) = (ids(&movies), ids(&series));
        let movies: Vec<&str> = movies.iter().map(String::as_str).collect();
        let series: Vec<&str> = series.iter().map(String::as_str).collect();
        Ok(self
            .store
            .title_badges_on(db, user.map(|user| user.id.as_str()), &movies, &series)
            .await?)
    }

    /// The count of `user`'s progress changes, for the cache tag of an answer
    /// with their badges.
    pub async fn progress_revision_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
    ) -> ReadResult<i64> {
        Ok(match user {
            Some(user) => self.store.progress_revision_on(db, &user.id).await?,
            None => 0,
        })
    }

    /// A movie, on a connection of its own.
    pub async fn movie(&self, user: Option<&User>, id: &str) -> ReadResult<MovieDetail> {
        let mut conn = self.acquire().await?;
        self.movie_on(&mut DbRef::Conn(&mut conn), user, id).await
    }

    /// A series, on a connection of its own.
    pub async fn series(&self, user: Option<&User>, id: &str) -> ReadResult<SeriesDetail> {
        let mut conn = self.acquire().await?;
        self.series_on(&mut DbRef::Conn(&mut conn), user, id).await
    }

    /// Season `number` of a series, on a connection of its own.
    pub async fn season(
        &self,
        user: Option<&User>,
        series_id: &str,
        number: i64,
    ) -> ReadResult<SeasonDetail> {
        let mut conn = self.acquire().await?;
        self.season_on(&mut DbRef::Conn(&mut conn), user, series_id, number)
            .await
    }

    /// An episode, on a connection of its own.
    pub async fn episode(&self, user: Option<&User>, id: &str) -> ReadResult<EpisodeDetail> {
        let mut conn = self.acquire().await?;
        self.episode_on(&mut DbRef::Conn(&mut conn), user, id).await
    }

    /// A page of the episodes with a file that the caller may see, of any
    /// series, and how many there are in all.
    pub async fn episodes(
        &self,
        user: Option<&User>,
        query: &EpisodeQuery,
    ) -> ReadResult<(Vec<EpisodeRow>, i64)> {
        let mut conn = self.acquire().await?;
        let mut db = DbRef::Conn(&mut conn);
        let set = self.visible_titles_on(&mut db, user).await?;
        Ok(self.store.episodes_on(&mut db, &set.scope, query).await?)
    }

    /// The seasons and episodes of a series, on a connection of its own.
    pub async fn series_episodes(
        &self,
        user: Option<&User>,
        series_id: &str,
        season: Option<i64>,
    ) -> ReadResult<SeriesEpisodes> {
        let mut conn = self.acquire().await?;
        self.series_episodes_on(&mut DbRef::Conn(&mut conn), user, series_id, season)
            .await
    }

    /// The libraries the caller may see, by name.
    pub async fn libraries(&self, user: Option<&User>) -> ReadResult<Vec<Library>> {
        let (all, visible) = identity::visible_libraries(user, self.access.as_deref())
            .await
            .map_err(ReadError::Access)?;
        let libraries = self.store.list_libraries().await?;
        Ok(libraries
            .into_iter()
            .filter(|library| all || visible.contains(&library.id))
            .collect())
    }

    /// The season with `id`, on a connection of its own.
    pub async fn season_by_id(&self, user: Option<&User>, id: &str) -> ReadResult<SeasonDetail> {
        let mut conn = self.acquire().await?;
        let mut db = DbRef::Conn(&mut conn);
        let season = match self.store.get_season_on(&mut db, id).await {
            Ok(season) => season,
            Err(Error::NotFound) => return Err(not_found("season", id)),
            Err(e) => return Err(e.into()),
        };
        self.season_on(&mut db, user, &season.series_id, season.number)
            .await
            .map_err(|e| match e {
                ReadError::NotFound { .. } => not_found("season", id),
                other => other,
            })
    }

    /// The owner kind ([`OWNER_MOVIE`] or [`OWNER_EPISODE`]) and id of the
    /// live file `file_id`.
    pub async fn file_owner(
        &self,
        user: Option<&User>,
        file_id: &str,
    ) -> ReadResult<(String, String)> {
        let file = match self.store.get_video_file(file_id).await {
            Ok(file) if !file.removed() => file,
            Ok(_) | Err(Error::NotFound) => return Err(not_found("file", file_id)),
            Err(e) => return Err(e.into()),
        };
        let mut conn = self.acquire().await?;
        self.see_library(
            &mut DbRef::Conn(&mut conn),
            user,
            &file.library_id,
            "file",
            file_id,
        )
        .await?;
        Ok((file.owner_kind, file.owner_id))
    }

    /// The stored art of a movie, series, season or episode, in the order
    /// the image routes serve it: one image of each kind.
    pub async fn art(
        &self,
        user: Option<&User>,
        owner_kind: &str,
        id: &str,
    ) -> ReadResult<Vec<Image>> {
        let mut conn = self.acquire().await?;
        let mut db = DbRef::Conn(&mut conn);
        self.see_owner(&mut db, user, owner_kind, id, "image")
            .await?;
        Ok(self.store.list_art_on(&mut db, owner_kind, id).await?)
    }

    /// The stored image `image_id` of a movie, series, season or episode,
    /// when it is one of the art the image routes serve for it. It takes no
    /// caller: it is for a client that names the image by the id a list it
    /// could see gave it, and image ids cannot be guessed.
    pub async fn art_by_id(
        &self,
        owner_kind: &str,
        id: &str,
        image_id: &str,
    ) -> ReadResult<Option<Image>> {
        let images = self.store.list_art(owner_kind, id).await?;
        Ok(images.into_iter().find(|image| image.id == image_id))
    }

    /// A movie, on a connection the caller holds.
    pub async fn movie_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        id: &str,
    ) -> ReadResult<MovieDetail> {
        let movie = match self.store.get_movie_on(db, id).await {
            Ok(movie) => movie,
            Err(Error::NotFound) => return Err(not_found("movie", id)),
            Err(e) => return Err(e.into()),
        };
        self.see_library(db, user, &movie.library_id, "movie", id)
            .await?;
        let ratings = decode_ratings(&movie.ratings)?;
        let external_ids = self.store.external_ids_on(db, OWNER_MOVIE, id).await?;
        let art = self.art_on(db, OWNER_MOVIE, id).await?;
        let files = self.store.list_movie_files_on(db, id).await?;
        let files = self.files_on(db, files).await?;
        let credits = self.credits_on(db, OWNER_MOVIE, id).await?;
        Ok(MovieDetail {
            movie,
            ratings,
            external_ids,
            art,
            files,
            credits,
        })
    }

    /// A series, on a connection the caller holds.
    pub async fn series_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        id: &str,
    ) -> ReadResult<SeriesDetail> {
        let series = self.visible_series(db, user, id).await?;
        let ratings = decode_ratings(&series.ratings)?;
        let external_ids = self.store.external_ids_on(db, OWNER_SERIES, id).await?;
        let art = self.art_on(db, OWNER_SERIES, id).await?;
        let stored = self.store.list_seasons_on(db, id).await?;
        // One grouped query counts every season's episodes, so none are loaded.
        let counts = self.store.season_episode_counts_on(db, id).await?;
        let mut seasons = Vec::with_capacity(stored.len());
        for season in stored {
            seasons.push(self.season_summary(db, season, &counts).await?);
        }
        let credits = self.credits_on(db, OWNER_SERIES, id).await?;
        Ok(SeriesDetail {
            series,
            ratings,
            external_ids,
            art,
            seasons,
            credits,
        })
    }

    /// Season `number` of a series, on a connection the caller holds.
    pub async fn season_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        series_id: &str,
        number: i64,
    ) -> ReadResult<SeasonDetail> {
        let series = self.visible_series(db, user, series_id).await?;
        let season = match self.store.find_season_on(db, series_id, number).await {
            Ok(season) => season,
            Err(Error::NotFound) => return Err(not_found("season", &number.to_string())),
            Err(e) => return Err(e.into()),
        };
        let counts = self.store.season_episode_counts_on(db, series_id).await?;
        let credits = self.credits_on(db, OWNER_SEASON, &season.id).await?;
        let season = self.season_summary(db, season, &counts).await?;
        Ok(SeasonDetail {
            series,
            season,
            credits,
        })
    }

    /// An episode, on a connection the caller holds.
    pub async fn episode_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        id: &str,
    ) -> ReadResult<EpisodeDetail> {
        let episode = match self.store.get_episode_on(db, id).await {
            Ok(episode) => episode,
            Err(Error::NotFound) => return Err(not_found("episode", id)),
            Err(e) => return Err(e.into()),
        };
        self.see_owner(db, user, OWNER_EPISODE, id, "episode")
            .await?;
        let series = self.store.get_series_on(db, &episode.series_id).await?;
        let season = self.store.get_season_on(db, &episode.season_id).await?;
        let external_ids = self.store.external_ids_on(db, OWNER_EPISODE, id).await?;
        let images = self.store.list_art_on(db, OWNER_EPISODE, id).await?;
        let thumb = first_of(&images, IMAGE_THUMB);
        let still = first_of(&images, IMAGE_STILL).or_else(|| thumb.clone());
        let files = self.store.list_episode_files_on(db, id).await?;
        let files = self.files_on(db, files).await?;
        let credits = self.credits_on(db, OWNER_EPISODE, id).await?;
        Ok(EpisodeDetail {
            episode,
            season,
            series,
            external_ids,
            thumb,
            still,
            files,
            credits,
        })
    }

    /// The seasons and episodes of a series, owned or not, merged from the
    /// stored rows and the provider guide, on a connection the caller holds.
    /// `season` limits the episodes, not the seasons, to one season.
    pub async fn series_episodes_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        series_id: &str,
        season: Option<i64>,
    ) -> ReadResult<SeriesEpisodes> {
        let series = self.visible_series(db, user, series_id).await?;
        let stored = self.store.list_seasons_on(db, series_id).await?;
        let guide = self.store.series_guide_on(db, series_id).await?;
        let now = Timestamp::now().rfc3339();
        let today = &now[..10.min(now.len())];

        let mut numbers: BTreeSet<i64> = stored.iter().map(|s| s.number).collect();
        numbers.extend(guide.iter().map(|s| s.number));
        // Specials (season 0) come after the numbered seasons.
        let mut ordered: Vec<i64> = numbers.iter().copied().filter(|n| *n != 0).collect();
        if numbers.contains(&0) {
            ordered.push(0);
        }

        let mut seasons = Vec::with_capacity(ordered.len());
        let mut episodes = Vec::new();
        for number in ordered {
            let owned = stored.iter().find(|s| s.number == number);
            let listed = guide.iter().find(|s| s.number == number);
            let mut rows: BTreeMap<i64, Episode> = BTreeMap::new();
            let mut files_by_episode: HashMap<String, Vec<FileDetail>> = HashMap::new();
            if let Some(season) = owned {
                for episode in self.store.list_episodes_on(db, &season.id).await? {
                    rows.insert(episode.number, episode);
                }
                let files = self
                    .store
                    .list_season_episode_files_on(db, &season.id)
                    .await?;
                let tracks = self.store.list_season_tracks_on(db, &season.id).await?;
                let mut tracks_by_file: HashMap<String, Vec<Track>> = HashMap::new();
                for track in tracks {
                    tracks_by_file
                        .entry(track.video_file_id.clone())
                        .or_default()
                        .push(track);
                }
                for file in files {
                    let tracks = tracks_by_file.get(&file.id).cloned().unwrap_or_default();
                    files_by_episode
                        .entry(file.owner_id.clone())
                        .or_default()
                        .push(FileDetail { file, tracks });
                }
            }
            let mut episode_numbers: BTreeSet<i64> = rows.keys().copied().collect();
            if let Some(listed) = listed {
                episode_numbers.extend(listed.episodes.iter().map(|e| e.number));
            }
            let wanted = season.is_none_or(|n| n == number);
            let mut available = 0;
            for episode_number in &episode_numbers {
                let planned =
                    listed.and_then(|l| l.episodes.iter().find(|e| e.number == *episode_number));
                let row = rows.remove(episode_number);
                if row.as_ref().is_some_and(|episode| episode.has_file) {
                    available += 1;
                }
                if !wanted {
                    continue;
                }
                let entry = match row {
                    Some(episode) => {
                        let files = files_by_episode.remove(&episode.id).unwrap_or_default();
                        self.owned_episode(db, episode, number, planned, files, today)
                            .await?
                    }
                    None => {
                        guide_episode(series_id, owned, number, *episode_number, planned, today)
                    }
                };
                episodes.push(entry);
            }
            let title = match (owned, listed) {
                (_, Some(l)) if !l.title.is_empty() => l.title.clone(),
                (Some(s), _) if !s.title.is_empty() => s.title.clone(),
                _ => format!("Season {number}"),
            };
            let poster = match owned {
                Some(season) => {
                    let images = self.store.list_art_on(db, OWNER_SEASON, &season.id).await?;
                    first_of(&images, IMAGE_POSTER)
                }
                None => None,
            };
            seasons.push(SeasonEntry {
                id: owned.map(|s| s.id.clone()),
                number,
                title,
                overview: listed
                    .map(|l| l.overview.clone())
                    .filter(|o| !o.is_empty())
                    .or_else(|| owned.map(|s| s.overview.clone()))
                    .unwrap_or_default(),
                air_date: listed
                    .map(|l| l.air_date.clone())
                    .filter(|d| !d.is_empty())
                    .or_else(|| owned.map(|s| s.air_date.clone()))
                    .unwrap_or_default(),
                poster,
                episode_count: episode_numbers.len() as i64,
                available_count: available,
            });
        }
        Ok(SeriesEpisodes {
            series,
            seasons,
            episodes,
        })
    }

    /// A stored episode of the guide merge.
    async fn owned_episode(
        &self,
        db: &mut DbRef<'_>,
        mut episode: Episode,
        season_number: i64,
        planned: Option<&GuideEpisode>,
        files: Vec<FileDetail>,
        today: &str,
    ) -> ReadResult<EpisodeEntry> {
        // A file the metadata provider could not match carries only the name
        // its file gave it; the guide knows better.
        if let Some(planned) = planned.filter(|_| episode.match_status == MATCH_UNMATCHED) {
            if !planned.title.is_empty() {
                episode.title = planned.title.clone();
            }
            if episode.overview.is_empty() {
                episode.overview = planned.overview.clone();
            }
            if episode.air_date.is_empty() {
                episode.air_date = planned.air_date.clone();
            }
            if episode.runtime_s == 0 {
                episode.runtime_s = planned.runtime_s;
            }
        }
        let images = self
            .store
            .list_art_on(db, OWNER_EPISODE, &episode.id)
            .await?;
        // The guide's stills stand in for ones the episode lacks.
        let thumb = first_of(&images, IMAGE_THUMB)
            .map(EpisodeArt::Own)
            .or_else(|| {
                planned
                    .is_some_and(|p| p.has_thumb)
                    .then_some(EpisodeArt::Guide(IMAGE_THUMB))
            });
        let still = first_of(&images, IMAGE_STILL)
            .map(EpisodeArt::Own)
            .or_else(|| {
                planned
                    .is_some_and(|p| p.has_still)
                    .then_some(EpisodeArt::Guide(IMAGE_STILL))
            })
            .or_else(|| thumb.clone());
        let playable = files.iter().any(FileDetail::playable);
        let unaired = episode.air_date.is_empty() || episode.air_date.as_str() > today;
        Ok(EpisodeEntry {
            availability: Availability::of(episode.has_file, unaired),
            added_at: episode.has_file.then_some(episode.added_at),
            id: Some(episode.id),
            season_id: Some(episode.season_id),
            series_id: episode.series_id,
            season_number,
            number: episode.number,
            absolute_number: episode.absolute_number,
            title: episode.title,
            overview: episode.overview,
            air_date: episode.air_date,
            runtime_s: episode.runtime_s,
            match_status: Some(episode.match_status),
            thumb,
            still,
            playable,
            files,
        })
    }

    async fn season_summary(
        &self,
        db: &mut DbRef<'_>,
        season: Season,
        counts: &HashMap<String, (i64, i64)>,
    ) -> ReadResult<SeasonSummary> {
        let images = self.store.list_art_on(db, OWNER_SEASON, &season.id).await?;
        let (episode_count, available_count) = counts.get(&season.id).copied().unwrap_or((0, 0));
        Ok(SeasonSummary {
            poster: first_of(&images, IMAGE_POSTER),
            season,
            episode_count,
            available_count,
        })
    }

    /// The series, when it exists and the caller may see its library.
    async fn visible_series(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        id: &str,
    ) -> ReadResult<Series> {
        let series = match self.store.get_series_on(db, id).await {
            Ok(series) => series,
            Err(Error::NotFound) => return Err(not_found("series", id)),
            Err(e) => return Err(e.into()),
        };
        self.see_library(db, user, &series.library_id, "series", id)
            .await?;
        Ok(series)
    }

    /// Not found unless the caller may see `library_id`.
    async fn see_library(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        library_id: &str,
        resource: &'static str,
        id: &str,
    ) -> ReadResult<()> {
        let ok = identity::can_see_on(Some(db), user, self.access.as_deref(), library_id)
            .await
            .map_err(ReadError::Access)?;
        if !ok {
            return Err(not_found(resource, id));
        }
        Ok(())
    }

    /// Not found unless the caller may see the library of the row.
    async fn see_owner(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&User>,
        owner_kind: &str,
        owner_id: &str,
        resource: &'static str,
    ) -> ReadResult<()> {
        if self.access.is_none() {
            return Ok(());
        }
        let library_id = match self
            .store
            .owner_library_id_on(db, owner_kind, owner_id)
            .await
        {
            Ok(id) => id,
            Err(Error::NotFound) => return Err(not_found(resource, owner_id)),
            Err(e) => return Err(e.into()),
        };
        self.see_library(db, user, &library_id, resource, owner_id)
            .await
    }

    async fn art_on(&self, db: &mut DbRef<'_>, owner_kind: &str, id: &str) -> ReadResult<Art> {
        let images = self.store.list_art_on(db, owner_kind, id).await?;
        Ok(Art {
            poster: first_of(&images, IMAGE_POSTER),
            backdrop: first_of(&images, IMAGE_BACKDROP),
            logo: first_of(&images, IMAGE_LOGO),
        })
    }

    async fn files_on(
        &self,
        db: &mut DbRef<'_>,
        files: Vec<VideoFile>,
    ) -> ReadResult<Vec<FileDetail>> {
        let mut out = Vec::with_capacity(files.len());
        for file in files {
            let tracks = self.store.list_tracks_on(db, &file.id).await?;
            out.push(FileDetail { file, tracks });
        }
        Ok(out)
    }

    async fn credits_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        id: &str,
    ) -> ReadResult<Credits> {
        let mut credits = Credits::default();
        for (kind, list) in [("cast", &mut credits.cast), ("crew", &mut credits.crew)] {
            *list = self
                .store
                .list_credits_on(db, owner_kind, id, kind, MAX_CREDITS as i64)
                .await?;
        }
        Ok(credits)
    }
}

/// The title kind a library lists.
fn library_title_kind(library: &Library) -> ReadResult<&'static str> {
    match library.kind.as_str() {
        KIND_MOVIES => Ok(TITLE_MOVIE),
        KIND_SHOWS => Ok(TITLE_SERIES),
        other => Err(Error::Message(format!(
            "library {:?} has unknown kind {other:?}",
            library.id
        ))
        .into()),
    }
}

/// An episode only the guide lists.
fn guide_episode(
    series_id: &str,
    owned: Option<&Season>,
    season_number: i64,
    number: i64,
    planned: Option<&GuideEpisode>,
    today: &str,
) -> EpisodeEntry {
    let planned = planned.cloned().unwrap_or_default();
    let thumb = planned.has_thumb.then_some(EpisodeArt::Guide(IMAGE_THUMB));
    let still = if planned.has_still {
        Some(EpisodeArt::Guide(IMAGE_STILL))
    } else {
        thumb.clone()
    };
    let unaired = planned.air_date.is_empty() || planned.air_date.as_str() > today;
    EpisodeEntry {
        id: None,
        season_id: owned.map(|s| s.id.clone()),
        series_id: series_id.to_string(),
        season_number,
        number,
        absolute_number: planned.absolute_number,
        title: planned.title,
        overview: planned.overview,
        air_date: planned.air_date,
        runtime_s: planned.runtime_s,
        availability: Availability::of(false, unaired),
        match_status: None,
        thumb,
        still,
        playable: false,
        files: Vec::new(),
        added_at: None,
    }
}

/// The first image of `kind`, in the store's order (the one the image routes
/// serve).
fn first_of(images: &[Image], kind: &str) -> Option<ImageRef> {
    images.iter().find(|i| i.kind == kind).map(|i| ImageRef {
        id: i.id.clone(),
        kind: i.kind.clone(),
    })
}

pub(crate) fn decode_ratings(raw: &str) -> Result<Vec<Rating>> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let values: Vec<serde_json::Value> =
        serde_json::from_str(raw).map_err(|e| Error::Message(format!("decode ratings: {e}")))?;
    Ok(values
        .iter()
        .map(|value| Rating {
            source: value
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            value: value.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0),
            votes: value.get("votes").and_then(|v| v.as_i64()).unwrap_or(0),
        })
        .collect())
}
