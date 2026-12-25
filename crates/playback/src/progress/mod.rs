//! Stores and serves per-user watch progress: the resume position of an item,
//! whether it has been watched, and the continue-watching list. Port of
//! `internal/playback/progress`.

pub mod http;
pub mod items;
pub mod resume;
pub mod row;
pub mod series;
pub mod service;
pub mod store;
pub mod thresholds;

use moss_platform::db;
use moss_platform::timestamp::Timestamp;

pub use resume::ResumeLookup;
pub use service::{Report, Save, Service, ServiceError};
pub use store::{EpisodeCounts, EpisodeGroup, PlayedTitle, Store, Title};
pub use thresholds::{Thresholds, DEFAULT_RESUME_MAX_PERCENT};

#[cfg(any(test, feature = "testing"))]
pub mod testenv;

/// Only movies are served through HTTP today; episodes use the same table.
pub const KIND_MOVIE: &str = "movie";
/// The episode owner kind.
pub const KIND_EPISODE: &str = "episode";

/// Why a progress operation failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No progress is stored for an item.
    #[error("progress not found")]
    NotFound,
    /// The database failed.
    #[error(transparent)]
    Db(#[from] db::Error),
}

/// The result of a progress operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Where a save stands among the saves of one player.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct SaveOrder {
    /// The player that sent the save.
    #[serde(rename = "id")]
    pub player: PlayerId,
    /// Counts up with each save of that player.
    pub seq: i64,
}

/// A player's own id: 1 to 64 visible ASCII characters.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct PlayerId(String);

impl PlayerId {
    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PlayerId {
    type Error = &'static str;

    fn try_from(id: String) -> std::result::Result<Self, Self::Error> {
        if (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()) {
            Ok(Self(id))
        } else {
            Err("a player id is 1 to 64 visible ASCII characters")
        }
    }
}

/// One stored progress row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// The user the progress belongs to.
    pub user_id: String,
    /// "movie" or "episode".
    pub owner_kind: String,
    /// The item id.
    pub owner_id: String,
    /// The file the position was reached in, if known.
    pub video_file_id: String,
    /// The resume position.
    pub position_ms: i64,
    /// The item's duration.
    pub duration_ms: i64,
    /// Whether the item counts as watched.
    pub watched: bool,
    /// The item is watched, and the position is a place in a later playback.
    pub replay: bool,
    /// When the position was reached or the mark set, by the server's clock.
    pub updated_at: Timestamp,
}

impl Entry {
    /// Watched to the end, and not being played again.
    pub fn finished(&self) -> bool {
        self.watched && !self.replay
    }
}
