//! A title's files and history (design: `docs/title-management.md`,
//! sections 1 and 4).
//!
//! - `GET /api/v1/admin/{series,movies}/{id}/files`: the live files, with
//!   their quality fields and custom-format score.
//! - `PATCH /api/v1/admin/files/{id}`: set a file's quality fields by hand.
//! - `POST /api/v1/admin/files/delete`: delete files from disk.
//! - `GET /api/v1/admin/{series,movies}/{id}/history`: newest first.
//! - `POST /api/v1/admin/history/{id}/failed`: mark a download failed.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use base64::Engine as _;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::store::{FileRow, Kind, TitleProfile};
use super::{not_found, present, store_error, Handler};
use moss_acquisition::blocklist::Blocklist;
use moss_acquisition::grab::{state as grab_state, GrabStore};
use moss_acquisition::quality::{original_language, scoring, BuiltFormats};
use moss_acquisition::usenet_health::{self, CheckError, Health};
use moss_catalog::history::{self, event, Record};
use moss_catalog::libraries::{FileToDelete, Removed};
use moss_platform::api::{self, Expected, Failure, Got, Invalid, Query};
use moss_platform::identity::CurrentUser;
use moss_platform::timestamp::Timestamp;
use moss_release::{score_of, FormatSet, Protocol, Quality, Release, LANGUAGES};

/// The most file ids one delete takes.
pub const MAX_DELETE_FILES: usize = 500;
/// The default and largest history page.
const DEFAULT_HISTORY_LIMIT: i64 = 50;
const MAX_HISTORY_LIMIT: i64 = 200;

/// The reason a grab marked failed by hand gets on the blocklist.
const MARKED_FAILED: &str = "marked failed by an administrator";

#[derive(Serialize)]
struct QualityBody {
    key: String,
    name: &'static str,
}

#[derive(Serialize)]
struct EpisodeBody<'a> {
    id: &'a str,
    season: i64,
    number: i64,
}

#[derive(Serialize)]
struct FileBody<'a> {
    id: &'a str,
    library_id: &'a str,
    rel_path: &'a str,
    size: i64,
    quality: Option<QualityBody>,
    languages: &'a [String],
    release_group: Option<&'a str>,
    quality_source: Option<&'a str>,
    episodes: Vec<EpisodeBody<'a>>,
    custom_format_score: Option<i32>,
    custom_formats: Vec<String>,
    /// Usenet stream files only; null for others and before seeding.
    health: Option<Health>,
}

/// Scores file names under one quality profile, for one title.
struct Scorer {
    profile: Option<moss_release::Profile>,
    formats: Arc<BuiltFormats>,
    set: FormatSet,
}

impl Scorer {
    /// The score and matched format names of `rel_path`'s file name, read as
    /// a release title.
    fn score(&self, rel_path: &str) -> (Option<i32>, Vec<String>) {
        let Some(profile) = &self.profile else {
            return (None, Vec::new());
        };
        let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
        let (score, ids) = score_of(profile, &self.set, &Release::new(name, Protocol::Usenet));
        let matched = ids
            .iter()
            .map(|id| self.formats.name_of(id).unwrap_or(id).to_string())
            .collect();
        (Some(score), matched)
    }
}

fn file_body(
    f: &FileRow,
    (score, formats): (Option<i32>, Vec<String>),
    health: Option<Health>,
) -> FileBody<'_> {
    FileBody {
        id: &f.id,
        library_id: &f.library_id,
        rel_path: &f.rel_path,
        size: f.size,
        quality: f.quality.as_deref().map(|key| QualityBody {
            key: key.to_string(),
            name: Quality::from_key(key).unwrap_or(Quality::Unknown).name(),
        }),
        languages: &f.languages,
        release_group: f.release_group.as_deref(),
        quality_source: f.quality_source.as_deref(),
        episodes: f
            .episodes
            .iter()
            .map(|(id, season, number)| EpisodeBody {
                id,
                season: *season,
                number: *number,
            })
            .collect(),
        custom_format_score: score,
        custom_formats: formats,
        health,
    }
}

#[derive(Serialize)]
struct HistoryBody<'a> {
    id: &'a str,
    event: &'a str,
    episode: Option<Json>,
    source_title: Option<&'a str>,
    quality: Option<&'a str>,
    /// The quality's display name, beside its key.
    quality_name: Option<&'static str>,
    grab_id: Option<&'a str>,
    data: &'a Json,
    created_at: Timestamp,
}

fn history_body(r: &Record) -> HistoryBody<'_> {
    HistoryBody {
        id: &r.id,
        event: &r.event,
        episode: r
            .episode
            .as_ref()
            .map(|e| json!({ "id": e.id, "season": e.season, "number": e.number })),
        source_title: r.source_title.as_deref(),
        quality: r.quality.as_deref(),
        quality_name: r
            .quality
            .as_deref()
            .and_then(moss_release::Quality::name_of_key),
        grab_id: r.grab_id.as_deref(),
        data: &r.data,
        created_at: Timestamp(r.created_at),
    }
}

fn history_cursor(r: &Record) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{}:{}", r.created_at, r.id))
}

fn parse_cursor(raw: &str) -> Result<(i64, String), Failure> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| api::invalid_cursor())?;
    let text = String::from_utf8(bytes).map_err(|_| api::invalid_cursor())?;
    let (at, id) = text.split_once(':').ok_or_else(api::invalid_cursor)?;
    let at: i64 = at.parse().map_err(|_| api::invalid_cursor())?;
    Ok((at, id.to_string()))
}

fn limit_error(got: Got) -> Failure {
    Invalid::new("limit", Expected::Integer, got)
        .range(1, MAX_HISTORY_LIMIT)
        .error(
            api::codes::INVALID_LIMIT,
            format!("limit must be between 1 and {MAX_HISTORY_LIMIT}"),
        )
        .into()
}

fn invalid(field: &'static str, expected: Expected, got: Got, message: String) -> Failure {
    Invalid::new(field, expected, got)
        .error(moss_acquisition::codes::INVALID_REQUEST, message)
        .into()
}

/// A file change. A field that is absent stays; `release_group: null`
/// clears the group.
#[derive(Deserialize)]
struct FilePatch {
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    languages: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    release_group: Option<Option<String>>,
}

/// Why one file was not deleted.
#[derive(Serialize)]
struct DeleteFailure {
    id: String,
    reason: String,
}

impl Handler {
    /// The catalog; the files routes are only served with one.
    fn catalog(&self) -> Result<&moss_catalog::Store, Failure> {
        self.catalog
            .as_deref()
            .ok_or_else(|| Failure::internal(std::io::Error::other("titles: no catalog")))
    }

    /// The profile and formats a title's files are scored with: the title's
    /// profile, else the library default, else the server default.
    async fn scorer(&self, title: &TitleProfile) -> Result<Scorer, Failure> {
        let mut profile = None;
        if let Some(id) = &title.profile_id {
            profile = self.quality.get_profile(id).await.ok();
        }
        if profile.is_none() {
            let id = moss_acquisition::requests::default_profile_id(
                &self.quality,
                Some(&self.defaults),
                &title.library_id,
            )
            .await
            .map_err(|e| Failure::internal(std::io::Error::other(e)))?;
            if let Some(id) = id {
                profile = self.quality.get_profile(&id).await.ok();
            }
        }
        let formats = self.quality.formats().await.map_err(Failure::internal)?;
        let language = title.original_language.as_deref();
        Ok(Scorer {
            profile: profile.map(|p| p.profile),
            set: formats
                .compiled
                .for_title(language.and_then(original_language).as_deref()),
            formats,
        })
    }

    /// The live files of a title as the routes show them.
    async fn files_json(&self, kind: Kind, id: &str) -> Result<Json, Failure> {
        let title = self
            .store
            .title_profile(kind, id)
            .await
            .map_err(store_error(kind.resource(), id))?;
        let files = self
            .store
            .files(kind, id)
            .await
            .map_err(Failure::internal)?;
        let scorer = self.scorer(&title).await?;
        let paths: Vec<String> = files.iter().map(|f| f.rel_path.clone()).collect();
        let scores =
            scoring(move || -> Vec<_> { paths.iter().map(|path| scorer.score(path)).collect() })
                .await;
        let ids: Vec<String> = files.iter().map(|f| f.id.clone()).collect();
        let mut health = usenet_health::health_of(self.store.db(), &ids)
            .await
            .map_err(Failure::internal)?;
        let items: Vec<FileBody> = files
            .iter()
            .zip(scores)
            .map(|(f, score)| file_body(f, score, health.remove(&f.id)))
            .collect();
        Ok(json!({ "items": items }))
    }
}

/// Checks a Usenet stream file now and answers its new health. Misses
/// follow the two-in-a-row rule: one gives `suspect`, not an action.
/// A removed file answers `health: null`.
pub(super) async fn health_check(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let Some(health) = &h.health else {
        return Err(not_found("file", &id));
    };
    match health.check_now(&id).await {
        Ok(h) => Ok(api::write_json(
            StatusCode::OK,
            &json!({ "file_id": id, "health": h }),
        )),
        Err(CheckError::NotFound) => {
            Err(api::not_found("file", &id, "no live Usenet stream file has this id").into())
        }
        Err(CheckError::Busy) => Err(api::Error::new(
            crate::codes::ALREADY_RUNNING,
            "a health check of this file is running",
        )
        .into()),
        Err(CheckError::Db(e)) => Err(Failure::internal(e)),
    }
}

pub(super) async fn list_files(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    kind: Kind,
) -> Result<Response, Failure> {
    let body = h.files_json(kind, &id).await?;
    Ok(api::write_json(StatusCode::OK, &body))
}

pub(super) async fn patch_file(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let (kind, title_id) = h
        .store
        .file_title(&id)
        .await
        .map_err(store_error("file", &id))?;
    let body: FilePatch = api::decode_json(request).await?;
    if body.quality.is_none() && body.languages.is_none() && body.release_group.is_none() {
        return Err(invalid(
            "quality",
            Expected::String,
            Got::Missing,
            "send at least one of quality, languages and release_group".into(),
        ));
    }
    if let Some(q) = &body.quality {
        if Quality::from_key(q).is_none() {
            let keys: Vec<&'static str> = Quality::all().map(Quality::key).collect();
            return Err(Invalid::new("quality", Expected::OneOf, Got::Unknown)
                .allowed(keys)
                .error(
                    moss_acquisition::codes::INVALID_REQUEST,
                    "quality must be a quality key",
                )
                .into());
        }
    }
    let mut languages: Option<Vec<String>> = None;
    if let Some(list) = &body.languages {
        let mut out: Vec<String> = Vec::with_capacity(list.len());
        for l in list {
            let Some(known) = LANGUAGES.iter().find(|k| k.eq_ignore_ascii_case(l.trim())) else {
                return Err(Invalid::new("languages", Expected::OneOf, Got::Unknown)
                    .allowed(LANGUAGES.iter().copied())
                    .error(
                        moss_acquisition::codes::INVALID_REQUEST,
                        format!("{l:?} is not a known language"),
                    )
                    .into());
            };
            if !out.iter().any(|o| o == known) {
                out.push(known.to_string());
            }
        }
        languages = Some(out);
    }
    let group: Option<Option<String>> = body
        .release_group
        .map(|g| g.map(|g| g.trim().to_string()).filter(|g| !g.is_empty()));
    let catalog = h.catalog()?;
    catalog
        .set_file_quality(
            &id,
            body.quality.as_deref(),
            languages.as_deref(),
            group.as_ref().map(|g| g.as_deref()),
        )
        .await
        .map_err(|e| match e {
            moss_catalog::Error::NotFound => not_found("file", &id),
            other => Failure::internal(other),
        })?;
    let files = h.files_json(kind, &title_id).await?;
    let item = files["items"]
        .as_array()
        .and_then(|items| items.iter().find(|f| f["id"] == id.as_str()))
        .cloned()
        .ok_or_else(|| not_found("file", &id))?;
    Ok(api::write_json(StatusCode::OK, &item))
}

pub(super) async fn delete_files(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        ids: Vec<String>,
        #[serde(default)]
        unmonitor: bool,
    }
    let body: Body = api::decode_json(request).await?;
    let mut ids: Vec<String> = Vec::with_capacity(body.ids.len());
    for id in body.ids {
        let id = id.trim().to_string();
        if !id.is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() || ids.len() > MAX_DELETE_FILES {
        let got = if ids.is_empty() {
            Got::Missing
        } else {
            Got::TooLong
        };
        return Err(Invalid::new("ids", Expected::List, got)
            .range(1, MAX_DELETE_FILES)
            .error(
                moss_acquisition::codes::INVALID_REQUEST,
                format!("ids must hold 1 to {MAX_DELETE_FILES} file ids"),
            )
            .into());
    }
    let catalog = h.catalog()?;
    // Every file must be live, and every library writable, before any
    // file goes.
    let mut files = Vec::with_capacity(ids.len());
    let mut unknown = Vec::new();
    for id in &ids {
        match catalog.get_video_file(id).await {
            Ok(f) if !f.removed() => files.push(f),
            Ok(_) | Err(moss_catalog::Error::NotFound) => unknown.push(id.clone()),
            Err(e) => return Err(Failure::internal(e)),
        }
    }
    if !unknown.is_empty() {
        return Err(api::not_found(
            "file",
            &unknown[0],
            format!("no live file has the id {}", unknown.join(", ")),
        )
        .with_details(json!({ "resource": "file", "id": unknown[0], "unknown_ids": unknown }))
        .into());
    }
    let mut roots: HashMap<String, String> = HashMap::new();
    for f in &files {
        if roots.contains_key(&f.library_id) {
            continue;
        }
        let library = catalog
            .get_library(&f.library_id)
            .await
            .map_err(Failure::internal)?;
        if !moss_catalog::libraries::can_delete_files(&library.root_path) {
            return Err(api::error(
                moss_catalog::codes::FILES_NOT_WRITABLE,
                "the server cannot write to the library's folder, so it cannot delete its files",
            )
            .into());
        }
        roots.insert(f.library_id.clone(), library.root_path);
    }
    let work: Vec<FileToDelete> = files
        .iter()
        .map(|f| FileToDelete {
            id: f.id.clone(),
            root: roots.get(&f.library_id).cloned().unwrap_or_default(),
            rel: f.rel_path.clone(),
        })
        .collect();
    let outcomes = moss_catalog::libraries::delete_catalog_files(
        catalog,
        h.invalidator.as_ref(),
        &work,
        user.shown_name(),
        body.unmonitor,
    )
    .await;
    let mut deleted = Vec::new();
    let mut missing = Vec::new();
    let mut failed = Vec::new();
    for (f, removed) in files.iter().zip(&outcomes) {
        match removed {
            Removed::Failed(reason) => {
                failed.push(DeleteFailure {
                    id: f.id.clone(),
                    reason: reason.clone(),
                });
                continue;
            }
            Removed::Deleted => deleted.push(f.id.clone()),
            Removed::Missing => missing.push(f.id.clone()),
        }
        let facts = history::file_facts(h.store.db(), &f.id)
            .await
            .ok()
            .flatten();
        if let Some(facts) = facts {
            history::file_deleted(h.store.db(), &facts).await;
        }
    }
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "deleted": deleted, "missing": missing, "failed": failed }),
    ))
}

pub(super) async fn list_history(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
    kind: Kind,
) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let limit = match query.get("limit").filter(|l| !l.is_empty()) {
        None => DEFAULT_HISTORY_LIMIT,
        Some(raw) => {
            let n: i64 = raw.parse().map_err(|_| limit_error(Got::NotANumber))?;
            if !(1..=MAX_HISTORY_LIMIT).contains(&n) {
                return Err(limit_error(Got::OutOfRange));
            }
            n
        }
    };
    let after = match query.get("cursor").filter(|c| !c.is_empty()) {
        Some(raw) => Some(parse_cursor(raw)?),
        None => None,
    };
    let episode = query
        .get("episode_id")
        .filter(|e| !e.is_empty())
        .map(str::to_string);
    h.store
        .title_profile(kind, &id)
        .await
        .map_err(store_error(kind.resource(), &id))?;
    let title_kind = match kind {
        Kind::Series => moss_catalog::TITLE_SERIES,
        Kind::Movie => moss_catalog::TITLE_MOVIE,
    };
    let mut page = history::page(
        h.store.db(),
        title_kind,
        &id,
        episode.as_deref(),
        after.as_ref().map(|(at, id)| (*at, id.as_str())),
        limit + 1,
    )
    .await
    .map_err(Failure::internal)?;
    let next_cursor = if page.len() as i64 > limit {
        page.truncate(limit as usize);
        page.last().map(history_cursor)
    } else {
        None
    };
    let items: Vec<HistoryBody> = page.iter().map(history_body).collect();
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "items": items, "next_cursor": next_cursor }),
    ))
}

pub(super) async fn mark_failed(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let record = history::get(h.store.db(), &id)
        .await
        .map_err(Failure::internal)?
        .ok_or_else(|| not_found("history", &id))?;
    let not_failable = |why: &str| -> Failure {
        api::conflict(crate::codes::HISTORY_NOT_FAILABLE, why.to_string())
            .with_details(json!({ "event": record.event }))
            .into()
    };
    if record.event != event::GRABBED && record.event != event::IMPORTED {
        return Err(not_failable(
            "only a grabbed or imported row can be marked failed",
        ));
    }
    let Some(grab_id) = record.grab_id.as_deref() else {
        return Err(not_failable("the row belongs to no download"));
    };
    let grab = h
        .grabs
        .get(grab_id)
        .await
        .map_err(Failure::internal)?
        .ok_or_else(|| not_failable("the download is no longer known"))?;
    // The state the grab is in when it cannot be marked: already failed,
    // or an import that is writing its files (its end would lose to the
    // mark and leave the files in the library under a failed grab).
    let refused = |state: &str| -> Option<Failure> {
        let why = match state {
            grab_state::FAILED => "the download is already marked failed",
            grab_state::IMPORTING => "the download is being imported",
            _ => return None,
        };
        Some(
            api::conflict(crate::codes::HISTORY_NOT_FAILABLE, why.to_string())
                .with_details(json!({ "event": record.event, "state": state }))
                .into(),
        )
    };
    if let Some(refused) = refused(&grab.state) {
        return Err(refused);
    }
    // From any other state, checked as it is written: a second mark or an
    // import that started since the read is a conflict, and the poller
    // cannot put an open state back over this one. The blocklist entry goes
    // with it.
    let now = Timestamp::now();
    let markable: Vec<&str> = grab_state::ALL
        .into_iter()
        .filter(|s| *s != grab_state::FAILED && *s != grab_state::IMPORTING)
        .collect();
    let mut tx = h.store.db().begin().await.map_err(Failure::internal)?;
    let moved = GrabStore::transition_tx(
        &mut tx,
        &grab.id,
        &markable,
        grab_state::FAILED,
        Some(MARKED_FAILED),
        now,
    )
    .await
    .map_err(Failure::internal)?;
    if !moved {
        tx.rollback().await.map_err(Failure::internal)?;
        let now_in = h
            .grabs
            .get(&grab.id)
            .await
            .map_err(Failure::internal)?
            .ok_or_else(|| not_failable("the download is no longer known"))?;
        return Err(refused(&now_in.state)
            .unwrap_or_else(|| not_failable("the download changed; try again")));
    }
    Blocklist::add_tx(
        &mut tx,
        &grab.release_title,
        grab.info_hash.as_deref(),
        grab.protocol,
        grab.indexer_id.as_deref(),
        grab.info_url.as_deref(),
        Some(&grab.id),
        MARKED_FAILED,
        now,
    )
    .await
    .map_err(Failure::internal)?;
    tx.commit().await.map_err(Failure::internal)?;
    remove_failed_download(&h, &grab).await;
    moss_acquisition::grab_history::download_failed(h.store.db(), &grab, MARKED_FAILED, true).await;
    if let Some(events) = &h.events {
        events.failed(&grab.id, MARKED_FAILED, true, false).await;
    }
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    Ok(response)
}

/// Removes a download marked failed from its client, with its data, when
/// the client is set to remove failed downloads. The writer that moves a
/// grab to `failed` owns this cleanup (the poller does it for a download the
/// client failed): once the grab is `failed` the poller no longer follows
/// it, so nothing else would. A client that is gone or cannot be reached is
/// logged; the mark stands.
async fn remove_failed_download(h: &Handler, grab: &moss_acquisition::grab::GrabRecord) {
    let Some(client_id) = grab.client_id.as_deref() else {
        return;
    };
    let stored = match h.defaults.get_client(client_id).await {
        Ok(stored) => stored,
        Err(moss_acquisition::clients::store::Error::NotFound) => return,
        Err(e) => {
            tracing::warn!(grab = %grab.id, error = %e, "titles: cannot read the download client");
            return;
        }
    };
    if !stored.settings.remove_failed {
        return;
    }
    let adapter = moss_download::build_with(
        stored.settings.client_kind(),
        grab.connection(&stored),
        h.client_http.clone(),
        h.usenet.as_ref(),
    );
    if let Err(e) = adapter.remove(&grab.client_item_id, true).await {
        tracing::warn!(grab = %grab.id, error = %e, "titles: cannot remove the failed download");
    }
}
