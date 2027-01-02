//! Reads and writes the `playback_history` table.

use moss_platform::db::{Db, Error, Row as DbRow};
use moss_platform::timestamp::Timestamp;

use super::logic::{Reading, Row};

/// Every column, in the order [`decode`] reads them.
pub const COLUMNS: &str = "session_id, user_id, owner_kind, owner_id, series_id, library_id, \
     file_id, client_name, mode, transcode_reason, video_codec, video_width, video_height, \
     duration_ms, started_at, last_seen_at, ended_at, start_position_ms, end_position_ms, \
     watch_ms, completed, bytes, end_reason, play_method, client_version, client_ip, remote, \
     encoder_kind, encoder, tone_mapped, subtitle_delivery, burned_subtitle_format, \
     out_video_codec, out_width, out_height, audio_language, audio_action, audio_channels, \
     start_saved_at, start_saved_position_ms, start_saved_duration_ms, start_saved_watched";

/// How many columns [`COLUMNS`] lists.
const COLUMN_COUNT: usize = 42;

/// One client address a user played from (see [`Store::addresses`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// The address.
    pub address: String,
    /// The client of the latest session from it.
    pub client_name: String,
    /// Whether the latest session came from outside the local networks.
    pub remote: bool,
    /// How many sessions came from it.
    pub sessions: i64,
    /// When the first of them started.
    pub first_seen_at: Timestamp,
    /// The last request of any of them.
    pub last_seen_at: Timestamp,
}

/// Reads and writes the `playback_history` table.
#[derive(Clone)]
pub struct Store {
    db: Db,
}

impl Store {
    /// A store over the main database.
    pub fn new(db: Db) -> Store {
        Store { db }
    }

    /// Writes the whole row: inserts it, or replaces the stored row of the
    /// same session. The recorder writes only this way, so a write that
    /// failed is made good by the next one. The row also keeps the TMDB id of
    /// the film or series, which is found while the library still has it.
    pub async fn save(&self, row: &Row) -> Result<(), Error> {
        let (kind, titles, title) = if row.owner_kind == "movie" {
            ("movie", "movies", row.owner_id.as_str())
        } else {
            ("series", "series", row.series_id.as_str())
        };
        self.db
            .query(&format!(
                "INSERT INTO playback_history ({COLUMNS}, tmdb_id) \
                 VALUES ({}, COALESCE( \
                 (SELECT external_id FROM external_ids \
                 WHERE owner_kind = ? AND owner_id = ? AND provider = 'tmdb'), \
                 (SELECT t.provider_id FROM {titles} o JOIN titles_metadata t ON t.id = o.metadata_id \
                 WHERE o.id = ? AND t.provider = 'tmdb'))) \
                 ON CONFLICT (session_id) DO UPDATE SET \
                 last_seen_at = excluded.last_seen_at, \
                 ended_at = excluded.ended_at, \
                 end_position_ms = excluded.end_position_ms, \
                 watch_ms = excluded.watch_ms, \
                 completed = excluded.completed, \
                 bytes = excluded.bytes, \
                 end_reason = excluded.end_reason, \
                 tmdb_id = COALESCE(excluded.tmdb_id, playback_history.tmdb_id)",
                ["?"; COLUMN_COUNT].join(", ")
            ))
            .bind(row.session_id.as_str())
            .bind(row.user_id.as_str())
            .bind(row.owner_kind.as_str())
            .bind(row.owner_id.as_str())
            .bind((!row.series_id.is_empty()).then_some(row.series_id.as_str()))
            .bind(row.library_id.as_str())
            .bind(row.file_id.as_str())
            .bind(row.client_name.as_str())
            .bind(row.mode.as_str())
            .bind(row.transcode_reason.as_str())
            .bind(row.video_codec.as_str())
            .bind(row.video_width)
            .bind(row.video_height)
            .bind(row.duration_ms)
            .bind(row.started_at.0)
            .bind(row.last_seen_at.0)
            .bind(row.ended_at.map(|t| t.0))
            .bind(row.start_position_ms)
            .bind(row.end_position_ms)
            .bind(row.watch_ms)
            .bind(row.completed)
            .bind(row.bytes)
            .bind(row.end_reason.as_str())
            .bind(row.play_method.as_str())
            .bind(row.client_version.as_str())
            .bind(row.client_ip.as_str())
            .bind(row.remote)
            .bind(row.encoder_kind.as_str())
            .bind(row.encoder.as_str())
            .bind(row.tone_mapped)
            .bind(row.subtitle_delivery.as_str())
            .bind(row.burned_subtitle_format.as_str())
            .bind(row.out_video_codec.as_str())
            .bind(row.out_width)
            .bind(row.out_height)
            .bind(row.audio_language.as_str())
            .bind(row.audio_action.as_str())
            .bind(row.audio_channels)
            .bind(row.start_reading.map(|r| r.updated_at.0))
            .bind(row.start_reading.map_or(0, |r| r.position_ms))
            .bind(row.start_reading.map_or(0, |r| r.duration_ms))
            .bind(row.start_reading.is_some_and(|r| r.watched))
            .bind(kind)
            .bind(title)
            .bind(title)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The rows that are not closed. At start they are the ones a crash
    /// left open.
    pub async fn open_rows(&self) -> Result<Vec<Row>, Error> {
        let rows = self
            .db
            .query(&format!(
                "SELECT {COLUMNS} FROM playback_history WHERE ended_at IS NULL \
                 ORDER BY started_at, session_id"
            ))
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(decode).collect()
    }

    /// The rows the insights of `[from, to)` need, for everyone or for one
    /// user: those that started in the range, and, for each user and title
    /// that has one, the last session that started before `from` (by start
    /// time, then session id). That session is the one a session in the range
    /// is compared with (see [`super::logic::viewings`]), so the sessions of
    /// the range are grouped as if the whole history had been read.
    pub async fn range(
        &self,
        from: Timestamp,
        to: Timestamp,
        user_id: Option<&str>,
    ) -> Result<Vec<Row>, Error> {
        let user = if user_id.is_some() {
            " AND h.user_id = ?"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {} FROM playback_history h WHERE h.started_at < ?{user} AND (h.started_at >= ? \
             OR (EXISTS (SELECT 1 FROM playback_history r WHERE r.user_id = h.user_id \
                 AND r.owner_kind = h.owner_kind AND r.owner_id = h.owner_id \
                 AND r.started_at >= ? AND r.started_at < ?) \
             AND NOT EXISTS (SELECT 1 FROM playback_history n WHERE n.user_id = h.user_id \
                 AND n.owner_kind = h.owner_kind AND n.owner_id = h.owner_id \
                 AND n.started_at < ? \
                 AND (n.started_at > h.started_at \
                      OR (n.started_at = h.started_at AND n.session_id > h.session_id))))) \
             ORDER BY h.started_at, h.session_id",
            COLUMNS
                .split(", ")
                .map(|c| format!("h.{}", c.trim()))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let mut query = self.db.query(&sql).bind(to.0);
        if let Some(user_id) = user_id {
            query = query.bind(user_id);
        }
        let rows = query
            .bind(from.0)
            .bind(from.0)
            .bind(to.0)
            .bind(from.0)
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(decode).collect()
    }

    /// The client addresses `user_id` played from: one entry per non-empty
    /// `client_ip`, with the latest session's client and `remote`, the one
    /// with the latest start (then the greater session id). The most recently
    /// seen address comes first, ties by address; at most `limit`.
    pub async fn addresses(&self, user_id: &str, limit: i64) -> Result<Vec<Address>, Error> {
        let rows = self
            .db
            .query(
                "WITH ranked AS (SELECT client_ip, client_name, remote, started_at, last_seen_at, \
                 ROW_NUMBER() OVER (PARTITION BY client_ip \
                     ORDER BY started_at DESC, session_id DESC) AS latest, \
                 COUNT(*) OVER (PARTITION BY client_ip) AS sessions, \
                 MIN(started_at) OVER (PARTITION BY client_ip) AS first_started, \
                 MAX(last_seen_at) OVER (PARTITION BY client_ip) AS last_seen \
                 FROM playback_history WHERE user_id = ? AND client_ip <> '') \
                 SELECT client_ip, client_name, remote, sessions, first_started, last_seen \
                 FROM ranked WHERE latest = 1 ORDER BY last_seen DESC, client_ip LIMIT ?",
            )
            .bind(user_id)
            .bind(limit)
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| {
                Ok(Address {
                    address: row.get("client_ip")?,
                    client_name: row.get("client_name")?,
                    remote: row.get("remote")?,
                    sessions: row.get("sessions")?,
                    first_seen_at: Timestamp(row.get("first_started")?),
                    last_seen_at: Timestamp(row.get("last_seen")?),
                })
            })
            .collect()
    }

    /// The user a session's row belongs to; `None` when there is no row.
    pub async fn owner(&self, session_id: &str) -> Result<Option<String>, Error> {
        let rows = self
            .db
            .query("SELECT user_id FROM playback_history WHERE session_id = ?")
            .bind(session_id)
            .fetch_all(&self.db)
            .await?;
        rows.first().map(|row| row.get_index(0)).transpose()
    }

    /// The start of the oldest row; `None` when there is none.
    pub async fn since(&self) -> Result<Option<Timestamp>, Error> {
        let row = self
            .db
            .query("SELECT MIN(started_at) FROM playback_history")
            .fetch_one(&self.db)
            .await?;
        Ok(row.get_index::<Option<i64>>(0)?.map(Timestamp))
    }
}

/// One stored row, selected with [`COLUMNS`].
pub fn decode(row: &DbRow) -> Result<Row, Error> {
    Ok(Row {
        session_id: row.get_index(0)?,
        user_id: row.get_index(1)?,
        owner_kind: row.get_index(2)?,
        owner_id: row.get_index(3)?,
        series_id: row.get_index::<Option<String>>(4)?.unwrap_or_default(),
        library_id: row.get_index(5)?,
        file_id: row.get_index(6)?,
        client_name: row.get_index(7)?,
        mode: row.get_index(8)?,
        transcode_reason: row.get_index(9)?,
        video_codec: row.get_index(10)?,
        video_width: row.get_index(11)?,
        video_height: row.get_index(12)?,
        duration_ms: row.get_index(13)?,
        started_at: Timestamp(row.get_index(14)?),
        last_seen_at: Timestamp(row.get_index(15)?),
        ended_at: row.get_index::<Option<i64>>(16)?.map(Timestamp),
        start_position_ms: row.get_index(17)?,
        end_position_ms: row.get_index(18)?,
        watch_ms: row.get_index(19)?,
        completed: row.get_index(20)?,
        bytes: row.get_index(21)?,
        end_reason: row.get_index(22)?,
        play_method: row.get_index(23)?,
        client_version: row.get_index(24)?,
        client_ip: row.get_index(25)?,
        remote: row.get_index(26)?,
        encoder_kind: row.get_index(27)?,
        encoder: row.get_index(28)?,
        tone_mapped: row.get_index(29)?,
        subtitle_delivery: row.get_index(30)?,
        burned_subtitle_format: row.get_index(31)?,
        out_video_codec: row.get_index(32)?,
        out_width: row.get_index(33)?,
        out_height: row.get_index(34)?,
        audio_language: row.get_index(35)?,
        audio_action: row.get_index(36)?,
        audio_channels: row.get_index(37)?,
        start_reading: row
            .get_index::<Option<i64>>(38)?
            .map(|updated_at| -> Result<Reading, Error> {
                Ok(Reading {
                    updated_at: Timestamp(updated_at),
                    position_ms: row.get_index(39)?,
                    duration_ms: row.get_index(40)?,
                    watched: row.get_index(41)?,
                })
            })
            .transpose()?,
    })
}
