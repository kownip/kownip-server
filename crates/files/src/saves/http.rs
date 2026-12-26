//! The routes of saved titles:
//!
//! - `POST /api/v1/saves`: what the device may keep, with the links.
//! - `POST /api/v1/saves/check`: whether the copies may stay.
//! - `DELETE /api/v1/saves/{id}`: ends the links of one copy.

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};

use moss_metadata::segments::chapters::Chapter;
use moss_metadata::segments::store::PlaybackSegment;
use moss_platform::api::{self, Expected, Failure, Got, Invalid, Level};
use moss_platform::identity::{self, CurrentUser};
use moss_playback::codes::{INVALID_PROFILE, INVALID_SAVE};
use moss_playback::selection::{ClientProfile, Preferences};
use moss_playback::start::save::{SaveError, SavePlan, SaveRequest};
use moss_playback::start::{routes::failure, StartError, SubtitleFont};

use super::{file_path, Allowed, OnDisk, Right, Save, Saves};
use crate::bytes::segment;

/// The most titles one request saves.
const MAX_ITEMS: usize = 100;
/// The most copies one check names.
const MAX_CHECKED: usize = 500;
/// The longest `device_id`, in characters.
const MAX_DEVICE_ID: usize = 128;
/// After this long, the titles that are left are answered `preparing`: each can
/// need a read of its file.
const BUDGET: std::time::Duration = std::time::Duration::from_secs(25);

impl Saves {
    /// Registers the endpoints on `mux`.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self))
            .add("POST /api/v1/saves", Level::User, create)
            .add("POST /api/v1/saves/check", Level::User, check)
            .add("DELETE /api/v1/saves/{id}", Level::User, remove);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    File,
    Hls,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Quality {
    #[default]
    Original,
    Smaller,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBody {
    #[serde(default)]
    items: Vec<ItemBody>,
    #[serde(default)]
    quality: Quality,
    #[serde(default)]
    accept: Vec<Kind>,
    profile: Option<ClientProfile>,
    #[serde(default)]
    preferences: Preferences,
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemBody {
    item_id: String,
    #[serde(default)]
    file_id: String,
    #[serde(default)]
    audio_track: Option<i64>,
}

#[derive(Serialize)]
struct Answers {
    items: Vec<Answer>,
}

#[derive(Serialize)]
struct Answer {
    item_id: String,
    save: Option<SaveBody>,
    refusal: Option<Refusal>,
}

#[derive(Serialize)]
struct Refusal {
    reason: &'static str,
    message: &'static str,
}

/// Why one title is not saved.
#[derive(Debug, Clone, Copy)]
enum Refused {
    NotAllowed,
    OnDemand,
    Smaller,
    NeedsConversion,
    FileMissing,
    NotFound,
    Preparing,
    SourceUnavailable,
}

impl Refused {
    fn body(self) -> Refusal {
        let (reason, message) = match self {
            Refused::NotAllowed => ("not_allowed", "This server does not allow saving titles."),
            Refused::OnDemand => (
                "on_demand_not_allowed",
                "This title streams from a download source, and this server does not allow saving such titles.",
            ),
            Refused::Smaller => (
                "smaller_not_allowed",
                "This server does not make smaller copies.",
            ),
            Refused::NeedsConversion => (
                "needs_conversion",
                "This device cannot play this title as it is, so it cannot be saved.",
            ),
            Refused::FileMissing => ("file_missing", "The server has no file for this title."),
            Refused::NotFound => ("not_found", "This title is not in your libraries."),
            Refused::Preparing => (
                "preparing",
                "The server still reads this file. Try again in a moment.",
            ),
            Refused::SourceUnavailable => (
                "source_unavailable",
                "The server cannot read this title now. Try again later.",
            ),
        };
        Refusal { reason, message }
    }
}

#[derive(Serialize)]
struct SaveBody {
    id: String,
    kind: &'static str,
    quality: &'static str,
    url: String,
    file_id: String,
    file_version: String,
    size_bytes: i64,
    size_exact: bool,
    on_demand: bool,
    audio: Option<AudioBody>,
    subtitles: Vec<SubtitleBody>,
    fonts: Vec<SubtitleFont>,
    chapters: Vec<Chapter>,
    segments: Vec<PlaybackSegment>,
    duration_ms: u64,
}

#[derive(Serialize)]
struct AudioBody {
    number: i64,
    codec: String,
    language: String,
    title: String,
    channels: i64,
    converted: bool,
}

#[derive(Serialize)]
struct SubtitleBody {
    number: i64,
    url: String,
    format: &'static str,
    language: String,
    title: String,
    forced: bool,
    default: bool,
}

fn invalid(problem: Invalid, message: impl Into<String>) -> Failure {
    problem.error(INVALID_SAVE, message.into()).into()
}

async fn create(
    State(saves): State<Arc<Saves>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let session_id = session_of(&request);
    let body: CreateBody = api::decode_json(request).await?;
    let Some(profile) = body.profile else {
        let missing = Invalid::new("profile", Expected::Object, Got::Missing);
        return Err(missing.error(INVALID_PROFILE, "profile is required").into());
    };
    if body.items.is_empty() || body.items.len() > MAX_ITEMS {
        let problem = Invalid::new("items", Expected::List, Got::OutOfRange);
        let message = format!("items must hold 1 to {MAX_ITEMS} titles");
        return Err(invalid(problem.min(1).max(MAX_ITEMS), message));
    }
    if body.accept.is_empty() {
        let problem = Invalid::new("accept", Expected::List, Got::Missing);
        return Err(invalid(
            problem.allowed(["file", "hls"]),
            "accept must name file, hls or both",
        ));
    }
    let device_id = body.device_id.trim().to_string();
    if device_id.is_empty() || device_id.chars().count() > MAX_DEVICE_ID {
        let problem = Invalid::new("device_id", Expected::String, Got::OutOfRange);
        let message = format!("device_id must be 1 to {MAX_DEVICE_ID} characters");
        return Err(invalid(problem.min(1).max(MAX_DEVICE_ID), message));
    }

    let started = Instant::now();
    let mut items = Vec::with_capacity(body.items.len());
    for item in body.items {
        let planned = if !saves.switches.titles() {
            Err(Refused::NotAllowed)
        } else if body.quality == Quality::Smaller {
            Err(Refused::Smaller)
        } else if started.elapsed() > BUDGET {
            Err(Refused::Preparing)
        } else {
            let ask = SaveRequest {
                profile: profile.clone(),
                preferences: body.preferences.clone(),
                file_id: item.file_id,
                audio_track: item.audio_track,
                accept_file: body.accept.contains(&Kind::File),
                accept_hls: body.accept.contains(&Kind::Hls),
                on_demand: saves.switches.on_demand(),
            };
            plan(&saves, &user, &item.item_id, ask).await?
        };
        let (save, refusal) = match planned {
            Err(refused) => (None, Some(refused.body())),
            Ok(plan) => {
                let mut link = None;
                if !body.dry_run {
                    let save = Save {
                        id: moss_platform::random::hex(16),
                        user_id: user.id.clone(),
                        session_id: session_id.clone(),
                        device_id: device_id.clone(),
                        item_id: item.item_id.clone(),
                        file_id: plan.file.id.clone(),
                        library_id: plan.file.library_id.clone(),
                        file_version: plan.file.version.clone(),
                        location: plan.location.clone().unwrap_or_default(),
                        created_at: (saves.now)(),
                    };
                    let id = saves.keep(&save).await.map_err(Failure::internal)?;
                    link = Some((id.clone(), saves.link(&id, &save.file_id)));
                }
                (Some(describe(plan, link)), None)
            }
        };
        items.push(Answer {
            item_id: item.item_id,
            save,
            refusal,
        });
    }
    Ok(api::write_json(StatusCode::OK, &Answers { items }))
}

/// Plans one title. A refusal is an answer for that title; an `Err` fails the
/// request.
async fn plan(
    saves: &Saves,
    user: &identity::User,
    item_id: &str,
    ask: SaveRequest,
) -> Result<Result<SavePlan, Refused>, Failure> {
    let plan = match saves.starts.plan_save(Some(user), item_id, ask).await {
        Ok(plan) => plan,
        Err(SaveError::OnDemand) => return Ok(Err(Refused::OnDemand)),
        Err(SaveError::NeedsConversion) => return Ok(Err(Refused::NeedsConversion)),
        Err(SaveError::Start(error)) => {
            return Ok(Err(match error {
                StartError::ItemNotFound(_) => Refused::NotFound,
                StartError::NoPlayableFile(_)
                | StartError::FileNotInItem(_)
                | StartError::FileNotFound(_) => Refused::FileMissing,
                StartError::NotProbed(_) | StartError::Preparing { .. } => Refused::Preparing,
                StartError::ProbeFailed(_)
                | StartError::InvalidStreamLayout
                | StartError::SourceUnavailable { .. } => Refused::SourceUnavailable,
                StartError::CannotPlay(_) => Refused::NeedsConversion,
                error @ (StartError::Invalid(_)
                | StartError::TranscodeBusy(_)
                | StartError::Internal(_)) => return Err(failure(error)),
            }))
        }
    };
    let library = saves.store.get_library(&plan.file.library_id).await;
    let on_disk = Allowed {
        save: Save {
            id: String::new(),
            user_id: String::new(),
            session_id: String::new(),
            device_id: String::new(),
            item_id: String::new(),
            file_id: plan.file.id.clone(),
            library_id: plan.file.library_id.clone(),
            file_version: plan.file.version.clone(),
            location: String::new(),
            created_at: Default::default(),
        },
        file: plan.file.clone(),
        root: library.map_err(Failure::internal)?.root_path,
        on_demand: plan.on_demand,
    };
    Ok(match on_disk.on_disk().await {
        OnDisk::Same => Ok(plan),
        // The next scan reads the new file.
        OnDisk::Other => Err(Refused::Preparing),
        OnDisk::Missing => Err(Refused::FileMissing),
    })
}

/// The answer for a planned save; `link` is its id and the front of its links,
/// `None` for a dry run.
fn describe(plan: SavePlan, link: Option<(String, String)>) -> SaveBody {
    let (id, front) = link.unzip();
    let url = |path: String| match &front {
        Some(front) => format!("{front}/{path}"),
        None => String::new(),
    };
    let file = segment(&plan.file.id);
    let subtitles = plan.subtitles.into_iter().map(|saved| SubtitleBody {
        number: saved.track.number,
        url: url(format!(
            "{}/{file}/sub-t{}.{}",
            super::PROTOCOL,
            saved.track.number,
            saved.format
        )),
        format: saved.format,
        language: saved.track.language,
        title: saved.track.title,
        forced: saved.track.forced,
        default: saved.track.default,
    });
    let fonts = plan.fonts.into_iter().map(|font| SubtitleFont {
        url: url(format!("hlsfmp4/{file}/attachment-{}", font.index)),
        mime: moss_vodengine::attachment_mime(&font.mime_type).to_string(),
        name: font.name,
    });
    let direct = plan.location.is_none();
    SaveBody {
        kind: if direct { "file" } else { "hls" },
        quality: "original",
        subtitles: subtitles.collect(),
        fonts: fonts.collect(),
        url: url(plan.location.unwrap_or_else(|| file_path(&plan.file))),
        id: id.unwrap_or_default(),
        file_id: plan.file.id,
        file_version: plan.file.version,
        size_bytes: plan.file.size,
        size_exact: direct,
        on_demand: plan.on_demand,
        audio: plan.audio.map(|track| AudioBody {
            number: track.number,
            channels: track.audio.map_or(0, |audio| audio.channels),
            codec: track.codec_name,
            language: track.language,
            title: track.title,
            converted: plan.audio_converted,
        }),
        chapters: plan.chapters,
        segments: plan.segments,
        duration_ms: plan.duration_ms,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckBody {
    #[serde(default)]
    ids: Vec<String>,
}

#[derive(Serialize)]
struct Checks {
    saves: Vec<Check>,
}

#[derive(Serialize)]
struct Check {
    id: String,
    status: &'static str,
    segments: Vec<PlaybackSegment>,
}

async fn check(
    State(saves): State<Arc<Saves>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let session_id = session_of(&request);
    let body: CheckBody = api::decode_json(request).await?;
    if body.ids.is_empty() || body.ids.len() > MAX_CHECKED {
        let problem = Invalid::new("ids", Expected::List, Got::OutOfRange);
        let message = format!("ids must hold 1 to {MAX_CHECKED} saves");
        return Err(invalid(problem.min(1).max(MAX_CHECKED), message));
    }
    let own = saves
        .take_over(&user.id, &session_id, &body.ids)
        .await
        .map_err(Failure::internal)?;
    let mut answers = Vec::with_capacity(body.ids.len());
    for id in body.ids {
        let (status, segments) = match own.get(&id) {
            None => ("denied", Vec::new()),
            Some(save) => status(&saves, &user, save).await?,
        };
        answers.push(Check {
            id,
            status,
            segments,
        });
    }
    Ok(api::write_json(StatusCode::OK, &Checks { saves: answers }))
}

/// What the app does with the copy, and the parts to skip in it.
async fn status(
    saves: &Saves,
    user: &identity::User,
    save: &Save,
) -> Result<(&'static str, Vec<PlaybackSegment>), Failure> {
    let internal = |e: String| Failure::internal(CheckError(e));
    let right = saves.right_of(user, save.clone()).await.map_err(internal)?;
    let word = match right {
        Right::Denied => "denied",
        Right::Allowed(allowed) if saves.switched_on(&allowed) => {
            let segments = saves.starts.saved_segments(&allowed.file).await;
            return Ok(("ok", segments.map_err(failure)?));
        }
        // The file is only out of reach now; the transfer tries again.
        Right::Missing if saves.switches.titles() => "ok",
        _ if !saves.switches.titles() => "stopped",
        Right::Allowed(_) | Right::Stopped | Right::Missing => "stopped",
        Right::Changed => match saves.has_file(&save.item_id).await.map_err(internal)? {
            true => "replaced",
            false => "gone",
        },
    };
    Ok((word, Vec::new()))
}

impl Saves {
    /// Whether the title has a file now.
    async fn has_file(&self, item_id: &str) -> Result<bool, String> {
        let row = self
            .store
            .db()
            .query("SELECT 1 FROM video_files WHERE owner_id = ? AND removed_at IS NULL LIMIT 1")
            .bind(item_id)
            .fetch_optional(self.store.db())
            .await
            .map_err(|e| e.to_string())?;
        Ok(row.is_some())
    }
}

async fn remove(
    State(saves): State<Arc<Saves>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, Failure> {
    saves
        .remove(&user.id, &id)
        .await
        .map_err(Failure::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The sign-in of the request; empty when it has none, which gives links that
/// never work.
fn session_of(request: &Request) -> String {
    identity::session_from(request.extensions())
        .unwrap_or_default()
        .to_string()
}

/// A failure the client sees as a 500.
#[derive(Debug)]
struct CheckError(String);

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "check a save: {}", self.0)
    }
}

impl std::error::Error for CheckError {}
