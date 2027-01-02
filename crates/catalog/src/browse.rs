//! The read-only browse endpoints: title lists, rows, shortcuts, movie, series
//! and episode detail, and movie artwork. Port of `internal/catalog/browse`.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::{header, HeaderValue, Method, StatusCode};
use serde::{Deserialize, Serialize};

use super::badges::{TitleBadges, UserState};
use super::reads::{
    EpisodeArt, EpisodeEntry, FileDetail, ImageRef, Rating, ReadError, ReadResult, Reads,
    SeasonSummary, TitleRequest, TitleSet, TitleStart, MAX_CREDITS,
};
use super::*;

type R<T> = std::result::Result<T, Failure>;
use moss_platform::api::{self, Failure, Level, Query};
use moss_platform::db::DbRef;
use moss_platform::identity::{self, CurrentUser};
use moss_platform::timestamp::Timestamp;

/// How long a request waits for the download of a full-size still before it
/// gets the small one.
const STILL_WAIT: std::time::Duration = std::time::Duration::from_secs(4);

const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 200;
const MAX_QUERY_LEN: usize = 200;
const MAX_LIBRARY_FILTER: usize = 50;
const MAX_SHORTCUTS: usize = 50;
const MAX_SHORTCUT_NAME: usize = 100;
const MAX_POSITION: i64 = 10_000;
const TITLE_CACHE_CONTROL: &str = "private, no-cache";
const IMAGE_CACHE_CONTROL: &str = "private, max-age=3600";

/// Serves the browse endpoints over one store.
pub struct Handler {
    store: Arc<Store>,
    reads: Reads,
    data_dir: String,
    access: Option<Arc<dyn identity::Access>>,
    still_fetcher: Option<Arc<dyn StillFetcher>>,
}

impl Handler {
    /// A handler over `store`, reading artwork from `data_dir`.
    pub fn new(store: Arc<Store>, data_dir: &str) -> Handler {
        Handler {
            reads: Reads::new(Arc::clone(&store), None),
            store,
            data_dir: data_dir.to_string(),
            access: None,
            still_fetcher: None,
        }
    }

    /// Registers the browse, shortcut and image routes.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        type H = State<Arc<Handler>>;
        let mut routes = api::routes(mux, Arc::clone(self));
        routes
            .add("GET /api/v1/titles", Level::User, list_all_titles)
            .add("GET /api/v1/rows", Level::User, list_rows_json)
            .add("GET /api/v1/rows/{id}", Level::User, get_row)
            .add(
                "GET /api/v1/libraries/{id}/titles",
                Level::User,
                list_titles,
            )
            .add("GET /api/v1/items/{id}", Level::User, get_item)
            .add(
                "GET /api/v1/libraries/{id}/genres",
                Level::User,
                list_library_genres,
            )
            .add(
                "GET /api/v1/libraries/{id}/years",
                Level::User,
                list_library_years,
            )
            .add("GET /api/v1/movies/{id}", Level::User, get_movie)
            .add("GET /api/v1/series/{id}", Level::User, get_series)
            .add(
                "GET /api/v1/series/{id}/seasons/{number}",
                Level::User,
                get_season,
            )
            .add(
                "GET /api/v1/series/{id}/languages",
                Level::User,
                series_languages,
            )
            .add(
                "GET /api/v1/series/{id}/episodes",
                Level::User,
                list_series_episodes,
            )
            .add("GET /api/v1/episodes/{id}", Level::User, get_episode)
            .add("GET /api/v1/me/shortcuts", Level::User, list_shortcuts)
            .add("POST /api/v1/me/shortcuts", Level::User, create_shortcut)
            .add(
                "PATCH /api/v1/me/shortcuts/{id}",
                Level::User,
                patch_shortcut,
            )
            .add(
                "DELETE /api/v1/me/shortcuts/{id}",
                Level::User,
                delete_shortcut,
            )
            .add(
                "GET /images/people/{id}/profile",
                Level::User,
                serve_person_image,
            );
        for (pattern, owner, kind) in [
            ("GET /images/movies/{id}/poster", OWNER_MOVIE, IMAGE_POSTER),
            (
                "GET /images/movies/{id}/backdrop",
                OWNER_MOVIE,
                IMAGE_BACKDROP,
            ),
            ("GET /images/movies/{id}/logo", OWNER_MOVIE, IMAGE_LOGO),
            ("GET /images/series/{id}/poster", OWNER_SERIES, IMAGE_POSTER),
            (
                "GET /images/series/{id}/backdrop",
                OWNER_SERIES,
                IMAGE_BACKDROP,
            ),
            ("GET /images/series/{id}/logo", OWNER_SERIES, IMAGE_LOGO),
            (
                "GET /images/seasons/{id}/poster",
                OWNER_SEASON,
                IMAGE_POSTER,
            ),
            (
                "GET /images/episodes/{id}/thumb",
                OWNER_EPISODE,
                IMAGE_THUMB,
            ),
            (
                "GET /images/episodes/{id}/still",
                OWNER_EPISODE,
                IMAGE_STILL,
            ),
        ] {
            routes.add(
                pattern,
                Level::User,
                move |h: H, user: CurrentUser, id: Path<String>, r: Request| {
                    serve_image(h, user, id, r, owner, kind)
                },
            );
        }
        for (pattern, kind) in [
            (
                "GET /images/series/{id}/episodes/{season}/{number}/thumb",
                IMAGE_THUMB,
            ),
            (
                "GET /images/series/{id}/episodes/{season}/{number}/still",
                IMAGE_STILL,
            ),
        ] {
            routes.add(
                pattern,
                Level::User,
                move |h: H, user: CurrentUser, episode: Path<GuideEpisode>, r: Request| {
                    serve_guide_image(h, user, episode, r, kind)
                },
            );
        }
    }

    /// Limits what the handler shows to the libraries `access` allows.
    pub fn with_access(mut self, access: Option<Arc<dyn identity::Access>>) -> Handler {
        self.reads = Reads::new(Arc::clone(&self.store), access.clone());
        self.access = access;
        self
    }

    /// Requests missing stills in the background.
    pub fn with_still_fetcher(mut self, fetcher: Option<Arc<dyn StillFetcher>>) -> Handler {
        self.still_fetcher = fetcher;
        self
    }

    fn access(&self) -> Option<&dyn identity::Access> {
        self.access.as_deref()
    }

    /// One connection for the whole request path (handoff O34). It is taken
    /// from the store's pool, so a handler of this port always has one.
    async fn acquire(&self) -> R<moss_platform::db::DbConn> {
        self.store.db().acquire().await.map_err(Failure::internal)
    }

    async fn guard_library(
        &self,
        db: Option<&mut DbRef<'_>>,
        user: Option<&identity::User>,
        library_id: &str,
        resource: &'static str,
        id: &str,
    ) -> R<()> {
        let ok = identity::can_see_on(db, user, self.access(), library_id)
            .await
            .map_err(Failure::Internal)?;
        if !ok {
            // Name what the request asked for, never the hidden library.
            return Err(not_found(resource, id));
        }
        Ok(())
    }

    async fn guard_owner(
        &self,
        mut db: Option<&mut DbRef<'_>>,
        user: Option<&identity::User>,
        owner_kind: &str,
        owner_id: &str,
        resource: &'static str,
    ) -> R<()> {
        if self.access.is_none() {
            return Ok(());
        }
        let library_id = match db.as_mut() {
            Some(held) => {
                self.store
                    .owner_library_id_on(held, owner_kind, owner_id)
                    .await
            }
            None => self.store.owner_library_id(owner_kind, owner_id).await,
        };
        let library_id = match library_id {
            Ok(id) => id,
            Err(Error::NotFound) => return Err(not_found(resource, owner_id)),
            Err(e) => return Err(Failure::internal(e)),
        };
        self.guard_library(db, user, &library_id, resource, owner_id)
            .await
    }

    /// Answers one page of `set`: a 304 while the client's copy is current,
    /// else the page with its ETag. The stamps are read once, not again for
    /// the 200 (profile P3).
    async fn title_response(
        &self,
        db: &mut DbRef<'_>,
        user: &identity::User,
        set: &TitleSet,
        uri: &http::Uri,
        headers: &http::HeaderMap,
        page: TitleRequest,
    ) -> R<Response> {
        let stamps = self
            .reads
            .title_stamps_on(db, set)
            .await
            .map_err(read_failure)?;
        // The items say what this user watched, so the tag names the user.
        let revision = self
            .reads
            .progress_revision_on(db, Some(user))
            .await
            .map_err(read_failure)?;
        let etag = title_etag(
            uri.path(),
            uri.query().unwrap_or(""),
            &user.id,
            revision,
            &stamps,
        );
        if if_none_match(headers, &etag) {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            response.headers_mut().insert(
                header::ETAG,
                HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"\"")),
            );
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(TITLE_CACHE_CONTROL),
            );
            return Ok(response);
        }
        let page = self
            .reads
            .titles_on(db, set, page)
            .await
            .map_err(read_failure)?;
        let mut badges = self
            .reads
            .badges_on(db, Some(user), &page.items)
            .await
            .map_err(read_failure)?;
        let body = TitleListResponse {
            items: title_items(&page.items, &mut badges),
            has_more: page.has_more,
            next_cursor: page
                .next
                .map(|cursor| encode_cursor(&cursor.sort, &cursor.key, &cursor.id)),
            total: page.total,
        };
        let mut response = api::write_json(StatusCode::OK, &body);
        if let Ok(value) = HeaderValue::from_str(&etag) {
            response.headers_mut().insert(header::ETAG, value);
        }
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(TITLE_CACHE_CONTROL),
        );
        Ok(response)
    }

    // --- lists ---------------------------------------------------------

    /// GET `/api/v1/rows`.
    pub fn list_rows(&self) -> R<Response> {
        let items: Vec<RowJson> = ROW_TEMPLATES
            .iter()
            .map(|t| RowJson {
                id: t.id,
                title: t.title,
                sort: t.sort.as_str(),
            })
            .collect();
        Ok(api::write_json(StatusCode::OK, &RowListResponse { items }))
    }

    // --- detail --------------------------------------------------------

    // --- images --------------------------------------------------------

    /// Serves the poster of `(owner_kind, id)` with no access check. Only
    /// for the sign-in artwork, which moss picked itself.
    pub async fn serve_poster_unchecked(
        &self,
        request: Request,
        owner_kind: &'static str,
        id: &str,
    ) -> R<Response> {
        self.serve_image_of(request, owner_kind, id, IMAGE_POSTER)
            .await
    }

    /// Serves the `image_kind` image stored on the titles_metadata row
    /// `metadata_id` (owner kind `metadata`), with `?w=` variants. No access
    /// check: the caller decides who may see the row's art (the request
    /// image route lets the requester and administrators see it).
    pub async fn serve_metadata_art(
        &self,
        request: Request,
        metadata_id: &str,
        image_kind: &'static str,
    ) -> R<Response> {
        self.serve_image_of(request, OWNER_METADATA, metadata_id, image_kind)
            .await
    }

    async fn serve_image_of(
        &self,
        request: Request,
        owner_kind: &'static str,
        id: &str,
        image_kind: &'static str,
    ) -> R<Response> {
        let width = super::image_sizes::requested_width(
            Query::parse(request.uri().query().unwrap_or(""))?.get("w"),
        )?;
        // A library row's art may be stored on its metadata row.
        let mut images = self
            .store
            .list_art(owner_kind, id)
            .await
            .map_err(Failure::internal)?;
        let data_dir = path::Path::new(&self.data_dir);
        // A full-size still is downloaded when somebody first asks for it.
        if image_kind == super::IMAGE_STILL {
            if let (Some(image), Some(fetcher)) = (
                images.iter().find(|i| i.kind == image_kind),
                &self.still_fetcher,
            ) {
                if !super::art_files::exists(data_dir, image) {
                    let download = fetcher.fetch(&image.owner_kind, &image.owner_id);
                    if tokio::time::timeout(STILL_WAIT, download).await.is_ok() {
                        images = self
                            .store
                            .list_art(owner_kind, id)
                            .await
                            .map_err(Failure::internal)?;
                    }
                }
            }
        }
        let Some(image) = images.iter().find(|i| i.kind == image_kind) else {
            return Err(not_found("image", id));
        };
        if image_kind == super::IMAGE_STILL {
            if let Err(error) = self.store.touch_still_view(&image.id).await {
                tracing::warn!(%error, "failed to record still view");
            }
        }
        let served = if super::art_files::exists(data_dir, image) {
            image
        } else if image_kind == super::IMAGE_STILL {
            images
                .iter()
                .find(|i| i.kind == IMAGE_THUMB)
                .ok_or_else(|| not_found("image", id))?
        } else {
            return Err(not_found("image", id));
        };
        let file = super::art_files::load(data_dir, served, width)
            .await
            .ok_or_else(|| not_found("image", id))?;
        let etag = file.etag();
        let mut response = serve_content(
            &request,
            file.bytes,
            file.content_type,
            &etag,
            file.modified,
        );
        if served.kind != image_kind {
            // The small one in its place. A client that keeps it would go on
            // to show it when the large one is here.
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        Ok(response)
    }
}

/// GET `/api/v1/titles`.
async fn list_all_titles(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> R<Response> {
    let query = request.uri().query().unwrap_or("").to_string();
    let lq = parse_list_query(&query, TitleSort::AddedDesc)?;
    let filter = parse_title_filter(&query)?;
    // A search reads one library's index.
    if !lq.search.is_empty() && filter.library_ids.len() != 1 {
        return Err(
            api::Invalid::new("q", api::Expected::String, api::Got::Invalid)
                .error(api::codes::INVALID_QUERY, "q needs exactly one library_id")
                .into(),
        );
    }
    let paging = parse_offset_paging(&query, lq.after.is_some())?;
    let mut conn = h.acquire().await?;
    let mut db = DbRef::Conn(&mut conn);
    let set = h
        .reads
        .visible_titles_on(&mut db, Some(&user))
        .await
        .map_err(read_failure)?;
    let start = match lq.after {
        Some(cursor) => TitleStart::After(cursor),
        None => TitleStart::Offset(paging.offset),
    };
    let page = TitleRequest {
        filter,
        sort: lq.sort,
        search: lq.search,
        start,
        limit: Some(lq.limit),
        total: paging.total,
    };
    h.title_response(&mut db, &user, &set, request.uri(), request.headers(), page)
        .await
}

/// GET `/api/v1/rows`, as a request handler.
async fn list_rows_json(State(h): State<Arc<Handler>>) -> R<Response> {
    h.list_rows()
}

/// GET `/api/v1/rows/{id}`.
async fn get_row(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let Some(template) = ROW_TEMPLATES.iter().find(|t| t.id == id) else {
        return Err(not_found("row", &id));
    };
    let query = request.uri().query().unwrap_or("").to_string();
    let values = Query::parse(&query)?;
    if let Some(sort) = values.get("sort") {
        if sort != template.sort.as_str() {
            return Err(
                api::Invalid::new("sort", api::Expected::OneOf, api::Got::Unknown)
                    .allowed([template.sort.as_str()])
                    .error(
                        crate::codes::INVALID_SORT,
                        format!(
                            "row {} is sorted by {}",
                            template.id,
                            template.sort.as_str()
                        ),
                    )
                    .into(),
            );
        }
    }
    let lq = parse_list_query(&query, template.sort)?;
    if values.has("q") {
        return Err(
            api::Invalid::new("q", api::Expected::String, api::Got::Unknown)
                .error(api::codes::INVALID_QUERY, "q is not accepted on a row")
                .into(),
        );
    }
    let filter = parse_title_filter(&query)?;
    let mut conn = h.acquire().await?;
    let mut db = DbRef::Conn(&mut conn);
    let set = h
        .reads
        .visible_titles_on(&mut db, Some(&user))
        .await
        .map_err(read_failure)?;
    let page = TitleRequest {
        filter,
        sort: template.sort,
        search: String::new(),
        start: lq.after.map(TitleStart::After).unwrap_or_default(),
        limit: Some(lq.limit),
        total: false,
    };
    h.title_response(&mut db, &user, &set, request.uri(), request.headers(), page)
        .await
}

/// GET `/api/v1/libraries/{id}/titles`.
async fn list_titles(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(library_id): Path<String>,
    request: Request,
) -> R<Response> {
    let raw = request.uri().query().unwrap_or("");
    let lq = parse_list_query(raw, TitleSort::Title)?;
    let looked_up = parse_looked_up(&Query::parse(raw)?)?;
    // The connection is taken before the first read, so the library, the
    // access check, the stamps and the page share it (handoff O34).
    let mut conn = h.acquire().await?;
    let mut db = DbRef::Conn(&mut conn);
    let set = h
        .reads
        .library_titles_on(&mut db, Some(&user), &library_id)
        .await
        .map_err(read_failure)?;
    let page = TitleRequest {
        filter: TitleFilter {
            looked_up,
            ..TitleFilter::default()
        },
        sort: lq.sort,
        search: lq.search,
        start: lq.after.map(TitleStart::After).unwrap_or_default(),
        limit: Some(lq.limit),
        total: false,
    };
    h.title_response(&mut db, &user, &set, request.uri(), request.headers(), page)
        .await
}

/// The answer of `getItem`: the kind of the item, and the item.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ItemJson {
    Movie { movie: Box<MovieJson> },
    Series { series: Box<SeriesJson> },
    Episode { episode: Box<EpisodeJson> },
}

/// GET `/api/v1/items/{id}`: a movie, a series or an episode, for a client that
/// has only the id.
async fn get_item(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let kind = h.store.item_kind(&id).await.map_err(Failure::internal)?;
    let read = match kind {
        Some(OWNER_MOVIE) => movie_json(&h, &user, &id)
            .await
            .map(|movie| ItemJson::Movie {
                movie: Box::new(movie),
            }),
        Some(OWNER_SERIES) => series_json(&h, &user, &id)
            .await
            .map(|series| ItemJson::Series {
                series: Box::new(series),
            }),
        Some(_) => episode_json(&h, &user, &id)
            .await
            .map(|episode| ItemJson::Episode {
                episode: Box::new(episode),
            }),
        None => return Err(not_found("item", &id)),
    };
    let body = read.map_err(|e| match e {
        // The kind of an item the caller may not see is not told.
        ReadError::NotFound { .. } => not_found("item", &id),
        e => read_failure(e),
    })?;
    api::write_conditional_json(&request, &body)
}

/// GET `/api/v1/libraries/{id}/genres`.
async fn list_library_genres(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(library_id): Path<String>,
    request: Request,
) -> R<Response> {
    let query = Query::parse(request.uri().query().unwrap_or(""))?;
    let genres = h
        .reads
        .library_genres(Some(&user), &library_id, parse_requested(&query)?)
        .await
        .map_err(read_failure)?;
    let items = genres
        .into_iter()
        .map(|(name, count)| GenreCountJson { name, count })
        .collect();
    Ok(api::write_json(
        StatusCode::OK,
        &GenreListResponse { items },
    ))
}

/// GET `/api/v1/libraries/{id}/years`: the newest first.
async fn list_library_years(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(library_id): Path<String>,
    request: Request,
) -> R<Response> {
    let query = Query::parse(request.uri().query().unwrap_or(""))?;
    let years = h
        .reads
        .library_years(Some(&user), &library_id, parse_requested(&query)?)
        .await
        .map_err(read_failure)?;
    let items = years
        .into_iter()
        .rev()
        .map(|(year, count)| YearCountJson { year, count })
        .collect();
    Ok(api::write_json(StatusCode::OK, &YearListResponse { items }))
}

/// GET `/api/v1/movies/{id}`.
async fn get_movie(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let body = movie_json(&h, &user, &id).await.map_err(read_failure)?;
    api::write_conditional_json(&request, &body)
}

/// The movie `id` as `user` may see it.
async fn movie_json(h: &Handler, user: &identity::User, id: &str) -> ReadResult<MovieJson> {
    let detail = h.reads.movie(Some(user), id).await?;
    let movie = detail.movie;
    let art = detail.art;
    Ok(MovieJson {
        cast: credit_list(&detail.credits.cast),
        crew: credit_list(&detail.credits.crew),
        metadata_id: (!movie.metadata_id.is_empty()).then(|| movie.metadata_id.clone()),
        library_id: movie.library_id,
        title: movie.title,
        original_title: movie.original_title,
        original_language: movie.original_language,
        year: movie.year,
        release_date: movie.release_date,
        runtime_s: movie.runtime_s,
        status: movie.status,
        overview: movie.overview,
        tagline: movie.tagline,
        homepage: movie.homepage,
        content_rating: movie.content_rating,
        adult: movie.adult,
        ratings: rating_list(detail.ratings),
        genres: movie.genres,
        keywords: movie.keywords,
        production_companies: movie.production_companies,
        production_countries: movie.production_countries,
        spoken_languages: movie.spoken_languages,
        collection_name: movie.collection_name,
        collection_id: optional(&movie.collection_id),
        match_status: movie.match_status,
        external_ids: detail.external_ids,
        poster_url: url_if(&art.poster, || poster_url(&movie.id)),
        backdrop_url: url_if(&art.backdrop, || backdrop_url(&movie.id)),
        logo_url: url_if(&art.logo, || logo_url(&movie.id)),
        id: movie.id,
        added_at: movie.added_at,
        metadata_updated_at: movie.metadata_updated_at,
        files: file_list(&detail.files),
    })
}

/// GET `/api/v1/series/{id}`.
async fn get_series(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let body = series_json(&h, &user, &id).await.map_err(read_failure)?;
    api::write_conditional_json(&request, &body)
}

/// The series `id` as `user` may see it.
async fn series_json(h: &Handler, user: &identity::User, id: &str) -> ReadResult<SeriesJson> {
    let detail = h.reads.series(Some(user), id).await?;
    let series = detail.series;
    let art = detail.art;
    Ok(SeriesJson {
        cast: credit_list(&detail.credits.cast),
        crew: credit_list(&detail.credits.crew),
        metadata_id: (!series.metadata_id.is_empty()).then(|| series.metadata_id.clone()),
        library_id: series.library_id,
        title: series.title,
        original_title: series.original_title,
        original_language: series.original_language,
        year: series.year,
        first_air_date: series.first_air_date,
        status: series.status,
        overview: series.overview,
        tagline: series.tagline,
        homepage: series.homepage,
        content_rating: series.content_rating,
        adult: series.adult,
        ratings: rating_list(detail.ratings),
        genres: series.genres,
        keywords: series.keywords,
        production_companies: series.production_companies,
        production_countries: series.production_countries,
        spoken_languages: series.spoken_languages,
        networks: series.networks,
        match_status: series.match_status,
        external_ids: detail.external_ids,
        poster_url: url_if(&art.poster, || series_poster_url(&series.id)),
        backdrop_url: url_if(&art.backdrop, || series_backdrop_url(&series.id)),
        logo_url: url_if(&art.logo, || series_logo_url(&series.id)),
        id: series.id,
        added_at: series.added_at,
        metadata_updated_at: series.metadata_updated_at,
        // A season's credits are left out: they made up most of the body, and
        // `getSeason` serves them for the one season a client shows.
        seasons: detail.seasons.into_iter().map(season_json).collect(),
    })
}

/// The season of a season route. The number is text here, so one that does
/// not parse is a 400 with `invalid_season`, as in `listSeriesEpisodes`.
#[derive(Deserialize)]
struct SeasonPath {
    id: String,
    number: String,
}

/// GET `/api/v1/series/{id}/seasons/{number}`: one season with its cast and
/// crew. The series detail leaves season credits out; a client asks here when
/// it shows one season.
async fn get_season(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(SeasonPath { id, number }): Path<SeasonPath>,
    request: Request,
) -> R<Response> {
    let Ok(number) = number.parse::<i64>() else {
        return Err(
            api::Invalid::new("number", api::Expected::Integer, api::Got::NotANumber)
                .error(crate::codes::INVALID_SEASON, "season must be a number")
                .into(),
        );
    };
    let detail = h
        .reads
        .season(Some(&user), &id, number)
        .await
        .map_err(read_failure)?;
    let body = SeasonDetailJson {
        cast: credit_list(&detail.credits.cast),
        crew: credit_list(&detail.credits.crew),
        season: season_json(detail.season),
    };
    api::write_conditional_json(&request, &body)
}

/// GET `/api/v1/series/{id}/languages`.
async fn series_languages(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> R<Response> {
    let series = match h.store.get_series(&id).await {
        Ok(series) => series,
        Err(Error::NotFound) => return Err(not_found("series", &id)),
        Err(e) => return Err(Failure::internal(e)),
    };
    h.guard_library(None, Some(&user), &series.library_id, "series", &id)
        .await?;
    let raw = h
        .store
        .list_series_track_languages(&id)
        .await
        .map_err(Failure::internal)?;
    let mut out: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for kind in ["audio", "subtitle"] {
        let mut seen: Vec<String> = Vec::new();
        let mut values: Vec<String> = Vec::new();
        for value in raw.get(kind).map(|v| v.as_slice()).unwrap_or(&[]) {
            let code = moss_platform::languagecode::normalize(value);
            if !code.is_empty() && !seen.contains(&code) {
                seen.push(code.clone());
                values.push(code);
            }
        }
        values.sort();
        out.insert(kind.to_string(), values);
    }
    Ok(api::write_json(StatusCode::OK, &out))
}

/// GET `/api/v1/series/{id}/episodes`: every episode of the series, owned or
/// not, merged from the library rows and the provider guide.
async fn list_series_episodes(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let only = match Query::parse(request.uri().query().unwrap_or(""))?.get("season") {
        None | Some("") => None,
        Some(raw) => Some(raw.parse::<i64>().map_err(|_| -> Failure {
            api::Invalid::new("season", api::Expected::Integer, api::Got::NotANumber)
                .error(crate::codes::INVALID_SEASON, "season must be a number")
                .into()
        })?),
    };
    let listed = h
        .reads
        .series_episodes(Some(&user), &id, only)
        .await
        .map_err(read_failure)?;
    let seasons = listed
        .seasons
        .into_iter()
        .map(|season| SeriesSeasonItem {
            poster_url: url_if(&season.poster, || {
                season_poster_url(season.id.as_deref().unwrap_or_default())
            }),
            id: season.id,
            number: season.number,
            title: season.title,
            overview: season.overview,
            air_date: season.air_date,
            episode_count: season.episode_count,
            available_count: season.available_count,
        })
        .collect();
    let items = listed
        .episodes
        .into_iter()
        .map(|entry| {
            let art_url = |art: &Option<EpisodeArt>| match art {
                Some(art) => entry_art_url(&entry, art),
                None => String::new(),
            };
            let thumb_url = art_url(&entry.thumb);
            let still_url = art_url(&entry.still);
            SeriesEpisodeItem {
                files: file_list(&entry.files),
                thumb_url,
                still_url,
                id: entry.id,
                season_id: entry.season_id,
                series_id: entry.series_id,
                season_number: entry.season_number,
                number: entry.number,
                absolute_number: entry.absolute_number,
                title: entry.title,
                overview: entry.overview,
                air_date: entry.air_date,
                runtime_s: entry.runtime_s,
                availability: entry.availability.as_str(),
                match_status: entry.match_status,
                playable: entry.playable,
                added_at: entry.added_at,
            }
        })
        .collect();
    api::write_conditional_json(&request, &SeriesEpisodesResponse { seasons, items })
}

/// GET `/api/v1/episodes/{id}`.
async fn get_episode(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let body = episode_json(&h, &user, &id).await.map_err(read_failure)?;
    api::write_conditional_json(&request, &body)
}

/// The episode `id` as `user` may see it.
async fn episode_json(h: &Handler, user: &identity::User, id: &str) -> ReadResult<EpisodeJson> {
    let detail = h.reads.episode(Some(user), id).await?;
    let episode = detail.episode;
    let image_url = |image: &Option<ImageRef>| match image {
        Some(image) if image.kind == IMAGE_STILL => episode_still_url(&episode.id),
        Some(_) => episode_thumb_url(&episode.id),
        None => String::new(),
    };
    Ok(EpisodeJson {
        cast: credit_list(&detail.credits.cast),
        crew: credit_list(&detail.credits.crew),
        thumb_url: image_url(&detail.thumb),
        still_url: image_url(&detail.still),
        library_id: detail.series.library_id,
        id: episode.id,
        season_id: episode.season_id,
        series_id: episode.series_id,
        number: episode.number,
        absolute_number: episode.absolute_number,
        title: episode.title,
        overview: episode.overview,
        air_date: episode.air_date,
        runtime_s: episode.runtime_s,
        match_status: episode.match_status,
        external_ids: detail.external_ids,
        added_at: episode.has_file.then_some(episode.added_at),
        metadata_updated_at: episode.metadata_updated_at,
        files: file_list(&detail.files),
    })
}
/// GET `/api/v1/me/shortcuts`.
async fn list_shortcuts(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
) -> R<Response> {
    let rows = h
        .store
        .list_shortcuts(&user.id)
        .await
        .map_err(Failure::internal)?;
    let mut items = Vec::with_capacity(rows.len());
    for shortcut in rows {
        items.push(shortcut_json(&shortcut)?);
    }
    Ok(api::write_json(
        StatusCode::OK,
        &ShortcutListResponse { items },
    ))
}

/// POST `/api/v1/me/shortcuts`.
async fn create_shortcut(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> R<Response> {
    let body: ShortcutCreate = api::decode_json(request).await?;
    let filter = body.filter.unwrap_or_default();
    let name = check_shortcut(Some(body.name), Some(&filter), Some(body.position))?;
    let existing = h
        .store
        .list_shortcuts(&user.id)
        .await
        .map_err(Failure::internal)?;
    if existing.len() >= MAX_SHORTCUTS {
        return Err(api::bad_request(
            crate::codes::TOO_MANY_SHORTCUTS,
            format!("a user may keep at most {MAX_SHORTCUTS} shortcuts"),
        )
        .into());
    }
    let mut shortcut = Shortcut {
        user_id: user.id,
        name: name.unwrap_or_default(),
        filter: stored_filter(&filter)?,
        pinned: body.pinned,
        position: body.position,
        ..Shortcut::default()
    };
    h.store
        .create_shortcut(&mut shortcut)
        .await
        .map_err(Failure::internal)?;
    Ok(api::write_json(
        StatusCode::CREATED,
        &shortcut_json(&shortcut)?,
    ))
}

/// PATCH `/api/v1/me/shortcuts/{id}`.
async fn patch_shortcut(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    let body: ShortcutPatch = api::decode_json(request).await?;
    if let Some(body_id) = &body.id {
        if *body_id != id {
            return Err(
                api::Invalid::new("id", api::Expected::PathId, api::Got::Mismatch)
                    .error(
                        crate::codes::INVALID_ID,
                        "the id in the body must match the path",
                    )
                    .into(),
            );
        }
    }
    let name = check_shortcut(body.name, body.filter.as_ref(), body.position)?;
    let mut shortcut = match h.store.get_shortcut(&user.id, &id).await {
        Ok(shortcut) => shortcut,
        Err(Error::NotFound) => return Err(not_found("shortcut", &id)),
        Err(e) => return Err(Failure::internal(e)),
    };
    if let Some(name) = name {
        shortcut.name = name;
    }
    if let Some(filter) = &body.filter {
        shortcut.filter = stored_filter(filter)?;
    }
    if let Some(pinned) = body.pinned {
        shortcut.pinned = pinned;
    }
    if let Some(position) = body.position {
        shortcut.position = position;
    }
    match h.store.save_shortcut(&mut shortcut).await {
        Ok(()) => {}
        Err(Error::NotFound) => return Err(not_found("shortcut", &id)),
        Err(e) => return Err(Failure::internal(e)),
    }
    Ok(api::write_json(StatusCode::OK, &shortcut_json(&shortcut)?))
}

/// DELETE `/api/v1/me/shortcuts/{id}`.
async fn delete_shortcut(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> R<Response> {
    match h.store.delete_shortcut(&user.id, &id).await {
        Ok(()) => {}
        Err(Error::NotFound) => return Err(not_found("shortcut", &id)),
        Err(e) => return Err(Failure::internal(e)),
    }
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    Ok(response)
}

/// GET `/images/{kind}/{id}/{image}`.
async fn serve_image(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
    owner_kind: &'static str,
    image_kind: &'static str,
) -> R<Response> {
    h.guard_owner(None, Some(&user), owner_kind, &id, "image")
        .await?;
    h.serve_image_of(request, owner_kind, &id, image_kind).await
}

/// GET `/images/people/{id}/profile`: a cast or crew member's photo. Any
/// signed-in user may read it: a person's photo is provider data, not
/// part of any one library.
async fn serve_person_image(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> R<Response> {
    h.serve_image_of(request, OWNER_PERSON, &id, IMAGE_PROFILE)
        .await
}

/// The episode of a guide image. The numbers are text here, so one that does
/// not parse is the image's 404.
#[derive(Deserialize)]
struct GuideEpisode {
    id: String,
    season: String,
    number: String,
}

/// GET `/images/series/{id}/episodes/{season}/{number}/thumb` (and
/// `/still`): the small or full-size still of an episode the provider
/// lists. The episode row's image when it has one, else the guide row's.
async fn serve_guide_image(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(GuideEpisode { id, season, number }): Path<GuideEpisode>,
    request: Request,
    image_kind: &'static str,
) -> R<Response> {
    let (Ok(season), Ok(number)) = (season.parse::<i64>(), number.parse::<i64>()) else {
        return Err(not_found("image", &id));
    };
    h.guard_owner(None, Some(&user), OWNER_SERIES, &id, "image")
        .await?;
    // An episode with a row of its own serves its art: its guide row's
    // stills when linked, else its own.
    if let Ok(season_row) = h.store.find_season(&id, season).await {
        if let Ok(episode) = h.store.find_episode(&season_row.id, number).await {
            let own = h
                .store
                .list_art(OWNER_EPISODE, &episode.id)
                .await
                .map_err(Failure::internal)?;
            if !own.is_empty() {
                return h
                    .serve_image_of(request, OWNER_EPISODE, &episode.id, image_kind)
                    .await;
            }
        }
    }
    let row = h
        .store
        .guide_episode_id(&id, season, number)
        .await
        .map_err(Failure::internal)?;
    let Some(row) = row else {
        return Err(not_found("image", &id));
    };
    h.serve_image_of(request, OWNER_METADATA, &row, image_kind)
        .await
}

// --- wire shapes -------------------------------------------------------

#[derive(Serialize)]
struct TitleListResponse {
    items: Vec<TitleItem>,
    has_more: bool,
    next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<i64>,
}

/// One title in a list: Go's `[]titleJSON`, whose elements carry the movie or
/// the series struct in declaration order. Never a `serde_json::Value`, which
/// would sort the keys (O24).
#[derive(Serialize)]
#[serde(untagged)]
enum TitleItem {
    Movie(ListItem),
    Series(SeriesListItem),
}

#[derive(Serialize)]
struct ListItem {
    kind: &'static str,
    id: String,
    metadata_id: Option<String>,
    library_id: String,
    title: String,
    #[serde(skip_serializing_if = "is_zero")]
    year: i64,
    #[serde(skip_serializing_if = "is_zero")]
    runtime_s: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    content_rating: String,
    genres: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    playable: bool,
    available: bool,
    added_at: Timestamp,
    user_state: UserStateJson,
    badges: BadgesJson,
}

#[derive(Serialize)]
struct SeriesListItem {
    kind: &'static str,
    id: String,
    metadata_id: Option<String>,
    library_id: String,
    title: String,
    #[serde(skip_serializing_if = "is_zero")]
    year: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    content_rating: String,
    genres: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    playable: bool,
    available: bool,
    added_at: Timestamp,
    user_state: UserStateJson,
    badges: BadgesJson,
}

/// What the user watched of a title, as the API answers it. The episodes left
/// of a series are a badge.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UserStateJson {
    watched: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    replay: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    position_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
}

impl From<UserState> for UserStateJson {
    fn from(state: UserState) -> UserStateJson {
        UserStateJson {
            watched: state.watched,
            replay: state.replay,
            position_ms: state.progress.map(|(position, _)| position),
            duration_ms: state.progress.map(|(_, duration)| duration),
        }
    }
}

/// The badges of a title, as the API answers them. The age rating is a field of
/// the item itself.
#[derive(Debug, Clone, Default, Serialize)]
pub struct BadgesJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hdr: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multi_audio: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<BadgeRatingJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unwatched: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_until: Option<Timestamp>,
}

#[derive(Debug, Clone, Serialize)]
struct BadgeRatingJson {
    source: String,
    value: f64,
}

impl From<TitleBadges> for BadgesJson {
    fn from(badges: TitleBadges) -> BadgesJson {
        BadgesJson {
            resolution: badges.resolution,
            hdr: badges.hdr,
            audio: badges.audio,
            multi_audio: badges.multi_audio,
            rating: badges.rating.map(|r| BadgeRatingJson {
                source: r.source,
                value: r.value,
            }),
            status: badges.status,
            unwatched: badges.unwatched,
            new_until: badges.new_until,
        }
    }
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

#[derive(Serialize)]
struct RowJson {
    id: &'static str,
    title: &'static str,
    sort: &'static str,
}

/// One genre of a library, as the API answers it.
#[derive(Serialize)]
struct GenreCountJson {
    name: String,
    count: i64,
}

#[derive(Serialize)]
struct GenreListResponse {
    items: Vec<GenreCountJson>,
}

/// One release year of a library, as the API answers it.
#[derive(Serialize)]
struct YearCountJson {
    year: i64,
    count: i64,
}

#[derive(Serialize)]
struct YearListResponse {
    items: Vec<YearCountJson>,
}

#[derive(Serialize)]
struct RowListResponse {
    items: Vec<RowJson>,
}

struct RowTemplate {
    id: &'static str,
    title: &'static str,
    sort: TitleSort,
}

const ROW_TEMPLATES: &[RowTemplate] = &[
    RowTemplate {
        id: "just_added",
        title: "Just Added",
        sort: TitleSort::AddedDesc,
    },
    RowTemplate {
        id: "top_rated",
        title: "Top Rated",
        sort: TitleSort::RatingDesc,
    },
];

#[derive(Serialize, Deserialize, Clone, Default)]
struct ShortcutFilter {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    library_id: Vec<String>,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    genre: String,
    #[serde(default)]
    year: i64,
    #[serde(default)]
    collection_id: String,
}

#[derive(Deserialize)]
struct ShortcutCreate {
    name: String,
    filter: Option<ShortcutFilter>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    position: i64,
}

#[derive(Deserialize)]
struct ShortcutPatch {
    id: Option<String>,
    name: Option<String>,
    filter: Option<ShortcutFilter>,
    pinned: Option<bool>,
    position: Option<i64>,
}

#[derive(Serialize, Deserialize)]
struct ShortcutJson {
    id: String,
    name: String,
    filter: ShortcutFilter,
    pinned: bool,
    position: i64,
}

#[derive(Serialize)]
struct ShortcutListResponse {
    items: Vec<ShortcutJson>,
}

#[derive(Serialize)]
struct RatingJson {
    source: String,
    value: f64,
    votes: i64,
}

/// One credit, as the API answers it.
#[derive(Serialize)]
pub struct CreditJson {
    provider: String,
    provider_id: String,
    credit_id: String,
    name: String,
    original_name: String,
    gender: i64,
    known_for_department: String,
    popularity: f64,
    /// The URL of the person's photo; empty when there is none.
    profile_url: String,
    character: String,
    department: String,
    job: String,
    order: Option<i64>,
    episode_count: i64,
}

fn credit_json(credit: &Credit, profile_url: String) -> CreditJson {
    CreditJson {
        provider: credit.provider.clone(),
        provider_id: credit.provider_id.clone(),
        credit_id: credit.credit_id.clone(),
        name: credit.name.clone(),
        original_name: credit.original_name.clone(),
        gender: credit.gender,
        known_for_department: credit.known_for_department.clone(),
        popularity: credit.popularity,
        profile_url,
        character: credit.character.clone(),
        department: credit.department.clone(),
        job: credit.job.clone(),
        order: credit.order,
        episode_count: credit.episode_count,
    }
}

/// A stored credit, with moss's own copy of the photo.
fn stored_credit_json(stored: &StoredCredit) -> CreditJson {
    let photo = if stored.has_photo {
        format!("/images/people/{}/profile", stored.person_id)
    } else {
        String::new()
    };
    credit_json(&stored.credit, photo)
}

/// The `kind` (`cast` or `crew`) of credits that moss does not store, with the
/// provider's own photo URLs. The directors, the writers, the first billed and
/// those in the most episodes come first, so the limit does not drop them.
pub fn provider_credits(credits: &[Credit], kind: &str) -> Vec<CreditJson> {
    let mut wanted: Vec<&Credit> = credits.iter().filter(|c| c.kind == kind).collect();
    wanted.sort_by_key(|credit| {
        let department = match credit.department.as_str() {
            "Directing" => 0,
            "Writing" => 1,
            _ => 2,
        };
        let order = credit.order.unwrap_or(i64::MAX);
        (department, order, Reverse(credit.episode_count))
    });
    wanted
        .into_iter()
        .take(MAX_CREDITS)
        .map(|credit| credit_json(credit, credit.profile_url.clone()))
        .collect()
}

#[derive(Serialize)]
struct TrackJson {
    r#type: String,
    number: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    codec: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    language: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    title: String,
    default: bool,
    forced: bool,
    #[serde(skip_serializing_if = "is_zero")]
    channels: i64,
    #[serde(skip_serializing_if = "is_zero")]
    width: i64,
    #[serde(skip_serializing_if = "is_zero")]
    height: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    hdr_format: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    hdr_base: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    profile: String,
}

#[derive(Serialize)]
struct FileJson {
    id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    edition: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    container: String,
    #[serde(skip_serializing_if = "is_zero")]
    duration_ms: i64,
    #[serde(skip_serializing_if = "is_zero")]
    size: i64,
    playable: bool,
    tracks: Vec<TrackJson>,
}

fn file_from(file: &VideoFile, tracks: &[Track]) -> FileJson {
    FileJson {
        id: file.id.clone(),
        edition: file.edition.clone(),
        container: file.container.clone(),
        duration_ms: file.duration_ms,
        size: file.size,
        playable: !file.probed_at.is_zero(),
        tracks: tracks
            .iter()
            .map(|t| TrackJson {
                r#type: t.r#type.clone(),
                number: t.number,
                codec: t.codec.clone(),
                language: t.language.clone(),
                title: t.title.clone(),
                default: t.default,
                forced: t.forced,
                channels: t.channels,
                width: t.width,
                height: t.height,
                hdr_format: crate::probe::api_hdr_format(&t.hdr_format).to_string(),
                hdr_base: crate::probe::hdr_base(&t.hdr_format).to_string(),
                profile: t.profile.clone(),
            })
            .collect(),
    }
}

#[derive(Serialize)]
struct MovieJson {
    cast: Vec<CreditJson>,
    crew: Vec<CreditJson>,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata_id: Option<String>,
    library_id: String,
    title: String,
    original_title: String,
    original_language: String,
    year: i64,
    release_date: String,
    runtime_s: i64,
    status: String,
    overview: String,
    tagline: String,
    homepage: String,
    content_rating: String,
    adult: bool,
    ratings: Vec<RatingJson>,
    genres: Vec<String>,
    keywords: Vec<String>,
    production_companies: Vec<String>,
    production_countries: Vec<String>,
    spoken_languages: Vec<String>,
    collection_name: String,
    collection_id: Option<String>,
    match_status: String,
    external_ids: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    backdrop_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    logo_url: String,
    added_at: Timestamp,
    #[serde(skip_serializing_if = "is_zero_timestamp")]
    metadata_updated_at: Timestamp,
    files: Vec<FileJson>,
}

#[derive(Serialize)]
struct SeasonJson {
    id: String,
    series_id: String,
    number: i64,
    title: String,
    overview: String,
    air_date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    added_at: Timestamp,
    updated_at: Timestamp,
    /// Episodes of the season, with or without a file.
    episode_count: i64,
    /// Episodes of the season with a file.
    available_count: i64,
}

/// One season from `getSeason`: the series detail's season and its credits.
#[derive(Serialize)]
struct SeasonDetailJson {
    cast: Vec<CreditJson>,
    crew: Vec<CreditJson>,
    #[serde(flatten)]
    season: SeasonJson,
}

fn season_json(summary: SeasonSummary) -> SeasonJson {
    let season = summary.season;
    SeasonJson {
        poster_url: url_if(&summary.poster, || season_poster_url(&season.id)),
        id: season.id,
        series_id: season.series_id,
        number: season.number,
        title: season.title,
        overview: season.overview,
        air_date: season.air_date,
        added_at: season.added_at,
        updated_at: season.updated_at,
        episode_count: summary.episode_count,
        available_count: summary.available_count,
    }
}

#[derive(Serialize)]
struct SeriesJson {
    cast: Vec<CreditJson>,
    crew: Vec<CreditJson>,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata_id: Option<String>,
    library_id: String,
    title: String,
    original_title: String,
    original_language: String,
    year: i64,
    first_air_date: String,
    status: String,
    overview: String,
    tagline: String,
    homepage: String,
    content_rating: String,
    adult: bool,
    ratings: Vec<RatingJson>,
    genres: Vec<String>,
    keywords: Vec<String>,
    production_companies: Vec<String>,
    production_countries: Vec<String>,
    spoken_languages: Vec<String>,
    networks: Vec<String>,
    match_status: String,
    external_ids: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    backdrop_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    logo_url: String,
    added_at: Timestamp,
    #[serde(skip_serializing_if = "is_zero_timestamp")]
    metadata_updated_at: Timestamp,
    seasons: Vec<SeasonJson>,
}

#[derive(Serialize)]
struct SeriesEpisodeItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season_id: Option<String>,
    series_id: String,
    season_number: i64,
    number: i64,
    #[serde(skip_serializing_if = "is_zero")]
    absolute_number: i64,
    title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    overview: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    air_date: String,
    #[serde(skip_serializing_if = "is_zero")]
    runtime_s: i64,
    availability: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    match_status: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    thumb_url: String,
    /// The full-size still; the thumb when there is none.
    #[serde(skip_serializing_if = "String::is_empty")]
    still_url: String,
    playable: bool,
    files: Vec<FileJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    added_at: Option<Timestamp>,
}

#[derive(Serialize)]
struct SeriesSeasonItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    number: i64,
    title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    overview: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    air_date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    episode_count: i64,
    available_count: i64,
}

#[derive(Serialize)]
struct SeriesEpisodesResponse {
    seasons: Vec<SeriesSeasonItem>,
    items: Vec<SeriesEpisodeItem>,
}

#[derive(Serialize)]
struct EpisodeJson {
    cast: Vec<CreditJson>,
    crew: Vec<CreditJson>,
    id: String,
    library_id: String,
    season_id: String,
    series_id: String,
    number: i64,
    absolute_number: i64,
    title: String,
    overview: String,
    air_date: String,
    runtime_s: i64,
    match_status: String,
    external_ids: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    thumb_url: String,
    /// The full-size still; the thumb when there is none.
    #[serde(skip_serializing_if = "String::is_empty")]
    still_url: String,
    /// Null until the episode has a file.
    added_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "is_zero_timestamp")]
    metadata_updated_at: Timestamp,
    files: Vec<FileJson>,
}

fn title_items(rows: &[TitleListing], badges: &mut HashMap<String, TitleBadges>) -> Vec<TitleItem> {
    rows.iter()
        .map(|listing| {
            let badges = badges.remove(listing.id()).unwrap_or_default();
            if listing.kind == TITLE_SERIES {
                TitleItem::Series(series_list_item(&listing.series, badges))
            } else {
                TitleItem::Movie(list_item(&listing.movie, badges))
            }
        })
        .collect()
}

fn list_item(listing: &MovieListing, mut badges: TitleBadges) -> ListItem {
    let movie = &listing.movie;
    ListItem {
        kind: TITLE_MOVIE,
        id: movie.id.clone(),
        metadata_id: optional(&movie.metadata_id),
        library_id: movie.library_id.clone(),
        title: movie.title.clone(),
        year: movie.year,
        runtime_s: movie.runtime_s,
        content_rating: movie.content_rating.clone(),
        genres: non_nil(movie.genres.clone()),
        poster_url: if listing.poster.is_some() {
            poster_url(&movie.id)
        } else {
            String::new()
        },
        playable: listing.playable,
        available: listing.available,
        added_at: movie.added_at,
        user_state: badges.user_state.take().unwrap_or_default().into(),
        badges: badges.into(),
    }
}

fn series_list_item(listing: &SeriesListing, mut badges: TitleBadges) -> SeriesListItem {
    let series = &listing.series;
    SeriesListItem {
        kind: TITLE_SERIES,
        id: series.id.clone(),
        metadata_id: optional(&series.metadata_id),
        library_id: series.library_id.clone(),
        title: series.title.clone(),
        year: series.year,
        content_rating: series.content_rating.clone(),
        genres: non_nil(series.genres.clone()),
        poster_url: if listing.poster.is_some() {
            series_poster_url(&series.id)
        } else {
            String::new()
        },
        playable: listing.playable,
        available: listing.available,
        added_at: series.added_at,
        user_state: badges.user_state.take().unwrap_or_default().into(),
        badges: badges.into(),
    }
}

fn rating_list(ratings: Vec<Rating>) -> Vec<RatingJson> {
    ratings
        .into_iter()
        .map(|r| RatingJson {
            source: r.source,
            value: r.value,
            votes: r.votes,
        })
        .collect()
}

fn credit_list(credits: &[StoredCredit]) -> Vec<CreditJson> {
    credits.iter().map(stored_credit_json).collect()
}

fn file_list(files: &[FileDetail]) -> Vec<FileJson> {
    files
        .iter()
        .map(|f| file_from(&f.file, &f.tracks))
        .collect()
}

/// `url()` when the image exists, else empty.
fn url_if(image: &Option<ImageRef>, url: impl FnOnce() -> String) -> String {
    if image.is_some() {
        url()
    } else {
        String::new()
    }
}

/// The URL of a picture of the guide-merged episode list.
fn entry_art_url(entry: &EpisodeEntry, art: &EpisodeArt) -> String {
    match art {
        EpisodeArt::Own(image) => {
            let id = entry.id.as_deref().unwrap_or_default();
            if image.kind == IMAGE_STILL {
                episode_still_url(id)
            } else {
                episode_thumb_url(id)
            }
        }
        EpisodeArt::Guide(IMAGE_STILL) => {
            guide_still_url(&entry.series_id, entry.season_number, entry.number)
        }
        EpisodeArt::Guide(_) => {
            guide_thumb_url(&entry.series_id, entry.season_number, entry.number)
        }
    }
}

fn non_nil(list: Vec<String>) -> Vec<String> {
    list
}

fn optional(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

pub fn poster_url(id: &str) -> String {
    format!("/images/movies/{id}/poster")
}

pub fn backdrop_url(id: &str) -> String {
    format!("/images/movies/{id}/backdrop")
}

pub fn logo_url(id: &str) -> String {
    format!("/images/movies/{id}/logo")
}

pub fn series_poster_url(id: &str) -> String {
    format!("/images/series/{id}/poster")
}

pub fn series_backdrop_url(id: &str) -> String {
    format!("/images/series/{id}/backdrop")
}

pub fn series_logo_url(id: &str) -> String {
    format!("/images/series/{id}/logo")
}

fn season_poster_url(id: &str) -> String {
    format!("/images/seasons/{id}/poster")
}

fn guide_thumb_url(series_id: &str, season: i64, number: i64) -> String {
    format!("/images/series/{series_id}/episodes/{season}/{number}/thumb")
}

fn guide_still_url(series_id: &str, season: i64, number: i64) -> String {
    format!("/images/series/{series_id}/episodes/{season}/{number}/still")
}

pub fn episode_thumb_url(id: &str) -> String {
    format!("/images/episodes/{id}/thumb")
}

pub fn episode_still_url(id: &str) -> String {
    format!("/images/episodes/{id}/still")
}

// --- request parsing ---------------------------------------------------

/// A 404 `not_found` for `resource` `id`, with the message "<resource> not
/// found".
pub(crate) fn not_found(resource: &'static str, id: &str) -> Failure {
    api::not_found(resource, id, format!("{resource} not found")).into()
}

fn read_failure(error: ReadError) -> Failure {
    match error {
        ReadError::NotFound { resource, id } => not_found(resource, &id),
        ReadError::BadCursor => invalid_cursor(),
        ReadError::Catalog(e) => Failure::internal(e),
        ReadError::Access(e) => Failure::Internal(e),
    }
}

fn invalid_cursor() -> Failure {
    api::invalid_cursor().into()
}

struct ListQuery {
    limit: i64,
    sort: TitleSort,
    after: Option<TitleCursor>,
    search: String,
}

fn parse_list_query(raw: &str, default_sort: TitleSort) -> R<ListQuery> {
    let query = Query::parse(raw)?;
    let limit = parse_limit(query.get("limit"))?;
    let mut sort = default_sort;
    if let Some(value) = query.get("sort") {
        if !value.is_empty() {
            sort = parse_title_sort(value).ok_or_else(|| {
                api::Invalid::new("sort", api::Expected::OneOf, api::Got::Unknown)
                    .allowed([
                        "added_desc",
                        "release_desc",
                        "rating_desc",
                        "episode_added_desc",
                        "episode_aired_desc",
                        "title",
                    ])
                    .error(
                        crate::codes::INVALID_SORT,
                        "sort must be added_desc, release_desc, rating_desc, \
                         episode_added_desc, episode_aired_desc or title",
                    )
            })?;
        }
    }
    let mut after = None;
    if let Some(raw_cursor) = query.get("cursor") {
        if !raw_cursor.is_empty() {
            let cursor = decode_cursor(raw_cursor)?;
            if cursor.sort != sort_as_str(sort) || cursor.valid().is_err() {
                return Err(invalid_cursor());
            }
            after = Some(cursor);
        }
    }
    let search = query.get("q").unwrap_or("").to_string();
    if search.chars().count() > MAX_QUERY_LEN {
        return Err(
            api::Invalid::new("q", api::Expected::String, api::Got::TooLong)
                .max(MAX_QUERY_LEN)
                .error(
                    api::codes::INVALID_QUERY,
                    format!("q must be at most {MAX_QUERY_LEN} characters"),
                )
                .into(),
        );
    }
    Ok(ListQuery {
        limit,
        sort,
        after,
        search,
    })
}

/// The offset paging of `/api/v1/titles`.
struct OffsetPaging {
    offset: i64,
    total: bool,
}

/// Reads `offset`, 0 when absent. An offset with a cursor is refused: a page
/// starts at one or the other.
pub fn parse_offset(query: &Query, has_cursor: bool) -> R<i64> {
    let Some(value) = query.get("offset").filter(|v| !v.is_empty()) else {
        return Ok(0);
    };
    let offset = match value.parse::<i64>() {
        Ok(n) if n >= 0 => n,
        _ => {
            return Err(api::Invalid::new(
                "offset",
                api::Expected::Integer,
                api::Got::of_integer(value),
            )
            .min(0)
            .error(
                crate::codes::INVALID_OFFSET,
                "offset must be a whole number, 0 or more",
            )
            .into())
        }
    };
    if has_cursor {
        return Err(
            api::Invalid::new("offset", api::Expected::Integer, api::Got::Invalid)
                .error(
                    crate::codes::INVALID_OFFSET,
                    "send cursor or offset, not both",
                )
                .into(),
        );
    }
    Ok(offset)
}

/// Reads `offset` (see [`parse_offset`]) and `total`.
fn parse_offset_paging(raw: &str, has_cursor: bool) -> R<OffsetPaging> {
    let query = Query::parse(raw)?;
    let offset = parse_offset(&query, has_cursor)?;
    let total = match query.get("total").unwrap_or("") {
        "" | "false" => false,
        "true" => true,
        _ => {
            return Err(
                api::Invalid::new("total", api::Expected::OneOf, api::Got::Unknown)
                    .allowed(["true", "false"])
                    .error(api::codes::INVALID_QUERY, "total must be true or false")
                    .into(),
            )
        }
    };
    Ok(OffsetPaging { offset, total })
}

fn parse_limit(raw: Option<&str>) -> R<i64> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_LIMIT);
    };
    if raw.is_empty() {
        return Ok(DEFAULT_LIMIT);
    }
    match raw.parse::<i64>() {
        Ok(n) if (1..=MAX_LIMIT).contains(&n) => Ok(n),
        _ => Err(
            api::Invalid::new("limit", api::Expected::Integer, api::Got::of_integer(raw))
                .range(1, MAX_LIMIT)
                .error(
                    api::codes::INVALID_LIMIT,
                    format!("limit must be between 1 and {MAX_LIMIT}"),
                )
                .into(),
        ),
    }
}

/// `looked_up`: whether to leave out the unmatched titles that metadata has not looked up yet.
fn parse_looked_up(query: &Query) -> R<bool> {
    match query.get("looked_up").unwrap_or("") {
        "" | "false" => Ok(false),
        "true" => Ok(true),
        _ => Err(
            api::Invalid::new("looked_up", api::Expected::OneOf, api::Got::Unknown)
                .allowed(["true", "false"])
                .error(api::codes::INVALID_QUERY, "looked_up must be true or false")
                .into(),
        ),
    }
}

/// `requested`: whether to list monitored titles that have no file yet too.
fn parse_requested(query: &Query) -> R<bool> {
    match query.get("requested").unwrap_or("") {
        "" | "false" => Ok(false),
        "true" => Ok(true),
        _ => Err(
            api::Invalid::new("requested", api::Expected::OneOf, api::Got::Unknown)
                .allowed(["true", "false"])
                .error(api::codes::INVALID_QUERY, "requested must be true or false")
                .into(),
        ),
    }
}

fn parse_title_filter(raw: &str) -> R<TitleFilter> {
    let query = Query::parse(raw)?;
    let mut filter = TitleFilter::default();
    let kind = query.get("kind").unwrap_or("");
    match kind {
        "" | TITLE_MOVIE | TITLE_SERIES => filter.kind = kind.to_string(),
        _ => {
            return Err(
                api::Invalid::new("kind", api::Expected::OneOf, api::Got::Unknown)
                    .allowed([TITLE_MOVIE, TITLE_SERIES])
                    .error(api::codes::INVALID_KIND, "kind must be movie or series")
                    .into(),
            );
        }
    }
    let libraries = query.all("library_id");
    if libraries.len() > MAX_LIBRARY_FILTER {
        return Err(
            api::Invalid::new("library_id", api::Expected::List, api::Got::TooLong)
                .max(MAX_LIBRARY_FILTER)
                .error(
                    crate::codes::INVALID_LIBRARY_ID,
                    format!("at most {MAX_LIBRARY_FILTER} library_id values"),
                )
                .into(),
        );
    }
    for id in &libraries {
        if id.is_empty() {
            return Err(
                api::Invalid::new("library_id", api::Expected::String, api::Got::Missing)
                    .error(
                        crate::codes::INVALID_LIBRARY_ID,
                        "library_id must not be empty",
                    )
                    .into(),
            );
        }
    }
    filter.library_ids = libraries;
    filter.include_wanted = parse_requested(&query)?;
    filter.looked_up = parse_looked_up(&query)?;
    if let Some(raw_year) = query.get("year") {
        if !raw_year.is_empty() {
            match raw_year.parse::<i64>() {
                Ok(year) if (1..=9999).contains(&year) => filter.year = year,
                _ => {
                    return Err(api::Invalid::new(
                        "year",
                        api::Expected::Year,
                        api::Got::of_integer(raw_year),
                    )
                    .range(1, 9999)
                    .error(crate::codes::INVALID_YEAR, "year must be a four-digit year")
                    .into())
                }
            }
        }
    }
    for (name, code, value) in [
        ("tag", crate::codes::INVALID_TAG, query.get("tag")),
        ("genre", crate::codes::INVALID_GENRE, query.get("genre")),
        (
            "collection_id",
            crate::codes::INVALID_COLLECTION_ID,
            query.get("collection_id"),
        ),
    ] {
        let value = value.unwrap_or("");
        if value.chars().count() > MAX_QUERY_LEN {
            return Err(
                api::Invalid::new(name, api::Expected::String, api::Got::TooLong)
                    .max(MAX_QUERY_LEN)
                    .error(
                        code,
                        format!("{name} must be at most {MAX_QUERY_LEN} characters"),
                    )
                    .into(),
            );
        }
        match name {
            "tag" => filter.tag = value.to_string(),
            "genre" => filter.genre = value.to_string(),
            _ => filter.collection_id = value.to_string(),
        }
    }
    Ok(filter)
}

#[derive(Serialize, Deserialize)]
struct CursorPayload {
    sort: String,
    key: String,
    id: String,
}

fn encode_cursor(sort: &str, key: &str, id: &str) -> String {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    let payload = CursorPayload {
        sort: sort.to_string(),
        key: key.to_string(),
        id: id.to_string(),
    };
    let raw = serde_json::to_vec(&payload).unwrap_or_default();
    URL_SAFE_NO_PAD.encode(raw)
}

fn decode_cursor(raw: &str) -> R<TitleCursor> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    let decoded = URL_SAFE_NO_PAD.decode(raw).map_err(|_| invalid_cursor())?;
    let payload: CursorPayload = serde_json::from_slice(&decoded).map_err(|_| invalid_cursor())?;
    Ok(TitleCursor {
        sort: payload.sort,
        key: payload.key,
        id: payload.id,
    })
}

// --- caching -----------------------------------------------------------

/// Names the fields of a listed title, for [`title_etag`]. Change it when an
/// answer gets a field that a client's stored copy does not have.
const TITLE_SHAPE: &[u8] = b"user_state,replay\n";

/// The ETag of a title or row response: the route, its query, the user with
/// the count of their progress changes, and the stamp of each library in
/// scope. Any change to those changes the tag.
///
/// [`TITLE_SHAPE`] is in it too: a copy from before an update that added a
/// field is not current, though no title changed.
fn title_etag(
    path: &str,
    raw_query: &str,
    user: &str,
    revision: i64,
    stamps: &[LibraryStamp],
) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(TITLE_SHAPE);
    // Then the same bytes as Go's `fmt.Fprintf(h, "%s?%s\n", path, rawQuery)`, without
    // building the strings (profile P3).
    hasher.update(path.as_bytes());
    hasher.update(b"?");
    hasher.update(raw_query.as_bytes());
    hasher.update(b"\n");
    let mut decimal = itoa::Buffer::new();
    hasher.update(user.as_bytes());
    hasher.update(b" ");
    hasher.update(decimal.format(revision).as_bytes());
    hasher.update(b"\n");
    for stamp in stamps {
        hasher.update(stamp.id.as_bytes());
        hasher.update(b" ");
        hasher.update(decimal.format(stamp.updated_at).as_bytes());
        hasher.update(b"\n");
    }
    format!("\"{}\"", &hex::encode(hasher.finalize())[..32])
}

fn if_none_match(headers: &http::HeaderMap, etag: &str) -> bool {
    for header in headers.get_all(header::IF_NONE_MATCH) {
        let Ok(text) = header.to_str() else {
            continue;
        };
        for tag in text.split(',') {
            let tag = tag.trim();
            let tag = tag.strip_prefix("W/").unwrap_or(tag);
            if tag == "*" || tag == etag {
                return true;
            }
        }
    }
    false
}

// --- shortcuts helpers -------------------------------------------------

fn check_shortcut(
    name: Option<String>,
    filter: Option<&ShortcutFilter>,
    position: Option<i64>,
) -> R<Option<String>> {
    let name = match name {
        Some(name) => {
            let trimmed = name.trim().to_string();
            let count = trimmed.chars().count();
            if count == 0 || count > MAX_SHORTCUT_NAME {
                let got = if count == 0 {
                    api::Got::Missing
                } else {
                    api::Got::TooLong
                };
                return Err(api::Invalid::new("name", api::Expected::String, got)
                    .range(1, MAX_SHORTCUT_NAME)
                    .error(
                        api::codes::INVALID_NAME,
                        format!("name must be 1 to {MAX_SHORTCUT_NAME} characters"),
                    )
                    .into());
            }
            Some(trimmed)
        }
        None => None,
    };
    if let Some(filter) = filter {
        // The filter's validation is the title filter's.
        let mut query = String::new();
        let mut push = |key: &str, value: &str| {
            if !value.is_empty() {
                if !query.is_empty() {
                    query.push('&');
                }
                query.push_str(key);
                query.push('=');
                query.push_str(&encode_component(value));
            }
        };
        push("kind", &filter.kind);
        for id in &filter.library_id {
            push("library_id", id);
        }
        push("tag", &filter.tag);
        push("genre", &filter.genre);
        if filter.year != 0 {
            push("year", &filter.year.to_string());
        }
        push("collection_id", &filter.collection_id);
        parse_title_filter(&query)?;
    }
    if let Some(position) = position {
        if !(0..=MAX_POSITION).contains(&position) {
            return Err(api::Invalid::new(
                "position",
                api::Expected::Integer,
                api::Got::OutOfRange,
            )
            .range(0, MAX_POSITION)
            .error(
                crate::codes::INVALID_POSITION,
                format!("position must be between 0 and {MAX_POSITION}"),
            )
            .into());
        }
    }
    Ok(name)
}

fn encode_component(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn stored_filter(filter: &ShortcutFilter) -> R<String> {
    let mut filter = filter.clone();
    if filter.library_id.is_empty() {
        filter.library_id = Vec::new();
    }
    serde_json::to_string(&filter)
        .map_err(|e| Failure::internal(Error::Message(format!("shortcut filter: {e}"))))
}

fn shortcut_json(shortcut: &Shortcut) -> R<ShortcutJson> {
    let mut filter: ShortcutFilter = serde_json::from_str(&shortcut.filter)
        .map_err(|e| Failure::internal(Error::Message(format!("shortcut filter: {e}"))))?;
    if filter.library_id.is_empty() {
        filter.library_id = Vec::new();
    }
    Ok(ShortcutJson {
        id: shortcut.id.clone(),
        name: shortcut.name.clone(),
        filter,
        pinned: shortcut.pinned,
        position: shortcut.position,
    })
}

// --- images ------------------------------------------------------------

/// Serves bytes the way Go's `http.ServeContent` does for these images: a strong
/// ETag, `Last-Modified`, single byte ranges, `If-None-Match` and `HEAD`.
fn serve_content(
    request: &Request,
    bytes: Vec<u8>,
    content_type: &'static str,
    etag: &str,
    modified: Timestamp,
) -> Response {
    let size = bytes.len();
    let response = |status: StatusCode| {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = status;
        response
    };
    if !modified.is_zero() {
        if let Some(since) = if_modified_since(request.headers()) {
            if modified.0 / 1000 <= since {
                let mut not_modified = response(StatusCode::NOT_MODIFIED);
                set_headers(&mut not_modified, content_type, etag, modified);
                return not_modified;
            }
        }
    }
    if if_none_match(request.headers(), etag) {
        let mut not_modified = response(StatusCode::NOT_MODIFIED);
        set_headers(&mut not_modified, content_type, etag, modified);
        return not_modified;
    }
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| parse_range(value, size as u64));
    let head = request.method() == Method::HEAD;
    match range {
        Some(Ok((start, end))) => {
            let length = end - start + 1;
            let mut response = Response::new(if head {
                Body::empty()
            } else {
                Body::from(bytes[start as usize..=end as usize].to_vec())
            });
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            set_headers(&mut response, content_type, etag, modified);
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {start}-{end}/{size}"))
                    .unwrap_or(HeaderValue::from_static("bytes */*")),
            );
            response.headers_mut().insert(
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&length.to_string()).unwrap_or(HeaderValue::from_static("0")),
            );
            response
        }
        Some(Err(())) => {
            let mut response = response(StatusCode::RANGE_NOT_SATISFIABLE);
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{size}"))
                    .unwrap_or(HeaderValue::from_static("bytes */*")),
            );
            response
        }
        None => {
            let mut response = Response::new(if head {
                Body::empty()
            } else {
                Body::from(bytes)
            });
            set_headers(&mut response, content_type, etag, modified);
            response.headers_mut().insert(
                header::CONTENT_LENGTH,
                HeaderValue::from_str(&size.to_string()).unwrap_or(HeaderValue::from_static("0")),
            );
            response
                .headers_mut()
                .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            response
        }
    }
}

fn set_headers(
    response: &mut Response,
    content_type: &'static str,
    etag: &str,
    modified: Timestamp,
) {
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(value) = HeaderValue::from_str(etag) {
        response.headers_mut().insert(header::ETAG, value);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(IMAGE_CACHE_CONTROL),
    );
    if !modified.is_zero() {
        if let Ok(value) = HeaderValue::from_str(&moss_platform::timestamp::http_time(modified)) {
            response.headers_mut().insert(header::LAST_MODIFIED, value);
        }
    }
}

/// Parses `bytes=start-end`, `bytes=start-` and `bytes=-suffix`. `Err` is an
/// unsatisfiable range.
fn parse_range(value: &str, size: u64) -> Option<std::result::Result<(u64, u64), ()>> {
    let spec = value.strip_prefix("bytes=")?;
    if spec.contains(',') {
        // Multiple ranges are not reproduced: answer the whole file.
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    if start.is_empty() {
        let suffix: u64 = end.parse().ok()?;
        if suffix == 0 || size == 0 {
            return Some(Err(()));
        }
        let start = size.saturating_sub(suffix);
        return Some(Ok((start, size - 1)));
    }
    let start: u64 = start.parse().ok()?;
    if start >= size {
        return Some(Err(()));
    }
    if end.is_empty() {
        return Some(Ok((start, size - 1)));
    }
    let end: u64 = end.parse().ok()?;
    if end < start {
        return Some(Err(()));
    }
    Some(Ok((start, end.min(size - 1))))
}

fn if_modified_since(headers: &http::HeaderMap) -> Option<i64> {
    let value = headers.get(header::IF_MODIFIED_SINCE)?.to_str().ok()?;
    parse_http_time(value)
}

/// Parses Go's `http.TimeFormat` into Unix seconds.
fn parse_http_time(value: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = MONTHS.iter().position(|m| *m == parts[2])? as i64 + 1;
    let year: i64 = parts[3].parse().ok()?;
    let time: Vec<&str> = parts[4].split(':').collect();
    if time.len() != 3 {
        return None;
    }
    let (hour, minute, second): (i64, i64, i64) = (
        time[0].parse().ok()?,
        time[1].parse().ok()?,
        time[2].parse().ok()?,
    );
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod title_tests {
    #[test]
    fn row_titles_are_in_title_case() {
        moss_platform::title_case::assert_title_case(super::ROW_TEMPLATES.iter().map(|t| t.title));
    }
}
