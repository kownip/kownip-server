//! Reads and writes the `watch_progress` table. Port of
//! `internal/playback/progress/store.go`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{Entry, Error, Result, SaveOrder, KIND_EPISODE, KIND_MOVIE};
use crate::sessions::{Play, Registry};
use moss_catalog::progress_time::{files_of, Stored};
use moss_platform::changes::Change;
use moss_platform::db::{Db, DbRef, Row};
use moss_platform::timestamp::{Duration, Timestamp};

/// One stored progress row's columns, in the order every query selects them.
const COLUMNS: &str =
    "user_id, owner_kind, owner_id, video_file_id, position_ms, duration_ms, watched, replay, updated_at";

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

/// A movie or a series: what Continue watching has one card for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Title {
    /// A movie, by id.
    Movie(String),
    /// A series, by id.
    Series(String),
}

/// A title that a user is in, and when they last played or marked something
/// of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedTitle {
    /// The title.
    pub title: Title,
    /// The newest progress of the title.
    pub last_at: Timestamp,
}

/// The stored progress that a save replaces.
#[derive(Debug, Clone, Copy)]
struct Replaced {
    mark: Mark,
    position_ms: i64,
    updated_at: Timestamp,
}

/// What a row says besides the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    watched: bool,
    replay: bool,
}

impl Mark {
    /// The mark that a save of `self` leaves, as the statement in
    /// [`Store::write`] decides it.
    fn over(self, replaced: Mark, keep_mark: bool) -> Mark {
        if !keep_mark {
            return self;
        }
        Mark {
            watched: self.watched || replaced.watched,
            replay: replaced.watched && !self.watched,
        }
    }
}

/// Whether a save changes what the user's other devices show of the item. A
/// player saves every few seconds, and a position that only moves on is not
/// news, in a replay neither. News is the item's first progress, a change of
/// the mark (`watched`, or a replay that begins or ends), the first save of a play (the item moves to the top of Continue watching) and a save
/// that comes after the play stopped (the place it ended at: a player sends
/// its last save and its stop at the same time, in no set order). A place that
/// was reached `ago` and has no play here was watched while this server was
/// away.
fn is_news(replaced: Option<Replaced>, mark: Mark, play: Option<Play>, ago: Duration) -> bool {
    let Some(replaced) = replaced else {
        return true;
    };
    replaced.mark != mark
        || match play {
            Some(play) => play.stopped || replaced.updated_at < play.started_at,
            None => ago > Duration::ZERO,
        }
}

/// Reads and writes the `watch_progress` table. It announces what the user's
/// other devices must read again ([`Change::progress`]).
pub struct Store {
    conn: Db,
    sessions: Option<Arc<Registry>>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Store {
    /// Builds a store. `now` may be `None`, which uses the wall clock.
    pub fn new(database: Db, now: Option<Arc<dyn Fn() -> Timestamp + Send + Sync>>) -> Store {
        Store {
            conn: database,
            sessions: None,
            now: now.unwrap_or_else(|| Arc::new(Timestamp::now)),
        }
    }

    /// Reads from `sessions` which save is the first of a play and which comes
    /// after its stop.
    pub fn with_sessions(mut self, sessions: Arc<Registry>) -> Store {
        self.sessions = Some(sessions);
        self
    }

    /// Announces that a play of `item` by `user` ended, when no stop of its
    /// session says so ([`Registry::stop`]).
    pub fn play_ended(&self, user: &str, item: &str) {
        self.conn.announce(vec![Change::progress(user, item)]);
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
    /// kind and item. `updated_at` is the time of the store clock.
    pub async fn upsert(&self, entry: Entry) -> Result<()> {
        self.write(entry, None, Duration::ZERO, false).await
    }

    /// Stores the position of a playback that was reached `ago` before now. As
    /// [`Store::upsert`], with two differences. A stored watched mark stays when
    /// `entry` is not watched, and the position is then a replay's. Nothing
    /// changes when the stored progress is newer: requests can arrive out of
    /// order, and a device can send a place long after it was watched. `order`
    /// decides between two saves of one player, the time between all others.
    pub async fn save_playback(
        &self,
        entry: Entry,
        order: Option<&SaveOrder>,
        ago: Duration,
    ) -> Result<()> {
        self.write(entry, order, ago, true).await
    }

    /// Stores a mark that the person set, in the order of [`Store::save_playback`].
    pub async fn save_mark(
        &self,
        entry: Entry,
        order: Option<&SaveOrder>,
        ago: Duration,
    ) -> Result<()> {
        self.write(entry, order, ago, false).await
    }

    /// One statement decides about the mark, so a mark that is cleared while
    /// the player saves does not come back.
    async fn write(
        &self,
        entry: Entry,
        order: Option<&SaveOrder>,
        ago: Duration,
        keep_mark: bool,
    ) -> Result<()> {
        let mut tx = self.conn.begin().await?;
        let items = same_file(&mut tx, &entry.owner_kind, &entry.owner_id).await?;
        let mut replaced = None;
        for item in &items {
            let stored = stored_on(&mut tx, &entry.user_id, &entry.owner_kind, item).await?;
            if *item == entry.owner_id {
                replaced = stored;
            }
        }
        // After the lock: what another save stored before it is not newer than now.
        let now = (self.now)();
        let reached_at = now.sub(ago).max(Timestamp::ZERO);
        // A stored time after now comes from a server clock that was wrong. It
        // is not newer than anything.
        let newer =
            "watch_progress.updated_at > excluded.updated_at AND watch_progress.updated_at <= ?";
        let mut saved_any = 0;
        for item in &items {
            let saved = tx
            .execute(
                tx.query(&format!(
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
			updated_at = CASE WHEN {newer} THEN watch_progress.updated_at ELSE excluded.updated_at END,
			player_id = excluded.player_id,
			player_seq = excluded.player_seq
		WHERE CASE WHEN watch_progress.player_id = excluded.player_id
			THEN watch_progress.player_seq < excluded.player_seq
			ELSE NOT ({newer}) END"
                ))
                .bind(entry.user_id.clone())
                .bind(entry.owner_kind.clone())
                .bind(item.clone())
                .bind(null_string(entry.video_file_id.clone()))
                .bind(entry.position_ms)
                .bind(entry.duration_ms)
                .bind(entry.watched)
                .bind(entry.replay)
                .bind(reached_at.0)
                .bind(order.map(|o| o.player.as_str().to_string()))
                .bind(order.map(|o| o.seq))
                .bind(keep_mark)
                .bind(keep_mark)
                .bind(now.0)
                .bind(now.0),
            )
            .await?;
            if *item == entry.owner_id {
                saved_any = saved;
            }
        }
        let saved = saved_any;
        if saved == 0 {
            return Ok(());
        }
        bump_revision(&mut tx, &entry.user_id).await?;
        // A player that was paused saves the place it had once more when it
        // closes. That is no play.
        let played = keep_mark && replaced.is_none_or(|r| r.position_ms != entry.position_ms);
        let came_back = played
            && put_back_on(&mut tx, &entry.user_id, &entry.owner_id, reached_at, now).await?;
        tx.commit().await?;
        // Read after the commit. A stop before this read makes the save news,
        // and a stop after it is announced after the commit, so a device that
        // reads again always finds the place the play ended at.
        let play = self
            .sessions
            .as_ref()
            .and_then(|sessions| sessions.play(&entry.user_id, &entry.owner_id));
        let saved = Mark {
            watched: entry.watched,
            replay: entry.replay,
        };
        let mark = replaced.map_or(saved, |r| saved.over(r.mark, keep_mark));
        if came_back || is_news(replaced, mark, play, ago) {
            self.conn.announce(
                items
                    .into_iter()
                    .map(|item| Change::progress(entry.user_id.clone(), item))
                    .collect(),
            );
        }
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
		FROM watch_progress
		WHERE user_id = ? AND owner_kind = ? AND owner_id = ? AND duration_ms > 0"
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

    /// Forgets the progress for one item. It is idempotent. The row stays, with
    /// a duration of 0 that no save has, and says when that was: a place that
    /// was watched before it and arrives after it does not come back.
    pub async fn delete(&self, user: &str, kind: &str, id: &str) -> Result<()> {
        let mut tx = self.conn.begin().await?;
        let items = same_file(&mut tx, kind, id).await?;
        let mut replaced = Vec::new();
        for item in &items {
            if stored_on(&mut tx, user, kind, item).await?.is_some() {
                replaced.push(item);
            }
            tx.execute(
                tx.query(
                    "INSERT INTO watch_progress
		(user_id, owner_kind, owner_id, position_ms, duration_ms, watched, replay, updated_at)
		VALUES (?, ?, ?, 0, 0, FALSE, FALSE, ?)
		ON CONFLICT (user_id, owner_kind, owner_id) DO UPDATE SET
			video_file_id = NULL,
			position_ms = 0,
			duration_ms = 0,
			watched = FALSE,
			replay = FALSE,
			updated_at = excluded.updated_at,
			player_id = NULL,
			player_seq = NULL",
                )
                .bind(user.to_string())
                .bind(kind.to_string())
                .bind(item.clone())
                .bind((self.now)().0),
            )
            .await?;
        }
        if !replaced.is_empty() {
            bump_revision(&mut tx, user).await?;
        }
        for item in replaced {
            tx.announce(Change::progress(user, item));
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
			WHERE user_id = ? AND owner_kind = ? AND duration_ms > 0 AND owner_id IN ({})",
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

    /// The titles `user` is in, newest first: movies with a place to go on
    /// from, and series with a played or marked episode and something left to
    /// watch. A title they took off Continue watching is left out.
    pub async fn played_titles(&self, user: &str, limit: i64) -> Result<Vec<PlayedTitle>> {
        let rows = self
            .conn
            .query(
                "SELECT TRUE AS movie, p.owner_id AS id, p.updated_at AS last_at
		FROM watch_progress p
		WHERE p.user_id = ? AND p.owner_kind = 'movie'
			AND (p.watched = FALSE OR p.replay = TRUE) AND p.position_ms > 0
			AND NOT EXISTS (SELECT 1 FROM continue_removals r
				WHERE r.user_id = p.user_id AND r.movie_id = p.owner_id)
		UNION ALL
		SELECT FALSE, s.series_id, s.last_at
		FROM (SELECT e.series_id, MAX(p.updated_at) AS last_at
			FROM watch_progress p JOIN episodes e ON e.id = p.owner_id
			WHERE p.user_id = ? AND p.owner_kind = 'episode'
				AND (p.position_ms > 0 OR p.watched = TRUE)
			GROUP BY e.series_id) s
		WHERE NOT EXISTS (SELECT 1 FROM continue_removals r
				WHERE r.user_id = ? AND r.series_id = s.series_id)
			AND EXISTS (SELECT 1 FROM episodes e
				LEFT JOIN watch_progress p
					ON p.user_id = ? AND p.owner_kind = 'episode' AND p.owner_id = e.id
				WHERE e.series_id = s.series_id AND e.has_file = TRUE
					AND (p.watched IS NULL OR p.watched = FALSE OR p.replay = TRUE))
		ORDER BY last_at DESC, id
		LIMIT ?",
            )
            .bind(user.to_string())
            .bind(user.to_string())
            .bind(user.to_string())
            .bind(user.to_string())
            .bind(limit)
            .fetch_all(&self.conn)
            .await?;
        rows.iter()
            .map(|row| {
                let id = row.get("id")?;
                Ok(PlayedTitle {
                    title: if row.get("movie")? {
                        Title::Movie(id)
                    } else {
                        Title::Series(id)
                    },
                    last_at: Timestamp(row.get("last_at")?),
                })
            })
            .collect()
    }

    /// Takes `title` off Continue watching for `user`. Its progress stays. It
    /// is off until the user plays something of it ([`Store::save_playback`])
    /// or [`Store::put_back`]. `item`, the movie or an episode, names it in the
    /// news to the user's other devices.
    pub async fn remove_title(&self, user: &str, title: &Title, item: &str) -> Result<()> {
        let (column, id) = title.column();
        self.conn
            .query(&format!(
                "INSERT INTO continue_removals (user_id, {column}, removed_at) VALUES (?, ?, ?)
		ON CONFLICT (user_id, {column}) DO UPDATE SET removed_at = excluded.removed_at"
            ))
            .bind(user.to_string())
            .bind(id.to_string())
            .bind((self.now)().0)
            .execute(&self.conn)
            .await?;
        self.conn.announce(vec![Change::progress(user, item)]);
        Ok(())
    }

    /// Undoes [`Store::remove_title`].
    pub async fn put_back(&self, user: &str, title: &Title, item: &str) -> Result<()> {
        let (column, id) = title.column();
        self.conn
            .query(&format!(
                "DELETE FROM continue_removals WHERE user_id = ? AND {column} = ?"
            ))
            .bind(user.to_string())
            .bind(id.to_string())
            .execute(&self.conn)
            .await?;
        self.conn.announce(vec![Change::progress(user, item)]);
        Ok(())
    }

    /// The ids of the movies and series that `user` took off Continue watching.
    pub async fn removed_titles(&self, user: &str) -> Result<HashSet<String>> {
        let rows = self
            .conn
            .query(
                "SELECT COALESCE(movie_id, series_id) AS id FROM continue_removals
		WHERE user_id = ?",
            )
            .bind(user.to_string())
            .fetch_all(&self.conn)
            .await?;
        rows.iter().map(|row| Ok(row.get("id")?)).collect()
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

impl Title {
    /// The column of `continue_removals` that holds the id, and the id.
    fn column(&self) -> (&'static str, &str) {
        match self {
            Title::Movie(id) => ("movie_id", id),
            Title::Series(id) => ("series_id", id),
        }
    }
}

/// Puts the title of `item` back on Continue watching when it was taken off
/// before `played_at`. A removal later than `now` comes from a server clock that
/// was wrong. Returns whether the title was off.
async fn put_back_on(
    tx: &mut moss_platform::db::Tx,
    user: &str,
    item: &str,
    played_at: Timestamp,
    now: Timestamp,
) -> Result<bool> {
    let back = tx
        .execute(
            tx.query(
                "DELETE FROM continue_removals
		WHERE user_id = ? AND (removed_at < ? OR removed_at > ?)
			AND (movie_id = ? OR series_id = (SELECT series_id FROM episodes WHERE id = ?))",
            )
            .bind(user.to_string())
            .bind(played_at.0)
            .bind(now.0)
            .bind(item.to_string())
            .bind(item.to_string()),
        )
        .await?;
    Ok(back > 0)
}

/// The item and the episodes that are in the same file ([`moss_catalog::Store::twins`]),
/// by id. They have one state: a write to one is a write to all.
async fn same_file(tx: &mut moss_platform::db::Tx, kind: &str, id: &str) -> Result<Vec<String>> {
    let mut items = vec![id.to_string()];
    if kind == KIND_EPISODE {
        items.extend(moss_catalog::twins_in(tx, id).await?);
        items.sort();
    }
    Ok(items)
}

/// What is stored for one item, for a write that replaces it. Two devices can
/// write at once: each compares with what it replaces. SQLite holds the write
/// lock from the start of the transaction.
async fn stored_on(
    tx: &mut moss_platform::db::Tx,
    user: &str,
    kind: &str,
    id: &str,
) -> Result<Option<Replaced>> {
    let lock = if tx.is_postgres() { " FOR UPDATE" } else { "" };
    let row = tx
        .fetch_optional(
            tx.query(&format!(
                "SELECT watched, replay, position_ms, updated_at FROM watch_progress
		WHERE user_id = ? AND owner_kind = ? AND owner_id = ? AND duration_ms > 0{lock}"
            ))
            .bind(user.to_string())
            .bind(kind.to_string())
            .bind(id.to_string()),
        )
        .await?;
    row.map(|row| {
        Ok(Replaced {
            mark: Mark {
                watched: row.get("watched")?,
                replay: row.get("replay")?,
            },
            position_ms: row.get("position_ms")?,
            updated_at: Timestamp(row.get("updated_at")?),
        })
    })
    .transpose()
}

/// Puts stored rows on the duration of their files (see [`Stored::on_files`]).
async fn correct(db: &mut DbRef<'_>, entries: &mut [Entry]) -> Result<()> {
    for kind in [KIND_MOVIE, KIND_EPISODE] {
        let ids: Vec<String> = entries
            .iter()
            .filter(|entry| entry.owner_kind == kind)
            .map(|entry| entry.owner_id.clone())
            .collect();
        let files = files_of(db, kind, &ids).await?;
        for entry in entries.iter_mut().filter(|entry| entry.owner_kind == kind) {
            let stored = Stored {
                file_id: &entry.video_file_id,
                position_ms: entry.position_ms,
                duration_ms: entry.duration_ms,
                finished: entry.finished(),
            };
            (entry.position_ms, entry.duration_ms) = stored.on_files(files.get(&entry.owner_id));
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

#[cfg(test)]
#[path = "store_tests.rs"]
mod store_tests;
