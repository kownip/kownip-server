//! The download queue and history:
//!
//! - `GET /api/v1/admin/download-queue`: the open grabs and those whose import
//!   failed, each with what its client
//!   says about it now (one call per client); and `held`, the releases that
//!   wait before an automatic download (see `held.rs`).
//! - `GET /api/v1/admin/grabs?state=..&limit=..&cursor=..`: grabs, newest
//!   first, a page at a time (the history is the finished states).
//! - `GET /api/v1/admin/grabs/{id}`: one grab, in any state.
//! - `DELETE /api/v1/admin/grabs/{id}?blocklist=..&removal=..`: remove an
//!   open grab, as Sonarr's remove asks: block the release (and search for
//!   the next one now, or let the request wait), and remove the download and
//!   its files from the client or leave it there.
//! - `POST /api/v1/admin/grabs/{id}/pause`, `.../resume`: pause or resume
//!   an open grab in its client.
//! - `POST /api/v1/admin/grabs/{id}/import`: retry the import of a grab
//!   whose import failed.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use base64::Engine as _;
use http::StatusCode;
use serde::Serialize;
use serde_json::json;

use super::grabs::{grab_view, GrabView};
use super::{client_problem, no_content, Handler};
use moss_acquisition::activity::{Activity, Live};
use moss_acquisition::blocklist::Blocklist;
use moss_acquisition::grab::{state, GrabRecord, GrabStore, TitleCheck};
use moss_acquisition::poll::Removed;
use moss_download::ClientKind;
use moss_platform::api::{self, Expected, Failure, Got, Invalid, Query};
use moss_platform::timestamp::Timestamp;

/// Grabs per history page when no limit is given.
const DEFAULT_LIMIT: i64 = 50;
/// The largest history page.
const MAX_LIMIT: i64 = 500;

/// One open grab (or one whose import failed) with its client's view of it.
#[derive(Serialize)]
struct QueueEntry<'a> {
    #[serde(flatten)]
    grab: GrabView<'a>,
    /// `None` when the client could not be asked or does not list it.
    live: Option<Live<'a>>,
    /// Why the client could not be asked.
    client_error: Option<String>,
    /// Whether the grab can be paused and resumed.
    can_pause: bool,
}

/// Pause or resume.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Switch {
    Pause,
    Resume,
}

fn limit_error(got: Got) -> Failure {
    Invalid::new("limit", Expected::Integer, got)
        .range(1, MAX_LIMIT)
        .error(
            api::codes::INVALID_LIMIT,
            format!("limit must be between 1 and {MAX_LIMIT}"),
        )
        .into()
}

/// The cursor after `g`: its `created_at` and id.
fn cursor_of(g: &GrabRecord) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{}:{}", g.created_at.0, g.id))
}

fn parse_cursor(raw: &str) -> Result<(Timestamp, String), Failure> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| api::invalid_cursor())?;
    let text = String::from_utf8(bytes).map_err(|_| api::invalid_cursor())?;
    let (at, id) = text.split_once(':').ok_or_else(api::invalid_cursor)?;
    let at: i64 = at.parse().map_err(|_| api::invalid_cursor())?;
    Ok((Timestamp(at), id.to_string()))
}

/// The `blocklist` values of a remove, and what each one does next.
const BLOCKLIST: [(&str, Removed); 3] = [
    ("none", Removed::Cancel),
    ("search", Removed::BlockAndSearch),
    ("only", Removed::BlockOnly),
];
/// The `removal` values of a remove: `remove` deletes the download and its
/// files in the client; `ignore` leaves them there and moss stops following
/// the download.
const REMOVAL: [&str; 2] = ["remove", "ignore"];

/// The value of the enum parameter `name` (`default` when it is absent), or
/// `invalid_removal` when it is not one of `allowed`.
fn removal_param<'a>(
    query: &'a Query,
    name: &'static str,
    allowed: &[&'static str],
    default: &'a str,
) -> Result<&'a str, Failure> {
    let value = query.get(name).unwrap_or(default);
    if allowed.contains(&value) {
        return Ok(value);
    }
    Err(Invalid::new(name, Expected::OneOf, Got::Unknown)
        .allowed(allowed.iter().copied())
        .error(
            crate::codes::INVALID_REMOVAL,
            format!("{name} must be one of {}", allowed.join(", ")),
        )
        .into())
}

impl Handler {
    /// Pauses or resumes an open grab in its client. The poller sees the
    /// new client state on its next pass.
    async fn switch_grab(&self, id: &str, switch: Switch) -> Result<Response, Failure> {
        let grab = self
            .grab_store
            .get(id)
            .await
            .map_err(Failure::internal)?
            .ok_or_else(|| Failure::from(api::not_found("grab", id, "grab not found")))?;
        let verb = match switch {
            Switch::Pause => "paused",
            Switch::Resume => "resumed",
        };
        if !state::OPEN.contains(&grab.state.as_str()) {
            return Err(api::conflict(
                crate::codes::GRAB_CLOSED,
                format!("the download is over; only an open download can be {verb}"),
            )
            .with_details(json!({ "state": grab.state }))
            .into());
        }
        let unsupported = |reason: &str| -> Failure {
            api::conflict(
                crate::codes::PAUSE_UNSUPPORTED,
                format!("the download cannot be {verb}: {reason}"),
            )
            .into()
        };
        let stored = match grab.client_id.as_deref() {
            None => return Err(unsupported("the download client was deleted")),
            Some(client_id) => match self.store.get_client(client_id).await {
                Ok(stored) => stored,
                Err(moss_acquisition::clients::store::Error::NotFound) => {
                    return Err(unsupported("the download client was deleted"))
                }
                Err(e) => return Err(Failure::internal(e)),
            },
        };
        let kind: ClientKind = stored.settings.client_kind();
        if !kind.can_pause() {
            return Err(unsupported(&format!(
                "a {} client cannot pause",
                kind.key()
            )));
        }
        let adapter = moss_download::build_with(
            kind,
            grab.connection(&stored),
            self.client_http.clone(),
            self.usenet.as_ref(),
        );
        let done = match switch {
            Switch::Pause => adapter.pause(&grab.client_item_id).await,
            Switch::Resume => adapter.resume(&grab.client_item_id).await,
        };
        done.map_err(|e| match e {
            moss_download::Error::Unsupported(what) => {
                unsupported(&format!("{what} is not supported"))
            }
            e => {
                let problem = client_problem(&e);
                Failure::from(
                    api::Error::new(crate::codes::DOWNLOAD_CLIENT_ERROR, problem.message)
                        .with_details(json!({ "reason": problem.code })),
                )
            }
        })?;
        Ok(no_content())
    }
}

pub(super) async fn list_grabs(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let mut states: Vec<&str> = Vec::new();
    for raw in query.all("state") {
        for s in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let Some(known) = state::ALL.iter().find(|k| **k == s) else {
                return Err(Invalid::new("state", Expected::OneOf, Got::Unknown)
                    .allowed(state::ALL)
                    .error(
                        moss_acquisition::codes::INVALID_STATE,
                        format!("state must be one of {}", state::ALL.join(", ")),
                    )
                    .into());
            };
            if !states.contains(known) {
                states.push(known);
            }
        }
    }
    let limit = match query.get("limit").filter(|l| !l.is_empty()) {
        None => DEFAULT_LIMIT,
        Some(raw) => {
            let n: i64 = raw.parse().map_err(|_| limit_error(Got::NotANumber))?;
            if !(1..=MAX_LIMIT).contains(&n) {
                return Err(limit_error(Got::OutOfRange));
            }
            n
        }
    };
    let after = match query.get("cursor").filter(|c| !c.is_empty()) {
        Some(raw) => Some(parse_cursor(raw)?),
        None => None,
    };
    let request_id = query
        .get("request")
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let mut page = h
        .grab_store
        .page(
            &states,
            request_id,
            after.as_ref().map(|(at, id)| (*at, id.as_str())),
            limit + 1,
        )
        .await
        .map_err(Failure::internal)?;
    let next_cursor = if page.len() as i64 > limit {
        page.truncate(limit as usize);
        page.last().map(cursor_of)
    } else {
        None
    };
    let names = h.store.client_names().await.map_err(Failure::internal)?;
    let items: Vec<GrabView> = page.iter().map(|g| grab_view(g, &names)).collect();
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "items": items, "next_cursor": next_cursor }),
    ))
}

pub(super) async fn queue(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let open = h.grab_store.active().await.map_err(Failure::internal)?;
    let activity = Activity::ask(&h.store, &h.client_http, h.usenet.as_ref(), &open)
        .await
        .map_err(Failure::internal)?;
    let names = h.store.client_names().await.map_err(Failure::internal)?;
    // Newest first, as the history.
    let entries: Vec<QueueEntry> = open
        .iter()
        .rev()
        .map(|g| {
            let look = activity.look(g);
            QueueEntry {
                grab: grab_view(g, &names),
                live: look.live,
                client_error: look.client_error,
                // Only an open download can be paused (`switch_grab`).
                can_pause: look.can_pause && state::OPEN.contains(&g.state.as_str()),
            }
        })
        .collect();
    let holds = match &h.holds {
        Some(holds) => holds.list().await.map_err(Failure::internal)?,
        None => Vec::new(),
    };
    let held: Vec<_> = holds.iter().filter_map(super::held::view).collect();
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "items": entries, "held": held }),
    ))
}

pub(super) async fn pause_grab(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    h.switch_grab(&id, Switch::Pause).await
}

/// Sets a grab whose import failed back to `completed`; the poller
/// imports it on its next pass. `?anyway=true`: also when its files name
/// another title.
pub(super) async fn retry_grab_import(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let anyway = match query.get("anyway") {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(Invalid::new("anyway", Expected::OneOf, Got::Unknown)
                .allowed(["true", "false"])
                .error(crate::codes::INVALID_GRAB, "anyway must be true or false")
                .into())
        }
    };
    let grab = h
        .grab_store
        .get(&id)
        .await
        .map_err(Failure::internal)?
        .ok_or_else(|| Failure::from(api::not_found("grab", &id, "grab not found")))?;
    if grab.state != state::IMPORT_FAILED {
        return Err(closed(RETRY_CLOSED, &grab.state));
    }
    // Before the move: the poller can import it at once after that.
    h.grab_store
        .set_title_check(&grab.id, anyway.then_some(TitleCheck::Trusted))
        .await
        .map_err(Failure::internal)?;
    // The poller does not touch an `import_failed` grab, but a second
    // retry or a remove may have moved it since it was read.
    let moved = h
        .grab_store
        .transition(
            &grab.id,
            &[state::IMPORT_FAILED],
            state::COMPLETED,
            None,
            Timestamp::now(),
        )
        .await
        .map_err(Failure::internal)?;
    if !moved {
        return Err(lost_race(&h, &id, |_| RETRY_CLOSED).await);
    }
    let grab = h
        .grab_store
        .get(&id)
        .await
        .map_err(Failure::internal)?
        .ok_or_else(|| Failure::from(api::not_found("grab", &id, "grab not found")))?;
    let names = h.store.client_names().await.map_err(Failure::internal)?;
    Ok(api::write_json(
        StatusCode::ACCEPTED,
        &grab_view(&grab, &names),
    ))
}

pub(super) async fn resume_grab(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    h.switch_grab(&id, Switch::Resume).await
}

/// One grab, in any state (a link to a download names it by its id).
pub(super) async fn get_grab(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let grab = h
        .grab_store
        .get(&id)
        .await
        .map_err(Failure::internal)?
        .ok_or_else(|| Failure::from(api::not_found("grab", &id, "grab not found")))?;
    let names = h.store.client_names().await.map_err(Failure::internal)?;
    Ok(api::write_json(StatusCode::OK, &grab_view(&grab, &names)))
}

pub(super) async fn delete_grab(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let names = BLOCKLIST.map(|(name, _)| name);
    let blocklist = removal_param(&query, "blocklist", &names, "none")?;
    let how = BLOCKLIST
        .iter()
        .find(|(name, _)| *name == blocklist)
        .map_or(Removed::Cancel, |(_, how)| *how);
    let block = how.blocked();
    let ignore = removal_param(&query, "removal", &REMOVAL, "remove")? == "ignore";
    let grab = h
        .grab_store
        .get(&id)
        .await
        .map_err(Failure::internal)?
        .ok_or_else(|| Failure::from(api::not_found("grab", &id, "grab not found")))?;
    if let Some(message) = remove_refused(&grab.state) {
        return Err(closed(message, &grab.state));
    }
    // A client that is gone has nothing left to remove; an ignored download
    // stays in its client.
    let client = match grab.client_id.as_deref().filter(|_| !ignore) {
        Some(client_id) => match h.store.get_client(client_id).await {
            Ok(stored) => Some(stored),
            Err(moss_acquisition::clients::store::Error::NotFound) => None,
            Err(e) => return Err(Failure::internal(e)),
        },
        None => None,
    };
    // The grab is claimed before the client is asked: a poll pass that
    // read it cannot start an import of a download the client is deleting,
    // and a second remove is a conflict. The remove wins over any state it
    // may take, and the blocklist entry is written only with it. A grab
    // that is over by now (imported, failed, lost, removed) or whose import
    // started is a conflict, as above.
    let now = Timestamp::now();
    let mut tx = h.grab_store.db().begin().await.map_err(Failure::internal)?;
    let moved = GrabStore::transition_tx(
        &mut tx,
        &grab.id,
        &REMOVABLE,
        state::REMOVED,
        Some("removed by an administrator"),
        now,
    )
    .await
    .map_err(Failure::internal)?;
    if !moved {
        tx.rollback().await.map_err(Failure::internal)?;
        return Err(lost_race(&h, &id, |s| remove_refused(s).unwrap_or(REMOVE_CLOSED)).await);
    }
    if block {
        Blocklist::add_tx(
            &mut tx,
            &grab.release_title,
            grab.info_hash.as_deref(),
            grab.protocol,
            grab.indexer_id.as_deref(),
            grab.info_url.as_deref(),
            Some(&grab.id),
            "removed by an administrator",
            now,
        )
        .await
        .map_err(Failure::internal)?;
    }
    tx.commit().await.map_err(Failure::internal)?;
    // The grab stays removed when the client fails: the response says so,
    // and what follows the remove (history, the request) still happens.
    let client_failure = match client {
        Some(stored) => {
            let adapter = moss_download::build_with(
                stored.settings.client_kind(),
                grab.connection(&stored),
                h.client_http.clone(),
                h.usenet.as_ref(),
            );
            h.grab_store
                .remove_from_client(&grab, adapter.as_ref())
                .await
                .err()
                .map(|e| {
                    let problem = client_problem(&e);
                    let message = format!(
                        "the download is removed here, but its client did not delete it yet; \
                         kownip will ask the client again ({})",
                        problem.message
                    );
                    Failure::from(
                        api::Error::new(crate::codes::DOWNLOAD_CLIENT_ERROR, message)
                            .with_details(json!({ "reason": problem.code })),
                    )
                })
        }
        None => None,
    };
    if block {
        moss_acquisition::grab_history::download_failed(
            h.grab_store.db(),
            &grab,
            "removed by an administrator",
            true,
        )
        .await;
    }
    if let Some(events) = &h.events {
        events.removed(&grab.id, how).await;
    }
    match client_failure {
        Some(failure) => Err(failure),
        None => Ok(no_content()),
    }
}

const RETRY_CLOSED: &str = "only a download whose import failed can be retried";
const REMOVE_CLOSED: &str = "the download is over; only an open download can be removed";
const REMOVE_IMPORTING: &str = "the download is being imported; remove it when the import is over";

/// The states a remove takes a grab from: those that still show, but not
/// `importing`. An import that is writing files would lose its end to the
/// remove and leave the files in the library under a removed grab.
const REMOVABLE: [&str; 4] = [
    state::GRABBED,
    state::DOWNLOADING,
    state::COMPLETED,
    state::IMPORT_FAILED,
];

/// Why a grab in `state` cannot be removed, or `None` when it can.
fn remove_refused(state: &str) -> Option<&'static str> {
    if state == state::IMPORTING {
        Some(REMOVE_IMPORTING)
    } else if REMOVABLE.contains(&state) {
        None
    } else {
        Some(REMOVE_CLOSED)
    }
}

/// The conflict of an action the grab's state (`state`) does not allow.
fn closed(message: &str, state: &str) -> Failure {
    api::conflict(crate::codes::GRAB_CLOSED, message)
        .with_details(json!({ "state": state }))
        .into()
}

/// The conflict of an action that lost the race to another writer: the
/// grab, read again, is in a state the action does not allow.
async fn lost_race(h: &Handler, id: &str, message: fn(&str) -> &'static str) -> Failure {
    match h.grab_store.get(id).await {
        Ok(Some(grab)) => closed(message(&grab.state), &grab.state),
        Ok(None) => api::not_found("grab", id, "grab not found").into(),
        Err(e) => Failure::internal(e),
    }
}
