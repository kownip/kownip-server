//! Reads and writes the `watch_progress` table. Port of
//! `internal/playback/progress/store.go`.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Entry, Error, Result, SaveOrder, KIND_EPISODE, KIND_MOVIE};
use moss_platform::db::{Db, DbRef, Row};
use moss_platform::timestamp::Timestamp;

/// One stored progress row's columns, in the order every query selects them.
const COLUMNS: &str =
    "user_id, owner_kind, owner_id, video_file_id, position_ms, duration_ms, watched, replay, updated_at";

/// The live files of one item that have a known duration.
#[derive(Debug, Default)]
struct Files(Vec<(String, i64)>);

impl Files {
    /// The duration of the file that a position of a video of `duration_ms`
    /// belongs to: the file `file_id`, else the one with the nearest duration,
    /// because an item can have two cuts. `None` when no duration is known.
    fn duration(&self, file_id: &str, duration_ms: i64) -> Option<i64> {
        let nearest = self.0.iter().min_by_key(|(id, duration)| {
            (id != file_id, duration.abs_diff(duration_ms), *duration)
        });
        nearest.map(|(_, duration)| *duration)
    }
}

/// How far past the end of its file a position can be: a stream can end some
/// frames after the duration of its file.
const PAST_THE_END_MS: i64 = 10_000;

/// The position and duration of a save, `(position_ms, duration_ms)`, on the
/// file's own duration when it is known. The client's duration is what its
/// player found, and that can be wrong by hours. A position at the client's own
/// end is the end of the file. `None`: the file has no such position.
pub(super) fn settle(position: i64, duration: i64, file: Option<i64>) -> Option<(i64, i64)> {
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

/// Bounds the ids sent in one IN list.
const OWNER_BATCH: usize = 500;

/// What [`Store::episode_counts`] counts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodeGroup {
    /// By series.
    Series,
    /// By season.
    Season,
}

/// The episodes of one series or season.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EpisodeCounts {
    /// Episodes with a file.
    pub episodes: i64,
    /// Of those, the ones watched.
    pub watched: i64,
    /// The seasons those episodes are in.
    pub seasons: i64,
}

/// Reads and writes the `watch_progress` table.
pub struct Store {
    conn: Db,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Store {
    /// Builds a store. `now` may be `None`, which uses the wall clock.
    pub fn new(database: Db, now: Option<Arc<dyn Fn() -> Timestamp + Send + Sync>>) -> Store {
        Store {
            conn: database,
            now: now.unwrap_or_else(|| Arc::new(Timestamp::now)),
        }
    }

    /// Overrides the clock, so a test can make `updated_at` deterministic.
    pub fn set_clock(&mut self, now: Option<Arc<dyn Fn() -> Timestamp + Send + Sync>>) {
        if let Some(now) = now {
            self.now = now;
        }
    }

    /// The database the store reads and writes.
    pub fn db(&self) -> &Db {
        &self.conn
    }

    /// Stores `entry`, replacing any progress already saved for the same user,
    /// kind and item. `updated_at` is stamped from the store clock.
    pub async fn upsert(&self, entry: Entry) -> Result<()> {
        self.write(entry, None, false).await
    }

    /// Stores the position of a playback. As [`Store::upsert`], with two
    /// differences. A stored watched mark stays when `entry` is not watched, and
    /// the position is then a replay's. Nothing changes when the stored progress
    /// is from the same player and not older than `order`: requests can arrive
    /// out of order.
    pub async fn save_playback(&self, entry: Entry, order: Option<&SaveOrder>) -> Result<()> {
        self.write(entry, order, true).await
    }

    /// Stores a mark that the person set, in the order of [`Store::save_playback`].
    pub async fn save_mark(&self, entry: Entry, order: Option<&SaveOrder>) -> Result<()> {
        self.write(entry, order, false).await
    }

    /// One statement decides about the mark, so a mark that is cleared while
    /// the player saves does not come back.
    async fn write(&self, entry: Entry, order: Option<&SaveOrder>, keep_mark: bool) -> Result<()> {
        let updated_at = (self.now)();
        let mut tx = self.conn.begin().await?;
        let saved = tx
            .execute(
                tx.query(
                    "INSERT INTO watch_progress
		(user_id, owner_kind, owner_id, video_file_id, position_ms, duration_ms, watched, replay, updated_at,
			player_id, player_seq)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (user_id, owner_kind, owner_id) DO UPDATE SET
			video_file_id = excluded.video_file_id,
			position_ms = excluded.position_ms,
			duration_ms = excluded.duration_ms,
			watched = CASE WHEN ? THEN (excluded.watched OR watch_progress.watched) ELSE excluded.watched END,
			replay = CASE WHEN ? THEN (watch_progress.watched AND NOT excluded.watched) ELSE excluded.replay END,
			updated_at = excluded.updated_at,
			player_id = excluded.player_id,
			player_seq = excluded.player_seq
		WHERE watch_progress.player_id IS NULL
			OR excluded.player_id IS NULL
			OR watch_progress.player_id <> excluded.player_id
			OR watch_progress.player_seq < excluded.player_seq",
                )
                .bind(entry.user_id.clone())
                .bind(entry.owner_kind)
                .bind(entry.owner_id)
                .bind(null_string(entry.video_file_id))
                .bind(entry.position_ms)
                .bind(entry.duration_ms)
                .bind(entry.watched)
                .bind(entry.replay)
                .bind(updated_at.0)
                .bind(order.map(|o| o.player.as_str().to_string()))
                .bind(order.map(|o| o.seq))
                .bind(keep_mark)
                .bind(keep_mark),
            )
            .await?;
        if saved == 0 {
            return Ok(());
        }
        bump_revision(&mut tx, &entry.user_id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The duration of the item's file that a save of `duration_ms` belongs
    /// to; `file_id` can be empty. `None` when no duration is known.
    pub(super) async fn file_duration(
        &self,
        kind: &str,
        id: &str,
        file_id: &str,
        duration_ms: i64,
    ) -> Result<Option<i64>> {
        let ids = [id.to_string()];
        let files = files_of(&mut DbRef::Db(&self.conn), kind, &ids).await?;
        Ok(files
            .get(id)
            .and_then(|files| files.duration(file_id, duration_ms)))
    }

    /// Returns the stored revision of `user`'s progress, 0 when there is none.
    pub async fn revision(&self, user: &str) -> Result<i64> {
        self.revision_on(&mut DbRef::Db(&self.conn), user).await
    }

    /// As [`Store::revision`], on one held connection.
    pub(crate) async fn revision_on(&self, db: &mut DbRef<'_>, user: &str) -> Result<i64> {
        let row = db
            .query("SELECT revision FROM progress_revisions WHERE user_id = ?")
            .bind(user.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            None => Ok(0),
            Some(row) => Ok(row.get("revision")?),
        }
    }

    /// Returns the stored progress for one item, or [`Error::NotFound`].
    pub async fn get(&self, user: &str, kind: &str, id: &str) -> Result<Entry> {
        self.get_on(&mut DbRef::Db(&self.conn), user, kind, id)
            .await
    }

    /// As [`Store::get`], on one held connection.
    pub(crate) async fn get_on(
        &self,
        db: &mut DbRef<'_>,
        user: &str,
        kind: &str,
        id: &str,
    ) -> Result<Entry> {
        let row = db
            .query(&format!(
                "SELECT {COLUMNS}
		FROM watch_progress WHERE user_id = ? AND owner_kind = ? AND owner_id = ?"
            ))
            .bind(user.to_string())
            .bind(kind.to_string())
            .bind(id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            None => Err(Error::NotFound),
            Some(row) => {
                let mut entry = [scan_entry(&row)?];
                correct(db, &mut entry).await?;
                let [entry] = entry;
                Ok(entry)
            }
        }
    }

    /// Forgets the progress for one item. It is idempotent.
    pub async fn delete(&self, user: &str, kind: &str, id: &str) -> Result<()> {
        let mut tx = self.conn.begin().await?;
        let n = tx
            .execute(
                tx.query(
                    "DELETE FROM watch_progress
		WHERE user_id = ? AND owner_kind = ? AND owner_id = ?",
                )
                .bind(user.to_string())
                .bind(kind.to_string())
                .bind(id.to_string()),
            )
            .await?;
        if n > 0 {
            bump_revision(&mut tx, user).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Returns the stored progress of the given items of one kind, in no
    /// particular order. Items without progress are left out.
    pub async fn list_for_owners(
        &self,
        user: &str,
        kind: &str,
        ids: &[String],
    ) -> Result<Vec<Entry>> {
        self.list_for_owners_on(&mut DbRef::Db(&self.conn), user, kind, ids)
            .await
    }

    /// As [`Store::list_for_owners`], on one held connection.
    pub(crate) async fn list_for_owners_on(
        &self,
        db: &mut DbRef<'_>,
        user: &str,
        kind: &str,
        ids: &[String],
    ) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        let mut start = 0;
        while start < ids.len() {
            let end = (start + OWNER_BATCH).min(ids.len());
            let batch = &ids[start..end];
            let marks: Vec<&str> = batch.iter().map(|_| "?").collect();
            let mut query = db
                .query(&format!(
                    "SELECT {COLUMNS}
			FROM watch_progress
			WHERE user_id = ? AND owner_kind = ? AND owner_id IN ({})",
                    marks.join(", ")
                ))
                .bind(user.to_string())
                .bind(kind.to_string());
            for id in batch {
                query = query.bind(id.clone());
            }
            for row in query.fetch_all_on(db).await? {
                out.push(scan_entry(&row)?);
            }
            start = end;
        }
        correct(db, &mut out).await?;
        Ok(out)
    }

    /// Returns the newest entries of every user that record a playback (a
    /// position or a finish), newest first: the dashboard's recently watched.
    pub async fn list_recent(&self, limit: i64) -> Result<Vec<Entry>> {
        let rows = self
            .conn
            .query(&format!(
                "SELECT {COLUMNS}
		FROM watch_progress
		WHERE position_ms > 0 OR watched = TRUE
		ORDER BY updated_at DESC, user_id, owner_id
		LIMIT ?"
            ))
            .bind(limit)
            .fetch_all(&self.conn)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(scan_entry(&row)?);
        }
        correct(&mut DbRef::Db(&self.conn), &mut out).await?;
        Ok(out)
    }

    /// Returns the entries of `kind` of `user` that record a playback (a
    /// position or a finish), newest first.
    pub async fn list_played(&self, user: &str, kind: &str, limit: i64) -> Result<Vec<Entry>> {
        let rows = self
            .conn
            .query(&format!(
                "SELECT {COLUMNS}
		FROM watch_progress
		WHERE user_id = ? AND owner_kind = ? AND (position_ms > 0 OR watched = TRUE)
		ORDER BY updated_at DESC, owner_id
		LIMIT ?"
            ))
            .bind(user.to_string())
            .bind(kind.to_string())
            .bind(limit)
            .fetch_all(&self.conn)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(scan_entry(&row)?);
        }
        correct(&mut DbRef::Db(&self.conn), &mut out).await?;
        Ok(out)
    }

    /// For each of `ids` (series or seasons, as `group` says): how many of
    /// its episodes have a file, and how many of those `user` has watched.
    /// An id with no such episode is left out.
    pub async fn episode_counts(
        &self,
        user: &str,
        group: EpisodeGroup,
        ids: &[String],
    ) -> Result<HashMap<String, EpisodeCounts>> {
        let column = match group {
            EpisodeGroup::Series => "series_id",
            EpisodeGroup::Season => "season_id",
        };
        let mut out = HashMap::new();
        for batch in ids.chunks(OWNER_BATCH) {
            let marks: Vec<&str> = batch.iter().map(|_| "?").collect();
            let mut query = self
                .conn
                .query(&format!(
                    "SELECT e.{column} AS id, COUNT(*) AS episodes,
			COUNT(DISTINCT e.season_id) AS seasons,
			COALESCE(SUM(CASE WHEN p.watched = TRUE THEN 1 ELSE 0 END), 0) AS watched
		FROM episodes e
		LEFT JOIN watch_progress p
			ON p.user_id = ? AND p.owner_kind = ? AND p.owner_id = e.id
		WHERE e.has_file = TRUE AND e.{column} IN ({})
		GROUP BY e.{column}",
                    marks.join(", ")
                ))
                .bind(user.to_string())
                .bind(KIND_EPISODE);
            for id in batch {
                query = query.bind(id.clone());
            }
            for row in query.fetch_all(&self.conn).await? {
                out.insert(
                    row.get("id")?,
                    EpisodeCounts {
                        episodes: row.get("episodes")?,
                        watched: row.get("watched")?,
                        seasons: row.get("seasons")?,
                    },
                );
            }
        }
        Ok(out)
    }

    /// Returns the entries with a place to go on from, unwatched or a replay,
    /// newest first.
    pub async fn list_continue(&self, user: &str, limit: i64) -> Result<Vec<Entry>> {
        let rows = self
            .conn
            .query(&format!(
                "SELECT {COLUMNS}
		FROM watch_progress
		WHERE user_id = ? AND (watched = FALSE OR replay = TRUE) AND position_ms > 0
		ORDER BY updated_at DESC, owner_id
		LIMIT ?"
            ))
            .bind(user.to_string())
            .bind(limit)
            .fetch_all(&self.conn)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(scan_entry(&row)?);
        }
        correct(&mut DbRef::Db(&self.conn), &mut out).await?;
        Ok(out)
    }
}

/// The files with a known duration of the items `ids` of one kind.
async fn files_of(
    db: &mut DbRef<'_>,
    kind: &str,
    ids: &[String],
) -> Result<HashMap<String, Files>> {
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

/// Puts stored rows on the duration of their files (see [`settle`]). A row can
/// hold a duration, and with it a position, that the file does not have; such
/// a position says nothing about where to resume.
async fn correct(db: &mut DbRef<'_>, entries: &mut [Entry]) -> Result<()> {
    for kind in [KIND_MOVIE, KIND_EPISODE] {
        let ids: Vec<String> = entries
            .iter()
            .filter(|entry| entry.owner_kind == kind)
            .map(|entry| entry.owner_id.clone())
            .collect();
        let files = files_of(db, kind, &ids).await?;
        for entry in entries.iter_mut().filter(|entry| entry.owner_kind == kind) {
            let Some(file) = files
                .get(&entry.owner_id)
                .and_then(|files| files.duration(&entry.video_file_id, entry.duration_ms))
            else {
                continue;
            };
            let unknown = if entry.finished() { file } else { 0 };
            (entry.position_ms, entry.duration_ms) =
                settle(entry.position_ms, entry.duration_ms, Some(file)).unwrap_or((unknown, file));
        }
    }
    Ok(())
}

async fn bump_revision(tx: &mut moss_platform::db::Tx, user: &str) -> Result<()> {
    tx.execute(
        tx.query(
            "INSERT INTO progress_revisions (user_id, revision) VALUES (?, 1)
		ON CONFLICT (user_id) DO UPDATE SET revision = progress_revisions.revision + 1",
        )
        .bind(user.to_string()),
    )
    .await?;
    Ok(())
}

fn scan_entry(row: &Row) -> Result<Entry> {
    let video_file: Option<String> = row.get("video_file_id")?;
    let updated_at: i64 = row.get("updated_at")?;
    Ok(Entry {
        user_id: row.get("user_id")?,
        owner_kind: row.get("owner_kind")?,
        owner_id: row.get("owner_id")?,
        video_file_id: video_file.unwrap_or_default(),
        position_ms: row.get("position_ms")?,
        duration_ms: row.get("duration_ms")?,
        watched: row.get("watched")?,
        replay: row.get("replay")?,
        updated_at: Timestamp(updated_at),
    })
}

fn null_string(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}
