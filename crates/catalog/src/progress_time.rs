//! The time of a saved position: the position and the duration that a player
//! sent, on the duration of the item's file. One rule for the progress of one
//! item and for the lists that say how far the user is.

use std::collections::HashMap;

use moss_platform::db::{self, DbRef};

/// How far past the end of its file a position can be: a stream can end some
/// frames after the duration of its file.
const PAST_THE_END_MS: i64 = 10_000;

/// Bounds the ids sent in one IN list.
const OWNER_BATCH: usize = 500;

/// The position and duration of a save, `(position_ms, duration_ms)`, on the
/// file's own duration when it is known. The client's duration is what its
/// player found, and that can be wrong by hours. A position at the client's own
/// end is the end of the file. `None`: the file has no such position.
pub fn settle(position: i64, duration: i64, file: Option<i64>) -> Option<(i64, i64)> {
    let Some(file) = file else {
        return Some((position, duration));
    };
    if position >= duration {
        Some((file, file))
    } else if position <= file.saturating_add(PAST_THE_END_MS) {
        Some((position.min(file), file))
    } else {
        None
    }
}

/// The live files of one item that have a known duration.
#[derive(Debug, Default)]
pub struct Files(Vec<(String, i64)>);

impl Files {
    /// The duration of the file that a position of a video of `duration_ms`
    /// belongs to: the file `file_id`, else the one with the nearest duration,
    /// because an item can have two cuts. `None` when no duration is known.
    pub fn duration(&self, file_id: &str, duration_ms: i64) -> Option<i64> {
        let nearest = self.0.iter().min_by_key(|(id, duration)| {
            (id != file_id, duration.abs_diff(duration_ms), *duration)
        });
        nearest.map(|(_, duration)| *duration)
    }
}

/// One stored progress row's times.
#[derive(Debug, Clone, Copy)]
pub struct Stored<'a> {
    /// The file it was saved for; empty when unknown.
    pub file_id: &'a str,
    /// The stored position.
    pub position_ms: i64,
    /// The stored duration.
    pub duration_ms: i64,
    /// Watched to the end, and not being played again.
    pub finished: bool,
}

impl Stored<'_> {
    /// `(position_ms, duration_ms)` on the duration of the item's `files` (see
    /// [`settle`]). A row can hold a duration, and with it a position, that the
    /// file does not have; such a position says nothing about where to resume.
    pub fn on_files(&self, files: Option<&Files>) -> (i64, i64) {
        let Some(file) = files.and_then(|files| files.duration(self.file_id, self.duration_ms))
        else {
            return (self.position_ms, self.duration_ms);
        };
        let unknown = if self.finished { file } else { 0 };
        settle(self.position_ms, self.duration_ms, Some(file)).unwrap_or((unknown, file))
    }
}

/// The files with a known duration of the items `ids` of one kind.
pub async fn files_of(
    db: &mut DbRef<'_>,
    kind: &str,
    ids: &[String],
) -> Result<HashMap<String, Files>, db::Error> {
    let mut out: HashMap<String, Files> = HashMap::new();
    for batch in ids.chunks(OWNER_BATCH) {
        let marks = vec!["?"; batch.len()].join(", ");
        let mut query = db
            .query(&format!(
                "SELECT id, owner_id, duration_ms FROM video_files
		WHERE owner_kind = ? AND owner_id IN ({marks}) AND removed_at IS NULL AND duration_ms > 0"
            ))
            .bind(kind.to_string());
        for id in batch {
            query = query.bind(id.clone());
        }
        for row in query.fetch_all_on(db).await? {
            let files = out.entry(row.get("owner_id")?).or_default();
            files.0.push((row.get("id")?, row.get("duration_ms")?));
        }
    }
    Ok(out)
}
