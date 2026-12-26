//! Reads and writes the Watch Party tables: the saved form of a room.

use std::collections::BTreeMap;

use async_trait::async_trait;
use thiserror::Error;

use super::room::{QueueEntry, SavedMember, SavedPhase, SavedRoom, Settings};
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::Timestamp;

/// A store failure.
#[derive(Debug, Error)]
pub enum StoreError {
    /// The user is a member of another saved room.
    #[error("Watch Party: user {0:?} is in another room")]
    UserInAnotherRoom(String),
    /// A stored row could not be read back.
    #[error("Watch Party: corrupt row: {0}")]
    Corrupt(String),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] db::Error),
}

type Result<T> = std::result::Result<T, StoreError>;

/// What the room actor and registry need from storage. [`Store`] is the real
/// one; tests use an in-memory stand-in.
#[async_trait]
pub trait RoomStore: Send + Sync {
    /// Saves a room with its members, invites and passes.
    async fn save(&self, room: &SavedRoom) -> Result<()>;
    /// Records that the room was active at `last_active_at`.
    async fn touch(&self, id: &str, last_active_at: Timestamp) -> Result<()>;
    /// Deletes a room and what hangs off it.
    async fn delete(&self, id: &str) -> Result<()>;
    /// Every saved room.
    async fn load_all(&self) -> Result<Vec<SavedRoom>>;
    /// The ids of rooms last active before `cutoff`.
    async fn idle_since(&self, cutoff: Timestamp) -> Result<Vec<String>>;
    /// The room `user` is a member of, if any.
    async fn room_of_user(&self, user_id: &str) -> Result<Option<String>>;
}

#[async_trait]
impl RoomStore for Store {
    async fn save(&self, room: &SavedRoom) -> Result<()> {
        Store::save(self, room).await
    }
    async fn touch(&self, id: &str, last_active_at: Timestamp) -> Result<()> {
        Store::touch(self, id, last_active_at).await
    }
    async fn delete(&self, id: &str) -> Result<()> {
        Store::delete(self, id).await
    }
    async fn load_all(&self) -> Result<Vec<SavedRoom>> {
        Store::load_all(self).await
    }
    async fn idle_since(&self, cutoff: Timestamp) -> Result<Vec<String>> {
        Store::idle_since(self, cutoff).await
    }
    async fn room_of_user(&self, user_id: &str) -> Result<Option<String>> {
        Store::room_of_user(self, user_id).await
    }
}

/// A table of the people of a room, rows of `(room_id, user_id)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeopleTable {
    Members,
    Invites,
    Passes,
    Removed,
}

impl PeopleTable {
    const fn as_sql(self) -> &'static str {
        match self {
            Self::Members => "watch_party_members",
            Self::Invites => "watch_party_invites",
            Self::Passes => "watch_party_passes",
            Self::Removed => "watch_party_removed",
        }
    }
}

/// Reads and writes saved rooms.
pub struct Store {
    conn: Db,
}

fn is_unique_violation(err: &db::Error) -> bool {
    let message = err.to_string().to_lowercase();
    message.contains("unique") || message.contains("duplicate key")
}

impl Store {
    /// A store over `database`.
    pub fn new(database: Db) -> Store {
        Store { conn: database }
    }

    /// Saves a room: upserts its row and replaces its members, invites and
    /// passes, in one transaction.
    pub async fn save(&self, room: &SavedRoom) -> Result<()> {
        let settings = serde_json::to_string(&room.settings)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        let mut tx = self.conn.begin().await?;
        tx.execute(
            tx.query(
                "INSERT INTO watch_party_rooms
		(id, code, host_user_id, item_id, file_id, duration_ms, settings, phase,
		 position_ms, anchor_ms, rev, created_at, last_active_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET
			code = excluded.code,
			host_user_id = excluded.host_user_id,
			item_id = excluded.item_id,
			file_id = excluded.file_id,
			duration_ms = excluded.duration_ms,
			settings = excluded.settings,
			phase = excluded.phase,
			position_ms = excluded.position_ms,
			anchor_ms = excluded.anchor_ms,
			rev = excluded.rev,
			created_at = excluded.created_at,
			last_active_at = excluded.last_active_at",
            )
            .bind(room.id.clone())
            .bind(room.code.clone())
            .bind(room.host.clone())
            .bind(room.item_id.clone())
            .bind(room.file_id.clone())
            .bind(room.duration_ms)
            .bind(settings)
            .bind(room.phase.as_str())
            .bind(room.position_ms)
            .bind(room.anchor.0)
            .bind(room.rev as i64)
            .bind(room.created_at.0)
            .bind(room.last_active_at.0),
        )
        .await?;
        for table in [
            PeopleTable::Members,
            PeopleTable::Invites,
            PeopleTable::Passes,
            PeopleTable::Removed,
        ] {
            tx.execute(
                tx.query(&format!("DELETE FROM {} WHERE room_id = ?", table.as_sql()))
                    .bind(room.id.clone()),
            )
            .await?;
        }
        for m in &room.members {
            let result = tx
                .execute(
                    tx.query(
                        "INSERT INTO watch_party_members (room_id, user_id, name, joined_at)
		VALUES (?, ?, ?, ?)",
                    )
                    .bind(room.id.clone())
                    .bind(m.user_id.clone())
                    .bind(m.name.clone())
                    .bind(m.joined_at.0),
                )
                .await;
            match result {
                Ok(_) => {}
                Err(e) if is_unique_violation(&e) && e.to_string().contains("user_id") => {
                    return Err(StoreError::UserInAnotherRoom(m.user_id.clone()));
                }
                Err(e) => return Err(e.into()),
            }
        }
        for (table, users) in [
            (PeopleTable::Invites, &room.invited),
            (PeopleTable::Passes, &room.passes),
            (PeopleTable::Removed, &room.removed),
        ] {
            for user in users {
                tx.execute(
                    // A room can still name a user whose account is gone.
                    tx.query(&format!(
                        "INSERT INTO {} (room_id, user_id) SELECT ?, id FROM users WHERE id = ?",
                        table.as_sql()
                    ))
                    .bind(room.id.clone())
                    .bind(user.clone()),
                )
                .await?;
            }
        }
        for (table, id) in [
            ("watch_party_queue", &room.id),
            ("watch_party_history", &room.id),
        ] {
            tx.execute(
                tx.query(&format!("DELETE FROM {table} WHERE room_id = ?"))
                    .bind(id.clone()),
            )
            .await?;
        }
        for (pos, entry) in room.queue.iter().enumerate() {
            tx.execute(
                tx.query(
                    "INSERT INTO watch_party_queue (room_id, pos, entry_id, item_id, added_by)
		VALUES (?, ?, ?, ?, ?)",
                )
                .bind(room.id.clone())
                .bind(pos as i64)
                .bind(entry.id as i64)
                .bind(entry.item_id.clone())
                .bind(entry.added_by.clone()),
            )
            .await?;
        }
        for (pos, item) in room.history.iter().enumerate() {
            tx.execute(
                tx.query(
                    "INSERT INTO watch_party_history (room_id, pos, item_id) VALUES (?, ?, ?)",
                )
                .bind(room.id.clone())
                .bind(pos as i64)
                .bind(item.clone()),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Records that the room was active at `last_active_at`.
    pub async fn touch(&self, id: &str, last_active_at: Timestamp) -> Result<()> {
        self.conn
            .query("UPDATE watch_party_rooms SET last_active_at = ? WHERE id = ?")
            .bind(last_active_at.0)
            .bind(id.to_string())
            .execute(&self.conn)
            .await?;
        Ok(())
    }

    /// Deletes a room; its members, invites and passes go with it.
    pub async fn delete(&self, id: &str) -> Result<()> {
        self.conn
            .query("DELETE FROM watch_party_rooms WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.conn)
            .await?;
        Ok(())
    }

    /// The ids of rooms last active before `cutoff`.
    pub async fn idle_since(&self, cutoff: Timestamp) -> Result<Vec<String>> {
        let rows = self
            .conn
            .query("SELECT id FROM watch_party_rooms WHERE last_active_at < ? ORDER BY id")
            .bind(cutoff.0)
            .fetch_all(&self.conn)
            .await?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            ids.push(row.get("id")?);
        }
        Ok(ids)
    }

    /// The room `user` is a member of, if any.
    pub async fn room_of_user(&self, user_id: &str) -> Result<Option<String>> {
        let row = self
            .conn
            .query("SELECT room_id FROM watch_party_members WHERE user_id = ?")
            .bind(user_id.to_string())
            .fetch_optional(&self.conn)
            .await?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(row.get("room_id")?)),
        }
    }

    /// Every saved room, ordered by creation then id.
    pub async fn load_all(&self) -> Result<Vec<SavedRoom>> {
        let rows = self
            .conn
            .query(
                "SELECT id, code, host_user_id, item_id, file_id, duration_ms, settings, phase,
		position_ms, anchor_ms, rev, created_at, last_active_at
		FROM watch_party_rooms ORDER BY created_at, id",
            )
            .fetch_all(&self.conn)
            .await?;
        let mut rooms = Vec::with_capacity(rows.len());
        for row in &rows {
            rooms.push(scan_room(row)?);
        }
        let mut index: BTreeMap<String, usize> = BTreeMap::new();
        for (i, room) in rooms.iter().enumerate() {
            index.insert(room.id.clone(), i);
        }
        let members = self
            .conn
            .query(
                "SELECT room_id, user_id, name, joined_at FROM watch_party_members
		ORDER BY joined_at, user_id",
            )
            .fetch_all(&self.conn)
            .await?;
        for row in members {
            let room_id: String = row.get("room_id")?;
            if let Some(&i) = index.get(&room_id) {
                let joined_at: i64 = row.get("joined_at")?;
                rooms[i].members.push(SavedMember {
                    user_id: row.get("user_id")?,
                    name: row.get("name")?,
                    joined_at: Timestamp(joined_at),
                });
            }
        }
        for table in [
            PeopleTable::Invites,
            PeopleTable::Passes,
            PeopleTable::Removed,
        ] {
            let rows = self
                .conn
                .query(&format!(
                    "SELECT room_id, user_id FROM {} ORDER BY user_id",
                    table.as_sql()
                ))
                .fetch_all(&self.conn)
                .await?;
            for row in rows {
                let room_id: String = row.get("room_id")?;
                if let Some(&i) = index.get(&room_id) {
                    let user: String = row.get("user_id")?;
                    match table {
                        PeopleTable::Invites => rooms[i].invited.push(user),
                        PeopleTable::Passes => rooms[i].passes.push(user),
                        PeopleTable::Removed => rooms[i].removed.push(user),
                        PeopleTable::Members => {}
                    }
                }
            }
        }
        let queue = self
            .conn
            .query(
                "SELECT room_id, entry_id, item_id, added_by FROM watch_party_queue
		ORDER BY room_id, pos",
            )
            .fetch_all(&self.conn)
            .await?;
        for row in queue {
            let room_id: String = row.get("room_id")?;
            if let Some(&i) = index.get(&room_id) {
                let id: i64 = row.get("entry_id")?;
                rooms[i].queue.push(QueueEntry {
                    id: id as u64,
                    item_id: row.get("item_id")?,
                    added_by: row.get("added_by")?,
                });
            }
        }
        let history = self
            .conn
            .query("SELECT room_id, item_id FROM watch_party_history ORDER BY room_id, pos")
            .fetch_all(&self.conn)
            .await?;
        for row in history {
            let room_id: String = row.get("room_id")?;
            if let Some(&i) = index.get(&room_id) {
                rooms[i].history.push(row.get("item_id")?);
            }
        }
        Ok(rooms)
    }
}

fn scan_room(row: &Row) -> Result<SavedRoom> {
    let settings: String = row.get("settings")?;
    let settings: Settings =
        serde_json::from_str(&settings).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let phase: String = row.get("phase")?;
    let phase = SavedPhase::parse(&phase)
        .ok_or_else(|| StoreError::Corrupt(format!("unknown phase {phase:?}")))?;
    let (anchor, rev, created, active): (i64, i64, i64, i64) = (
        row.get("anchor_ms")?,
        row.get("rev")?,
        row.get("created_at")?,
        row.get("last_active_at")?,
    );
    Ok(SavedRoom {
        id: row.get("id")?,
        code: row.get("code")?,
        host: row.get("host_user_id")?,
        item_id: row.get("item_id")?,
        file_id: row.get("file_id")?,
        duration_ms: row.get("duration_ms")?,
        settings,
        phase,
        position_ms: row.get("position_ms")?,
        anchor: Timestamp(anchor),
        rev: rev as u64,
        created_at: Timestamp(created),
        last_active_at: Timestamp(active),
        members: Vec::new(),
        invited: Vec::new(),
        removed: Vec::new(),
        passes: Vec::new(),
        queue: Vec::new(),
        history: Vec::new(),
    })
}
