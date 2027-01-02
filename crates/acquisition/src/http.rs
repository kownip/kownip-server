//! The request routes.
//!
//! Signed-in users:
//! - `POST /api/v1/requests`: ask for a film or for seasons or episodes of
//!   a show.
//! - `GET /api/v1/requests/options?metadata_id=`: what the caller may pick
//!   when requesting a title, with the defaults.
//! - `GET /api/v1/requests`: my requests (`?all=true`: everyone's, for an
//!   administrator; `?state=` a comma list of states; `?limit=`).
//! - `GET /api/v1/requests/{id}`, `DELETE /api/v1/requests/{id}` (cancel).
//! - `GET /images/requests/{id}/{poster|backdrop|logo}`: the requested
//!   title's art (`?w=` a width variant), to the requester and
//!   administrators, like the request itself.
//! - `GET /api/v1/titles/{id}/acquisition`: the open requests and downloads
//!   of a title (see [`Handler::title_acquisition`]).
//!
//! Administrators:
//! - `POST /api/v1/admin/requests/{id}/approve`, `.../decline`,
//!   `.../search`.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::activity::{Activity, Live, Look};
use super::grab::{protocol_key, state as grab_state, GrabRecord, TitleCheck};
use super::import::Target;
use super::redownload::researching;
use super::requests::{
    state as req_state, Actor, Coverage, ListFilter, NewRequest, RequestError, RequestRecord,
    Requests, TitleOptions, MONITOR_VALUES, RESEARCH_AFTER,
};
use super::titles::{MINIMUM_AVAILABILITY, MONITOR_NEW_SEASONS, SERIES_TYPES};
use moss_accounts::permissions::{self, REQUEST_ADVANCED};
use moss_catalog::tables::TitleTable;
use moss_platform::api::{self, Expected, Failure, Got, Invalid, Level};
use moss_platform::identity::{self, CurrentUser, User};
use moss_platform::timestamp::Timestamp;

/// The body of a new request.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewBody {
    #[serde(default)]
    metadata_id: String,
    #[serde(default)]
    library_id: String,
    #[serde(default)]
    profile_id: Option<String>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episodes: Vec<u32>,
    #[serde(default)]
    seasons: Vec<u32>,
    // The advanced fields: they need the `request_advanced` permission.
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    search: Option<bool>,
    #[serde(default)]
    monitor: Option<String>,
    #[serde(default)]
    monitor_new_seasons: Option<String>,
    #[serde(default)]
    series_type: Option<String>,
    #[serde(default)]
    minimum_availability: Option<String>,
}

impl NewBody {
    /// The first advanced field the body sets, if any.
    fn advanced_field(&self) -> Option<&'static str> {
        [
            ("profile_id", self.profile_id.is_some()),
            ("client_id", self.client_id.is_some()),
            ("tags", self.tags.is_some()),
            ("folder", self.folder.is_some()),
            ("search", self.search.is_some()),
            ("monitor", self.monitor.is_some()),
            ("monitor_new_seasons", self.monitor_new_seasons.is_some()),
            ("series_type", self.series_type.is_some()),
            ("minimum_availability", self.minimum_availability.is_some()),
        ]
        .into_iter()
        .find(|(_, set)| *set)
        .map(|(field, _)| field)
    }
}

/// `value` when it is one of `allowed`, else a 400 on `field`.
fn one_of(
    field: &'static str,
    value: Option<String>,
    allowed: &'static [&'static str],
) -> Result<Option<String>, Failure> {
    match value {
        None => Ok(None),
        Some(v) if allowed.contains(&v.as_str()) => Ok(Some(v)),
        Some(v) => Err(Invalid::new(field, Expected::OneOf, Got::Unknown)
            .allowed(allowed.iter().copied())
            .error(
                crate::codes::INVALID_REQUEST,
                format!("{field} {v:?} is not one of {}", allowed.join(", ")),
            )
            .into()),
    }
}

/// The body of a decline.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclineBody {
    #[serde(default)]
    reason: Option<String>,
}

/// A request as the routes show it.
#[derive(Serialize)]
struct RequestView<'a> {
    id: &'a str,
    user_id: &'a str,
    /// The requester's display name; `None` when the user is gone.
    requested_by: Option<String>,
    metadata_id: &'a str,
    /// The title's name and year; `None` when the title is gone.
    title: Option<String>,
    year: Option<u16>,
    kind: &'a str,
    library_id: &'a str,
    /// The film or series of the request's library that holds the title
    /// (the title page's id); `None` while the library has none.
    title_id: Option<String>,
    profile_id: &'a str,
    season: Option<u32>,
    episodes: &'a [u32],
    state: &'a str,
    reason: Option<&'a str>,
    grab_id: Option<&'a str>,
    approved_by: Option<&'a str>,
    searched_at: Option<Timestamp>,
    created_at: Timestamp,
    updated_at: Timestamp,
    /// The options the request was made with.
    options: &'a TitleOptions,
    /// Whether the request is being searched now.
    searching: bool,
    /// The `request-search` job that searched it last (or searches it now).
    job_id: Option<&'a str>,
    /// Aired episodes asked for; `None` for a film or a title not in its
    /// library.
    episodes_total: Option<u32>,
    /// Those with a live file or an imported grab of the request.
    episodes_covered: Option<u32>,
    /// When the sweep searches a `wanted` request again; `None` otherwise.
    next_search_at: Option<Timestamp>,
    /// The request image routes of the title's stored art; absent until
    /// the image is downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backdrop_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    logo_url: Option<String>,
}

/// Names to show with requests: titles by metadata id, users by id, and
/// what each request has by request id.
#[derive(Default)]
struct Names {
    titles: std::collections::HashMap<String, (String, Option<u16>)>,
    users: std::collections::HashMap<String, String>,
    coverage: std::collections::HashMap<String, Coverage>,
    /// The library title of each request, by request id.
    title_ids: std::collections::HashMap<String, String>,
    /// The art kinds stored for each title, by metadata id.
    art: std::collections::HashMap<String, Vec<String>>,
}

fn view<'a>(r: &'a RequestRecord, names: &Names, searching: bool) -> RequestView<'a> {
    let title = names.titles.get(&r.metadata_id);
    let art = |kind: &str| {
        names
            .art
            .get(&r.metadata_id)
            .is_some_and(|kinds| kinds.iter().any(|k| k == kind))
            .then(|| format!("/images/requests/{}/{kind}", r.id))
    };
    RequestView {
        id: &r.id,
        user_id: &r.user_id,
        requested_by: names.users.get(&r.user_id).cloned(),
        metadata_id: &r.metadata_id,
        title: title.map(|t| t.0.clone()),
        year: title.and_then(|t| t.1),
        kind: &r.kind,
        library_id: &r.library_id,
        title_id: names.title_ids.get(&r.id).cloned(),
        profile_id: &r.profile_id,
        season: r.season,
        episodes: &r.episodes,
        state: &r.state,
        reason: r.reason.as_deref(),
        grab_id: r.grab_id.as_deref(),
        approved_by: r.approved_by.as_deref(),
        searched_at: r.searched_at,
        created_at: r.created_at,
        updated_at: r.updated_at,
        options: &r.options,
        searching,
        job_id: r.job_id.as_deref(),
        episodes_total: names.coverage.get(&r.id).map(|c| c.total),
        episodes_covered: names.coverage.get(&r.id).map(|c| c.covered),
        next_search_at: next_search_at(r),
        poster_url: art(moss_catalog::IMAGE_POSTER),
        backdrop_url: art(moss_catalog::IMAGE_BACKDROP),
        logo_url: art(moss_catalog::IMAGE_LOGO),
    }
}

fn invalid(field: &'static str, got: Got, message: impl Into<String>) -> Failure {
    Invalid::new(field, Expected::String, got)
        .error(crate::codes::INVALID_REQUEST, message)
        .into()
}

fn map_error(id: &str) -> impl Fn(RequestError) -> Failure + '_ {
    move |e| match e {
        RequestError::NoTitle => invalid("metadata_id", Got::Unknown, "no such title"),
        RequestError::NoLibrary => invalid("library_id", Got::Unknown, "no such library"),
        RequestError::NoProfile => invalid("profile_id", Got::Unknown, "no such quality profile"),
        RequestError::Mismatch(m) => invalid("metadata_id", Got::Mismatch, m),
        RequestError::NotFound => api::not_found("request", id, "request not found").into(),
        RequestError::WrongState(s) => {
            api::conflict(crate::codes::REQUEST_STATE, format!("the request is {s}"))
                .with_details(json!({ "state": s }))
                .into()
        }
        RequestError::Invalid(field, m) => invalid(field, Got::Invalid, m),
        RequestError::FolderTaken(folder) => api::conflict(
            crate::codes::FOLDER_TAKEN,
            format!("the library already holds a folder {folder:?} with other files"),
        )
        .with_details(json!({ "field": "folder", "path": folder }))
        .into(),
        RequestError::Exists { id: request_id, .. } => api::conflict(
            crate::codes::REQUEST_EXISTS,
            "the film already has an open request in that library",
        )
        .with_details(json!({ "request_id": request_id }))
        .into(),
        RequestError::Store(_) => Failure::internal(e),
    }
}

/// 409 `request_exists` for a caller who may not learn whose request it is,
/// or which: it is asked for already, and that is all.
fn asked_already() -> Failure {
    api::conflict(
        crate::codes::REQUEST_EXISTS,
        "it is already requested in that library",
    )
    .into()
}

fn actor(user: User) -> Actor {
    Actor {
        id: user.id,
        is_admin: user.is_admin,
    }
}

/// The provider ids of a title, to find the downloads for it.
#[derive(Debug, Default)]
struct TitleIds {
    /// True for a film, false for a show.
    movie: bool,
    tmdb_id: Option<u32>,
    tvdb_id: Option<u32>,
    imdb_id: Option<String>,
}

impl TitleIds {
    /// Whether the grab `target` is for this title: the same kind and at
    /// least one equal provider id.
    fn matches(&self, target: &Target) -> bool {
        let (movie, tmdb, tvdb, imdb) = match target {
            Target::Movie {
                tmdb_id, imdb_id, ..
            } => (true, tmdb_id, &None, imdb_id),
            Target::Episode {
                tmdb_id,
                tvdb_id,
                imdb_id,
                ..
            } => (false, tmdb_id, tvdb_id, imdb_id),
        };
        if movie != self.movie {
            return false;
        }
        let same = |a: &Option<u32>, b: &Option<u32>| a.is_some() && a == b;
        same(&self.tmdb_id, tmdb)
            || same(&self.tvdb_id, tvdb)
            || matches!((&self.imdb_id, imdb), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
    }

    /// Fills the ids that are not set from the catalog's `external_ids`.
    fn fill(&mut self, ids: &std::collections::HashMap<String, String>) {
        if self.tmdb_id.is_none() {
            self.tmdb_id = ids.get("tmdb").and_then(|v| v.parse().ok());
        }
        if self.tvdb_id.is_none() {
            self.tvdb_id = ids.get("tvdb").and_then(|v| v.parse().ok());
        }
        if self.imdb_id.is_none() {
            self.imdb_id = ids.get("imdb").filter(|v| v.starts_with("tt")).cloned();
        }
    }
}

/// An open request for a title, as the acquisition route shows it.
#[derive(Serialize)]
struct AcquisitionRequest<'a> {
    id: &'a str,
    state: &'a str,
    user_id: &'a str,
    requested_by: Option<String>,
    mine: bool,
    created_at: Timestamp,
    searched_at: Option<Timestamp>,
    /// Whether the request is being searched now.
    searching: bool,
    /// The last search's outcome while `wanted` (why nothing was grabbed).
    reason: Option<&'a str>,
    /// When the sweep searches a `wanted` request again; `None` otherwise.
    next_search_at: Option<Timestamp>,
    /// The `request-search` job that searched it last (or searches it now).
    job_id: Option<&'a str>,
    /// Aired episodes asked for; `None` for a film or a title not in its
    /// library.
    episodes_total: Option<u32>,
    /// Those with a live file or an imported grab of the request.
    episodes_covered: Option<u32>,
}

/// An open download for a title, as the acquisition route shows it.
#[derive(Serialize)]
struct AcquisitionGrab<'a> {
    id: &'a str,
    state: &'a str,
    release_title: &'a str,
    indexer_name: Option<String>,
    client_name: &'a str,
    protocol: &'static str,
    size: Option<u64>,
    quality: Option<&'a str>,
    /// The quality's display name, beside its key.
    quality_name: Option<&'static str>,
    created_at: Timestamp,
    /// When the grab was imported; `None` unless its state is `imported`.
    imported_at: Option<Timestamp>,
    message: Option<&'a str>,
    other_title: bool,
    live: Option<Live<'a>>,
    client_error: Option<String>,
    can_pause: bool,
    episodes: Vec<u32>,
    /// The grab failed and its items are being searched again now.
    researching: bool,
}

/// Whether the acquisition route leaves `g`'s client unasked: every grab
/// that is not active (an imported grab, or a failed or removed one shown
/// while it is searched again).
fn done_with_client(g: &GrabRecord) -> bool {
    !grab_state::ACTIVE.contains(&g.state.as_str())
}

/// The episode numbers a grab holds, lowest first: those its target lists,
/// else those its release name holds. A target with no episodes whose
/// release names no episode (a season pack) holds every episode of the
/// season, as `episode_counts` (season number to episode count from the
/// stored guide) says. Listed episodes count for the season of the part
/// (`part`; `None`: the target's season). Empty for a film, for a release
/// numbered only by absolute episode, and when the guide does not know the
/// season.
fn grab_episodes(
    g: &GrabRecord,
    part: Option<u32>,
    episode_counts: &std::collections::HashMap<(String, u32), u32>,
) -> Vec<u32> {
    let target = g
        .target
        .as_ref()
        .and_then(|t| serde_json::from_value::<Target>(t.clone()).ok());
    let Some(Target::Episode {
        library_id,
        season,
        episodes,
        ..
    }) = target
    else {
        return Vec::new();
    };
    let mut out: Vec<u32> = if !episodes.is_empty() {
        episodes
            .iter()
            .filter(|e| e.season.unwrap_or(season) == part.unwrap_or(season))
            .map(|e| e.number)
            .collect()
    } else {
        let named = moss_release::parse(&g.release_title).episodes;
        if !named.episodes.is_empty() {
            if named.seasons.first().is_some_and(|s| *s != season) {
                Vec::new()
            } else {
                named.episodes
            }
        } else if named.absolute.is_empty() {
            (1..=episode_counts
                .get(&(library_id, season))
                .copied()
                .unwrap_or(0))
                .collect()
        } else {
            Vec::new()
        }
    };
    out.sort_unstable();
    out.dedup();
    out
}

/// One part of a title: a film, a season or some episodes of a season.
#[derive(Serialize)]
struct AcquisitionItem<'a> {
    season: Option<u32>,
    episodes: Vec<u32>,
    request: Option<AcquisitionRequest<'a>>,
    grab: Option<AcquisitionGrab<'a>>,
}

fn facts_error(e: String) -> Failure {
    Failure::internal(RequestError::Store(e))
}

/// A part of a title before it is shown: its request, its grab, the
/// season and the episodes.
type Part<'a> = (
    Option<&'a RequestRecord>,
    Option<&'a GrabRecord>,
    Option<u32>,
    Vec<u32>,
);

/// The order of the items: films first, then by season, then by the
/// lowest episode (a whole season first).
fn item_order(a: &AcquisitionItem, b: &AcquisitionItem) -> std::cmp::Ordering {
    let key = |i: &AcquisitionItem| (i.season, i.episodes.iter().min().copied());
    key(a).cmp(&key(b))
}

/// Serves the request routes.
pub struct Handler {
    requests: Arc<Requests>,
    permissions: Option<permissions::Store>,
    access: Option<Arc<dyn identity::Access>>,
    client_http: reqwest::Client,
    /// Serves the requested titles' art; `None` registers no image routes.
    images: Option<Arc<moss_catalog::browse::Handler>>,
}

impl Handler {
    /// A handler over `requests`. Without [`Self::with_permissions`] only
    /// administrators have `request_advanced`.
    pub fn new(requests: Arc<Requests>) -> Handler {
        Handler {
            requests,
            permissions: None,
            access: None,
            client_http: moss_download::http_client(),
            images: None,
        }
    }

    /// Limits catalog-id resolution to libraries the caller may see.
    pub fn with_access(mut self, access: Option<Arc<dyn identity::Access>>) -> Handler {
        self.access = access;
        self
    }

    /// Serves the request image routes from the images `images` reads.
    pub fn with_images(mut self, images: Arc<moss_catalog::browse::Handler>) -> Handler {
        self.images = Some(images);
        self
    }

    /// Asks the download clients with `http` (tests use a fake).
    pub fn with_client_http(mut self, http: reqwest::Client) -> Handler {
        self.client_http = http;
        self
    }

    /// Reads users' permissions from `store`.
    pub fn with_permissions(mut self, store: permissions::Store) -> Handler {
        self.permissions = Some(store);
        self
    }

    /// Whether `actor` has `request_advanced`.
    async fn advanced(&self, actor: &Actor) -> Result<bool, Failure> {
        if actor.is_admin {
            return Ok(true);
        }
        match &self.permissions {
            Some(store) => store
                .has(&actor.id, false, REQUEST_ADVANCED)
                .await
                .map_err(Failure::internal),
            None => Ok(false),
        }
    }

    /// The names shown with `records`.
    async fn names(&self, records: &[RequestRecord]) -> Result<Names, Failure> {
        let ids: Vec<&str> = records.iter().map(|r| r.metadata_id.as_str()).collect();
        let request_ids: Vec<&str> = records.iter().map(|r| r.id.as_str()).collect();
        Ok(Names {
            titles: self.requests.title_names(&ids).await,
            users: self
                .requests
                .store()
                .user_names()
                .await
                .map_err(Failure::internal)?,
            coverage: self.coverage(records).await,
            title_ids: self
                .requests
                .store()
                .title_ids(&request_ids)
                .await
                .map_err(Failure::internal)?,
            art: self
                .requests
                .title_art(&ids)
                .await
                .map_err(|e| Failure::Internal(e.into()))?,
        })
    }

    /// What each of `records` has, by request id (series in their library
    /// only).
    async fn coverage(
        &self,
        records: &[RequestRecord],
    ) -> std::collections::HashMap<String, Coverage> {
        let mut out = std::collections::HashMap::new();
        for r in records {
            if let Some(c) = self.requests.coverage(r).await {
                out.insert(r.id.clone(), c);
            }
        }
        out
    }

    /// One request as the routes show it.
    async fn one(&self, status: StatusCode, r: &RequestRecord) -> Result<Response, Failure> {
        let names = self.names(std::slice::from_ref(r)).await?;
        Ok(api::write_json(
            status,
            &view(r, &names, self.requests.is_searching(&r.id)),
        ))
    }

    /// Registers the routes on `mux`.
    pub fn routes(self, mux: &mut api::Mux) {
        let images = self.images.clone();
        let mut routes = api::routes(mux, Arc::new(self));
        routes
            .add("POST /api/v1/requests", Level::User, create)
            .add("GET /api/v1/requests/options", Level::User, options)
            .add("GET /api/v1/requests", Level::User, list)
            .add("GET /api/v1/requests/{id}", Level::User, get)
            .add("DELETE /api/v1/requests/{id}", Level::User, cancel)
            .add(
                "GET /api/v1/titles/{id}/acquisition",
                Level::User,
                title_acquisition,
            )
            .add(
                "POST /api/v1/admin/requests/{id}/approve",
                Level::Admin,
                approve,
            )
            .add(
                "POST /api/v1/admin/requests/{id}/decline",
                Level::Admin,
                decline,
            )
            .add(
                "POST /api/v1/admin/requests/{id}/search",
                Level::Admin,
                search,
            );
        // Under /images with the other art (cached and sized the same way),
        // but served here: who may see it is the request's rule, which this
        // handler owns.
        let Some(images) = images else {
            return;
        };
        for (pattern, kind) in [
            (
                "GET /images/requests/{id}/poster",
                moss_catalog::IMAGE_POSTER,
            ),
            (
                "GET /images/requests/{id}/backdrop",
                moss_catalog::IMAGE_BACKDROP,
            ),
            ("GET /images/requests/{id}/logo", moss_catalog::IMAGE_LOGO),
        ] {
            let images = Arc::clone(&images);
            routes.add(
                pattern,
                Level::User,
                move |h: State<Arc<Handler>>, user: CurrentUser, id: Path<String>, r: Request| {
                    image(h, user, id, r, images, kind)
                },
            );
        }
    }

    /// The catalog id `id` (a `movies` or `series` row in a visible library,
    /// else a `titles_metadata` row) as the requests' metadata id and the
    /// provider ids. Returns `None` when `id` names a catalog title in a
    /// library `user` cannot see, or when no title has the id.
    async fn resolve_title(
        &self,
        user: &User,
        id: &str,
    ) -> Result<Option<(Option<String>, TitleIds)>, Failure> {
        let db = self.requests.store().db();
        let tables = [
            (TitleTable::Movies, moss_catalog::OWNER_MOVIE, true),
            (TitleTable::Series, moss_catalog::OWNER_SERIES, false),
        ];
        // Direct catalog ids must belong to a library the user may see;
        // guide rows may resolve across visible links only.
        let mut catalog: Option<(String, &str, bool, Option<String>)> = None;
        for (table, owner, movie) in tables {
            let sql = format!(
                "SELECT id, library_id, metadata_id FROM {} WHERE id = ? ORDER BY id LIMIT 1",
                table.as_sql()
            );
            let row = db
                .query(&sql)
                .bind(id)
                .fetch_optional(&db)
                .await
                .map_err(Failure::internal)?;
            if let Some(row) = row {
                let row_id: String = row.get("id").map_err(Failure::internal)?;
                let library_id: String = row.get("library_id").map_err(Failure::internal)?;
                let allowed = identity::can_see(Some(user), self.access.as_deref(), &library_id)
                    .await
                    .map_err(Failure::Internal)?;
                if !allowed {
                    return Ok(None);
                }
                let metadata_id: Option<String> =
                    row.get("metadata_id").map_err(Failure::internal)?;
                catalog = Some((row_id, owner, movie, metadata_id));
                break;
            }
        }
        if catalog.is_none() {
            let visible = identity::visible(Some(user), self.access.as_deref())
                .await
                .map_err(Failure::Internal)?;
            for (table, owner, movie) in tables {
                let sql = format!(
                    "SELECT id, library_id, metadata_id FROM {} WHERE metadata_id = ? ORDER BY id",
                    table.as_sql()
                );
                let rows = db
                    .query(&sql)
                    .bind(id)
                    .fetch_all(&db)
                    .await
                    .map_err(Failure::internal)?;
                for row in rows {
                    let library_id: String = row.get("library_id").map_err(Failure::internal)?;
                    if !visible(&library_id) {
                        continue;
                    }
                    let row_id: String = row.get("id").map_err(Failure::internal)?;
                    let metadata_id: Option<String> =
                        row.get("metadata_id").map_err(Failure::internal)?;
                    catalog = Some((row_id, owner, movie, metadata_id));
                    break;
                }
                if catalog.is_some() {
                    break;
                }
            }
        }
        let metadata_id = match &catalog {
            Some((_, _, _, m)) => m.clone(),
            None => Some(id.to_string()),
        };
        let facts = match &metadata_id {
            Some(m) => self.requests.title_facts(m).await.map_err(facts_error)?,
            None => None,
        };
        let mut ids = match (&facts, &catalog) {
            (Some(f), _) => TitleIds {
                movie: f.kind == moss_catalog::TITLE_MOVIE,
                tmdb_id: f.tmdb_id,
                tvdb_id: f.tvdb_id,
                imdb_id: f.imdb_id.clone(),
            },
            (None, Some((_, _, movie, _))) => TitleIds {
                movie: *movie,
                ..TitleIds::default()
            },
            (None, None) => return Ok(None),
        };
        if let Some((row_id, owner, _, _)) = &catalog {
            let rows = db
                .query("SELECT provider, external_id FROM external_ids WHERE owner_kind = ? AND owner_id = ?")
                .bind(*owner)
                .bind(row_id.as_str())
                .fetch_all(&db)
                .await
                .map_err(Failure::internal)?;
            let mut found = std::collections::HashMap::new();
            for row in &rows {
                let provider: String = row.get("provider").map_err(Failure::internal)?;
                let value: String = row.get("external_id").map_err(Failure::internal)?;
                found.insert(provider, value);
            }
            ids.fill(&found);
        }
        Ok(Some((metadata_id, ids)))
    }
}

async fn create(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let body: NewBody = api::decode_json(request).await?;
    let metadata_id = body.metadata_id.trim().to_string();
    if metadata_id.is_empty() {
        return Err(invalid(
            "metadata_id",
            Got::Missing,
            "metadata_id is required",
        ));
    }
    if let Some(field) = body.advanced_field() {
        if !h.advanced(&actor).await? {
            return Err(api::error(
                crate::codes::MISSING_PERMISSION,
                format!("{field} needs the {REQUEST_ADVANCED} permission"),
            )
            .with_details(json!({ "permission": REQUEST_ADVANCED, "field": field }))
            .into());
        }
    }
    let library_id = body.library_id.trim().to_string();
    if body.episodes.len() > 1000 {
        return Err(invalid("episodes", Got::TooLong, "at most 1000 episodes"));
    }
    if body.seasons.len() > 1000 {
        return Err(invalid("seasons", Got::TooLong, "at most 1000 seasons"));
    }
    if !body.episodes.is_empty() && body.season.is_none() {
        return Err(invalid(
            "season",
            Got::Missing,
            "episodes need their season",
        ));
    }
    let folder = match body.folder {
        None => None,
        Some(folder) => {
            if let Some(problem) = moss_release::naming::folder::folder_name_problem(&folder) {
                let got = if folder.is_empty() {
                    Got::Missing
                } else if folder.len() > moss_release::naming::folder::MAX_FOLDER_NAME {
                    Got::TooLong
                } else {
                    Got::Malformed
                };
                return Err(Invalid::new("folder", Expected::String, got)
                    .range(1, moss_release::naming::folder::MAX_FOLDER_NAME)
                    .error(crate::codes::INVALID_REQUEST, format!("folder: {problem}"))
                    .into());
            }
            Some(folder)
        }
    };
    let tags = match body.tags {
        None => Vec::new(),
        Some(tags) => super::tags::check(crate::codes::INVALID_REQUEST, "tags", &tags)?,
    };
    let options = TitleOptions {
        client_id: body
            .client_id
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty()),
        tags,
        folder,
        monitor: one_of("monitor", body.monitor, MONITOR_VALUES)?,
        monitor_new_seasons: one_of(
            "monitor_new_seasons",
            body.monitor_new_seasons,
            MONITOR_NEW_SEASONS,
        )?,
        series_type: one_of("series_type", body.series_type, SERIES_TYPES)?,
        minimum_availability: one_of(
            "minimum_availability",
            body.minimum_availability,
            MINIMUM_AVAILABILITY,
        )?,
        search: body.search.unwrap_or(true),
        ..TitleOptions::default()
    };
    let new = NewRequest {
        metadata_id,
        library_id,
        profile_id: body
            .profile_id
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty()),
        season: body.season,
        episodes: body.episodes,
        seasons: body.seasons,
        options,
    };
    let (made, _task) = h
        .requests
        .create_now(&actor, new)
        .await
        .map_err(|e| match e {
            RequestError::Exists { ref owner, .. } if !actor.is_admin && *owner != actor.id => {
                asked_already()
            }
            e => map_error("")(e),
        })?;
    // A user sees only their own requests. What another's request covers, or
    // took over from this one, is only said to be asked for already.
    let records: Vec<RequestRecord> = made
        .records
        .iter()
        .filter(|r| actor.is_admin || r.user_id == actor.id)
        .cloned()
        .collect();
    if records.is_empty() {
        return Err(asked_already());
    }
    let names = h.names(&records).await?;
    let first = &records[0];
    let mut out = serde_json::to_value(view(first, &names, h.requests.is_searching(&first.id)))
        .map_err(Failure::internal)?;
    if records.len() > 1 {
        let also: Vec<RequestView> = records[1..]
            .iter()
            .map(|r| view(r, &names, h.requests.is_searching(&r.id)))
            .collect();
        out["also_created"] = serde_json::to_value(also).map_err(Failure::internal)?;
    }
    out["searching"] = json!(made.searching);
    // 200 when open requests already covered everything asked.
    let status = if made.changed_any() {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(api::write_json(status, &out))
}

async fn options(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let metadata_id = api::query::query_param(&request, "metadata_id")?
        .map(|m| m.trim().to_string())
        .unwrap_or_default();
    if metadata_id.is_empty() {
        return Err(invalid(
            "metadata_id",
            Got::Missing,
            "metadata_id is required",
        ));
    }
    let advanced = h.advanced(&actor).await?;
    let options = h
        .requests
        .options(&actor, advanced, &metadata_id)
        .await
        .map_err(map_error(""))?;
    Ok(api::write_json(StatusCode::OK, &options))
}

/// GET `/api/v1/requests`: the caller's requests, or everyone's for an
/// administrator with `all=true`, or one user's with `user_id` too (both
/// are ignored for anyone else). `state` (a comma list, repeatable)
/// keeps those states; `limit` caps the items, and `total` counts them
/// before the cap. Exactly `state=pending` (the approval queue) comes
/// oldest first; anything else most recently changed first. `others` is
/// what other users have asked for already (see
/// [`Requests::asked_by_others`]); empty with `all=true`, which lists them.
async fn list(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let query = api::Query::parse(request.uri().query().unwrap_or_default())?;
    let all = query.get("all") == Some("true");
    let mut states: Vec<&str> = Vec::new();
    for raw in query.all("state") {
        for s in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let Some(known) = req_state::ALL.iter().find(|k| **k == s) else {
                return Err(Invalid::new("state", Expected::OneOf, Got::Unknown)
                    .allowed(req_state::ALL)
                    .error(
                        crate::codes::INVALID_STATE,
                        format!("state must be one of {}", req_state::ALL.join(", ")),
                    )
                    .into());
            };
            if !states.contains(known) {
                states.push(known);
            }
        }
    }
    let limit = match query.get("limit").filter(|l| !l.is_empty()) {
        None => None,
        Some(raw) => match raw.parse::<u32>() {
            Ok(n) if n >= 1 => Some(n),
            _ => {
                return Err(
                    Invalid::new("limit", Expected::Integer, Got::of_integer(raw))
                        .min(1)
                        .error(
                            api::codes::INVALID_LIMIT,
                            "limit must be a whole number from 1",
                        )
                        .into(),
                );
            }
        },
    };
    let user = if all && actor.is_admin {
        query.get("user_id").filter(|id| !id.is_empty())
    } else {
        Some(actor.id.as_str())
    };
    let listed = h
        .requests
        .store()
        .list(&ListFilter {
            user_id: user,
            states: &states,
            limit,
        })
        .await
        .map_err(Failure::internal)?;
    let names = h.names(&listed.items).await?;
    let items: Vec<RequestView> = listed
        .items
        .iter()
        .map(|r| view(r, &names, h.requests.is_searching(&r.id)))
        .collect();
    let others = if all && actor.is_admin {
        Vec::new()
    } else {
        h.requests
            .asked_by_others(&actor)
            .await
            .map_err(map_error(""))?
    };
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "items": items, "total": listed.total, "others": others }),
    ))
}

async fn get(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let r = h
        .requests
        .get_for(&actor, &id)
        .await
        .map_err(map_error(&id))?;
    h.one(StatusCode::OK, &r).await
}

async fn cancel(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let r = h
        .requests
        .cancel(&actor, &id)
        .await
        .map_err(map_error(&id))?;
    h.one(StatusCode::OK, &r).await
}

/// `GET /api/v1/titles/{id}/acquisition`: the title's open requests,
/// each with its open grab, and (for an administrator) the open grabs
/// for the title that no request holds. A grab no request holds that
/// failed stays while its items are searched again (`researching`), so
/// the title does not look empty until the next grab. A grab imported less than
/// [`LINGER_FOR`] ago whose files the catalog does not have yet stays,
/// with its (now `available`) request, so the title does not look
/// empty between the import and the scan. A user who is not an
/// administrator sees only their own requests.
async fn title_acquisition(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let Some((metadata_id, ids)) = h.resolve_title(&user, &id).await? else {
        return Err(api::not_found("title", &id, "title not found").into());
    };
    let visible = if user.is_admin {
        None
    } else {
        Some(
            identity::visible(Some(&user), h.access.as_deref())
                .await
                .map_err(Failure::Internal)?,
        )
    };
    let actor = actor(user);
    let store = h.requests.store();
    let mut records = match &metadata_id {
        Some(m) => store.open_for_title(m).await.map_err(Failure::internal)?,
        None => Vec::new(),
    };
    let grab_store = h.requests.grabber().grab_store();
    let mut open: Vec<GrabRecord> = grab_store.active().await.map_err(Failure::internal)?;
    // Read once: a search that ends during this request still shows,
    // with its flag, rather than as a bare failed grab.
    let researching: std::collections::HashSet<String> = researching().into_iter().collect();
    for grab_id in &researching {
        if open.iter().any(|g| &g.id == grab_id) {
            continue;
        }
        if let Some(g) = grab_store.get(grab_id).await.map_err(Failure::internal)? {
            open.push(g);
        }
    }
    let since = Timestamp::now().sub(moss_platform::timestamp::Duration::from_std(LINGER_FOR));
    let lingering: Vec<GrabRecord> = grab_store
        .lingering_imports(since)
        .await
        .map_err(Failure::internal)?
        .into_iter()
        .filter(|g| {
            g.target
                .as_ref()
                .and_then(|t| serde_json::from_value::<Target>(t.clone()).ok())
                .is_some_and(|t| ids.matches(&t))
        })
        .collect();
    let mut held = store.open_grab_ids().await.map_err(Failure::internal)?;
    if let (Some(m), false) = (&metadata_id, lingering.is_empty()) {
        let grab_ids: Vec<&str> = lingering.iter().map(|g| g.id.as_str()).collect();
        let done = store
            .available_for_grabs(m, &grab_ids)
            .await
            .map_err(Failure::internal)?;
        held.extend(done.iter().filter_map(|r| r.grab_id.clone()));
        records.extend(done);
    }
    open.extend(lingering);
    if !actor.is_admin {
        records.retain(|r| r.user_id == actor.id);
    }
    let by_id: std::collections::HashMap<&str, &GrabRecord> =
        open.iter().map(|g| (g.id.as_str(), g)).collect();

    // The parts of the title: requests first, then grabs with no request.
    let mut parts: Vec<Part> = Vec::new();
    for r in &records {
        let grab = r.grab_id.as_deref().and_then(|g| by_id.get(g).copied());
        let mut episodes = r.episodes.clone();
        episodes.sort_unstable();
        parts.push((Some(r), grab, r.season, episodes));
    }
    if actor.is_admin {
        for g in &open {
            if held.contains(&g.id) {
                continue;
            }
            let target = g
                .target
                .as_ref()
                .and_then(|t| serde_json::from_value::<Target>(t.clone()).ok());
            let Some(target) = target.filter(|t| ids.matches(t)) else {
                continue;
            };
            match &target {
                Target::Movie { .. } => parts.push((None, Some(g), None, Vec::new())),
                Target::Episode {
                    season, episodes, ..
                } => {
                    // One part for each season the grab holds episodes
                    // of (a regroup may spread them).
                    let mut by_season: std::collections::BTreeMap<u32, Vec<u32>> =
                        [(*season, Vec::new())].into();
                    for e in episodes {
                        by_season
                            .entry(e.season.unwrap_or(*season))
                            .or_default()
                            .push(e.number);
                    }
                    for (s, mut numbers) in by_season {
                        if numbers.is_empty() && s != *season {
                            continue;
                        }
                        numbers.sort_unstable();
                        parts.push((None, Some(g), Some(s), numbers));
                    }
                }
            }
        }
    }

    // Owned, so the future stays Send.
    let grabs: Vec<GrabRecord> = parts.iter().filter_map(|p| p.1.cloned()).collect();
    let (activity, indexers, client_names) = if grabs.is_empty() {
        (
            Activity::default(),
            std::collections::HashMap::new(),
            Default::default(),
        )
    } else {
        let clients = h.requests.grabber().client_store();
        // Grabs that are over (imported, or failed and searched again)
        // are done with their client.
        let in_client: Vec<GrabRecord> = grabs
            .iter()
            .filter(|g| !done_with_client(g))
            .cloned()
            .collect();
        let activity = Activity::ask(
            clients,
            &h.client_http,
            h.requests.grabber().usenet(),
            &in_client,
        )
        .await
        .map_err(Failure::internal)?;
        let indexers: std::collections::HashMap<String, String> = clients
            .list_indexers()
            .await
            .map_err(Failure::internal)?
            .into_iter()
            .map(|i| (i.row.id, i.row.settings.name))
            .collect();
        let client_names = clients.client_names().await.map_err(Failure::internal)?;
        (activity, indexers, client_names)
    };
    // The guide's episode counts, for season packs with no episodes
    // listed in their target.
    let whole_season = grabs.iter().any(|g| {
        matches!(
            g.target.as_ref().and_then(|t| serde_json::from_value::<Target>(t.clone()).ok()),
            Some(Target::Episode { ref episodes, .. }) if episodes.is_empty()
        )
    });
    // Counted in each grab's library: the library series' own seasons
    // follow its episode order.
    let mut episode_counts: std::collections::HashMap<(String, u32), u32> =
        std::collections::HashMap::new();
    if let (Some(m), true) = (&metadata_id, whole_season) {
        let libraries: std::collections::BTreeSet<String> = grabs
            .iter()
            .filter_map(
                |g| match serde_json::from_value::<Target>(g.target.clone()?).ok()? {
                    Target::Episode { library_id, .. } => Some(library_id),
                    Target::Movie { .. } => None,
                },
            )
            .filter(|library| visible.as_ref().is_none_or(|sees| sees(library)))
            .collect();
        for library in libraries {
            for s in h
                .requests
                .stored_seasons(m, Some(&library))
                .await
                .map_err(Failure::internal)?
            {
                episode_counts.insert((library.clone(), s.number), s.episode_count);
            }
        }
    }
    let names = if records.is_empty() {
        std::collections::HashMap::new()
    } else {
        store.user_names().await.map_err(Failure::internal)?
    };

    let coverage = h.coverage(&records).await;
    let mut items: Vec<AcquisitionItem> = parts
        .into_iter()
        .map(|(r, g, season, episodes)| AcquisitionItem {
            season,
            episodes,
            request: r.map(|r| AcquisitionRequest {
                id: &r.id,
                state: &r.state,
                user_id: &r.user_id,
                requested_by: names.get(&r.user_id).cloned(),
                mine: r.user_id == actor.id,
                created_at: r.created_at,
                searched_at: r.searched_at,
                searching: h.requests.is_searching(&r.id),
                reason: r.reason.as_deref(),
                next_search_at: next_search_at(r),
                job_id: r.job_id.as_deref(),
                episodes_total: coverage.get(&r.id).map(|c| c.total),
                episodes_covered: coverage.get(&r.id).map(|c| c.covered),
            }),
            grab: g.map(|g| {
                let imported = g.state == grab_state::IMPORTED;
                let look = if done_with_client(g) {
                    Look {
                        live: None,
                        client_error: None,
                        can_pause: false,
                    }
                } else {
                    activity.look(g)
                };
                AcquisitionGrab {
                    id: &g.id,
                    state: &g.state,
                    release_title: &g.release_title,
                    indexer_name: g.indexer_id.as_ref().and_then(|i| indexers.get(i).cloned()),
                    client_name: client_names.of(g.client_id.as_deref(), &g.client_name),
                    protocol: protocol_key(g.protocol),
                    size: g.size,
                    quality: g.quality.as_deref(),
                    quality_name: g
                        .quality
                        .as_deref()
                        .and_then(moss_release::Quality::name_of_key),
                    created_at: g.created_at,
                    // Nothing updates an imported grab after its import.
                    imported_at: imported.then_some(g.updated_at),
                    message: g.message.as_deref(),
                    other_title: g.title_check == Some(TitleCheck::OtherTitle),
                    live: look.live,
                    client_error: look.client_error,
                    can_pause: look.can_pause,
                    episodes: grab_episodes(g, season, &episode_counts),
                    researching: researching.contains(&g.id),
                }
            }),
        })
        .collect();
    // A stable sort keeps requests before grabs and older before newer.
    items.sort_by(item_order);
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

async fn approve(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let (r, task) = h
        .requests
        .approve_now(&actor, &id)
        .await
        .map_err(map_error(&id))?;
    let names = h.names(std::slice::from_ref(&r)).await?;
    let mut out = serde_json::to_value(view(&r, &names, h.requests.is_searching(&r.id)))
        .map_err(Failure::internal)?;
    out["searching"] = json!(task.is_some());
    Ok(api::write_json(StatusCode::OK, &out))
}

async fn decline(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let body: DeclineBody = api::decode_optional_json(request).await?;
    let reason = body
        .reason
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty());
    if reason.as_ref().is_some_and(|r| r.chars().count() > 500) {
        return Err(invalid(
            "reason",
            Got::TooLong,
            "reason has at most 500 characters",
        ));
    }
    let r = h
        .requests
        .decline(&id, reason)
        .await
        .map_err(map_error(&id))?;
    h.one(StatusCode::OK, &r).await
}

async fn search(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let r = h.requests.search_now(&id).await.map_err(map_error(&id))?;
    h.one(StatusCode::OK, &r).await
}

/// GET `/images/requests/{id}/{kind}`: the art of the request's title.
/// A request the caller may not see is not found, as on
/// `GET /api/v1/requests/{id}`.
async fn image(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
    images: Arc<moss_catalog::browse::Handler>,
    kind: &'static str,
) -> Result<Response, Failure> {
    let actor = actor(user);
    let r = h
        .requests
        .get_for(&actor, &id)
        .await
        .map_err(map_error(&id))?;
    images
        .serve_metadata_art(request, &r.metadata_id, kind)
        .await
}

/// How long an imported grab stays on its title while the catalog does not
/// have its files yet (see `title_acquisition`).
const LINGER_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// When the sweep searches `r` again: for a `wanted` request, its
/// provider-outage retry (`retry_at`) when it has one, else the last search
/// plus [`RESEARCH_AFTER`]. A request never searched (made with
/// `search: false`) waits one period from when it was made or approved
/// (`updated_at`), as the sweep does.
fn next_search_at(r: &RequestRecord) -> Option<Timestamp> {
    if r.state != req_state::WANTED {
        return None;
    }
    if let Some(at) = r.retry_at {
        return Some(at);
    }
    let after = moss_platform::timestamp::Duration::from_std(RESEARCH_AFTER);
    Some(r.searched_at.unwrap_or(r.updated_at).add(after))
}
