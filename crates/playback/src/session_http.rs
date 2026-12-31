//! The endpoints a player calls about its own playback session: stop it, and
//! report how it went. Only the session's own user may call them; another
//! user's session answers as if it did not exist.

use std::sync::Arc;

use axum::extract::{Path, RawQuery, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Deserialize;

use crate::history::reports::{Report, Store as ReportStore};
use crate::history::store::Store as HistoryStore;
use crate::sessions::{Registry, Stopped};
use moss_platform::api::{self, Failure, Level};
use moss_platform::identity::{CurrentUser, User};
use moss_platform::timestamp::Timestamp;

/// The longest error code a report may carry.
pub const MAX_ERROR_CODE: usize = 64;
/// The longest error message a report may carry.
pub const MAX_ERROR_MESSAGE: usize = 500;
/// The largest time a report may state (7 days), for each of its times.
pub const MAX_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The largest stall count a report may state.
pub const MAX_STALLS: i64 = 1_000_000;

/// What runs after a player stops its session, with the user who stopped it:
/// the server logs it and releases the file's transcode runs.
pub type OnStop =
    Arc<dyn Fn(User, Stopped) -> futures_util::future::BoxFuture<'static, ()> + Send + Sync>;

/// Serves `DELETE /api/v1/playback/sessions/{id}` and
/// `POST /api/v1/playback/sessions/{id}/report`.
pub struct Handler {
    registry: Arc<Registry>,
    history: HistoryStore,
    reports: ReportStore,
    on_stop: Option<OnStop>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Handler {
    /// Builds the handler over the registry, the history rows (which say whose
    /// a finished session was) and the report table.
    pub fn new(registry: Arc<Registry>, history: HistoryStore, reports: ReportStore) -> Handler {
        Handler {
            registry,
            history,
            reports,
            on_stop: None,
            now: Arc::new(Timestamp::now),
        }
    }

    /// Runs `on_stop` after each session a player stops. A session that had
    /// already ended does not run it.
    pub fn with_on_stop(mut self, on_stop: OnStop) -> Handler {
        self.on_stop = Some(on_stop);
        self
    }

    /// Replaces the clock; the tests pin it.
    pub fn with_clock(mut self, now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> Handler {
        self.now = now;
        self
    }

    /// Registers the routes on `mux`.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self))
            .add("DELETE /api/v1/playback/sessions/{id}", Level::User, stop)
            .add(
                "POST /api/v1/playback/sessions/{id}/report",
                Level::User,
                report,
            );
    }

    /// Whether `user_id` owns the session: the registry knows it, or the
    /// history has its row.
    async fn owns(&self, id: &str, user_id: &str) -> Result<bool, Failure> {
        if let Some(owner) = self.registry.owner(id) {
            return Ok(owner == user_id);
        }
        match self.history.owner(id).await {
            Ok(owner) => Ok(owner.as_deref() == Some(user_id)),
            Err(e) => Err(Failure::internal(SessionError(e.to_string()))),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("playback session: {0}")]
struct SessionError(String);

fn not_found(id: &str) -> Failure {
    api::not_found("session", id, "session not found").into()
}

fn no_content() -> Response {
    // Cannot fail: the status is a literal and no header value is set.
    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .body(axum::body::Body::empty())
        .expect("valid response")
}

/// The player says it stopped. A session that already ended (its link expired
/// and the registry dropped it) is not an error for its own user. With
/// `end_link=true` its signed link serves nothing any more.
async fn stop(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    if !h.owns(&id, &user.id).await? {
        return Err(not_found(&id));
    }
    let ends_link = |query: String| query.split('&').any(|pair| pair == "end_link=true");
    if query.is_some_and(ends_link) {
        h.registry.end_link(&id);
    }
    if let Some(stopped) = h.registry.stop(&id, &user.id, (h.now)()) {
        if let Some(on_stop) = &h.on_stop {
            on_stop(user, stopped).await;
        }
    }
    Ok(no_content())
}

/// What a player reports about its session.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportBody {
    /// Whether the player showed a first frame.
    first_frame: Option<bool>,
    /// How long the first frame took.
    #[serde(default)]
    first_frame_ms: Option<i64>,
    /// The player's error.
    #[serde(default)]
    error: Option<PlayerError>,
    #[serde(default)]
    stall_count: i64,
    #[serde(default)]
    stall_ms: i64,
    #[serde(default)]
    played_ms: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayerError {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

fn out_of_range(field: &'static str, max: i64) -> Failure {
    api::Invalid::new(field, api::Expected::Integer, api::Got::OutOfRange)
        .range(0, max)
        .error(
            crate::codes::INVALID_PLAYER_REPORT,
            format!("{field} must be between 0 and {max}"),
        )
        .into()
}

fn too_long(field: &'static str, max: usize) -> Failure {
    api::Invalid::new(field, api::Expected::String, api::Got::TooLong)
        .max(max)
        .error(
            crate::codes::INVALID_PLAYER_REPORT,
            format!("{field} must be at most {max} characters"),
        )
        .into()
}

/// Checks a report body and turns it into a stored report.
fn validate(body: ReportBody, id: &str, user_id: &str, now: Timestamp) -> Result<Report, Failure> {
    let Some(first_frame) = body.first_frame else {
        return Err(
            api::Invalid::new("first_frame", api::Expected::OneOf, api::Got::Missing)
                .allowed(["true", "false"])
                .error(
                    crate::codes::INVALID_PLAYER_REPORT,
                    "first_frame is required",
                )
                .into(),
        );
    };
    if let Some(ms) = body.first_frame_ms {
        if !(0..=MAX_MS).contains(&ms) {
            return Err(out_of_range("first_frame_ms", MAX_MS));
        }
        if !first_frame {
            return Err(api::Invalid::new(
                "first_frame_ms",
                api::Expected::Integer,
                api::Got::Mismatch,
            )
            .error(
                crate::codes::INVALID_PLAYER_REPORT,
                "first_frame_ms needs first_frame to be true",
            )
            .into());
        }
    }
    if !(0..=MAX_STALLS).contains(&body.stall_count) {
        return Err(out_of_range("stall_count", MAX_STALLS));
    }
    for (field, value) in [("stall_ms", body.stall_ms), ("played_ms", body.played_ms)] {
        if !(0..=MAX_MS).contains(&value) {
            return Err(out_of_range(field, MAX_MS));
        }
    }
    let error = body.error.unwrap_or_default();
    if error.code.chars().count() > MAX_ERROR_CODE {
        return Err(too_long("error.code", MAX_ERROR_CODE));
    }
    if error.message.chars().count() > MAX_ERROR_MESSAGE {
        return Err(too_long("error.message", MAX_ERROR_MESSAGE));
    }
    Ok(Report {
        session_id: id.to_string(),
        user_id: user_id.to_string(),
        reported_at: now,
        first_frame,
        first_frame_ms: body.first_frame_ms,
        error_code: error.code.trim().to_string(),
        error_message: error.message.trim().to_string(),
        stall_count: body.stall_count,
        stall_ms: body.stall_ms,
        played_ms: body.played_ms,
    })
}

/// A player's report on its session. The newest report replaces the one
/// before.
async fn report(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let body: ReportBody = api::decode_json(request).await?;
    if !h.owns(&id, &user.id).await? {
        return Err(not_found(&id));
    }
    let report = validate(body, &id, &user.id, (h.now)())?;
    if !report.error_code.is_empty() || !report.error_message.is_empty() {
        h.registry.failed(&id);
    }
    h.reports
        .save(&report)
        .await
        .map_err(|e| Failure::internal(SessionError(e.to_string())))?;
    Ok(no_content())
}

#[cfg(test)]
mod tests;
