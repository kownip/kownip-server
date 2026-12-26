//! Serves [`Service`] over HTTP: `POST /api/v1/items/{id}/playback` and
//! `GET /api/v1/items/{id}/segments`. The routes decode the request, call the
//! service and turn a [`StartError`] into its answer.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Deserialize;

use super::{
    InvalidRequest, Service, StartError, StartRequest, MAX_CLIENT_NAME, MAX_CLIENT_VERSION,
    MAX_PLAYER_ID,
};
use crate::selection::{self, ClientProfile, Preferences};
use moss_platform::api::{self, Error, Failure, Level};
use moss_platform::identity::CurrentUser;
use moss_platform::timestamp::Duration;

impl Service {
    /// Registers the endpoints on `mux`.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self))
            .add("POST /api/v1/items/{id}/playback", Level::User, start)
            .add("GET /api/v1/items/{id}/segments", Level::User, segments);
    }
}

async fn start(
    State(service): State<Arc<Service>>,
    user: Option<CurrentUser>,
    Path(item_id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let user = user.map(|CurrentUser(user)| user);
    let client_ip = moss_platform::http::client_addr::client_addr(&request);
    let body: StartBody = api::decode_json(request).await?;
    let Some(profile) = body.profile else {
        return Err(
            api::Invalid::new("profile", api::Expected::Object, api::Got::Missing)
                .error(crate::codes::INVALID_PROFILE, "profile is required")
                .into(),
        );
    };
    let request = StartRequest {
        profile,
        preferences: body.preferences,
        file_id: body.file_id,
        quality: body.quality,
        below_height: body.below_height,
        burn_subtitle: body.burn_subtitle,
        subtitle_track: body.subtitle_track,
        audio_track: body.audio_track,
        client_name: body.client_name,
        client_version: body.client_version,
        player_id: body.player_id,
        client_ip,
        watch_party: body.watch_party,
    };
    let response = service
        .start(user.as_ref(), &item_id, request)
        .await
        .map_err(failure)?;
    Ok(api::write_json(StatusCode::OK, &response))
}

/// `GET /api/v1/items/{id}/segments`: the skip segments of the file a
/// start would play (or `?file_id=`), with the same access check. A
/// Watch Party room member passes `?watch_party=`.
async fn segments(
    State(service): State<Arc<Service>>,
    user: Option<CurrentUser>,
    Path(item_id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let user = user.map(|CurrentUser(user)| user);
    let query = api::Query::parse(request.uri().query().unwrap_or_default())?;
    let file_id = query.get("file_id").unwrap_or_default();
    let watch_party = query.get("watch_party").unwrap_or_default();
    let segments = service
        .segments(user.as_ref(), &item_id, file_id, watch_party)
        .await
        .map_err(failure)?;
    Ok(api::write_json(StatusCode::OK, &segments))
}

/// The answer for a refused start.
pub fn failure(error: StartError) -> Failure {
    match error {
        StartError::Invalid(invalid) => invalid_request(invalid).into(),
        StartError::ItemNotFound(item_id) => {
            api::not_found("item", &item_id, "item not found").into()
        }
        StartError::NoPlayableFile(kind) => api::conflict(
            crate::codes::NO_PLAYABLE_FILE,
            format!("{kind} has no files"),
        )
        .into(),
        StartError::FileNotInItem(file_id) => api::error(
            crate::codes::FILE_NOT_FOUND,
            format!("file {file_id} not found"),
        )
        .into(),
        StartError::NotProbed(Some(file_id)) => api::conflict(
            moss_metadata::codes::NOT_PROBED,
            format!("file {file_id} has not been probed"),
        )
        .into(),
        StartError::NotProbed(None) => {
            api::conflict(moss_metadata::codes::NOT_PROBED, "no file has been probed").into()
        }
        StartError::SourceUnavailable { file_id, why } => api::error(
            crate::codes::SOURCE_UNAVAILABLE,
            format!("file {file_id}: {}", why.message()),
        )
        .with_details(serde_json::json!({ "reason": why.reason() }))
        .into(),
        StartError::InvalidStreamLayout => api::error(
            crate::codes::INVALID_STREAM_LAYOUT,
            "This on-demand file's post list cannot be read, so it cannot be played.",
        )
        .into(),
        StartError::Preparing {
            file_id,
            retry_after_s,
        } => api::error(
            crate::codes::PREPARING,
            format!("file {file_id} is being prepared; retry shortly"),
        )
        .with_retry_after(retry_after_s)
        .into(),
        StartError::ProbeFailed(file_id) => api::error(
            crate::codes::PROBE_FAILED,
            format!("failed to probe file {file_id}"),
        )
        .into(),
        StartError::CannotPlay(cannot) => cannot_play(&cannot).into(),
        StartError::FileNotFound(file_id) => {
            api::not_found("file", &file_id, "file not found").into()
        }
        StartError::TranscodeBusy(retry_after) => transcode_busy(retry_after).into(),
        StartError::Internal(message) => Failure::internal(Logged(message)),
    }
}

/// The 400 for a request field the start refuses.
fn invalid_request(invalid: InvalidRequest) -> Error {
    match invalid {
        InvalidRequest::Profile(message) => {
            api::Invalid::new("profile", api::Expected::Object, api::Got::Invalid)
                .error(crate::codes::INVALID_PROFILE, message)
        }
        InvalidRequest::Preferences(message) => {
            api::Invalid::new("preferences", api::Expected::Object, api::Got::Invalid)
                .error(crate::codes::INVALID_PREFERENCES, message)
        }
        InvalidRequest::Quality(message) => {
            api::Invalid::new("quality", api::Expected::OneOf, api::Got::Unknown)
                .allowed(["original", "1080p", "720p", "480p"])
                .error(crate::codes::INVALID_QUALITY, message)
        }
        InvalidRequest::BurnSubtitleRange => api::Invalid::new(
            "burn_subtitle",
            api::Expected::Integer,
            api::Got::OutOfRange,
        )
        .min(1)
        .error(
            crate::codes::INVALID_SUBTITLE,
            "burn_subtitle must be a subtitle track number",
        ),
        InvalidRequest::BurnSubtitleTrack(message) => {
            api::Invalid::new("burn_subtitle", api::Expected::Integer, api::Got::Invalid)
                .error(crate::codes::INVALID_SUBTITLE, message)
        }
        InvalidRequest::SubtitleTrack { out_of_range } => {
            let got = if out_of_range {
                api::Got::OutOfRange
            } else {
                api::Got::Invalid
            };
            api::Invalid::new("subtitle_track", api::Expected::Integer, got)
                .min(1)
                .error(
                    crate::codes::INVALID_SUBTITLE,
                    "subtitle_track must be a subtitle track number and cannot be combined with burn_subtitle",
                )
        }
        InvalidRequest::AudioTrack { out_of_range } => {
            let got = if out_of_range {
                api::Got::OutOfRange
            } else {
                api::Got::Invalid
            };
            api::Invalid::new("audio_track", api::Expected::Integer, got)
                .min(1)
                .error(
                    crate::codes::INVALID_AUDIO,
                    "audio_track must be an audio track number of the file",
                )
        }
        InvalidRequest::ClientName => {
            api::Invalid::new("client_name", api::Expected::String, api::Got::TooLong)
                .max(MAX_CLIENT_NAME)
                .error(
                    crate::codes::INVALID_CLIENT_NAME,
                    format!("client_name must be at most {MAX_CLIENT_NAME} characters"),
                )
        }
        InvalidRequest::ClientVersion => {
            api::Invalid::new("client_version", api::Expected::String, api::Got::TooLong)
                .max(MAX_CLIENT_VERSION)
                .error(
                    crate::codes::INVALID_CLIENT_VERSION,
                    format!("client_version must be at most {MAX_CLIENT_VERSION} characters"),
                )
        }
        InvalidRequest::PlayerId => {
            api::Invalid::new("player_id", api::Expected::String, api::Got::TooLong)
                .max(MAX_PLAYER_ID)
                .error(
                    crate::codes::INVALID_PLAYER_ID,
                    format!("player_id must be at most {MAX_PLAYER_ID} characters"),
                )
        }
    }
}

/// A failure start reports only through the log.
#[derive(Debug, thiserror::Error)]
#[error("start: {0}")]
struct Logged(String);

/// The `details` of the cannot-play answer: Go's
/// `map[string]any{"reasons": reasons}` over a struct slice, so each reason
/// keeps its field order.
#[derive(serde::Serialize)]
struct CannotPlayDetails<'a> {
    reasons: &'a [selection::UnavailableTrack],
}

/// Turns a selection refusal into a final 422. There is no retry hint because
/// another request with the same profile cannot succeed.
fn cannot_play(cannot: &selection::CannotPlayError) -> Error {
    let message = if cannot.message.is_empty() {
        "no supported playback target".to_string()
    } else {
        cannot.message.clone()
    };
    api::error(crate::codes::CANNOT_PLAY, message).with_details(CannotPlayDetails {
        reasons: &cannot.reasons,
    })
}

/// The 503 for a start over the limit on conversions. `Retry-After` and
/// `details.retry_after_s` carry the same whole-second hint; a sub-second wait
/// is rounded up to 1 because `Retry-After` has no smaller unit.
fn transcode_busy(retry_after: Duration) -> Error {
    let millis = retry_after.nanos().max(0) + 999_999_999;
    let mut seconds = millis / 1_000_000_000;
    if seconds < 1 {
        seconds = 1;
    }
    api::error(
        crate::codes::TRANSCODE_BUSY,
        "the server converts as many videos as it may",
    )
    .with_retry_after(seconds)
    .with_details(serde_json::json!({ "retry_after_s": seconds }))
}

/// The body of `POST /api/v1/items/{id}/playback`.
#[derive(Debug, Default, Deserialize)]
struct StartBody {
    #[serde(default)]
    profile: Option<ClientProfile>,
    #[serde(default)]
    preferences: Preferences,
    #[serde(default)]
    file_id: String,
    #[serde(default)]
    quality: String,
    /// The height of an `auto` conversion that did not keep up.
    #[serde(default)]
    below_height: Option<i64>,
    /// The subtitle track number drawn into the picture; absent leaves the
    /// stream unburned.
    #[serde(default)]
    burn_subtitle: Option<i64>,
    /// An explicit subtitle track selection.
    #[serde(default)]
    subtitle_track: Option<i64>,
    /// An explicit audio track selection; it wins over the audio languages.
    #[serde(default)]
    audio_track: Option<i64>,
    /// Labels the session in the streams list. Blank means none.
    #[serde(default)]
    client_name: String,
    /// The version of the app that plays. Blank means none.
    #[serde(default)]
    client_version: String,
    /// The id the player made up for itself. Blank means none.
    #[serde(default)]
    player_id: String,
    /// A Watch Party room id: a member with a room pass may play its current item.
    #[serde(default)]
    watch_party: String,
}
