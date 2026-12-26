//! Titles that a person keeps on a device to watch without a connection
//! (`saves`, one row for each copy).
//!
//! [`http`] answers what an app may keep and gives the links, and says later
//! whether a copy may stay. The links are `/video/<token>/...`; the token names
//! the save ([`claim_id`]) and is signed with a key that lives through a
//! restart ([`signing_key`]), so a link is the same as long as its row is there.
//! The right is not in the link: the `/video/` mount asks [`Saves::right`] on
//! every request. [`turns`] says when a request may read.

pub mod http;
pub mod turns;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;

use moss_catalog::{Store, VideoFile};
use moss_platform::db::{self, Db, Row};
use moss_platform::identity;
use moss_platform::secrets::Secret;
use moss_platform::server_values;
use moss_platform::timestamp::{Duration, Timestamp};
use moss_playback::signedlink::Signer;
use moss_playback::start;

use crate::bytes::{self, segment, Pace};
use turns::{Starts, Turn, Turns, Underway};

/// The protocol segment of the links that vod does not serve itself:
/// `/video/<token>/save/<file id>/...`.
pub const PROTOCOL: &str = "save";

/// What a save's link carries where a playback link carries its session: this
/// prefix and the save's id. A playback session id is hex.
const CLAIM_PREFIX: &str = "save.";

/// How long a right is kept before it is read again, in milliseconds.
pub const RIGHT_TTL_MS: i64 = 15_000;

/// Past this many kept rights, the old ones are dropped first.
const PRUNE_AT: usize = 4096;

/// Where the signing key is in `server_values`, and what it is sealed for.
const SIGNING_KEY: &str = "saves_signing_key";

/// The save a link was made for; `None` when `claim` is of another kind of link.
pub fn claim_id(claim: &str) -> Option<&str> {
    claim.strip_prefix(CLAIM_PREFIX).filter(|id| !id.is_empty())
}

/// The key that signs the links of saves. It is made once and kept, sealed when
/// the server seals its secrets. A key that cannot be opened (`secret.key` was
/// replaced) is made anew: the old links end, and the apps ask for new ones.
pub async fn signing_key(db: &Db) -> Result<Secret, db::Error> {
    let sealing = db.sealing_key();
    let make = || {
        let key = Secret::new(moss_platform::random::hex(32));
        match &sealing {
            Some(sealing) => sealing.seal(SIGNING_KEY, &key),
            None => key.reveal().to_string(),
        }
    };
    let stored = server_values::get_or_insert(db, SIGNING_KEY, make).await?;
    let Some(sealing) = &sealing else {
        return Ok(Secret::new(stored));
    };
    match sealing.open(SIGNING_KEY, &stored) {
        Ok(key) => Ok(key),
        Err(error) => {
            tracing::warn!(%error, "saves: a new signing key; the links of saved titles end");
            db.query("DELETE FROM server_values WHERE key = ?")
                .bind(SIGNING_KEY)
                .execute(db)
                .await?;
            let stored = server_values::get_or_insert(db, SIGNING_KEY, make).await?;
            sealing
                .open(SIGNING_KEY, &stored)
                .map_err(|e| db::Error::Column(format!("server_values.{SIGNING_KEY}: {e}")))
        }
    }
}

/// The administrator's switches, changed while the server runs.
#[derive(Debug, Default)]
pub struct Switches {
    titles: AtomicBool,
    on_demand: AtomicBool,
}

impl Switches {
    /// The switches as the settings say.
    pub fn new(titles: bool, on_demand: bool) -> Switches {
        Switches {
            titles: AtomicBool::new(titles),
            on_demand: AtomicBool::new(on_demand),
        }
    }

    /// Whether people may save titles.
    pub fn titles(&self) -> bool {
        self.titles.load(Ordering::Relaxed)
    }

    /// Whether people may save titles that stream from a download source.
    pub fn on_demand(&self) -> bool {
        self.titles() && self.on_demand.load(Ordering::Relaxed)
    }

    /// Turns saving on or off.
    pub fn set_titles(&self, on: bool) {
        self.titles.store(on, Ordering::Relaxed);
    }

    /// Turns saving of on-demand titles on or off.
    pub fn set_on_demand(&self, on: bool) {
        self.on_demand.store(on, Ordering::Relaxed);
    }
}

/// One row of `saves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    /// The id in the links.
    pub id: String,
    /// Whose it is.
    pub user_id: String,
    /// The sign-in that uses it.
    pub session_id: String,
    /// The installation that asked for it.
    pub device_id: String,
    /// The film or episode.
    pub item_id: String,
    /// The saved file.
    pub file_id: String,
    /// The library the file was in.
    pub library_id: String,
    /// The file's version when it was saved.
    pub file_version: String,
    /// The stream's path; empty for the file as it is.
    pub location: String,
    /// When it was made.
    pub created_at: Timestamp,
}

const COLUMNS: &str = "s.id, s.user_id, s.session_id, s.device_id, s.item_id, s.file_id, \
                       s.library_id, s.file_version, s.location, s.created_at";

fn save_of(row: &Row) -> Result<Save, db::Error> {
    Ok(Save {
        id: row.get("id")?,
        user_id: row.get("user_id")?,
        session_id: row.get("session_id")?,
        device_id: row.get("device_id")?,
        item_id: row.get("item_id")?,
        file_id: row.get("file_id")?,
        library_id: row.get("library_id")?,
        file_version: row.get("file_version")?,
        location: row.get("location")?,
        created_at: Timestamp(row.get("created_at")?),
    })
}

/// A save whose file may be read, and where the file is.
#[derive(Debug, Clone)]
pub struct Allowed {
    /// The save.
    pub save: Save,
    /// The catalog's file, in the version that was saved.
    pub file: VideoFile,
    /// The folder of the file's library.
    pub root: String,
    /// The file streams from a download source.
    pub on_demand: bool,
}

/// What a link may do now.
#[derive(Debug, Clone)]
pub enum Right {
    /// Read the file.
    Allowed(Arc<Allowed>),
    /// Nothing: no such save, its sign-in ended, or the person may not have
    /// the title.
    Denied,
    /// Nothing for now: the administrator turned saving off.
    Stopped,
    /// The saved file is another one now, or gone from the catalog.
    Changed,
    /// The file is in the catalog and not on the disk, as when a share is not
    /// mounted.
    Missing,
}

/// The saved copies and their links.
pub struct Saves {
    store: Arc<Store>,
    access: Arc<dyn identity::Access>,
    starts: Arc<start::Service>,
    signer: Arc<Signer>,
    switches: Arc<Switches>,
    turns: Arc<Turns>,
    /// The same for titles that stream from a download source: one at a time.
    on_demand_turns: Arc<Turns>,
    on_demand_starts: Arc<Starts>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    /// Per save: when its right was read, and the answer.
    rights: Mutex<HashMap<String, (Timestamp, Right)>>,
}

impl Saves {
    /// Builds the service. `signer` holds [`signing_key`]; `starts` picks the
    /// file and the tracks.
    pub fn new(
        store: Arc<Store>,
        access: Arc<dyn identity::Access>,
        starts: Arc<start::Service>,
        signer: Arc<Signer>,
        switches: Arc<Switches>,
        turns: Arc<Turns>,
    ) -> Saves {
        Saves {
            store,
            access,
            starts,
            signer,
            switches,
            turns,
            on_demand_turns: Arc::new(Turns::new(1, 1)),
            on_demand_starts: Arc::default(),
            now: Arc::new(Timestamp::now),
            rights: Mutex::new(HashMap::new()),
        }
    }

    /// Overrides the time source.
    pub fn with_clock(mut self, now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> Saves {
        self.now = now;
        self
    }

    /// The administrator's switches.
    pub fn switches(&self) -> &Switches {
        &self.switches
    }

    /// The turns that the reads for saves take.
    pub fn turns(&self) -> &Arc<Turns> {
        &self.turns
    }

    /// Waits for the turn to read for `allowed`.
    pub async fn turn(&self, allowed: &Allowed) -> Turn {
        let turns = match allowed.on_demand {
            true => &self.on_demand_turns,
            false => &self.turns,
        };
        turns.wait(allowed.save.created_at.0).await
    }

    /// Notes a request of an on-demand save. `None`: it would start beside
    /// another one ([`Starts::enter`]).
    pub fn enter(&self, allowed: &Allowed, starts: bool) -> Option<Underway> {
        self.on_demand_starts.enter(&allowed.save.id, starts)
    }

    /// Checks the links of saves.
    pub fn signer(&self) -> &Signer {
        &self.signer
    }

    fn rights(&self) -> MutexGuard<'_, HashMap<String, (Timestamp, Right)>> {
        self.rights.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The front of a save's links, `/video/<token>`. It is always the same
    /// for a save: a transfer that waits for days still has the right address.
    fn link(&self, id: &str, file_id: &str) -> String {
        let claim = format!("{CLAIM_PREFIX}{id}");
        // The end of a save is its row, not a date.
        let never = Duration(i64::MAX);
        let token = self
            .signer
            .issue_session(file_id, &claim, never, Timestamp(0));
        format!("/video/{token}")
    }

    /// What the link of save `id` may do. The answer is at most
    /// [`RIGHT_TTL_MS`] old; the switches count at once. `Err`: the right could
    /// not be read, and nothing newer is known.
    pub async fn right(&self, id: &str) -> Result<Right, String> {
        let now = (self.now)();
        let last = self.rights().get(id).cloned();
        let right = match last {
            Some((at, right)) if now.since_ms(at) < RIGHT_TTL_MS => right,
            _ => {
                let right = self.read_right(id, now).await?;
                let mut rights = self.rights();
                if rights.len() > PRUNE_AT {
                    rights.retain(|_, (at, _)| now.since_ms(*at) < RIGHT_TTL_MS);
                }
                rights.insert(id.to_string(), (now, right.clone()));
                right
            }
        };
        Ok(match right {
            Right::Allowed(allowed) if !self.switched_on(&allowed) => Right::Stopped,
            right => right,
        })
    }

    fn switched_on(&self, allowed: &Allowed) -> bool {
        match allowed.on_demand {
            true => self.switches.on_demand(),
            false => self.switches.titles(),
        }
    }

    async fn read_right(&self, id: &str, now: Timestamp) -> Result<Right, String> {
        let db = self.store.db();
        let row = db
            .query(&format!(
                "SELECT {COLUMNS}, u.username, u.display_name, u.is_admin \
                 FROM saves s JOIN users u ON u.id = s.user_id \
                 JOIN auth_sessions a ON a.id = s.session_id AND a.user_id = s.user_id \
                 WHERE s.id = ? AND u.disabled = ? AND a.revoked_at IS NULL AND a.expires_at > ?"
            ))
            .bind(id)
            .bind(false)
            .bind(now.0)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
        let Some(row) = row else {
            return Ok(Right::Denied);
        };
        let read = |e: db::Error| e.to_string();
        let save = save_of(&row).map_err(read)?;
        let user = identity::User {
            id: save.user_id.clone(),
            username: row.get("username").map_err(read)?,
            display_name: row.get("display_name").map_err(read)?,
            is_admin: row.get("is_admin").map_err(read)?,
        };
        self.right_of(&user, save).await
    }

    /// The right of `user`, who is signed in, to `save`. The switches are not
    /// in it.
    async fn right_of(&self, user: &identity::User, save: Save) -> Result<Right, String> {
        let file = match self.store.get_video_file(&save.file_id).await {
            Ok(file) => Some(file),
            Err(moss_catalog::Error::NotFound) => None,
            Err(e) => return Err(e.to_string()),
        };
        // A file can move to another library, which has its own right.
        let library_id = file.as_ref().map_or(&save.library_id, |f| &f.library_id);
        if !identity::can_see(Some(user), Some(self.access.as_ref()), library_id)
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok(Right::Denied);
        }
        let Some(file) = file.filter(|f| !f.removed() && f.version == save.file_version) else {
            return Ok(Right::Changed);
        };
        let root = match self.store.get_library(&file.library_id).await {
            Ok(library) => library.root_path,
            Err(moss_catalog::Error::NotFound) => return Ok(Right::Changed),
            Err(e) => return Err(e.to_string()),
        };
        let on_demand = bytes::stream_of(self.store.db(), &file.id).await?.is_some();
        let allowed = Allowed {
            save,
            file,
            root,
            on_demand,
        };
        Ok(match allowed.on_disk().await {
            OnDisk::Same => Right::Allowed(Arc::new(allowed)),
            OnDisk::Other => Right::Changed,
            OnDisk::Missing => Right::Missing,
        })
    }

    /// Stores a save, or finds the same one again, and returns its id. The
    /// sign-in that asks takes it over.
    async fn keep(&self, save: &Save) -> Result<String, db::Error> {
        let db = self.store.db();
        let kind = if save.location.is_empty() {
            "file"
        } else {
            "hls"
        };
        let row = db
            .query(
                "INSERT INTO saves (id, user_id, session_id, device_id, item_id, file_id, \
                 library_id, file_version, kind, quality, location, created_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'original', ?, ?) \
                 ON CONFLICT (user_id, device_id, file_id, file_version, kind, quality, location) \
                 DO UPDATE SET session_id = excluded.session_id RETURNING id",
            )
            .bind(save.id.as_str())
            .bind(save.user_id.as_str())
            .bind(save.session_id.as_str())
            .bind(save.device_id.as_str())
            .bind(save.item_id.as_str())
            .bind(save.file_id.as_str())
            .bind(save.library_id.as_str())
            .bind(save.file_version.as_str())
            .bind(kind)
            .bind(save.location.as_str())
            .bind(save.created_at.0)
            .fetch_one(db)
            .await?;
        let id: String = row.get("id")?;
        self.rights().remove(&id);
        Ok(id)
    }

    /// The user's saves among `ids`, given to the sign-in `session_id`.
    async fn take_over(
        &self,
        user_id: &str,
        session_id: &str,
        ids: &[String],
    ) -> Result<HashMap<String, Save>, db::Error> {
        let db = self.store.db();
        let marks = vec!["?"; ids.len()].join(", ");
        let mut query = db
            .query(&format!(
                "UPDATE saves SET session_id = ? WHERE user_id = ? AND id IN ({marks})"
            ))
            .bind(session_id)
            .bind(user_id);
        for id in ids {
            query = query.bind(id.as_str());
        }
        query.execute(db).await?;
        let rows = db
            .query(&format!(
                "SELECT {COLUMNS} FROM saves s WHERE s.user_id = ? AND s.session_id = ?"
            ))
            .bind(user_id)
            .bind(session_id)
            .fetch_all(db)
            .await?;
        let mut rights = self.rights();
        for id in ids {
            rights.remove(id);
        }
        rows.iter()
            .map(|row| save_of(row).map(|save| (save.id.clone(), save)))
            .collect()
    }

    /// Removes a save of `user_id`; its links end at once.
    async fn remove(&self, user_id: &str, id: &str) -> Result<(), db::Error> {
        let db = self.store.db();
        let removed = db
            .query("DELETE FROM saves WHERE id = ? AND user_id = ?")
            .bind(id)
            .bind(user_id)
            .execute(db)
            .await?;
        if removed > 0 {
            self.on_demand_starts.forget(id);
            self.rights().remove(id);
        }
        Ok(())
    }

    /// Removes the saves of a sign-in that the person ended.
    pub async fn signed_out(&self, session_id: &str) -> Result<(), db::Error> {
        let db = self.store.db();
        db.query("DELETE FROM saves WHERE session_id = ?")
            .bind(session_id)
            .execute(db)
            .await?;
        self.rights().clear();
        Ok(())
    }

    /// The pace of a whole file's body for the save `allowed`.
    pub fn pace(
        self: &Arc<Self>,
        allowed: &Arc<Allowed>,
        underway: Option<Underway>,
    ) -> Arc<dyn Pace> {
        Arc::new(SavePace {
            _underway: underway,
            saves: Arc::clone(self),
            allowed: Arc::clone(allowed),
        })
    }
}

/// The saved file on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDisk {
    /// It has the saved version. An on-demand file always has it: its version
    /// is in the catalog.
    Same,
    /// It was replaced.
    Other,
    /// It cannot be found or read.
    Missing,
}

impl Allowed {
    /// Looks the file up now. The catalog hears of a new file only at the next
    /// scan.
    pub async fn on_disk(&self) -> OnDisk {
        if self.on_demand {
            return OnDisk::Same;
        }
        let path = moss_vodengine::storage::local::file_path(&self.root, &self.file.rel_path);
        let version = tokio::task::spawn_blocking(move || {
            let meta = std::fs::metadata(path?).ok()?;
            Some(moss_vodengine::storage::local::version_of(&meta))
        })
        .await;
        match version {
            Ok(Some(version)) if version == self.save.file_version => OnDisk::Same,
            Ok(Some(_)) => OnDisk::Other,
            _ => OnDisk::Missing,
        }
    }

    /// Whether a link of this save serves vod's artifact `name` (the last
    /// segment of `hlsfmp4/<file id>/<name>`). A save asks for no conversion
    /// that its own stream does not have: such a token starts with `q`.
    pub fn serves(&self, name: &str) -> bool {
        let tokens = |name: &str| -> Vec<String> {
            let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
            stem.split('-').map(str::to_string).collect()
        };
        if self.save.location.is_empty() {
            return false;
        }
        let own = tokens(self.save.location.rsplit('/').next().unwrap_or_default());
        tokens(name)
            .iter()
            .all(|token| !token.starts_with('q') || own.contains(token))
    }
}

/// `save/<file id>/file/<name>`.
fn file_path(file: &VideoFile) -> String {
    format!(
        "{PROTOCOL}/{}/file/{}",
        segment(&file.id),
        segment(crate::tree::file_name(&file.rel_path))
    )
}

/// Lets a whole file through in small reads: each waits for its turn, and the
/// body ends when the right does or the file is replaced.
struct SavePace {
    _underway: Option<Underway>,
    saves: Arc<Saves>,
    allowed: Arc<Allowed>,
}

#[async_trait]
impl Pace for SavePace {
    async fn before(&self) -> Result<Box<dyn Send>, String> {
        let save = &self.allowed.save;
        let turn = self.saves.turn(&self.allowed).await;
        match self.saves.right(&save.id).await? {
            Right::Allowed(_) => Ok(Box::new(turn)),
            right => Err(format!("the save {} ended: {right:?}", save.id)),
        }
    }

    async fn after(&self) -> Result<(), String> {
        match self.allowed.on_disk().await {
            OnDisk::Other => Err("the file was replaced".to_string()),
            // An open file can be read to its end after its name is gone.
            OnDisk::Same | OnDisk::Missing => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moss_platform::db::dbtest;
    use moss_platform::sealed::SealingKey;

    #[tokio::test]
    async fn the_signing_key_lives_through_a_restart_and_is_sealed() {
        let test = dbtest::open_test_db().await;
        let db = test.db();
        db.set_sealing_key(SealingKey::from_bytes(&[7; 32]));
        let key = signing_key(db).await.expect("made");
        assert_eq!(signing_key(db).await.expect("kept").reveal(), key.reveal());
        let rows = db.fetch_all("SELECT value FROM server_values").await;
        let stored: String = rows.expect("rows")[0].get("value").expect("value");
        assert!(!stored.contains(key.reveal()), "stored as it is");

        // Another secret.key: the old links end, and the server still starts.
        db.set_sealing_key(SealingKey::from_bytes(&[8; 32]));
        let new = signing_key(db).await.expect("made anew");
        assert_ne!(new.reveal(), key.reveal());
        assert_eq!(signing_key(db).await.expect("kept").reveal(), new.reveal());
    }
}
