//! Browsing the libraries: the views, item lists and details, Latest,
//! Continue Watching, Next Up, and the seasons and episodes of a series.
//!
//! The catalog reads apply the library grants and the progress service the
//! watch state; this module only reads Jellyfin's query and writes its
//! items. A list without `Limit` holds every row, `Limit=0` only the count.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::Json;
use http::Method;
use moss_catalog::reads::{
    Availability, EpisodeArt, EpisodeDetail, MovieDetail, ReadError, SeasonDetail, SeriesDetail,
    TitleRequest, TitleStart,
};
use moss_catalog::{
    EpisodeQuery, EpisodeRow, EpisodeSort, Image, Library, TitleFilter, TitleListing, TitleSort,
    IMAGE_BACKDROP, IMAGE_LOGO, IMAGE_POSTER, KIND_SHOWS, OWNER_EPISODE, OWNER_MOVIE, OWNER_SERIES,
    TITLE_MOVIE, TITLE_SERIES,
};
use moss_platform::identity;
use moss_playback::progress::{self, Entry, EpisodeCounts, EpisodeGroup};

use crate::auth::Caller;
use crate::context::{Context, Media};
use crate::error::Error;
use crate::ids;
use crate::item::{
    self, BaseItem, EpisodeView, Parent, QueryResult, SeasonView, Shape, Tags, UserData,
};
use crate::query::{Fields, Query};
use crate::routes::Routes;

/// The most items Continue Watching and Next Up read when no `Limit` is
/// given.
const MAX_ROW: usize = 100;
/// The items Latest gives when no `Limit` is given, as Jellyfin.
const LATEST_DEFAULT: i64 = 20;

/// The routes of this area.
pub(crate) fn routes(routes: Routes) -> Routes {
    routes
        .route(&[Method::GET], "/UserViews", views)
        .route(&[Method::GET], "/Users/{id}/Views", user_views)
        .route(&[Method::GET], "/Library/VirtualFolders", virtual_folders)
        .route(&[Method::GET], "/Items", items)
        .route(&[Method::GET], "/Users/{id}/Items", user_items)
        .route(&[Method::GET], "/Items/{id}", item)
        .route(&[Method::GET], "/Users/{id}/Items/{item}", user_item)
        .route(&[Method::GET], "/Items/Latest", latest)
        .route(&[Method::GET], "/Users/{id}/Items/Latest", user_latest)
        .route(&[Method::GET], "/UserItems/Resume", resume)
        .route(&[Method::GET], "/Users/{id}/Items/Resume", user_resume)
        .route(&[Method::GET], "/Shows/NextUp", next_up)
        .route(&[Method::GET], "/Shows/{id}/Seasons", seasons)
        .route(&[Method::GET], "/Shows/{id}/Episodes", episodes)
        .route(&[Method::GET], "/Items/{id}/Ancestors", ancestors)
}

// --- shared --------------------------------------------------------------

impl From<ReadError> for Error {
    fn from(e: ReadError) -> Error {
        match e {
            ReadError::NotFound { .. } => Error::NotFound,
            ReadError::BadCursor => Error::BadRequest("The list position is not valid.".into()),
            other => Error::Internal(other.to_string()),
        }
    }
}

impl From<progress::ServiceError> for Error {
    fn from(e: progress::ServiceError) -> Error {
        match e {
            progress::ServiceError::ItemNotFound(_) => Error::NotFound,
            other => Error::Internal(other.to_string()),
        }
    }
}

impl From<progress::Error> for Error {
    fn from(e: progress::Error) -> Error {
        Error::Internal(e.to_string())
    }
}

/// The caller as moss's services know a user.
pub(crate) fn identity(caller: &Caller) -> identity::User {
    identity::User {
        id: caller.user.id.clone(),
        username: caller.user.username.clone(),
        display_name: caller.user.display_name.clone(),
        is_admin: caller.user.is_admin,
    }
}

/// Not found unless the user id in a `/Users/{user}/…` path is the caller.
pub(crate) fn same_user(caller: &Caller, user: &str) -> Result<(), Error> {
    if crate::dto::same_id(user, &caller.user.id) {
        Ok(())
    } else {
        Err(Error::NotFound)
    }
}

/// What an item id names.
pub(crate) enum Found {
    Library(Library),
    Movie(Box<MovieDetail>),
    Series(Box<SeriesDetail>),
    Season(Box<SeasonDetail>),
    Episode(Box<EpisodeDetail>),
}

/// Whether `result` is a read of something that does not exist (or the
/// caller may not see), so the next kind of item is tried.
fn missing<T>(result: &Result<T, ReadError>) -> bool {
    matches!(result, Err(ReadError::NotFound { .. }))
}

/// The item `id` names, in either id form: a library, then a movie,
/// series, season or episode, then a media source (a file id), which names
/// the movie or episode of the file.
pub(crate) async fn find(media: &Media, user: &identity::User, id: &str) -> Result<Found, Error> {
    let id = ids::catalog(id);
    if let Some(library) = media
        .reads
        .libraries(Some(user))
        .await?
        .into_iter()
        .find(|l| l.id == id)
    {
        return Ok(Found::Library(library));
    }
    if let Some(found) = find_title(media, user, &id).await? {
        return Ok(found);
    }
    let season = media.reads.season_by_id(Some(user), &id).await;
    if !missing(&season) {
        return Ok(Found::Season(Box::new(season?)));
    }
    let owner = media.reads.file_owner(Some(user), &id).await;
    if !missing(&owner) {
        let (kind, owner) = owner?;
        let found = if kind == OWNER_EPISODE {
            Found::Episode(Box::new(media.reads.episode(Some(user), &owner).await?))
        } else {
            Found::Movie(Box::new(media.reads.movie(Some(user), &owner).await?))
        };
        return Ok(found);
    }
    Err(Error::NotFound)
}

/// The movie, series or episode `id`, when it is one.
async fn find_title(
    media: &Media,
    user: &identity::User,
    id: &str,
) -> Result<Option<Found>, Error> {
    let movie = media.reads.movie(Some(user), id).await;
    if !missing(&movie) {
        return Ok(Some(Found::Movie(Box::new(movie?))));
    }
    let series = media.reads.series(Some(user), id).await;
    if !missing(&series) {
        return Ok(Some(Found::Series(Box::new(series?))));
    }
    let episode = media.reads.episode(Some(user), id).await;
    if !missing(&episode) {
        return Ok(Some(Found::Episode(Box::new(episode?))));
    }
    Ok(None)
}

/// The tags of the first poster, backdrop and logo of `images`.
pub(crate) fn tags_of(images: &[Image]) -> Tags {
    let first = |kind: &str| images.iter().find(|i| i.kind == kind).map(|i| i.id.clone());
    Tags {
        primary: first(IMAGE_POSTER),
        backdrop: first(IMAGE_BACKDROP),
        logo: first(IMAGE_LOGO),
    }
}

/// What series `id` titled `name` gives its seasons and episodes.
async fn parent(
    media: &Media,
    user: &identity::User,
    id: &str,
    name: &str,
) -> Result<Parent, Error> {
    let art = media.reads.art(Some(user), OWNER_SERIES, id).await?;
    Ok(Parent {
        id: id.to_string(),
        name: name.to_string(),
        tags: tags_of(&art),
    })
}

/// The stored progress of `user` on items of `kind`, by item.
async fn entries(
    media: &Media,
    user: &identity::User,
    kind: &str,
    ids: Vec<String>,
) -> Result<HashMap<String, Entry>, Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(media
        .progress
        .store()
        .list_for_owners(&user.id, kind, &ids)
        .await?
        .into_iter()
        .map(|e| (e.owner_id.clone(), e))
        .collect())
}

/// The episode counts of `user` for series or seasons.
async fn counts(
    media: &Media,
    user: &identity::User,
    group: EpisodeGroup,
    ids: Vec<String>,
) -> Result<HashMap<String, EpisodeCounts>, Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(media
        .progress
        .store()
        .episode_counts(&user.id, group, &ids)
        .await?)
}

/// The user data of one item, by what it is.
pub(crate) async fn user_data(
    media: &Media,
    user: &identity::User,
    found: &Found,
) -> Result<UserData, Error> {
    let entry = |kind: &'static str, id: String| async move {
        let found = entries(media, user, kind, vec![id.clone()]).await?;
        Ok::<_, Error>(UserData::of_entry(&id, found.get(&id)))
    };
    let counted = |group, id: String| async move {
        let found = counts(media, user, group, vec![id.clone()]).await?;
        Ok::<_, Error>(UserData::of_counts(&id, found.get(&id)))
    };
    match found {
        Found::Library(library) => Ok(UserData::none(&library.id)),
        Found::Movie(d) => entry(OWNER_MOVIE, d.movie.id.clone()).await,
        Found::Episode(d) => entry(OWNER_EPISODE, d.episode.id.clone()).await,
        Found::Series(d) => counted(EpisodeGroup::Series, d.series.id.clone()).await,
        Found::Season(d) => counted(EpisodeGroup::Season, d.season.season.id.clone()).await,
    }
}

/// The whole item of `found`, with the fields `shape` asks for.
pub(crate) async fn item_of(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    found: &Found,
) -> Result<BaseItem, Error> {
    let data = user_data(media, user, found).await?;
    Ok(match found {
        Found::Library(library) => item::library(shape, library),
        Found::Movie(d) => {
            let mut out = item::movie(shape, &d.movie, &Tags::of(&d.art), data);
            item::files(shape, &mut out, &d.files);
            item::provider_ids(shape, &mut out, &d.external_ids);
            item::people(shape, &mut out, &d.credits);
            out
        }
        Found::Series(d) => {
            let counted =
                counts(media, user, EpisodeGroup::Series, vec![d.series.id.clone()]).await?;
            let mut out = item::series(
                shape,
                &d.series,
                &Tags::of(&d.art),
                counted.get(&d.series.id),
            );
            item::provider_ids(shape, &mut out, &d.external_ids);
            item::people(shape, &mut out, &d.credits);
            out
        }
        Found::Season(d) => {
            let parent = parent(media, user, &d.series.id, &d.series.title).await?;
            let counted = counts(
                media,
                user,
                EpisodeGroup::Season,
                vec![d.season.season.id.clone()],
            )
            .await?;
            let season = &d.season.season;
            let mut out = item::season(
                shape,
                &parent,
                &SeasonView {
                    id: &season.id,
                    number: season.number,
                    title: &season.title,
                    overview: &season.overview,
                    air_date: &season.air_date,
                    poster: d.season.poster.as_ref().map(|p| p.id.clone()),
                },
                counted.get(&season.id),
            );
            item::people(shape, &mut out, &d.credits);
            out
        }
        Found::Episode(d) => {
            let parent = parent(media, user, &d.series.id, &d.series.title).await?;
            let episode = &d.episode;
            let mut out = item::episode(
                shape,
                &parent,
                &EpisodeView {
                    id: &episode.id,
                    season_id: &d.season.id,
                    season_number: d.season.number,
                    season_name: season_title(&d.season.title, d.season.number),
                    number: episode.number,
                    title: &episode.title,
                    overview: &episode.overview,
                    air_date: &episode.air_date,
                    runtime_s: episode.runtime_s,
                    added_at: episode.has_file.then_some(episode.added_at),
                    still: d.still.as_ref().map(|s| s.id.clone()),
                    files: &d.files,
                },
                data,
            );
            item::provider_ids(shape, &mut out, &d.external_ids);
            item::people(shape, &mut out, &d.credits);
            out
        }
    })
}

fn season_title(title: &str, number: i64) -> String {
    if title.is_empty() {
        item::season_name(number)
    } else {
        title.to_string()
    }
}

/// One page of `items`: from `StartIndex`, at most `Limit`, or every item
/// after the start when `Limit` is absent.
fn page<T>(items: Vec<T>, query: &Query) -> QueryResult<T> {
    let total = items.len() as i64;
    let start = query.int("StartIndex").unwrap_or(0).max(0);
    let limit = query.int("Limit").map(|l| l.max(0));
    let items = items
        .into_iter()
        .skip(start as usize)
        .take(limit.map_or(usize::MAX, |l| l as usize))
        .collect();
    QueryResult {
        items,
        total_record_count: total,
        start_index: start,
    }
}

/// The item types a query asks for, in lower case; empty for any.
fn types(query: &Query) -> Vec<String> {
    query
        .list("IncludeItemTypes")
        .into_iter()
        .map(|t| t.to_ascii_lowercase())
        .collect()
}

/// Whether the query asks only for favorites, which moss does not have.
fn favorites_only(query: &Query) -> bool {
    query.bool("IsFavorite") == Some(true) || query.has("Filters", "IsFavorite")
}

/// The watch state a list keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watch {
    Any,
    Watched,
    Unwatched,
    Resumable,
}

fn played(query: &Query) -> Watch {
    if query.has("Filters", "IsResumable") {
        Watch::Resumable
    } else if query.bool("IsPlayed") == Some(true) || query.has("Filters", "IsPlayed") {
        Watch::Watched
    } else if query.bool("IsPlayed") == Some(false) || query.has("Filters", "IsUnplayed") {
        Watch::Unwatched
    } else {
        Watch::Any
    }
}

fn keeps(played: Watch, data: Option<&UserData>) -> bool {
    let Some(data) = data else {
        return played == Watch::Any;
    };
    match played {
        Watch::Any => true,
        Watch::Watched => data.played,
        Watch::Unwatched => !data.played,
        Watch::Resumable => data.playback_position_ticks > 0,
    }
}

// --- views -----------------------------------------------------------------

async fn view_list(context: &Context, caller: &Caller) -> Result<QueryResult<BaseItem>, Error> {
    let user = identity(caller);
    let fields = Fields::default();
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let libraries = context.media.reads.libraries(Some(&user)).await?;
    let items: Vec<BaseItem> = libraries.iter().map(|l| item::library(&shape, l)).collect();
    Ok(QueryResult {
        total_record_count: items.len() as i64,
        items,
        start_index: 0,
    })
}

/// `GET /UserViews`: the libraries the caller may see.
async fn views(
    State(context): State<Context>,
    caller: Caller,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    Ok(Json(view_list(&context, &caller).await?))
}

/// `GET /Users/{user}/Views`.
async fn user_views(
    State(context): State<Context>,
    caller: Caller,
    Path(user): Path<String>,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    same_user(&caller, &user)?;
    Ok(Json(view_list(&context, &caller).await?))
}

/// Jellyfin's `VirtualFolderInfo`.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct VirtualFolder {
    name: String,
    locations: Vec<String>,
    collection_type: &'static str,
    library_options: serde_json::Value,
    item_id: String,
    refresh_progress: f64,
    refresh_status: &'static str,
}

/// `GET /Library/VirtualFolders`: the libraries with their collection
/// types. The folders on disk stay private.
async fn virtual_folders(
    State(context): State<Context>,
    caller: Caller,
) -> Result<Json<Vec<VirtualFolder>>, Error> {
    let user = identity(&caller);
    let libraries = context.media.reads.libraries(Some(&user)).await?;
    Ok(Json(
        libraries
            .iter()
            .map(|l| VirtualFolder {
                name: l.name.clone(),
                locations: Vec::new(),
                collection_type: item::collection_type(l),
                library_options: serde_json::json!({ "TypeOptions": [], "PathInfos": [] }),
                item_id: l.id.clone(),
                refresh_progress: 0.0,
                refresh_status: "Idle",
            })
            .collect(),
    ))
}

// --- titles ---------------------------------------------------------------

/// How a title list is read.
struct TitleAsk {
    /// `""`, [`TITLE_MOVIE`] or [`TITLE_SERIES`].
    kind: &'static str,
    /// The libraries to read; empty for every visible one.
    libraries: Vec<Library>,
    search: String,
    sort: TitleSort,
    /// The order opposite to the sort's own.
    reverse: bool,
    played: Watch,
}

/// The kind of title the types ask for; `None` when they ask for no movie
/// or series.
fn title_kind(types: &[String]) -> Option<&'static str> {
    if types.is_empty() {
        return Some("");
    }
    let movies = types.iter().any(|t| t == "movie");
    let series = types.iter().any(|t| t == "series");
    match (movies, series) {
        (true, true) => Some(""),
        (true, false) => Some(TITLE_MOVIE),
        (false, true) => Some(TITLE_SERIES),
        (false, false) => None,
    }
}

/// The sort a query asks for, and whether its order is the opposite of the
/// sort's own (titles go up, the others down).
fn sort_of(query: &Query) -> (TitleSort, bool) {
    let sort = query
        .list("SortBy")
        .iter()
        .find_map(|by| match by.to_ascii_lowercase().as_str() {
            "sortname" | "name" => Some(TitleSort::Title),
            "datecreated" => Some(TitleSort::AddedDesc),
            "datelastcontentadded" => Some(TitleSort::EpisodeAddedDesc),
            "premieredate" | "productionyear" => Some(TitleSort::ReleaseDesc),
            "communityrating" | "criticrating" => Some(TitleSort::RatingDesc),
            _ => None,
        })
        .unwrap_or(TitleSort::Title);
    let descending = query
        .list("SortOrder")
        .first()
        .is_some_and(|o| o.eq_ignore_ascii_case("Descending"));
    let natural_descending = sort != TitleSort::Title;
    (sort, descending != natural_descending)
}

/// The rows of a title list and the count of the whole list.
async fn read_titles(
    media: &Media,
    user: &identity::User,
    ask: &TitleAsk,
    query: &Query,
) -> Result<(Vec<TitleListing>, i64, i64, bool), Error> {
    let start = query.int("StartIndex").unwrap_or(0).max(0);
    let limit = query.int("Limit").map(|l| l.max(0));
    // Search needs one library; an order or filter the catalog does not
    // have reads every row and pages here.
    let whole = ask.reverse
        || ask.played != Watch::Any
        || (!ask.search.is_empty() && ask.libraries.len() != 1);
    let request = |library: Option<&Library>| {
        let mut filter = TitleFilter {
            kind: ask.kind.to_string(),
            ..TitleFilter::default()
        };
        if let Some(library) = library {
            filter.library_ids = vec![library.id.clone()];
        }
        TitleRequest {
            filter,
            sort: ask.sort,
            search: ask.search.clone(),
            start: TitleStart::Offset(if whole { 0 } else { start }),
            limit: if whole { None } else { limit },
            total: !whole,
        }
    };
    if !whole {
        let page = media
            .reads
            .titles(Some(user), None, request(ask.libraries.first()))
            .await?;
        return Ok((page.items, page.total.unwrap_or(0), start, false));
    }
    let mut rows = Vec::new();
    if ask.libraries.is_empty() {
        rows = media
            .reads
            .titles(Some(user), None, request(None))
            .await?
            .items;
    } else {
        for library in &ask.libraries {
            let page = media
                .reads
                .titles(Some(user), None, request(Some(library)))
                .await?;
            rows.extend(page.items);
        }
    }
    if ask.reverse {
        rows.reverse();
    }
    let total = rows.len() as i64;
    Ok((rows, total, start, true))
}

/// The items of title rows, with their user data, and each title read
/// whole when the fields ask for more than a row holds.
async fn title_items(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    rows: &[TitleListing],
) -> Result<Vec<BaseItem>, Error> {
    let movie_ids: Vec<String> = rows
        .iter()
        .filter(|r| r.kind == TITLE_MOVIE)
        .map(|r| r.movie.movie.id.clone())
        .collect();
    let series_ids: Vec<String> = rows
        .iter()
        .filter(|r| r.kind == TITLE_SERIES)
        .map(|r| r.series.series.id.clone())
        .collect();
    let progress = entries(media, user, OWNER_MOVIE, movie_ids).await?;
    let counted = counts(media, user, EpisodeGroup::Series, series_ids).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        if row.kind == TITLE_SERIES {
            let listing = &row.series;
            let tags = Tags {
                primary: listing.poster.clone(),
                backdrop: listing.backdrop.clone(),
                logo: None,
            };
            let mut series = item::series(
                shape,
                &listing.series,
                &tags,
                counted.get(&listing.series.id),
            );
            if shape.fields.need_detail() {
                let detail = media.reads.series(Some(user), &listing.series.id).await?;
                item::provider_ids(shape, &mut series, &detail.external_ids);
                item::people(shape, &mut series, &detail.credits);
            }
            out.push(series);
        } else {
            let listing = &row.movie;
            let id = &listing.movie.id;
            let tags = Tags {
                primary: listing.poster.clone(),
                backdrop: listing.backdrop.clone(),
                logo: None,
            };
            let data = UserData::of_entry(id, progress.get(id));
            let mut movie = item::movie(shape, &listing.movie, &tags, data);
            if shape.fields.need_detail() {
                let detail = media.reads.movie(Some(user), id).await?;
                item::files(shape, &mut movie, &detail.files);
                item::provider_ids(shape, &mut movie, &detail.external_ids);
                item::people(shape, &mut movie, &detail.credits);
            }
            out.push(movie);
        }
    }
    Ok(out)
}

/// A title list, paged.
async fn title_list(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    ask: TitleAsk,
    query: &Query,
) -> Result<QueryResult<BaseItem>, Error> {
    let (rows, total, start, whole) = read_titles(media, user, &ask, query).await?;
    if !whole {
        return Ok(QueryResult {
            items: title_items(media, user, shape, &rows).await?,
            total_record_count: total,
            start_index: start,
        });
    }
    let items = title_items(media, user, shape, &rows).await?;
    let kept: Vec<BaseItem> = items
        .into_iter()
        .filter(|i| keeps(ask.played, i.user_data.as_ref()))
        .collect();
    Ok(page(kept, query))
}

// --- seasons and episodes ---------------------------------------------------

/// The seasons of a series with an episode that has a file.
async fn season_items(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    detail: &SeriesDetail,
) -> Result<Vec<BaseItem>, Error> {
    let parent = Parent {
        id: detail.series.id.clone(),
        name: detail.series.title.clone(),
        tags: Tags::of(&detail.art),
    };
    let seasons: Vec<_> = detail
        .seasons
        .iter()
        .filter(|s| s.available_count > 0)
        .collect();
    let counted = counts(
        media,
        user,
        EpisodeGroup::Season,
        seasons.iter().map(|s| s.season.id.clone()).collect(),
    )
    .await?;
    let mut ordered: Vec<_> = seasons.iter().filter(|s| s.season.number != 0).collect();
    ordered.extend(seasons.iter().filter(|s| s.season.number == 0));
    Ok(ordered
        .into_iter()
        .map(|s| {
            item::season(
                shape,
                &parent,
                &SeasonView {
                    id: &s.season.id,
                    number: s.season.number,
                    title: &s.season.title,
                    overview: &s.season.overview,
                    air_date: &s.season.air_date,
                    poster: s.poster.as_ref().map(|p| p.id.clone()),
                },
                counted.get(&s.season.id),
            )
        })
        .collect())
}

/// The episodes with a file of a series, or of one season number.
async fn episode_items(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    series_id: &str,
    season: Option<i64>,
) -> Result<Vec<BaseItem>, Error> {
    let listed = media
        .reads
        .series_episodes(Some(user), series_id, season)
        .await?;
    let parent = parent(media, user, &listed.series.id, &listed.series.title).await?;
    let names: HashMap<i64, String> = listed
        .seasons
        .iter()
        .map(|s| (s.number, season_title(&s.title, s.number)))
        .collect();
    let episodes: Vec<_> = listed
        .episodes
        .iter()
        .filter(|e| e.availability == Availability::Available && e.id.is_some())
        .collect();
    let progress = entries(
        media,
        user,
        OWNER_EPISODE,
        episodes.iter().filter_map(|e| e.id.clone()).collect(),
    )
    .await?;
    Ok(episodes
        .into_iter()
        .filter_map(|e| {
            let id = e.id.as_deref()?;
            let still = match e.still.as_ref().or(e.thumb.as_ref()) {
                Some(EpisodeArt::Own(image)) => Some(image.id.clone()),
                _ => None,
            };
            Some(item::episode(
                shape,
                &parent,
                &EpisodeView {
                    id,
                    season_id: e.season_id.as_deref().unwrap_or_default(),
                    season_number: e.season_number,
                    season_name: names
                        .get(&e.season_number)
                        .cloned()
                        .unwrap_or_else(|| item::season_name(e.season_number)),
                    number: e.number,
                    title: &e.title,
                    overview: &e.overview,
                    air_date: &e.air_date,
                    runtime_s: e.runtime_s,
                    added_at: e.added_at,
                    still,
                    files: &e.files,
                },
                UserData::of_entry(id, progress.get(id)),
            ))
        })
        .collect())
}

/// Whether the types ask for episodes and for no title. A list of titles and
/// episodes together has the titles only.
fn episodes_only(types: &[String]) -> bool {
    types.iter().any(|t| t == "episode") && title_kind(types).is_none()
}

/// The items of rows of any series, in the order of the rows. Each series is
/// read once.
async fn row_items(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    rows: &[EpisodeRow],
) -> Result<Vec<BaseItem>, Error> {
    let places: HashMap<&str, usize> = rows
        .iter()
        .enumerate()
        .map(|(at, row)| (row.id.as_str(), at))
        .collect();
    let mut items: Vec<(usize, BaseItem)> = Vec::with_capacity(rows.len());
    let mut read = HashSet::new();
    for row in rows {
        if !read.insert(row.series_id.as_str()) {
            continue;
        }
        let episodes = episode_items(media, user, shape, &row.series_id, None).await?;
        items.extend(
            episodes
                .into_iter()
                .filter_map(|item| Some((*places.get(item.id.as_str())?, item))),
        );
    }
    items.sort_by_key(|(at, _)| *at);
    Ok(items.into_iter().map(|(_, item)| item).collect())
}

/// The episodes of every series, or of those in one library.
async fn episode_list(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    library: Option<&Library>,
    search: String,
    query: &Query,
) -> Result<QueryResult<BaseItem>, Error> {
    let (sort, reverse) = sort_of(query);
    let watch = played(query);
    let whole = watch != Watch::Any;
    let start = query.int("StartIndex").unwrap_or(0).max(0);
    let (sort, descending) = match sort {
        TitleSort::AddedDesc | TitleSort::EpisodeAddedDesc => (EpisodeSort::Added, !reverse),
        TitleSort::ReleaseDesc | TitleSort::EpisodeAiredDesc => (EpisodeSort::Aired, !reverse),
        TitleSort::Title => (EpisodeSort::Series, reverse),
        // An episode has no rating.
        TitleSort::RatingDesc => (EpisodeSort::Series, false),
    };
    let ask = EpisodeQuery {
        library_ids: library.iter().map(|l| l.id.clone()).collect(),
        search,
        sort,
        descending,
        offset: if whole { 0 } else { start },
        limit: query.int("Limit").filter(|_| !whole),
    };
    let (rows, total) = media.reads.episodes(Some(user), &ask).await?;
    let items = row_items(media, user, shape, &rows).await?;
    if whole {
        return Ok(page(filter_played(items, watch), query));
    }
    Ok(QueryResult {
        items,
        total_record_count: total,
        start_index: start,
    })
}

// --- items ----------------------------------------------------------------

/// The items of `GET /Items`.
async fn item_list(
    context: &Context,
    caller: &Caller,
    query: &Query,
) -> Result<QueryResult<BaseItem>, Error> {
    let media = &context.media;
    let user = identity(caller);
    let fields = Fields::of(query);
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    if favorites_only(query) {
        return Ok(QueryResult::empty());
    }
    let types = types(query);
    let wants = |t: &str| types.is_empty() || types.iter().any(|x| x == t);

    // Items by id.
    let wanted = query.list("Ids");
    if !wanted.is_empty() {
        let mut items = Vec::new();
        for id in wanted {
            match find(media, &user, &id).await {
                Ok(found) => items.push(item_of(media, &user, &shape, &found).await?),
                Err(Error::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        return Ok(page(items, query));
    }

    let search = query
        .get("SearchTerm")
        .or_else(|| query.get("NameStartsWith"))
        .unwrap_or_default()
        .to_string();
    let (sort, reverse) = sort_of(query);
    let recursive = query.bool("Recursive") == Some(true);
    let Some(parent_id) = query.get("ParentId") else {
        if !recursive && search.is_empty() && types.is_empty() {
            return view_list(context, caller)
                .await
                .map(|v| page(v.items, query));
        }
        if episodes_only(&types) {
            return episode_list(media, &user, &shape, None, search, query).await;
        }
        let Some(kind) = title_kind(&types) else {
            return Ok(QueryResult::empty());
        };
        let libraries = if search.is_empty() {
            Vec::new()
        } else {
            media.reads.libraries(Some(&user)).await?
        };
        let ask = TitleAsk {
            kind,
            libraries,
            search,
            sort,
            reverse,
            played: played(query),
        };
        return title_list(media, &user, &shape, ask, query).await;
    };

    match find(media, &user, parent_id).await? {
        Found::Library(library) => {
            let own = if library.kind == KIND_SHOWS {
                TITLE_SERIES
            } else {
                TITLE_MOVIE
            };
            if episodes_only(&types) {
                return episode_list(media, &user, &shape, Some(&library), search, query).await;
            }
            let Some(kind) = title_kind(&types) else {
                return Ok(QueryResult::empty());
            };
            if !kind.is_empty() && kind != own {
                return Ok(QueryResult::empty());
            }
            let ask = TitleAsk {
                kind: own,
                libraries: vec![library],
                search,
                sort,
                reverse,
                played: played(query),
            };
            title_list(media, &user, &shape, ask, query).await
        }
        Found::Series(detail) => {
            let items = if types.iter().any(|t| t == "episode") && !wants("season") {
                episode_items(media, &user, &shape, &detail.series.id, None).await?
            } else if wants("season") {
                season_items(media, &user, &shape, &detail).await?
            } else {
                Vec::new()
            };
            Ok(page(filter_played(items, played(query)), query))
        }
        Found::Season(detail) => {
            let items = if wants("episode") {
                episode_items(
                    media,
                    &user,
                    &shape,
                    &detail.series.id,
                    Some(detail.season.season.number),
                )
                .await?
            } else {
                Vec::new()
            };
            Ok(page(filter_played(items, played(query)), query))
        }
        Found::Movie(_) | Found::Episode(_) => Ok(QueryResult::empty()),
    }
}

fn filter_played(items: Vec<BaseItem>, played: Watch) -> Vec<BaseItem> {
    items
        .into_iter()
        .filter(|i| keeps(played, i.user_data.as_ref()))
        .collect()
}

/// `GET /Items`.
async fn items(
    State(context): State<Context>,
    caller: Caller,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    Ok(Json(item_list(&context, &caller, &query).await?))
}

/// `GET /Users/{user}/Items`.
async fn user_items(
    State(context): State<Context>,
    caller: Caller,
    Path(user): Path<String>,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    same_user(&caller, &user)?;
    Ok(Json(item_list(&context, &caller, &query).await?))
}

async fn detail(context: &Context, caller: &Caller, id: &str) -> Result<BaseItem, Error> {
    let user = identity(caller);
    let found = find(&context.media, &user, id).await?;
    let fields = Fields::all();
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    item_of(&context.media, &user, &shape, &found).await
}

/// `GET /Items/{id}`: a library, movie, series, season or episode, whole.
async fn item(
    State(context): State<Context>,
    caller: Caller,
    Path(id): Path<String>,
) -> Result<Json<BaseItem>, Error> {
    Ok(Json(detail(&context, &caller, &id).await?))
}

/// `GET /Users/{user}/Items/{id}`.
async fn user_item(
    State(context): State<Context>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> Result<Json<BaseItem>, Error> {
    same_user(&caller, &user)?;
    Ok(Json(detail(&context, &caller, &id).await?))
}

// --- latest ----------------------------------------------------------------

/// How many of the newest episodes Latest looks at for each item it gives, as
/// Jellyfin.
const LATEST_LOOKS_AT: i64 = 5;

/// The newest episodes. As in Jellyfin, a series with several of them stands
/// there itself, unless the query says `GroupItems=false`.
async fn latest_episodes(
    media: &Media,
    user: &identity::User,
    shape: &Shape<'_>,
    library: Option<&Library>,
    query: &Query,
    (limit, watch): (i64, Watch),
) -> Result<Vec<BaseItem>, Error> {
    let grouped = query.bool("GroupItems") != Some(false);
    let ask = EpisodeQuery {
        library_ids: library.iter().map(|l| l.id.clone()).collect(),
        sort: EpisodeSort::Added,
        descending: true,
        // The watched ones are left out after the read.
        limit: (watch == Watch::Any).then(|| match grouped {
            true => limit.saturating_mul(LATEST_LOOKS_AT),
            false => limit,
        }),
        ..EpisodeQuery::default()
    };
    let (mut rows, _) = media.reads.episodes(Some(user), &ask).await?;
    if watch == Watch::Unwatched {
        let ids = rows.iter().map(|row| row.id.clone()).collect();
        let progress = entries(media, user, OWNER_EPISODE, ids).await?;
        rows.retain(|row| !progress.get(&row.id).is_some_and(|entry| entry.watched));
    }
    let limit = limit as usize;
    if !grouped {
        rows.truncate(limit);
        return row_items(media, user, shape, &rows).await;
    }
    rows.truncate(limit.saturating_mul(LATEST_LOOKS_AT as usize));
    let mut of_series: HashMap<&str, usize> = HashMap::new();
    for row in &rows {
        *of_series.entry(&row.series_id).or_default() += 1;
    }
    let mut seen = HashSet::new();
    let shown: Vec<EpisodeRow> = rows
        .iter()
        .filter(|row| seen.insert(row.series_id.as_str()))
        .take(limit)
        .cloned()
        .collect();
    let mut items = Vec::with_capacity(shown.len());
    for row in &shown {
        if of_series[row.series_id.as_str()] == 1 {
            items.extend(row_items(media, user, shape, std::slice::from_ref(row)).await?);
        } else {
            let detail = media.reads.series(Some(user), &row.series_id).await?;
            let found = Found::Series(Box::new(detail));
            items.push(item_of(media, user, shape, &found).await?);
        }
    }
    Ok(items)
}

/// The newest titles: movies by their first file, series by their newest
/// episode. Without item types, the parent library's kind decides. A list of a
/// shows library has the episodes, unless it asks for the series.
async fn latest_list(
    context: &Context,
    caller: &Caller,
    query: &Query,
) -> Result<Vec<BaseItem>, Error> {
    let media = &context.media;
    let user = identity(caller);
    let fields = Fields::of(query);
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let types = types(query);
    let mut libraries = Vec::new();
    let mut kind = if types.is_empty() {
        ""
    } else {
        let movies = types.iter().any(|t| t == "movie");
        let shows = types
            .iter()
            .any(|t| t == "series" || t == "episode" || t == "season");
        match (movies, shows) {
            (true, true) => "",
            (true, false) => TITLE_MOVIE,
            (false, true) => TITLE_SERIES,
            (false, false) => return Ok(Vec::new()),
        }
    };
    if let Some(parent_id) = query.get("ParentId") {
        let Found::Library(library) = find(media, &user, parent_id).await? else {
            return Ok(Vec::new());
        };
        let own = if library.kind == KIND_SHOWS {
            TITLE_SERIES
        } else {
            TITLE_MOVIE
        };
        if !kind.is_empty() && kind != own {
            return Ok(Vec::new());
        }
        kind = own;
        libraries.push(library);
    }
    let limit = query.int("Limit").unwrap_or(LATEST_DEFAULT).max(0);
    let played = if query.bool("IsPlayed") == Some(false) {
        Watch::Unwatched
    } else {
        Watch::Any
    };
    if kind == TITLE_SERIES && !types.iter().any(|t| t == "series") {
        let library = libraries.first();
        return latest_episodes(media, &user, &shape, library, query, (limit, played)).await;
    }
    let mut filter = TitleFilter {
        kind: kind.to_string(),
        ..TitleFilter::default()
    };
    filter.library_ids = libraries.iter().map(|l| l.id.clone()).collect();
    let page = media
        .reads
        .titles(
            Some(&user),
            None,
            TitleRequest {
                filter,
                sort: TitleSort::EpisodeAddedDesc,
                search: String::new(),
                start: TitleStart::Offset(0),
                limit: Some(limit),
                total: false,
            },
        )
        .await?;
    let items = title_items(media, &user, &shape, &page.items).await?;
    Ok(filter_played(items, played))
}

/// `GET /Items/Latest`: a bare list, as Jellyfin answers it.
async fn latest(
    State(context): State<Context>,
    caller: Caller,
    query: Query,
) -> Result<Json<Vec<BaseItem>>, Error> {
    Ok(Json(latest_list(&context, &caller, &query).await?))
}

/// `GET /Users/{user}/Items/Latest`.
async fn user_latest(
    State(context): State<Context>,
    caller: Caller,
    Path(user): Path<String>,
    query: Query,
) -> Result<Json<Vec<BaseItem>>, Error> {
    same_user(&caller, &user)?;
    Ok(Json(latest_list(&context, &caller, &query).await?))
}

// --- resume and next up ------------------------------------------------------

/// How many rows a paged row reads: the page's end, or [`MAX_ROW`].
fn row_end(query: &Query) -> usize {
    let start = query.int("StartIndex").unwrap_or(0).max(0) as usize;
    match query.int("Limit") {
        Some(limit) => start + limit.max(0) as usize,
        None => MAX_ROW,
    }
}

/// The library a query's `ParentId` names, when it names one.
async fn parent_library(
    media: &Media,
    user: &identity::User,
    query: &Query,
) -> Result<Option<String>, Error> {
    match query.get("ParentId") {
        Some(id) => match find(media, user, id).await? {
            Found::Library(library) => Ok(Some(library.id)),
            _ => Err(Error::NotFound),
        },
        None => Ok(None),
    }
}

async fn resume_list(
    context: &Context,
    caller: &Caller,
    query: &Query,
) -> Result<QueryResult<BaseItem>, Error> {
    let media = &context.media;
    let user = identity(caller);
    let fields = Fields::of(query);
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let types = types(query);
    let wants = |t: &str| types.is_empty() || types.iter().any(|x| x == t);
    let library = parent_library(media, &user, query).await?;
    let row = media.progress.continue_row(&user, row_end(query)).await?;
    let mut items = Vec::new();
    for entry in row {
        if library
            .as_ref()
            .is_some_and(|l| *l != entry.summary.library_id)
        {
            continue;
        }
        let found = if entry.entry.owner_kind == progress::KIND_MOVIE {
            if !wants("movie") {
                continue;
            }
            media
                .reads
                .movie(Some(&user), &entry.entry.owner_id)
                .await
                .map(|d| Found::Movie(Box::new(d)))
        } else {
            if !wants("episode") {
                continue;
            }
            media
                .reads
                .episode(Some(&user), &entry.entry.owner_id)
                .await
                .map(|d| Found::Episode(Box::new(d)))
        };
        match found {
            Ok(found) => items.push(item_of(media, &user, &shape, &found).await?),
            Err(ReadError::NotFound { .. }) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(page(items, query))
}

/// `GET /UserItems/Resume`: Continue Watching.
async fn resume(
    State(context): State<Context>,
    caller: Caller,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    Ok(Json(resume_list(&context, &caller, &query).await?))
}

/// `GET /Users/{user}/Items/Resume`.
async fn user_resume(
    State(context): State<Context>,
    caller: Caller,
    Path(user): Path<String>,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    same_user(&caller, &user)?;
    Ok(Json(resume_list(&context, &caller, &query).await?))
}

/// `GET /Shows/NextUp`: the episode to watch next of each series the caller
/// watches, or of `SeriesId`.
async fn next_up(
    State(context): State<Context>,
    caller: Caller,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    let media = &context.media;
    let user = identity(&caller);
    let fields = Fields::of(&query);
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let library = parent_library(media, &user, &query).await?;
    let series = query.get("SeriesId").map(ids::catalog);
    let episodes = media
        .progress
        .next_up(&user, series.as_deref(), row_end(&query))
        .await?;
    let mut items = Vec::new();
    for id in episodes {
        let detail = match media.reads.episode(Some(&user), &id).await {
            Ok(detail) => detail,
            Err(ReadError::NotFound { .. }) => continue,
            Err(e) => return Err(e.into()),
        };
        if library
            .as_ref()
            .is_some_and(|l| *l != detail.series.library_id)
        {
            continue;
        }
        let found = Found::Episode(Box::new(detail));
        items.push(item_of(media, &user, &shape, &found).await?);
    }
    Ok(Json(page(items, &query)))
}

/// `GET /Shows/{id}/Seasons`.
async fn seasons(
    State(context): State<Context>,
    caller: Caller,
    Path(id): Path<String>,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    let media = &context.media;
    let user = identity(&caller);
    let fields = Fields::of(&query);
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let detail = media.reads.series(Some(&user), &ids::catalog(&id)).await?;
    let items = season_items(media, &user, &shape, &detail).await?;
    Ok(Json(page(filter_played(items, played(&query)), &query)))
}

/// `GET /Shows/{id}/Episodes`: every episode with a file, or those of
/// `SeasonId` or season number `Season`.
async fn episodes(
    State(context): State<Context>,
    caller: Caller,
    Path(id): Path<String>,
    query: Query,
) -> Result<Json<QueryResult<BaseItem>>, Error> {
    let media = &context.media;
    let user = identity(&caller);
    let fields = Fields::of(&query);
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let series_id = ids::catalog(&id);
    let season = match query.get("SeasonId") {
        Some(season_id) => {
            let season = media
                .reads
                .season_by_id(Some(&user), &ids::catalog(season_id))
                .await?;
            if season.series.id != series_id {
                return Err(Error::NotFound);
            }
            Some(season.season.season.number)
        }
        None => query.int("Season"),
    };
    let items = episode_items(media, &user, &shape, &series_id, season).await?;
    Ok(Json(page(filter_played(items, played(&query)), &query)))
}

/// `GET /Items/{id}/Ancestors`: the season, series and library above an
/// item, nearest first.
async fn ancestors(
    State(context): State<Context>,
    caller: Caller,
    Path(id): Path<String>,
) -> Result<Json<Vec<BaseItem>>, Error> {
    let media = &context.media;
    let user = identity(&caller);
    let fields = Fields::default();
    let shape = Shape {
        server_id: &context.server.id,
        fields: &fields,
        token: &caller.client.token,
    };
    let found = find(media, &user, &id).await?;
    let mut chain: Vec<String> = Vec::new();
    match &found {
        Found::Library(_) => {}
        Found::Movie(d) => chain.push(d.movie.library_id.clone()),
        Found::Series(d) => chain.push(d.series.library_id.clone()),
        Found::Season(d) => {
            chain.push(d.series.id.clone());
            chain.push(d.series.library_id.clone());
        }
        Found::Episode(d) => {
            chain.push(d.season.id.clone());
            chain.push(d.series.id.clone());
            chain.push(d.series.library_id.clone());
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in chain {
        if !seen.insert(id.clone()) {
            continue;
        }
        let found = find(media, &user, &id).await?;
        out.push(item_of(media, &user, &shape, &found).await?);
    }
    Ok(Json(out))
}
