//! The playback streams: the open sessions, who is watching what, and whether
//! each one is a direct play or a transcode. Port of `internal/admin/streams`.
//!
//! The endpoint and the dashboard's streams section both use [`Handler::body`],
//! so they cannot drift apart. The sessions and the saved positions come from
//! traits defined here; the app composition wires the playback registry and the
//! progress store in.

pub mod http;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::Serialize;

use moss_platform::timestamp::Timestamp;

pub use http::Handler;

/// Caps the sessions listed. `active` and `transcodes` still count them all.
pub const MAX_ITEMS: usize = 50;

/// The `play_method` of a stream whose video is re-encoded.
pub const METHOD_TRANSCODE: &str = "transcode";

/// A future a source returns.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Lists the open playback sessions at `now`, newest first. Idle sessions are
/// included; they are told apart by [`Session::idle`].
pub trait Source: Send + Sync {
    /// The listed sessions at `now`.
    fn sessions(&self, now: Timestamp) -> BoxFuture<'_, Vec<Session>>;
}

/// The saved progress of an item for a user: the position and when it was
/// saved, or `None` when nothing is saved.
pub trait Positions: Send + Sync {
    /// The saved position for (user, kind, item).
    fn position(
        &self,
        user_id: &str,
        kind: &str,
        item_id: &str,
    ) -> BoxFuture<'_, Option<(i64, Timestamp)>>;
}

/// The streams section: the counts and the newest sessions.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Body {
    /// The number of open sessions, idle ones included.
    pub active: i64,
    /// How many of the open sessions re-encode the video.
    pub transcodes: i64,
    /// At most [`MAX_ITEMS`] sessions, newest first; `[]` when there are none.
    pub items: Vec<Session>,
}

/// One open playback session. Field order and `omitempty` follow Go's
/// `Session`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Session {
    /// The session id.
    pub id: String,
    /// The account.
    pub user: User,
    /// What the playback request named as its client.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<Client>,
    /// The media being played.
    pub item: Item,
    /// When the session opened.
    pub started_at: Timestamp,
    /// The last request that touched it.
    pub last_seen_at: Timestamp,
    /// True once no segment has been requested for the idle gap.
    pub idle: bool,
    /// "direct", "remux" or "transcode".
    pub mode: String,
    /// "direct_play", "direct_stream" or "transcode", as in the playback
    /// history. An audio-only conversion is a direct stream.
    pub play_method: String,
    /// Set for transcodes only.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcode_reason: String,
    /// "hls" or "dash".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub protocol: String,
    /// "mpegts", "fmp4" or "webm".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub packager: String,
    /// The item's duration; omitted when unknown.
    #[serde(skip_serializing_if = "is_zero")]
    pub duration_ms: i64,
    /// The source video stream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<Video>,
    /// The chosen audio stream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Audio>,
    /// What a transcode produces.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Output>,
    /// The item's saved position, but only when it was saved after the session
    /// started. Otherwise omitted, and `started_at` stands in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<i64>,
    /// The bits per second delivered over the last 10 seconds; omitted while
    /// the session is idle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_bps: Option<i64>,
}

/// The source video stream; zero fields are unknown and omitted.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Video {
    /// The codec name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub codec: String,
    /// The picture width.
    #[serde(skip_serializing_if = "is_zero")]
    pub width: i64,
    /// The picture height.
    #[serde(skip_serializing_if = "is_zero")]
    pub height: i64,
}

/// The chosen audio stream; zero fields are unknown and omitted.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Audio {
    /// The codec name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub codec: String,
    /// The channel count.
    #[serde(skip_serializing_if = "is_zero")]
    pub channels: i64,
    /// The language.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
}

/// What a transcode produces; zero fields are unknown and omitted.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Output {
    /// The output video codec.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub video_codec: String,
    /// The height cap in effect.
    #[serde(skip_serializing_if = "is_zero")]
    pub max_height: i64,
    /// The bitrate cap in effect.
    #[serde(skip_serializing_if = "is_zero")]
    pub bitrate_bps: i64,
}

/// The account a session belongs to. `name` is the id until accounts exist.
#[derive(Debug, Clone, Default, Serialize)]
pub struct User {
    /// The user id.
    pub id: String,
    /// The display name.
    pub name: String,
}

/// The name the playback request gave for its client.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Client {
    /// The client's name.
    pub name: String,
}

/// The media a session plays. `season` and `episode` are set for episodes only,
/// `year` when it is known; a `None` is omitted from the JSON.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Item {
    /// The item id.
    pub id: String,
    /// "movie" or "episode".
    pub kind: String,
    /// The title.
    pub title: String,
    /// The series' id, for episodes: a link opens the episode on its page.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub series_id: String,
    /// The series title, for episodes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub series_title: String,
    /// The season number; season 0 is specials.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<i64>,
    /// The episode number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub episode: Option<i64>,
    /// The year.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// The section for a source and positions, at `now`.
pub async fn body_of(
    source: Arc<dyn Source>,
    positions: Option<Arc<dyn Positions>>,
    now: Timestamp,
) -> Body {
    let all = source.sessions(now).await;
    let mut out = Body {
        active: all.len() as i64,
        transcodes: 0,
        items: Vec::new(),
    };
    for session in &all {
        if session.play_method == METHOD_TRANSCODE {
            out.transcodes += 1;
        }
    }
    let mut listed = all;
    if listed.len() > MAX_ITEMS {
        listed.truncate(MAX_ITEMS);
    }
    out.items = listed;
    if let Some(positions) = positions {
        for session in &mut out.items {
            if let Some((position, updated)) = positions
                .position(&session.user.id, &session.item.kind, &session.item.id)
                .await
            {
                if updated.0 > session.started_at.0 {
                    session.position_ms = Some(position);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
