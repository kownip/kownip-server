//! All live rooms: creation, lookup by id or code, listing, startup from the
//! store, the idle sweep and shutdown.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use thiserror::Error;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::actor::{self, ConnectRequest, Connection, JoinError, RoomHandle};
use super::deps::{Clock, Deps};
use super::metrics::Metrics;
use super::names;
use super::room::{Event, ListEntry, Room, RoomInit, SavedMember, Settings, UserId, ROOM_IDLE_END};
use super::store::{RoomStore, StoreError};
use moss_jobs::timer::{Timer, When};
use moss_platform::changes::{Bus, Change};
use moss_platform::random;
use moss_platform::timestamp::Timestamp;

/// Characters of a join code.
const CODE_LEN: usize = 10;
/// Crockford base32.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// How often the idle sweep runs.
const SWEEP_EVERY: StdDuration = StdDuration::from_secs(60 * 60);
/// How often every room checks its members' access again, as a safety net
/// for changes no hook reported.
const RECHECK_EVERY: StdDuration = StdDuration::from_secs(60);

/// Why a room could not be created.
#[derive(Debug, Error)]
pub enum CreateError {
    /// The host is already in a room.
    #[error("Watch Party: user is already in a room")]
    UserInRoom,
    /// The item has no playable file.
    #[error("Watch Party: no playable file")]
    NoFile,
    /// The custom name is not allowed.
    #[error("Watch Party: bad room name: {0}")]
    BadName(&'static str),
    /// The store failed.
    #[error(transparent)]
    Store(StoreError),
}

#[derive(Default)]
struct Index {
    by_id: HashMap<String, RoomHandle>,
    by_code: HashMap<String, String>,
}

struct Shared {
    index: Mutex<Index>,
    /// Serializes `create` and `connect`, so two requests cannot take the same
    /// code, or put one user in two rooms.
    entry_lock: tokio::sync::Mutex<()>,
    store: Arc<dyn RoomStore>,
    deps: Arc<dyn Deps>,
    clock: Clock,
    token: CancellationToken,
    bus: Bus,
    tracker: TaskTracker,
    metrics: Arc<Metrics>,
}

/// The live rooms.
#[derive(Clone)]
pub struct Registry {
    shared: Arc<Shared>,
}

fn new_code() -> String {
    random::bytes::<CODE_LEN>()
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(b & 31)] as char)
        .collect()
}

/// A code as typed: case-insensitive, dashes and spaces ignored, and the
/// look-alikes I, L and O read as 1, 1 and 0.
pub(crate) fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            other => other,
        })
        .collect()
}

impl Registry {
    /// An empty registry. `bus` hears of every room that opens, changes what
    /// a list of rooms says of it, or ends ([`Change::watch_party`]).
    pub fn new(
        store: Arc<dyn RoomStore>,
        deps: Arc<dyn Deps>,
        clock: Clock,
        token: CancellationToken,
        bus: Bus,
    ) -> Registry {
        Registry {
            shared: Arc::new(Shared {
                index: Mutex::new(Index::default()),
                entry_lock: tokio::sync::Mutex::new(()),
                store,
                deps,
                clock,
                token,
                bus,
                tracker: TaskTracker::new(),
                metrics: Arc::new(Metrics::default()),
            }),
        }
    }

    /// Loads the saved rooms, starts their actors and the idle sweep.
    /// Rooms idle for longer than [`ROOM_IDLE_END`] are deleted instead.
    pub async fn boot(
        store: Arc<dyn RoomStore>,
        deps: Arc<dyn Deps>,
        clock: Clock,
        token: CancellationToken,
        bus: Bus,
    ) -> Result<Registry, StoreError> {
        let registry = Registry::new(store, deps, clock, token, bus);
        let now = (registry.shared.clock)();
        let cutoff = Timestamp(now.0 - ROOM_IDLE_END);
        for saved in registry.shared.store.load_all().await? {
            if saved.last_active_at < cutoff {
                registry.shared.store.delete(&saved.id).await?;
                continue;
            }
            let (room, ended) = Room::restore(saved, now);
            registry.spawn(room, ended);
        }
        let sweeper = registry.clone();
        registry
            .shared
            .tracker
            .spawn(Timer::new("", When::Every(SWEEP_EVERY)).run(
                None,
                registry.shared.token.clone(),
                move |_| {
                    let sweeper = sweeper.clone();
                    async move { sweeper.sweep_once().await }
                },
            ));
        let checker = registry.clone();
        registry
            .shared
            .tracker
            .spawn(Timer::new("", When::Every(RECHECK_EVERY)).run(
                None,
                registry.shared.token.clone(),
                move |_| {
                    let checker = checker.clone();
                    async move { checker.recheck_all().await }
                },
            ));
        Ok(registry)
    }

    fn spawn(&self, room: Room, ended: bool) -> RoomHandle {
        let shared = self.shared.clone();
        let saved = room.save((self.shared.clock)());
        let (id, code) = (saved.id, saved.code);
        let stop_id = id.clone();
        let env = actor::Env {
            store: self.shared.store.clone(),
            deps: self.shared.deps.clone(),
            clock: self.shared.clock.clone(),
            token: self.shared.token.child_token(),
            bus: self.shared.bus.clone(),
            metrics: Arc::clone(&self.shared.metrics),
        };
        let handle = actor::spawn(room, ended, env, &self.shared.tracker, move || {
            let mut index = shared.index.lock().expect("lock");
            if let Some(h) = index.by_id.remove(&stop_id) {
                index.by_code.remove(&normalize_code(h.code()));
            }
        });
        let mut index = self.shared.index.lock().expect("lock");
        index.by_code.insert(normalize_code(&code), id.clone());
        index.by_id.insert(id.clone(), handle.clone());
        drop(index);
        self.shared.bus.publish(vec![Change::watch_party(id)]);
        handle
    }

    fn handles(&self) -> Vec<RoomHandle> {
        let index = self.shared.index.lock().expect("lock");
        index.by_id.values().cloned().collect()
    }

    /// Creates a room for `host` playing `item_id`.
    ///
    /// The host is saved as a member (a placeholder device that their first
    /// connection takes over), so the store's one-room-per-user rule holds
    /// from the moment the room exists. The room waits at `start_ms` (kept
    /// inside the title) for everybody and then plays, or is Idle when
    /// `item_id` is `None`.
    pub async fn create(
        &self,
        host: UserId,
        host_name: String,
        item_id: Option<String>,
        file_id: Option<String>,
        start_ms: i64,
        name: Option<String>,
    ) -> Result<RoomHandle, CreateError> {
        let _guard = self.shared.entry_lock.lock().await;
        let store = &self.shared.store;
        if store
            .room_of_user(&host)
            .await
            .map_err(CreateError::Store)?
            .is_some()
        {
            return Err(CreateError::UserInRoom);
        }
        let file = match &item_id {
            Some(item_id) => Some(
                self.shared
                    .deps
                    .item_file(item_id, file_id.as_deref())
                    .await
                    .ok_or(CreateError::NoFile)?,
            ),
            None => None,
        };
        let name = match name {
            Some(n) => names::validate(&n).map_err(CreateError::BadName)?,
            None => {
                let taken: Vec<String> = self
                    .handles()
                    .iter()
                    .map(|h| h.snapshot_now().name)
                    .collect();
                names::generate(&|n| taken.iter().any(|t| t == n), &mut |n| {
                    usize::from(u16::from_le_bytes(random::bytes::<2>())) % n
                })
            }
        };
        let code = {
            let index = self.shared.index.lock().expect("lock");
            loop {
                let code = new_code();
                if !index.by_code.contains_key(&code) {
                    break code;
                }
            }
        };
        let now = (self.shared.clock)();
        let room = Room::new(
            now,
            RoomInit {
                id: random::uuid_v4(),
                code,
                host: host.clone(),
                item_id: file.as_ref().map(|f| f.item_id.clone()),
                file_id: file.as_ref().map(|f| f.file_id.clone()),
                duration_ms: file.as_ref().map_or(0, |f| f.duration_ms),
                start_ms,
                settings: Settings {
                    name,
                    ..Settings::default()
                },
            },
        );
        let mut saved = room.save(now);
        saved.members.push(SavedMember {
            user_id: host,
            name: host_name,
            joined_at: now,
        });
        match store.save(&saved).await {
            Ok(()) => {}
            Err(StoreError::UserInAnotherRoom(_)) => return Err(CreateError::UserInRoom),
            Err(e) => return Err(CreateError::Store(e)),
        }
        let (room, ended) = Room::restore(saved, now);
        Ok(self.spawn(room, ended))
    }

    /// Connects a device to `room`, which decides whether the user may join. A
    /// member of another room gets [`JoinError::UserInRoom`]: a user is in at
    /// most one room, and the store saves no room that breaks this.
    pub async fn connect(
        &self,
        room: &RoomHandle,
        req: ConnectRequest,
    ) -> Result<Connection, JoinError> {
        // The room has saved a new member when it answers, so the next one to
        // hold the lock finds them.
        let _guard = self.shared.entry_lock.lock().await;
        if let Some(other) = self.current(&req.user_id).await {
            // The other room answers after what it got before, so a `leave`
            // that is not in the store yet counts.
            if other.id() != room.id() && other.has_member(&req.user_id).await {
                return Err(JoinError::UserInRoom);
            }
        }
        room.connect(req).await
    }

    /// The room with this join code (case-insensitive, dashes ignored).
    pub fn by_code(&self, code: &str) -> Option<RoomHandle> {
        let index = self.shared.index.lock().expect("lock");
        let id = index.by_code.get(&normalize_code(code))?;
        index.by_id.get(id).cloned()
    }

    /// The room with this id.
    pub fn by_id(&self, id: &str) -> Option<RoomHandle> {
        self.shared
            .index
            .lock()
            .expect("lock")
            .by_id
            .get(id)
            .cloned()
    }

    /// The metrics the rooms report to. Call `register` on it to export them.
    pub fn metrics(&self) -> &Metrics {
        &self.shared.metrics
    }

    /// Every live room, hidden ones included, ordered by id (admin list).
    pub fn all(&self) -> Vec<RoomHandle> {
        let mut all = self.handles();
        all.sort_by(|a, b| a.id().cmp(b.id()));
        all
    }

    /// The rooms `user_id` may see, with how each appears to them.
    pub async fn list(&self, user_id: &str) -> Vec<(RoomHandle, ListEntry)> {
        let listed = self.listed(user_id).await;
        listed.into_iter().map(|(h, e, _)| (h, e)).collect()
    }

    /// [`Self::list`] as each room's id with the number of times that what
    /// the lists say of it changed: two equal answers are one list.
    pub async fn listed_revs(&self, user_id: &str) -> BTreeMap<String, u64> {
        let listed = self.listed(user_id).await;
        listed
            .into_iter()
            .map(|(h, _, rev)| (h.id().to_string(), rev))
            .collect()
    }

    async fn listed(&self, user_id: &str) -> Vec<(RoomHandle, ListEntry, u64)> {
        let mut out = Vec::new();
        for handle in self.handles() {
            // A room with no title has nothing to watch: no access check.
            let own = match handle.snapshot_now().item_id {
                Some(item) => self.shared.deps.own_access(user_id, &item).await,
                None => true,
            };
            if let Some((entry, rev)) = handle.list_entry(user_id, own).await {
                out.push((handle, entry, rev));
            }
        }
        out.sort_by(|a, b| a.0.id().cmp(b.0.id()));
        out
    }

    /// The room file `user_id` may play with a room pass: `Some(file_id)` only
    /// when the room exists, its current item is `item_id`, the user is a
    /// member holding a pass and the item's library allows sharing.
    pub async fn pass_allows(&self, room_id: &str, user_id: &str, item_id: &str) -> Option<String> {
        let info = self.by_id(room_id)?.pass_info(user_id).await?;
        if info.item_id.as_deref() != Some(item_id) || !info.holds_pass {
            return None;
        }
        if !self.shared.deps.shareable(item_id).await {
            return None;
        }
        info.file_id
    }

    /// The room `user_id` is a member of.
    pub async fn current(&self, user_id: &str) -> Option<RoomHandle> {
        let id = self.shared.store.room_of_user(user_id).await.ok()??;
        self.by_id(&id)
    }

    /// Ends every room that was idle longer than [`ROOM_IDLE_END`]. Rooms
    /// with an actor expire through it; the rest are deleted from the store.
    pub async fn sweep_once(&self) {
        let cutoff = Timestamp((self.shared.clock)().0 - ROOM_IDLE_END);
        let ids = match self.shared.store.idle_since(cutoff).await {
            Ok(ids) => ids,
            Err(e) => {
                tracing::warn!("Watch Party: idle sweep: {e}");
                return;
            }
        };
        for id in ids {
            match self.by_id(&id) {
                Some(handle) => handle.send_event(Event::Expire).await,
                None => {
                    if let Err(e) = self.shared.store.delete(&id).await {
                        tracing::warn!("Watch Party room {id}: delete: {e}");
                    }
                }
            }
        }
    }

    /// Has every room check its members' access and the item's sharing again.
    /// Each room answers in its own time.
    pub async fn recheck_all(&self) {
        for handle in self.handles() {
            handle.recheck().await;
        }
    }

    /// Ends the rooms whose current file is one of `file_ids`.
    pub async fn file_gone(&self, file_ids: &[String]) {
        for handle in self.handles() {
            if handle
                .snapshot_now()
                .file_id
                .is_some_and(|f| file_ids.contains(&f))
            {
                handle.send_event(Event::FileGone).await;
            }
        }
    }

    /// [`Self::recheck_all`] in the background, for a request that changed
    /// access or a library.
    pub fn recheck_soon(&self) {
        let this = self.clone();
        self.shared.tracker.spawn(async move {
            this.recheck_all().await;
        });
    }

    /// [`Self::file_gone`] then [`Self::recheck_all`] in the background, for
    /// files a scan or a library delete removed.
    pub fn files_gone_soon(&self, file_ids: Vec<String>) {
        let this = self.clone();
        self.shared.tracker.spawn(async move {
            this.file_gone(&file_ids).await;
            this.recheck_all().await;
        });
    }

    /// Stops every actor; each saves its room once. Returns when all stopped.
    pub async fn shutdown(&self) {
        self.shared.token.cancel();
        self.shared.tracker.close();
        self.shared.tracker.wait().await;
    }
}

#[async_trait::async_trait]
impl crate::start::RoomPasses for Registry {
    async fn pass_file(&self, room_id: &str, user_id: &str, item_id: &str) -> Option<String> {
        self.pass_allows(room_id, user_id, item_id).await
    }
}

impl moss_catalog::libraries::WatchPartyRooms for Registry {
    fn recheck_soon(&self) {
        Registry::recheck_soon(self);
    }

    fn files_gone_soon(&self, file_ids: Vec<String>) {
        Registry::files_gone_soon(self, file_ids);
    }
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod registry_tests;
