//! Library endpoints: listing, creating, reading, patching and deleting.
//! Port of `internal/catalog/libraries` (the folder import is not ported yet;
//! it needs the admin file browser from step 8).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{self, Request, State};
use axum::response::Response;
use http::{header, HeaderValue, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::folderimport;
use super::title_remove::{remove_title, RemoveError, RemoveOptions, TitleKind};

use super::*;

type R<T> = std::result::Result<T, Failure>;
use moss_platform::api::{self, Failure, Level};
use moss_platform::identity::{self, CurrentUser};
use moss_platform::schedule::Schedule;
use moss_platform::timestamp::{Duration, SECOND};

const MAX_NAME_LEN: usize = 200;
const MIN_SCAN_INTERVAL_S: i64 = 60;
/// One year.
const MAX_SCAN_INTERVAL_S: i64 = 31_536_000;

/// Reports whether a scan or metadata refresh is queued, running or paused.
///
/// Async because the check reads the scheduler's store, as Go's
/// `ActiveJob(ctx, ...)` did.
pub trait Busy: Send + Sync {
    /// Whether `library_id` is busy.
    fn busy<'a>(
        &'a self,
        library_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>>;
}

/// Drops cached state belonging to a vod file id.
///
/// Async because vod's `Engine::invalidate` is async; the delete route awaits
/// it before answering, as Go's synchronous invalidator did (O27).
pub trait Invalidator: Send + Sync {
    /// Drops `id`.
    fn invalidate<'a>(
        &'a self,
        id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>;
}

/// The Watch Party rooms, as the library routes and the scan tell them about
/// changes.
pub trait WatchPartyRooms: Send + Sync {
    /// Rechecks every room in the background, after access or a library
    /// changed.
    fn recheck_soon(&self);
    /// Drops `file_ids` from the rooms in the background, then rechecks
    /// them, after a library delete or a scan removed the files.
    fn files_gone_soon(&self, file_ids: Vec<String>);
}

/// Serves the library endpoints.
pub struct Handler {
    store: Arc<Store>,
    access: Option<Arc<dyn identity::Access>>,
    default_scan_schedule: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    busy: Option<Arc<dyn Busy>>,
    invalidator: Option<Arc<dyn Invalidator>>,
    data_dir: String,
    delete_configured: bool,
    /// Lists the folders an import offers.
    dirs: crate::fs::Service,
    watch_party: Option<Arc<dyn WatchPartyRooms>>,
}

impl Handler {
    /// A handler over `store`.
    pub fn new(store: Arc<Store>) -> Handler {
        Handler {
            store,
            access: None,
            default_scan_schedule: None,
            busy: None,
            invalidator: None,
            data_dir: String::new(),
            delete_configured: false,
            dirs: crate::fs::Service::new(crate::fs::MAX_ENTRIES),
            watch_party: None,
        }
    }

    /// Registers the library routes.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self))
            .add("GET /api/v1/libraries", Level::User, list)
            .add(
                "GET /api/v1/libraries/import/preview",
                Level::Admin,
                import_preview,
            )
            .add(
                "POST /api/v1/libraries/import",
                Level::Admin,
                import_libraries,
            )
            .add("POST /api/v1/libraries", Level::Admin, create)
            .add("GET /api/v1/libraries/{id}", Level::User, get)
            .add("PATCH /api/v1/libraries/{id}", Level::Admin, patch)
            .add("DELETE /api/v1/libraries/{id}", Level::Admin, delete)
            .add(
                "DELETE /api/v1/admin/series/{id}",
                Level::Admin,
                delete_series,
            )
            .add(
                "DELETE /api/v1/admin/movies/{id}",
                Level::Admin,
                delete_movie,
            )
            .add(
                "GET /api/v1/admin/libraries/{id}/disabled-titles",
                Level::Admin,
                disabled_titles,
            )
            .add(
                "POST /api/v1/admin/libraries/{id}/disabled-titles/enable",
                Level::Admin,
                enable_title,
            );
    }

    /// Has Watch Party react to library changes and deletes.
    pub fn with_watch_party(mut self, watch_party: Option<Arc<dyn WatchPartyRooms>>) -> Handler {
        self.watch_party = watch_party;
        self
    }

    /// Limits the list and detail to what `access` allows.
    pub fn with_access(mut self, access: Option<Arc<dyn identity::Access>>) -> Handler {
        self.access = access;
        self
    }

    /// Sets the scan schedule (text) a create request gets when it names none.
    pub fn with_default_scan_schedule(
        mut self,
        default: Arc<dyn Fn() -> String + Send + Sync>,
    ) -> Handler {
        self.default_scan_schedule = Some(default);
        self
    }

    /// Sets the data directory the deleted titles' image files are under.
    pub fn with_data_dir(mut self, data_dir: &str) -> Handler {
        self.data_dir = data_dir.to_string();
        self
    }

    /// Enables `DELETE /api/v1/libraries/{id}`.
    pub fn with_delete(
        mut self,
        busy: Option<Arc<dyn Busy>>,
        invalidator: Option<Arc<dyn Invalidator>>,
        data_dir: &str,
    ) -> Handler {
        self.busy = busy;
        self.invalidator = invalidator;
        self.data_dir = data_dir.to_string();
        self.delete_configured = true;
        self
    }

    async fn visible(&self, user: Option<&identity::User>, id: &str) -> bool {
        identity::can_see(user, self.access.as_deref(), id)
            .await
            .unwrap_or(false)
    }

    async fn validate(&self, body: &CreateRequest) -> R<Library> {
        let name = body.name.trim().to_string();
        let name_chars = name.chars().count();
        if name_chars == 0 || name_chars > MAX_NAME_LEN {
            return Err(invalid_name(name_chars).into());
        }
        match body.kind.as_str() {
            KIND_MOVIES | KIND_SHOWS => {}
            _ => {
                let got = if body.kind.is_empty() {
                    api::Got::Missing
                } else {
                    api::Got::Unknown
                };
                return Err(api::Invalid::new("kind", api::Expected::OneOf, got)
                    .allowed([KIND_MOVIES, KIND_SHOWS])
                    .error(
                        api::codes::INVALID_KIND,
                        format!("kind must be {KIND_MOVIES:?} or {KIND_SHOWS:?}"),
                    )
                    .into());
            }
        }
        let schedule = match resolve_schedule(body.scan_schedule.as_deref(), body.scan_interval_s)?
        {
            Some(schedule) => schedule,
            None => self
                .default_scan_schedule
                .as_ref()
                .and_then(|default| Schedule::parse(&default(), true).ok())
                .unwrap_or(Schedule::Manual),
        };
        let path = Path::new(&body.root_path);
        if !path.is_absolute() {
            let got = if body.root_path.is_empty() {
                api::Got::Missing
            } else {
                api::Got::Invalid
            };
            return Err(
                api::Invalid::new("root_path", api::Expected::AbsolutePath, got)
                    .error(
                        crate::codes::INVALID_ROOT_PATH,
                        "root_path must be an absolute path",
                    )
                    .into(),
            );
        }
        let root = clean_path(path);
        match std::fs::metadata(&root) {
            Ok(metadata) if metadata.is_dir() => {}
            _ => {
                return Err(api::Invalid::new(
                    "root_path",
                    api::Expected::Directory,
                    api::Got::Invalid,
                )
                .error(
                    crate::codes::INVALID_ROOT_PATH,
                    "root_path is not an existing directory",
                )
                .into())
            }
        }
        let root = root.to_string_lossy().to_string();
        let existing = self
            .store
            .list_libraries()
            .await
            .map_err(Failure::internal)?;
        for library in existing {
            if library.root_path == root {
                return Err(Failure::Api(
                    api::conflict(
                        crate::codes::LIBRARY_EXISTS,
                        format!("library {:?} already uses this root_path", library.name),
                    )
                    .with_details(serde_json::json!({"library_id": library.id})),
                ));
            }
        }
        Ok(Library {
            name,
            kind: body.kind.clone(),
            root_path: root,
            scan_interval_s: schedule.every_seconds(),
            scan_schedule: schedule.text(),
            ..Library::default()
        })
    }

    /// Deletes one title. `?delete_files=true` deletes its files from disk
    /// too; with the files kept, `?exclude` (default true) keeps its folder
    /// out of later scans. The rules are in [`super::title_remove`].
    async fn delete_title(
        &self,
        user: &identity::User,
        id: &str,
        request: Request,
        kind: TitleKind,
    ) -> R<Response> {
        let query = api::Query::parse(request.uri().query().unwrap_or(""))?;
        let options = RemoveOptions {
            delete_files: bool_param(&query, "delete_files", false)?,
            exclude: bool_param(&query, "exclude", true)?,
        };
        let name = kind.name();
        let removed = match remove_title(&self.store, kind, id, options, user.shown_name()).await {
            Ok(removed) => removed,
            Err(RemoveError::NotFound) => {
                return Err(api::not_found(name, id, format!("{name} not found")).into())
            }
            Err(RemoveError::NotWritable) => return Err(api::error(
                crate::codes::FILES_NOT_WRITABLE,
                "the server cannot write to the library's folder, so it cannot delete its files",
            )
            .into()),
            Err(RemoveError::Partial { gone, failed }) => {
                self.files_gone(&gone).await;
                let failed: Vec<Value> = failed
                    .iter()
                    .map(|f| serde_json::json!({ "path": f.path, "reason": f.reason }))
                    .collect();
                return Err(api::error(
                    crate::codes::FILES_NOT_DELETED,
                    format!(
                        "{} of the {name}'s paths could not be deleted; the {name} is kept",
                        failed.len()
                    ),
                )
                .with_details(serde_json::json!({ "failed": failed, "removed_file_ids": gone }))
                .into());
            }
            Err(RemoveError::Store(e)) => return Err(Failure::internal(e)),
        };
        self.files_gone(&removed.deleted.file_ids).await;
        remove_images(&self.data_dir, &removed.deleted.image_paths);
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        Ok(response)
    }

    /// Tells Watch Party and vod that the files `ids` are gone.
    async fn files_gone(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        if let Some(watch_party) = &self.watch_party {
            watch_party.files_gone_soon(ids.to_vec());
        }
        if let Some(invalidator) = &self.invalidator {
            for id in ids {
                invalidator.invalidate(id).await;
            }
        }
    }
}

/// GET `/api/v1/libraries`.
async fn list(State(h): State<Arc<Handler>>, CurrentUser(user): CurrentUser) -> R<Response> {
    let libraries = h.store.list_libraries().await.map_err(Failure::internal)?;
    let counts = h.store.library_counts().await.map_err(Failure::internal)?;
    let mut by_id: std::collections::HashMap<String, LibraryCounts> =
        std::collections::HashMap::new();
    for count in counts {
        by_id.insert(count.library_id.clone(), count);
    }
    let mut items = Vec::with_capacity(libraries.len());
    for library in libraries {
        if !h.visible(Some(&user), &library.id).await {
            continue;
        }
        let count = by_id
            .get(&library.id)
            .cloned()
            .unwrap_or_else(|| LibraryCounts {
                library_id: library.id.clone(),
                ..LibraryCounts::default()
            });
        items.push(for_viewer(to_json(&library, Some(&count)), &user));
    }
    Ok(api::write_json(StatusCode::OK, &ItemsBody { items }))
}

/// POST `/api/v1/libraries`.
async fn create(State(h): State<Arc<Handler>>, request: Request) -> R<Response> {
    let body: CreateRequest = api::decode_json(request).await?;
    let mut library = h.validate(&body).await?;
    h.store
        .create_library(&mut library)
        .await
        .map_err(Failure::internal)?;
    let counts = LibraryCounts {
        library_id: library.id.clone(),
        ..LibraryCounts::default()
    };
    let mut response = api::write_json(StatusCode::CREATED, &to_json(&library, Some(&counts)));
    if let Ok(value) = HeaderValue::from_str(&format!("/api/v1/libraries/{}", library.id)) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// GET `/api/v1/libraries/{id}`.
async fn get(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    extract::Path(id): extract::Path<String>,
    request: Request,
) -> R<Response> {
    let library = match h.store.get_library(&id).await {
        Ok(library) => library,
        Err(Error::NotFound) => {
            return Err(api::not_found("library", &id, "library not found").into())
        }
        Err(e) => return Err(Failure::internal(e)),
    };
    if !h.visible(Some(&user), &library.id).await {
        return Err(api::not_found("library", &id, "library not found").into());
    }
    let counts = match h.store.library_counts_for(&library.id).await {
        Ok(counts) => counts,
        Err(Error::NotFound) => {
            return Err(api::not_found("library", &id, "library not found").into())
        }
        Err(e) => return Err(Failure::internal(e)),
    };
    api::write_conditional_json(
        &request,
        &for_viewer(to_json(&library, Some(&counts)), &user),
    )
}

/// PATCH `/api/v1/libraries/{id}`.
async fn patch(
    State(h): State<Arc<Handler>>,
    extract::Path(id): extract::Path<String>,
    request: Request,
) -> R<Response> {
    let body: PatchRequest = api::decode_json(request).await?;
    if body.name.is_none()
        && body.scan_interval_s.is_none()
        && body.scan_schedule.is_none()
        && body.auto_metadata.is_none()
        && body.watch_party_sharing.is_none()
    {
        return Err(
            api::Invalid::new("body", api::Expected::Object, api::Got::Missing)
                .allowed([
                    "name",
                    "scan_interval_s",
                    "scan_schedule",
                    "auto_metadata",
                    "watch_party_sharing",
                ])
                .error(
                    crate::codes::EMPTY_PATCH,
                    "patch must set name, scan_schedule, auto_metadata or watch_party_sharing",
                )
                .into(),
        );
    }
    let mut patch = LibraryPatch {
        auto_metadata: body.auto_metadata,
        watch_party_sharing: body.watch_party_sharing,
        ..LibraryPatch::default()
    };
    if let Some(name) = &body.name {
        let name = name.trim().to_string();
        let count = name.chars().count();
        if count == 0 || count > MAX_NAME_LEN {
            return Err(invalid_name(count).into());
        }
        patch.name = Some(name);
    }
    if let Some(schedule) = resolve_schedule(body.scan_schedule.as_deref(), body.scan_interval_s)? {
        patch.scan_interval_s = Some(schedule.every_seconds());
        patch.scan_schedule = Some(schedule.text());
    }
    let library = match h.store.update_library(&id, &patch).await {
        Ok(library) => library,
        Err(Error::NotFound) => {
            return Err(api::not_found("library", &id, "library not found").into())
        }
        Err(e) => return Err(Failure::internal(e)),
    };
    if let Some(watch_party) = &h.watch_party {
        watch_party.recheck_soon();
    }
    let counts = match h.store.library_counts_for(&library.id).await {
        Ok(counts) => counts,
        Err(e) => return Err(Failure::internal(e)),
    };
    Ok(api::write_json(
        StatusCode::OK,
        &to_json(&library, Some(&counts)),
    ))
}

/// DELETE `/api/v1/libraries/{id}`.
/// Answers 404 when there is no library `id`.
async fn known_library(h: &Handler, id: &str) -> R<()> {
    match h.store.get_library(id).await {
        Ok(_) => Ok(()),
        Err(Error::NotFound) => Err(api::not_found("library", id, "library not found").into()),
        Err(e) => Err(Failure::internal(e)),
    }
}

async fn disabled_titles(
    State(h): State<Arc<Handler>>,
    extract::Path(id): extract::Path<String>,
) -> R<Response> {
    known_library(&h, &id).await?;
    let items = h
        .store
        .disabled_titles(&id)
        .await
        .map_err(Failure::internal)?;
    Ok(api::write_json(
        StatusCode::OK,
        &serde_json::json!({ "items": items }),
    ))
}

#[derive(Deserialize)]
struct EnableBody {
    #[serde(default)]
    paths: Vec<String>,
}

async fn enable_title(
    State(h): State<Arc<Handler>>,
    extract::Path(id): extract::Path<String>,
    request: Request,
) -> R<Response> {
    let body: EnableBody = api::decode_json(request).await?;
    if body.paths.is_empty() {
        return Err(
            api::Invalid::new("paths", api::Expected::List, api::Got::Missing)
                .error(crate::codes::INVALID_PATH, "paths must name what to enable")
                .into(),
        );
    }
    known_library(&h, &id).await?;
    h.store
        .remove_exclusions(&id, &body.paths)
        .await
        .map_err(Failure::internal)?;
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    Ok(response)
}

async fn delete(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    extract::Path(id): extract::Path<String>,
    request: Request,
) -> R<Response> {
    if !h.delete_configured {
        return Err(api::error(
            api::codes::NOT_IMPLEMENTED,
            "deleting libraries is not configured",
        )
        .into());
    }
    let library = match h.store.get_library(&id).await {
        Ok(library) => library,
        Err(Error::NotFound) => {
            return Err(api::not_found("library", &id, "library not found").into())
        }
        Err(e) => return Err(Failure::internal(e)),
    };
    let delete_files = query_has_true(request.uri().query().unwrap_or(""), "delete_files");
    if delete_files && !safe_root(&library.root_path) {
        return Err(api::error(
            crate::codes::UNSAFE_ROOT,
            "files are only deleted from a folder at least one level below the top of the disk",
        )
        .into());
    }
    if delete_files && !can_delete_files(&library.root_path) {
        return Err(api::error(
            crate::codes::FILES_NOT_WRITABLE,
            "the server cannot write to the library's folder, so it cannot delete its files",
        )
        .into());
    }
    if let Some(busy) = &h.busy {
        if busy.busy(&id).await {
            return Err(api::conflict(
                crate::codes::LIBRARY_BUSY,
                "a scan or metadata refresh is queued, running or paused",
            )
            .into());
        }
    }
    let deleted = match h.store.delete_library(&id, user.shown_name()).await {
        Ok(deleted) => deleted,
        Err(Error::NotFound) => {
            return Err(api::not_found("library", &id, "library not found").into())
        }
        Err(e) => return Err(Failure::internal(e)),
    };
    if let Some(watch_party) = &h.watch_party {
        watch_party.files_gone_soon(deleted.file_ids.clone());
    }
    if let Some(invalidator) = &h.invalidator {
        for file_id in &deleted.file_ids {
            invalidator.invalidate(file_id).await;
        }
    }
    remove_images(&h.data_dir, &deleted.image_paths);
    if !delete_files {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        return Ok(response);
    }
    let removed = remove_media(&library.root_path, &deleted.file_paths);
    Ok(api::write_json(StatusCode::OK, &removed))
}

/// DELETE `/api/v1/admin/series/{id}`.
async fn delete_series(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    extract::Path(id): extract::Path<String>,
    request: Request,
) -> R<Response> {
    h.delete_title(&user, &id, request, TitleKind::Series).await
}

/// DELETE `/api/v1/admin/movies/{id}`.
async fn delete_movie(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    extract::Path(id): extract::Path<String>,
    request: Request,
) -> R<Response> {
    h.delete_title(&user, &id, request, TitleKind::Movie).await
}

/// The boolean query parameter `name`: `true` or `false`, `default` when it is
/// absent or empty.
fn bool_param(query: &api::Query, name: &'static str, default: bool) -> R<bool> {
    match query.get(name) {
        None | Some("") => Ok(default),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(_) => Err(
            api::Invalid::new(name, api::Expected::OneOf, api::Got::Unknown)
                .allowed(["true", "false"])
                .error(
                    api::codes::INVALID_QUERY_STRING,
                    format!("{name} must be true or false"),
                )
                .into(),
        ),
    }
}

/// The schedule a request names: `scan_schedule` (text) wins over the older
/// `scan_interval_s` (seconds). `None` when the request names neither.
fn resolve_schedule(text: Option<&str>, seconds: Option<i64>) -> R<Option<Schedule>> {
    if let Some(text) = text {
        return Schedule::parse(text, true).map(Some).map_err(|message| {
            api::bad_request(crate::codes::INVALID_SCAN_SCHEDULE, message).into()
        });
    }
    let Some(seconds) = seconds else {
        return Ok(None);
    };
    if seconds == 0 {
        return Ok(Some(Schedule::Manual));
    }
    if (MIN_SCAN_INTERVAL_S..=MAX_SCAN_INTERVAL_S).contains(&seconds) {
        return Ok(Some(Schedule::Every(Duration(seconds * SECOND.0))));
    }
    // 0 is also allowed: it means manual scans only (see the message).
    Err(
        api::Invalid::new("scan_interval_s", api::Expected::Integer, api::Got::OutOfRange)
            .range(MIN_SCAN_INTERVAL_S, MAX_SCAN_INTERVAL_S)
            .error(
                crate::codes::INVALID_SCAN_INTERVAL,
                format!(
                    "scan_interval_s must be 0 (manual scans) or between {MIN_SCAN_INTERVAL_S} and {MAX_SCAN_INTERVAL_S} seconds"
                ),
            )
            .into(),
    )
}

/// A 400 `invalid_name` for a library name of `chars` characters.
fn invalid_name(chars: usize) -> api::Error {
    let got = if chars == 0 {
        api::Got::Missing
    } else {
        api::Got::TooLong
    };
    api::Invalid::new("name", api::Expected::String, got)
        .range(1, MAX_NAME_LEN)
        .error(
            api::codes::INVALID_NAME,
            format!("name is required and at most {MAX_NAME_LEN} characters"),
        )
}

#[derive(Deserialize)]
struct CreateRequest {
    // Go decodes into a struct of strings, so a missing field is empty and the
    // validator names it (`invalid_name`, `invalid_kind`) instead of the JSON
    // decoder refusing the body.
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    root_path: String,
    #[serde(default)]
    scan_interval_s: Option<i64>,
    /// An interval (`6h`), a cron schedule (`0 3 * * *`) or `manual`.
    #[serde(default)]
    scan_schedule: Option<String>,
}

#[derive(Deserialize)]
struct PatchRequest {
    name: Option<String>,
    scan_interval_s: Option<i64>,
    scan_schedule: Option<String>,
    auto_metadata: Option<bool>,
    watch_party_sharing: Option<bool>,
}

#[derive(Serialize)]
struct ItemsBody {
    items: Vec<LibraryJson>,
}

#[derive(Serialize)]
pub(crate) struct CountsJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    movies: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seasons: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episodes: Option<i64>,
    files: i64,
    unprobed: i64,
    unmatched: i64,
}

#[derive(Serialize)]
pub struct LibraryJson {
    id: String,
    name: String,
    kind: String,
    storage_type: String,
    root_path: String,
    scan_interval_s: i64,
    scan_schedule: String,
    #[serde(skip_serializing_if = "super::is_zero_timestamp")]
    last_scan_at: Timestamp,
    created_at: Timestamp,
    auto_metadata: bool,
    watch_party_sharing: bool,
    can_delete_files: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    counts: Option<CountsJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_bytes: Option<i64>,
}

/// `library` as `user` may read it. Where the files are on the server is
/// for administrators: other users get an empty `root_path`.
fn for_viewer(mut library: LibraryJson, user: &identity::User) -> LibraryJson {
    if !user.is_admin {
        library.root_path.clear();
    }
    library
}

pub fn to_json(library: &Library, counts: Option<&LibraryCounts>) -> LibraryJson {
    let mut out = LibraryJson {
        id: library.id.clone(),
        name: library.name.clone(),
        kind: library.kind.clone(),
        storage_type: library.storage_type.clone(),
        root_path: library.root_path.clone(),
        scan_interval_s: library.scan_interval_s,
        scan_schedule: library.schedule().text(),
        last_scan_at: library.last_scan_at,
        created_at: library.created_at,
        auto_metadata: library.auto_metadata,
        watch_party_sharing: library.watch_party_sharing,
        can_delete_files: can_delete_files(&library.root_path),
        counts: None,
        size_bytes: None,
    };
    let Some(counts) = counts else {
        return out;
    };
    let mut json = CountsJson {
        movies: None,
        series: None,
        seasons: None,
        episodes: None,
        files: counts.files,
        unprobed: counts.unprobed,
        unmatched: counts.unmatched,
    };
    if library.kind == KIND_SHOWS {
        json.series = Some(counts.series);
        json.seasons = Some(counts.seasons);
        json.episodes = Some(counts.episodes);
    } else {
        json.movies = Some(counts.movies);
    }
    out.counts = Some(json);
    out.size_bytes = Some(counts.size_bytes);
    out
}

// --- filesystem helpers ------------------------------------------------

fn clean_path(path: &Path) -> PathBuf {
    let absolute = path.is_absolute();
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    let mut leading_parents = 0usize;
    for component in path.components() {
        match component {
            std::path::Component::RootDir => parts.clear(),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if parts.pop().is_none() && !absolute {
                    leading_parents += 1;
                }
            }
            other => parts.push(other.as_os_str().to_os_string()),
        }
    }
    // Go's filepath.Clean keeps a relative path relative; forcing a root here
    // made "media" answer as "/media", which `safe_root` then accepted.
    let mut out = PathBuf::new();
    if absolute {
        out.push("/");
    }
    for _ in 0..leading_parents {
        out.push("..");
    }
    for part in parts {
        out.push(part);
    }
    out
}

/// Whether the server may remove files below `root`: the folder exists, is not
/// the top of the disk ([`safe_root`]), and the server's user can write to it
/// and search it. Go called `syscall.Access(root, W_OK|X_OK)`; `rustix` gives
/// the same check without `unsafe`.
pub fn can_delete_files(root: &str) -> bool {
    safe_root(root)
        && rustix::fs::access(
            clean_path(Path::new(root)),
            rustix::fs::Access::WRITE_OK | rustix::fs::Access::EXEC_OK,
        )
        .is_ok()
}

/// What deleting one media file did.
pub enum Removed {
    /// It was deleted.
    Deleted,
    /// It was not there.
    Missing,
    /// It could not be deleted, and why.
    Failed(String),
}

/// Deletes `rel` below `root`. A file (or folder) that is not there is
/// `Missing`; a path that leaves the root is refused.
pub(crate) fn remove_file(root: &str, rel: &str) -> Removed {
    let real_root = match std::fs::canonicalize(root) {
        Ok(path) => path,
        Err(e) => return Removed::Failed(format!("the library folder cannot be read: {e}")),
    };
    let path = match media_path(&real_root, rel) {
        Ok(path) => path,
        Err(MediaPath::Gone) => return Removed::Missing,
        Err(MediaPath::Outside) => {
            return Removed::Failed("the file path leaves the library folder".into())
        }
    };
    match std::fs::remove_file(Path::new(&path)) {
        Ok(()) => Removed::Deleted,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Removed::Missing,
        Err(e) => Removed::Failed(e.to_string()),
    }
}

/// Deletes catalog file `id` (at `rel` below `root`), marks it removed and
/// tells vod. When the delete fails the row is kept. The caller writes the
/// history. Used by the Usenet health check and the removal of a download
/// source; an administrator's delete is [`delete_catalog_files`].
pub async fn delete_catalog_file(
    catalog: &Store,
    invalidator: Option<&Arc<dyn Invalidator>>,
    root: &str,
    id: &str,
    rel: &str,
) -> Removed {
    let (root, rel) = (root.to_string(), rel.to_string());
    let removed = tokio::task::spawn_blocking(move || remove_file(&root, &rel))
        .await
        .unwrap_or_else(|e| Removed::Failed(e.to_string()));
    if matches!(removed, Removed::Failed(_)) {
        return removed;
    }
    if let Err(e) = catalog
        .mark_file_removed(id, moss_platform::timestamp::Timestamp::now())
        .await
    {
        tracing::warn!(file = %id, error = %e, "libraries: cannot mark the deleted file removed");
    }
    if let Some(invalidator) = invalidator {
        invalidator.invalidate(id).await;
    }
    removed
}

/// A file an administrator deletes: its row, its library's root and its
/// path below that root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileToDelete {
    /// The `video_files` row.
    pub id: String,
    /// The library root.
    pub root: String,
    /// The path relative to the root.
    pub rel: String,
}

/// Deletes `files` from disk for administrator `by`, then marks the ones
/// gone (deleted, or not there) removed in one transaction that also tells
/// the delete hook (see [`super::deletion`]), and tells vod. A file that
/// could not be deleted keeps its row. With `unmonitor`, a film or episode
/// whose last file goes stops being monitored in that transaction. The caller
/// writes the history. What happened to each file, in order.
pub async fn delete_catalog_files(
    catalog: &Store,
    invalidator: Option<&Arc<dyn Invalidator>>,
    files: &[FileToDelete],
    by: &str,
    unmonitor: bool,
) -> Vec<Removed> {
    let work = files.to_vec();
    let removed = tokio::task::spawn_blocking(move || {
        work.iter()
            .map(|f| remove_file(&f.root, &f.rel))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_else(|e| {
        files
            .iter()
            .map(|_| Removed::Failed(e.to_string()))
            .collect()
    });
    let gone: Vec<String> = files
        .iter()
        .zip(&removed)
        .filter(|(_, r)| !matches!(r, Removed::Failed(_)))
        .map(|(f, _)| f.id.clone())
        .collect();
    if let Err(e) = catalog.mark_files_deleted(&gone, by, unmonitor).await {
        tracing::error!(files = ?gone, error = %e, "libraries: cannot mark the deleted files removed");
    }
    if let Some(invalidator) = invalidator {
        for id in &gone {
            invalidator.invalidate(id).await;
        }
    }
    removed
}

pub(crate) fn safe_root(root: &str) -> bool {
    let path = clean_path(Path::new(root));
    path.is_absolute() && path.parent().is_some()
}

fn query_has_true(raw: &str, name: &str) -> bool {
    raw.split('&').any(|pair| pair == format!("{name}=true"))
}

#[derive(Serialize)]
pub(crate) struct FilesDeleted {
    pub(crate) files_deleted: i64,
    pub(crate) files_failed: i64,
    pub(crate) directories_removed: i64,
}

pub(crate) fn remove_media(root: &str, rels: &[String]) -> FilesDeleted {
    let mut out = FilesDeleted {
        files_deleted: 0,
        files_failed: 0,
        directories_removed: 0,
    };
    let real_root = match std::fs::canonicalize(clean_path(Path::new(root))) {
        Ok(path) => path,
        Err(e) => {
            tracing::warn!(root, error = %e, "libraries: resolve library root");
            out.files_failed = rels.len() as i64;
            return out;
        }
    };
    let mut directories: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    for rel in rels {
        let path = match media_path(&real_root, rel) {
            Ok(path) => path,
            Err(MediaPath::Gone) => continue,
            Err(MediaPath::Outside) => {
                tracing::warn!(
                    root,
                    path = rel,
                    "libraries: file path escapes library root"
                );
                out.files_failed += 1;
                continue;
            }
        };
        match std::fs::remove_file(&path) {
            Ok(()) => {
                out.files_deleted += 1;
                let mut dir = path.parent();
                while let Some(current) = dir {
                    if current == real_root || !current.starts_with(&real_root) {
                        break;
                    }
                    directories.insert(current.to_path_buf());
                    dir = current.parent();
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "libraries: remove media file");
                out.files_failed += 1;
            }
        }
    }
    let mut ordered: Vec<PathBuf> = directories.into_iter().collect();
    ordered.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in ordered {
        if std::fs::remove_dir(&directory).is_ok() {
            out.directories_removed += 1;
        }
    }
    out
}

#[derive(Debug)]
pub(crate) enum MediaPath {
    Outside,
    Gone,
}

pub(crate) fn media_path(real_root: &Path, rel: &str) -> std::result::Result<PathBuf, MediaPath> {
    if rel.is_empty() || Path::new(rel).is_absolute() {
        return Err(MediaPath::Outside);
    }
    for part in rel.replace('\\', "/").split('/') {
        if part == ".." {
            return Err(MediaPath::Outside);
        }
    }
    let path = real_root.join(rel);
    let directory = path.parent().ok_or(MediaPath::Outside)?;
    let real_directory = match std::fs::canonicalize(directory) {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(MediaPath::Gone),
        Err(_) => return Err(MediaPath::Outside),
    };
    if real_directory != real_root && !real_directory.starts_with(real_root) {
        return Err(MediaPath::Outside);
    }
    let name = path.file_name().ok_or(MediaPath::Outside)?;
    Ok(real_directory.join(name))
}

fn remove_images(data_dir: &str, paths: &[String]) {
    let root = clean_path(Path::new(data_dir));
    for rel in paths {
        let Some(path) = image_path(&root, rel) else {
            tracing::warn!(path = rel, "libraries: image path escapes data directory");
            continue;
        };
        super::image_sizes::remove_variants(data_dir, rel);
        if let Err(e) = std::fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %path.display(), error = %e, "libraries: remove image");
            }
        }
    }
}

fn image_path(root: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() {
        return None;
    }
    for part in rel.replace('\\', "/").split('/') {
        if part == ".." {
            return None;
        }
    }
    let path = clean_path(&root.join(rel));
    if path != root && !path.starts_with(root) {
        return None;
    }
    Some(path)
}

// --- folder import -----------------------------------------------------
//
// Port of `internal/catalog/libraries/import.go`.

/// Caps one import request.
pub const MAX_IMPORT_ITEMS: usize = 200;

/// One folder was created.
pub const IMPORT_CREATED: &str = "created";
/// One folder's root path already had a library.
pub const IMPORT_EXISTS: &str = "exists";
/// One folder failed validation or creation.
pub const IMPORT_FAILED: &str = "failed";

#[derive(Serialize)]
pub(crate) struct ExistingJson {
    id: String,
    name: String,
}

#[derive(Serialize)]
pub(crate) struct CandidateJson {
    name: String,
    root_path: String,
    /// `None` when the folder holds nothing to guess from.
    kind: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    confidence: String,
    reason: String,
    existing_library: Option<ExistingJson>,
    /// False for folders an import should leave out by default.
    recommended: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    note: String,
}

/// `GET /api/v1/libraries/import/preview`: what a folder is (one library or
/// a media root) and, for a media root, each subfolder with a guess at its
/// kind. It writes nothing.
async fn import_preview(State(h): State<Arc<Handler>>, request: Request) -> R<Response> {
    let values = api::Query::parse(request.uri().query().unwrap_or_default())?;
    let p = values.get("path").unwrap_or_default();
    if p.is_empty() {
        return Err(
            api::Invalid::new("path", api::Expected::AbsolutePath, api::Got::Missing)
                .error(crate::codes::INVALID_PATH, "path is required")
                .into(),
        );
    }
    let listing = h.dirs.list(p)?;
    let existing = h.store.list_libraries().await.map_err(Failure::internal)?;
    let by_root: std::collections::HashMap<String, Library> = existing
        .into_iter()
        .map(|library| (library.root_path.clone(), library))
        .collect();

    let (shape, self_guess) = folderimport::detect_shape(&listing.path);
    let mut items = Vec::with_capacity(listing.entries.len());
    for entry in &listing.entries {
        if shape != folderimport::SHAPE_COLLECTION {
            break;
        }
        let mut candidate = CandidateJson {
            name: entry.name.clone(),
            root_path: entry.path.clone(),
            kind: None,
            confidence: String::new(),
            reason: String::new(),
            existing_library: None,
            recommended: true,
            note: String::new(),
        };
        if let Some(library) = by_root.get(&entry.path) {
            candidate.existing_library = Some(ExistingJson {
                id: library.id.clone(),
                name: library.name.clone(),
            });
            candidate.recommended = false;
            candidate.note = "already a library".to_string();
        }
        if entry.name.starts_with('.') || entry.name.starts_with('_') {
            candidate.recommended = false;
            candidate.note = "hidden or underscore folder".to_string();
            candidate.reason = "not looked into".to_string();
        } else {
            let guess = folderimport::guess_kind(&entry.path);
            if !guess.kind.is_empty() {
                candidate.kind = Some(guess.kind.clone());
                candidate.confidence = guess.confidence.clone();
            } else if candidate.note.is_empty() {
                candidate.recommended = false;
                candidate.note = "no video files found".to_string();
            }
            candidate.reason = guess.reason.clone();
            // Not sure it is a library, or not sure of its type: leave it
            // unselected and let the admin decide.
            if !guess.kind.is_empty() && candidate.recommended {
                if guess.confidence == folderimport::CONFIDENCE_LOW {
                    candidate.recommended = false;
                    candidate.note = "not sure of the type, check it".to_string();
                } else if !folderimport::library_like(&entry.path) {
                    candidate.recommended = false;
                    candidate.note =
                        "does not look like its own library, add it only if it is one".to_string();
                }
            }
        }
        items.push(candidate);
    }

    let mut out = serde_json::Map::new();
    out.insert("path".into(), serde_json::json!(listing.path));
    out.insert(
        "name".into(),
        serde_json::json!(std::path::Path::new(&listing.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()),
    );
    out.insert("shape".into(), serde_json::json!(shape));
    out.insert("kind".into(), Value::Null);
    out.insert("reason".into(), serde_json::json!(self_guess.reason));
    out.insert("existing_library".into(), Value::Null);
    out.insert(
        "items".into(),
        serde_json::to_value(&items).unwrap_or(Value::Null),
    );
    out.insert("truncated".into(), serde_json::json!(listing.truncated));
    if !self_guess.kind.is_empty() {
        out.insert("kind".into(), serde_json::json!(self_guess.kind));
        out.insert(
            "confidence".into(),
            serde_json::json!(self_guess.confidence),
        );
    }
    if let Some(library) = by_root.get(&listing.path) {
        out.insert(
            "existing_library".into(),
            serde_json::json!(ExistingJson {
                id: library.id.clone(),
                name: library.name.clone(),
            }),
        );
    }
    Ok(api::write_json(StatusCode::OK, &Value::Object(out)))
}

/// `POST /api/v1/libraries/import`: one library per item with the same
/// checks as a single create. A folder that fails does not stop the
/// others; each gets its own result.
async fn import_libraries(State(h): State<Arc<Handler>>, request: Request) -> R<Response> {
    let body: ImportRequest = api::decode_json(request).await?;
    if body.items.is_empty() || body.items.len() > MAX_IMPORT_ITEMS {
        let got = if body.items.is_empty() {
            api::Got::Missing
        } else {
            api::Got::TooLong
        };
        return Err(api::Invalid::new("items", api::Expected::List, got)
            .range(1, MAX_IMPORT_ITEMS)
            .error(
                crate::codes::INVALID_ITEMS,
                format!("items must hold 1 to {MAX_IMPORT_ITEMS} folders"),
            )
            .into());
    }
    let mut results = Vec::with_capacity(body.items.len());
    for item in &body.items {
        let mut result = ImportResultJson {
            name: item.name.clone(),
            root_path: item.root_path.clone(),
            status: String::new(),
            library: None,
            error: None,
        };
        let created = match h
            .validate(&CreateRequest {
                name: item.name.clone(),
                kind: item.kind.clone(),
                root_path: item.root_path.clone(),
                scan_interval_s: body.scan_interval_s,
                scan_schedule: body.scan_schedule.clone(),
            })
            .await
        {
            Ok(mut library) => match h.store.create_library(&mut library).await {
                Ok(()) => Ok(library),
                Err(e) => Err(Failure::internal(e)),
            },
            Err(failure) => Err(failure),
        };
        match created {
            Err(failure) => {
                let (code, message, internal) = match failure {
                    Failure::Api(error) => (error.code.as_str(), error.message, false),
                    Failure::Internal(error) => {
                        tracing::error!(
                            path = %item.root_path,
                            error = %error,
                            "libraries: import create"
                        );
                        (
                            api::codes::INTERNAL.as_str(),
                            "could not create the library".to_string(),
                            true,
                        )
                    }
                };
                let _ = internal;
                result.status = if code == crate::codes::LIBRARY_EXISTS.as_str() {
                    IMPORT_EXISTS.to_string()
                } else {
                    IMPORT_FAILED.to_string()
                };
                result.error = Some(ImportErrorJson { code, message });
            }
            Ok(library) => {
                let counts = LibraryCounts {
                    library_id: library.id.clone(),
                    ..LibraryCounts::default()
                };
                result.status = IMPORT_CREATED.to_string();
                result.library = Some(to_json(&library, Some(&counts)));
            }
        }
        results.push(result);
    }
    Ok(api::write_json(StatusCode::OK, &ImportResponse { results }))
}

#[derive(Deserialize)]
struct ImportItem {
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    root_path: String,
}

#[derive(Deserialize)]
struct ImportRequest {
    /// Absent means no folders, which the validator refuses.
    #[serde(default)]
    items: Vec<ImportItem>,
    #[serde(default)]
    scan_interval_s: Option<i64>,
    #[serde(default)]
    scan_schedule: Option<String>,
}

#[derive(Serialize)]
struct ImportErrorJson {
    code: &'static str,
    message: String,
}

/// Go's `map[string]any{"results": results}`, which holds the one key in
/// order because the values are structs, not a map.
#[derive(Serialize)]
struct ImportResponse {
    results: Vec<ImportResultJson>,
}

#[derive(Serialize)]
struct ImportResultJson {
    name: String,
    root_path: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<LibraryJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ImportErrorJson>,
}
