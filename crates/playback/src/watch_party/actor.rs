//! One tokio task per room. It owns the [`Room`], feeds it messages and
//! timer ticks, routes what the room emits to the connected devices, and
//! saves the room when it changes.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration as StdDuration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{interval_at, sleep, Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::deps::{Clock, Deps};
use super::room::{
    Caps, Command, Event, Gate, ListEntry, Listing, MemberId, MemberView, NamedUser, NextChoice,
    NextItem, Out, Phase, QueueEntry, QueueIntent, Room, SavedPhase, SavedRoom, Snapshot,
    Suggested, UserId, SUGGESTED_MAX,
};
use super::store::RoomStore;
use moss_platform::changes::{Bus, Change};
use moss_platform::timestamp::{Duration, Timestamp};

/// Events a device may fall behind by before it is dropped (plan 3.10).
const EVENT_QUEUE: usize = 64;
/// How many messages may wait for the room.
const INBOX: usize = 256;
/// How often a room with connected devices records that it is alive.
const HEARTBEAT: StdDuration = StdDuration::from_secs(30);
/// The pause before the next tick when a tick did not move the wake time.
const STUCK_BACKOFF_MS: u64 = 250;

/// What the room tells one connected device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    /// The member list.
    Members(Vec<MemberView>),
    /// The device should fetch the current state again.
    Resync,
    /// A command was rejected.
    Error(&'static str),
    /// Joiners the host may wait for (host devices only).
    JoinPrompt(Vec<UserId>),
    /// Another device of the account watches: this one does not.
    TakenOver,
    /// The host is asked to share an item (host devices only).
    SharePrompt {
        /// `"next"`, `"join"` or `"item"`.
        kind: &'static str,
        /// The users without access.
        users: Vec<NamedUser>,
        /// The item.
        item_id: String,
        /// Whether the item's library allows sharing. When false the host
        /// cannot share it and the prompt can only be declined.
        shareable: bool,
    },
    /// The user was removed from the room; the connection closes.
    Removed(&'static str),
    /// The room ended; the connection closes.
    Ended(&'static str),
}

/// Who connects and how.
#[derive(Debug, Clone)]
pub struct ConnectRequest {
    /// The device id.
    pub member_id: MemberId,
    /// The account.
    pub user_id: UserId,
    /// The display name.
    pub name: String,
    /// Player capabilities.
    pub caps: Caps,
    /// The user came in with the join code.
    pub has_code: bool,
}

/// Why a connection was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    /// The room has no free place.
    Full,
    /// The join code is needed.
    NeedCode,
    /// The user has no access; the host must share the item.
    NeedShare,
    /// The host removed the user, and has not invited them again.
    Removed,
    /// The user is a member of another room.
    UserInRoom,
    /// The room is over or gone.
    Refused,
}

/// The host's answer to a join request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinOutcome {
    /// The host allowed it.
    Approved,
    /// The host refused, the request timed out or the room ended.
    Denied,
}

enum Msg {
    Connect {
        req: ConnectRequest,
        reply: oneshot::Sender<Result<Parts, JoinError>>,
    },
    Event(Event),
    Disconnect {
        member: MemberId,
        gen: u64,
    },
    RequestJoin {
        user_id: UserId,
        name: String,
        reply: oneshot::Sender<JoinOutcome>,
    },
    List {
        user_id: UserId,
        own_access: bool,
        reply: oneshot::Sender<Option<(ListEntry, u64)>>,
    },
    Recheck,
    Members {
        reply: oneshot::Sender<Vec<MemberView>>,
    },
    PassCheck {
        user_id: UserId,
        reply: oneshot::Sender<Option<PassInfo>>,
    },
}

/// What a room says about one user's room pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassInfo {
    /// The room's current item; `None` while the room has no title.
    pub item_id: Option<String>,
    /// The room's current file; `None` while the room has no title.
    pub file_id: Option<String>,
    /// The user is a member and holds a pass for the current item.
    pub holds_pass: bool,
    /// The host removed the user, and has not invited them again.
    pub removed: bool,
}

struct Parts {
    gen: u64,
    events: mpsc::Receiver<ServerEvent>,
    snapshot: watch::Receiver<Snapshot>,
}

/// A way to talk to a room's actor.
#[derive(Clone)]
pub struct RoomHandle {
    id: String,
    code: String,
    tx: mpsc::Sender<Msg>,
    snap: watch::Receiver<Snapshot>,
}

impl RoomHandle {
    /// The room id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The join code.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Connects a device. The room decides whether the user may join. It knows
    /// no other room: connect through [`super::registry::Registry::connect`].
    pub(super) async fn connect(&self, req: ConnectRequest) -> Result<Connection, JoinError> {
        let (member, user) = (req.member_id.clone(), req.user_id.clone());
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Msg::Connect { req, reply })
            .await
            .map_err(|_| JoinError::Refused)?;
        let parts = rx.await.map_err(|_| JoinError::Refused)??;
        Ok(Connection {
            snapshot: parts.snapshot,
            events: parts.events,
            member,
            user,
            gen: parts.gen,
            tx: self.tx.clone(),
        })
    }

    /// Asks to join without access and waits for the host's answer. The room
    /// times the request out itself.
    pub async fn request_join(&self, user_id: &str, name: &str) -> JoinOutcome {
        let (reply, rx) = oneshot::channel();
        let msg = Msg::RequestJoin {
            user_id: user_id.to_string(),
            name: name.to_string(),
            reply,
        };
        if self.tx.send(msg).await.is_err() {
            return JoinOutcome::Denied;
        }
        rx.await.unwrap_or(JoinOutcome::Denied)
    }

    /// How the room appears in `user_id`'s list, if it does, and the number
    /// of times that what the lists say of the room changed.
    pub async fn list_entry(&self, user_id: &str, own_access: bool) -> Option<(ListEntry, u64)> {
        let (reply, rx) = oneshot::channel();
        let msg = Msg::List {
            user_id: user_id.to_string(),
            own_access,
            reply,
        };
        self.tx.send(msg).await.ok()?;
        rx.await.ok().flatten()
    }

    /// The members, one for each account, by join order. Empty when the room has stopped.
    pub async fn members(&self) -> Vec<MemberView> {
        let (reply, rx) = oneshot::channel();
        if self.tx.send(Msg::Members { reply }).await.is_err() {
            return Vec::new();
        }
        rx.await.unwrap_or_default()
    }

    /// Whether the user is a member. False when the room has stopped, and then
    /// the room is no longer in the store either.
    pub(super) async fn has_member(&self, user_id: &str) -> bool {
        self.members().await.iter().any(|m| m.user_id == user_id)
    }

    /// The room's current item and file, and whether `user_id` is a member
    /// holding a room pass. `None` when the room has stopped.
    pub async fn pass_info(&self, user_id: &str) -> Option<PassInfo> {
        let (reply, rx) = oneshot::channel();
        let msg = Msg::PassCheck {
            user_id: user_id.to_string(),
            reply,
        };
        self.tx.send(msg).await.ok()?;
        rx.await.ok().flatten()
    }

    /// Asks the room to check its members' access and the item's sharing
    /// again. It returns once the request is queued.
    pub async fn recheck(&self) {
        let _ = self.tx.send(Msg::Recheck).await;
    }

    /// The current state.
    pub async fn snapshot(&self) -> Snapshot {
        self.snapshot_now()
    }

    /// The current state, without waiting.
    pub fn snapshot_now(&self) -> Snapshot {
        self.snap.borrow().clone()
    }

    /// Feeds the room an event, such as an access change.
    pub async fn send_event(&self, ev: Event) {
        let _ = self.tx.send(Msg::Event(ev)).await;
    }

    /// Whether the room's actor has stopped.
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

/// One device's link to a room. Dropping it disconnects the device.
pub struct Connection {
    /// The room state, shared by all connections.
    pub snapshot: watch::Receiver<Snapshot>,
    /// What the room tells this device.
    pub events: mpsc::Receiver<ServerEvent>,
    member: MemberId,
    user: UserId,
    gen: u64,
    tx: mpsc::Sender<Msg>,
}

impl Connection {
    /// The device id.
    pub fn member_id(&self) -> &str {
        &self.member
    }

    /// The account.
    pub fn user_id(&self) -> &str {
        &self.user
    }

    /// Sends a playback command as this device.
    pub async fn send(&self, cmd: Command) {
        let event = Event::Command {
            member: self.member.clone(),
            command: cmd,
        };
        let _ = self.tx.send(Msg::Event(event)).await;
    }

    /// Reports a round-trip measurement.
    pub async fn rtt(&self, rtt: StdDuration) {
        let event = Event::Rtt {
            member: self.member.clone(),
            rtt: Duration::from_std(rtt),
        };
        let _ = self.tx.send(Msg::Event(event)).await;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let msg = Msg::Disconnect {
            member: self.member.clone(),
            gen: self.gen,
        };
        if let Err(mpsc::error::TrySendError::Full(msg)) = self.tx.try_send(msg) {
            let tx = self.tx.clone();
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move {
                    let _ = tx.send(msg).await;
                });
            }
        }
    }
}

struct ConnEntry {
    gen: u64,
    user_id: UserId,
    tx: mpsc::Sender<ServerEvent>,
}

/// What a saved room is compared by: a change in any part is worth a save.
type Fingerprint = (
    u64,
    SavedPhase,
    Vec<UserId>,
    Vec<UserId>,
    Vec<UserId>,
    Vec<UserId>,
    Vec<QueueEntry>,
);

/// What the suggestions were last made for: the item, the queue and the host.
/// A change in any asks `Deps::suggest` again.
type SuggestKey = (Option<String>, Vec<u64>, UserId);

fn fingerprint(saved: &SavedRoom) -> Fingerprint {
    (
        saved.rev,
        saved.phase,
        saved.members.iter().map(|m| m.user_id.clone()).collect(),
        saved.invited.clone(),
        saved.removed.clone(),
        saved.passes.clone(),
        saved.queue.clone(),
    )
}

enum Work {
    Event(Event),
    NeedNext,
}

struct Actor {
    room: Room,
    store: Arc<dyn RoomStore>,
    deps: Arc<dyn Deps>,
    clock: Clock,
    inbox: mpsc::Receiver<Msg>,
    snap_tx: watch::Sender<Snapshot>,
    conns: HashMap<MemberId, ConnEntry>,
    next_gen: u64,
    waiters: HashMap<UserId, Vec<oneshot::Sender<JoinOutcome>>>,
    saved: Fingerprint,
    suggest_key: SuggestKey,
    bus: Bus,
    /// What was last announced, and how many times.
    listing: Listing,
    listing_rev: u64,
    ended: bool,
    id: String,
    metrics: Arc<super::metrics::Metrics>,
    reported_devices: usize,
}

/// What an actor runs on.
pub(crate) struct Env {
    pub store: Arc<dyn RoomStore>,
    pub deps: Arc<dyn Deps>,
    pub clock: Clock,
    pub token: CancellationToken,
    pub bus: Bus,
    pub metrics: Arc<super::metrics::Metrics>,
}

/// Starts the actor for `room` on `tracker`. `ended` is the flag from
/// [`Room::restore`]. `on_stop` runs when the actor has stopped.
pub(crate) fn spawn(
    room: Room,
    ended: bool,
    env: Env,
    tracker: &TaskTracker,
    on_stop: impl FnOnce() + Send + 'static,
) -> RoomHandle {
    let Env {
        store,
        deps,
        clock,
        token,
        bus,
        metrics,
    } = env;
    let now = clock();
    let saved = room.save(now);
    let (tx, inbox) = mpsc::channel(INBOX);
    let (snap_tx, snap) = watch::channel(room.snapshot());
    let handle = RoomHandle {
        id: saved.id.clone(),
        code: saved.code.clone(),
        tx,
        snap,
    };
    let actor = Actor {
        saved: fingerprint(&saved),
        suggest_key: (None, Vec::new(), UserId::new()),
        id: saved.id,
        bus,
        listing: room.listing(),
        listing_rev: 0,
        room,
        store,
        deps,
        clock,
        inbox,
        snap_tx,
        conns: HashMap::new(),
        next_gen: 0,
        waiters: HashMap::new(),
        ended: false,
        metrics: Arc::clone(&metrics),
        reported_devices: 0,
    };
    metrics.room_started();
    let room_id = handle.id.clone();
    tracker.spawn(async move {
        actor.run(ended, token).await;
        metrics.room_stopped(&room_id);
        on_stop();
    });
    handle
}

impl Actor {
    async fn run(mut self, restored_ended: bool, token: CancellationToken) {
        if restored_ended {
            self.process(Work::NeedNext).await;
            self.announce();
        }
        let mut heartbeat = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut stuck = false;
        while !self.ended {
            let now = (self.clock)();
            let wait = self.room.next_wake().map(|t| {
                let ms = (t.0 - now.0).max(0) as u64;
                if stuck && ms == 0 {
                    STUCK_BACKOFF_MS
                } else {
                    ms
                }
            });
            tokio::select! {
                _ = token.cancelled() => {
                    self.save_now().await;
                    return;
                }
                msg = self.inbox.recv() => {
                    let Some(msg) = msg else {
                        self.save_now().await;
                        return;
                    };
                    stuck = false;
                    self.handle_msg(msg).await;
                }
                _ = async {
                    match wait {
                        Some(ms) => sleep(StdDuration::from_millis(ms)).await,
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    self.process(Work::Event(Event::Tick)).await;
                    let now = (self.clock)();
                    stuck = self.room.next_wake().is_some_and(|t| t <= now);
                }
                _ = heartbeat.tick() => {
                    if !self.conns.is_empty() {
                        let now = (self.clock)();
                        if let Err(e) = self.store.touch(&self.id, now).await {
                            tracing::warn!("Watch Party room {}: touch: {e}", self.id);
                        }
                    }
                }
            }
            self.announce();
            if self.reported_devices != self.conns.len() {
                self.reported_devices = self.conns.len();
                self.metrics.set_devices(&self.id, self.reported_devices);
            }
        }
        if let Err(e) = self.store.delete(&self.id).await {
            tracing::warn!("Watch Party room {}: delete: {e}", self.id);
        }
    }

    /// Announces the room when what a list of rooms says of it changed.
    fn announce(&mut self) {
        let listing = self.room.listing();
        if listing != self.listing {
            self.listing = listing;
            self.listing_rev += 1;
            self.bus.publish(vec![Change::watch_party(&self.id)]);
        }
    }

    /// Feeds the drift histogram from a `report` of a watching Normal member
    /// while the room is Playing.
    fn record_drift(&self, member: &str, position_ms: i64, at: Timestamp) {
        let Some(m) = self.room.member(member) else {
            return;
        };
        if !m.is_watching()
            || m.gate != Gate::Normal
            || self.room.snapshot().phase != Phase::Playing
        {
            return;
        }
        self.metrics
            .observe_drift(position_ms - self.room.position_at(at));
    }

    async fn handle_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Connect { req, reply } => {
                let result = self.connect(req).await;
                let _ = reply.send(result);
            }
            Msg::Event(Event::Command {
                member,
                command: Command::Report { position_ms, at },
            }) => {
                self.record_drift(&member, position_ms, at);
                self.process(Work::Event(Event::Command {
                    member,
                    command: Command::Report { position_ms, at },
                }))
                .await;
            }
            Msg::Event(Event::Command {
                member,
                command:
                    Command::SetItem {
                        item_id,
                        file_id,
                        position_ms,
                    },
            }) => {
                self.set_item(member, item_id, file_id, position_ms.unwrap_or(0))
                    .await;
            }
            Msg::Event(Event::Command {
                member,
                command: Command::QueueAdd { item_id, at },
            }) => self.queue_add(member, item_id, QueueIntent::Add(at)).await,
            Msg::Event(Event::Command {
                member,
                command: Command::QueueRequest { item_id },
            }) => self.queue_add(member, item_id, QueueIntent::Request).await,
            Msg::Event(event) => {
                if let Some((member, code)) = self.refuse_share(&event).await {
                    if let Some(c) = self.conns.get(&member) {
                        let _ = c.tx.try_send(ServerEvent::Error(code));
                    }
                    return;
                }
                self.process(Work::Event(event)).await;
            }
            Msg::Disconnect { member, gen } => {
                if self.conns.get(&member).is_some_and(|c| c.gen == gen) {
                    self.conns.remove(&member);
                    self.process(Work::Event(Event::Disconnect { member }))
                        .await;
                }
            }
            Msg::RequestJoin {
                user_id,
                name,
                reply,
            } => {
                let shareable = match self.room.snapshot().item_id {
                    Some(item) => self.deps.shareable(&item).await,
                    None => false,
                };
                if !shareable {
                    let _ = reply.send(JoinOutcome::Denied);
                    return;
                }
                self.waiters.entry(user_id.clone()).or_default().push(reply);
                self.process(Work::Event(Event::JoinRequest { user_id, name }))
                    .await;
            }
            Msg::List {
                user_id,
                own_access,
                reply,
            } => {
                let entry = self.room.list_entry(&user_id, own_access);
                let _ = reply.send(entry.map(|e| (e, self.listing_rev)));
            }
            Msg::Recheck => self.recheck().await,
            Msg::Members { reply } => {
                let _ = reply.send(self.room.member_views());
            }
            Msg::PassCheck { user_id, reply } => {
                let snap = self.room.snapshot();
                let member = self
                    .room
                    .member_views()
                    .iter()
                    .any(|m| m.user_id == user_id);
                let _ = reply.send(Some(PassInfo {
                    item_id: snap.item_id,
                    file_id: snap.file_id,
                    holds_pass: member && self.room.has_pass(&user_id),
                    removed: self.room.is_removed(&user_id),
                }));
            }
        }
    }

    /// Tells the room each member's current own access and whether the item
    /// may still be shared.
    async fn recheck(&mut self) {
        let Some(item) = self.room.snapshot().item_id else {
            return;
        };
        let users: BTreeSet<UserId> = self
            .room
            .member_views()
            .into_iter()
            .map(|m| m.user_id)
            .collect();
        let mut events = Vec::new();
        for user_id in users {
            let own_access = self.deps.own_access(&user_id, &item).await;
            events.push(Event::AccessChanged {
                user_id,
                own_access,
            });
        }
        if !self.deps.shareable(&item).await {
            events.push(Event::SharingDisabled);
        }
        for event in events {
            if self.ended {
                return;
            }
            self.process(Work::Event(event)).await;
        }
    }

    /// For a command that would share an item the library does not allow
    /// sharing, the sender and the error code.
    async fn refuse_share(&self, event: &Event) -> Option<(MemberId, &'static str)> {
        let Event::Command { member, command } = event else {
            return None;
        };
        let item = match command {
            Command::Share { .. } | Command::ShareDecision { allow: true, .. } => {
                self.room.snapshot().item_id?
            }
            Command::NextDecision {
                choice: NextChoice::Share,
            } => match self.room.pending_item_id() {
                Some(pending) => pending.to_string(),
                None => self.room.snapshot().up_next?.item_id,
            },
            _ => return None,
        };
        if self.deps.shareable(&item).await {
            None
        } else {
            Some((member.clone(), "not_shareable"))
        }
    }

    async fn connect(&mut self, req: ConnectRequest) -> Result<Parts, JoinError> {
        // A room with no title has nothing to watch: no access check.
        let own_access = match self.room.snapshot().item_id {
            Some(item_id) => self.deps.own_access(&req.user_id, &item_id).await,
            None => true,
        };
        match self
            .room
            .join_decision(&req.user_id, own_access, req.has_code)
        {
            super::room::JoinDecision::Allow => {}
            super::room::JoinDecision::Full => return Err(JoinError::Full),
            super::room::JoinDecision::NeedCode => return Err(JoinError::NeedCode),
            super::room::JoinDecision::NeedShare => return Err(JoinError::NeedShare),
            super::room::JoinDecision::Removed => return Err(JoinError::Removed),
            super::room::JoinDecision::Refuse => return Err(JoinError::Refused),
        }
        let (tx, events) = mpsc::channel(EVENT_QUEUE);
        self.next_gen += 1;
        let gen = self.next_gen;
        self.conns.insert(
            req.member_id.clone(),
            ConnEntry {
                gen,
                user_id: req.user_id.clone(),
                tx: tx.clone(),
            },
        );
        let before = self.room.member_views();
        let was_member = before.iter().any(|m| m.user_id == req.user_id);
        let join = Event::Join {
            member: req.member_id.clone(),
            user_id: req.user_id,
            name: req.name,
            caps: req.caps,
            own_access,
            via_code: req.has_code,
        };
        self.process(Work::Event(join)).await;
        if !was_member {
            if let Some((by, item)) = self.room.take_pending_item() {
                self.set_item(by, item.item_id, Some(item.file_id), item.start_ms)
                    .await;
            }
        }
        let views = self.room.member_views();
        if views == before {
            // No broadcast reached the new device; it still needs the list.
            let _ = tx.try_send(ServerEvent::Members(views));
        }
        Ok(Parts {
            gen,
            events,
            snapshot: self.snap_tx.subscribe(),
        })
    }

    /// Runs one piece of work and everything it causes, then saves.
    async fn process(&mut self, first: Work) {
        let mut queue = VecDeque::from([first]);
        loop {
            while let Some(work) = queue.pop_front() {
                let now = (self.clock)();
                let outs = match work {
                    Work::Event(event) => self.room.handle(now, event),
                    Work::NeedNext => {
                        for event in self.next_events().await {
                            queue.push_back(Work::Event(event));
                        }
                        continue;
                    }
                };
                self.route(outs, &mut queue).await;
                if self.ended {
                    self.waiters.clear();
                    return;
                }
            }
            match self.suggest_event().await {
                Some(event) => queue.push_back(Work::Event(event)),
                None => break,
            }
        }
        self.persist().await;
    }

    /// What follows the title that ended: the head of the queue (an entry with
    /// no file goes, and the next one is tried), else what `Deps::suggest`
    /// gives. A queued title the host cannot watch goes in the room.
    async fn next_events(&self) -> Vec<Event> {
        let snap = self.room.snapshot();
        let mut events = Vec::new();
        for entry in &snap.queue {
            match self.deps.item_file(&entry.item_id, None).await {
                None => events.push(Event::QueueDrop { id: entry.id }),
                Some(file) => {
                    let item = self.next_item_of(file, &snap).await;
                    events.push(Event::NextQueued {
                        entry: entry.id,
                        item,
                    });
                    return events;
                }
            }
        }
        let Some(current) = snap.item_id.clone() else {
            return events;
        };
        if let Some(found) = self
            .suggest_for(&snap.host, &current, &snap.queue, 1)
            .await
            .into_iter()
            .next()
        {
            let item = self.next_item_of(found.file, &snap).await;
            events.push(Event::NextCandidate(Some(item)));
        }
        events
    }

    /// The next item for `file`, with who cannot watch it.
    async fn next_item_of(&self, file: super::deps::ItemFile, snap: &Snapshot) -> NextItem {
        let mut no_access = Vec::new();
        for user in self.member_users() {
            if !self.deps.own_access(&user, &file.item_id).await {
                no_access.push(user);
            }
        }
        let deciding = snap.acting_host.as_ref().unwrap_or(&snap.host);
        let host_has_access = self.deps.own_access(deciding, &file.item_id).await;
        NextItem {
            item_id: file.item_id,
            file_id: file.file_id,
            duration_ms: file.duration_ms,
            no_access,
            host_has_access,
            start_ms: 0,
        }
    }

    /// What `Deps::suggest` gives for `current`, leaving out what the queue
    /// holds. The room's history shapes it.
    async fn suggest_for(
        &self,
        host: &str,
        current: &str,
        queue: &[QueueEntry],
        limit: usize,
    ) -> Vec<super::deps::Suggestion> {
        let exclude: Vec<String> = std::iter::once(current.to_string())
            .chain(queue.iter().map(|e| e.item_id.clone()))
            .collect();
        self.deps
            .suggest(&super::deps::SuggestAsk {
                current,
                host,
                exclude: &exclude,
                history: self.room.history(),
                limit,
            })
            .await
    }

    /// Asks for new suggestions when the item, the queue or the host changed
    /// since the last ones.
    async fn suggest_event(&mut self) -> Option<Event> {
        let snap = self.room.snapshot();
        let key: SuggestKey = (
            snap.item_id.clone(),
            snap.queue.iter().map(|e| e.id).collect(),
            snap.host.clone(),
        );
        if key == self.suggest_key {
            return None;
        }
        self.suggest_key = key;
        let current = snap.item_id?;
        let found = self
            .suggest_for(&snap.host, &current, &snap.queue, SUGGESTED_MAX)
            .await;
        Some(Event::Suggested {
            for_item: current,
            suggestions: found
                .into_iter()
                .map(|f| Suggested {
                    item_id: f.file.item_id,
                    reason: f.reason,
                })
                .collect(),
        })
    }

    /// Resolves a queue add or request and feeds the room the result. The room
    /// decides who may; the file must exist and the sender must have their own
    /// access to it, as for `set_item`.
    async fn queue_add(&mut self, member: MemberId, item_id: String, intent: QueueIntent) {
        let deny = |actor: &Self, code: &'static str| {
            if let Some(c) = actor.conns.get(&member) {
                let _ = c.tx.try_send(ServerEvent::Error(code));
            }
        };
        let Some(sender) = self.room.member(&member).map(|m| m.user_id.clone()) else {
            return;
        };
        if let Err(code) = self.room.queue_route(&member, intent) {
            return deny(self, code);
        }
        let Some(file) = self.deps.item_file(&item_id, None).await else {
            return deny(self, "no_file");
        };
        if !self.deps.own_access(&sender, &file.item_id).await {
            return deny(self, "not_allowed");
        }
        let item_id = file.item_id;
        let event = match intent {
            QueueIntent::Add(at) => Event::QueueAdd {
                member,
                item_id,
                at,
            },
            QueueIntent::Request => Event::QueueRequest { member, item_id },
        };
        self.process(Work::Event(event)).await;
    }

    fn member_users(&self) -> BTreeSet<UserId> {
        self.room
            .member_views()
            .into_iter()
            .map(|m| m.user_id)
            .collect()
    }

    /// Resolves a `set_item` request and feeds the room the result. The
    /// sender must be a host device; the file must exist; the sender must
    /// have their own access (a room pass does not count).
    async fn set_item(
        &mut self,
        member: MemberId,
        item_id: String,
        file_id: Option<String>,
        start_ms: i64,
    ) {
        let deny = |actor: &Self, code: &'static str| {
            if let Some(c) = actor.conns.get(&member) {
                let _ = c.tx.try_send(ServerEvent::Error(code));
            }
        };
        let Some(sender) = self.room.member(&member).map(|m| m.user_id.clone()) else {
            return;
        };
        if !self.room.is_host_like(&member) {
            return deny(self, "not_allowed");
        }
        let Some(file) = self.deps.item_file(&item_id, file_id.as_deref()).await else {
            return deny(self, "no_file");
        };
        let mut no_access = Vec::new();
        for user in self.member_users() {
            if !self.deps.own_access(&user, &file.item_id).await {
                no_access.push(user);
            }
        }
        let host_has_access = !no_access.contains(&sender);
        let item = NextItem {
            item_id: file.item_id,
            file_id: file.file_id,
            duration_ms: file.duration_ms,
            no_access,
            host_has_access,
            start_ms,
        };
        self.process(Work::Event(Event::SetItem { member, item }))
            .await;
    }

    /// Delivers the room's outputs. A device whose queue is full is dropped
    /// and the room is told it disconnected.
    async fn route(&mut self, outs: Vec<Out>, queue: &mut VecDeque<Work>) {
        let mut slow: Vec<MemberId> = Vec::new();
        for out in outs {
            match out {
                Out::State(snapshot) => {
                    self.snap_tx.send_replace(*snapshot);
                }
                Out::Members(views) => {
                    for (id, c) in &self.conns {
                        if c.tx.try_send(ServerEvent::Members(views.clone())).is_err() {
                            slow.push(id.clone());
                        }
                    }
                }
                Out::Resync { member } => {
                    self.send_to(&member, ServerEvent::Resync, &mut slow);
                }
                Out::Error { member, code } => {
                    self.send_to(&member, ServerEvent::Error(code), &mut slow);
                }
                Out::TakenOver { member } => {
                    self.send_to(&member, ServerEvent::TakenOver, &mut slow);
                }
                Out::JoinPrompt { user_ids } => {
                    self.send_to_hosts(ServerEvent::JoinPrompt(user_ids), &mut slow);
                }
                Out::SharePrompt {
                    kind,
                    users,
                    item_id,
                } => {
                    let shareable = self.deps.shareable(&item_id).await;
                    let ev = ServerEvent::SharePrompt {
                        kind,
                        users,
                        item_id,
                        shareable,
                    };
                    self.send_to_hosts(ev, &mut slow);
                }
                Out::Removed { user_id, reason } => {
                    let ids: Vec<MemberId> = self
                        .conns
                        .iter()
                        .filter(|(_, c)| c.user_id == user_id)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in ids {
                        if let Some(c) = self.conns.remove(&id) {
                            let _ = c.tx.try_send(ServerEvent::Removed(reason));
                        }
                    }
                }
                Out::Ended { reason } => {
                    for c in self.conns.values() {
                        let _ = c.tx.try_send(ServerEvent::Ended(reason));
                    }
                    self.conns.clear();
                    self.ended = true;
                }
                Out::NeedNext => queue.push_back(Work::NeedNext),
                Out::JoinApproved { user_id } => self.resolve(&user_id, JoinOutcome::Approved),
                Out::JoinDenied { user_id } => self.resolve(&user_id, JoinOutcome::Denied),
            }
        }
        slow.sort();
        slow.dedup();
        for member in slow {
            if self.conns.remove(&member).is_some() {
                queue.push_back(Work::Event(Event::Disconnect { member }));
            }
        }
    }

    fn send_to(&self, member: &str, event: ServerEvent, slow: &mut Vec<MemberId>) {
        if let Some(c) = self.conns.get(member) {
            if c.tx.try_send(event).is_err() {
                slow.push(member.to_string());
            }
        }
    }

    fn send_to_hosts(&self, event: ServerEvent, slow: &mut Vec<MemberId>) {
        for (id, c) in &self.conns {
            if self.room.is_host_like(id) && c.tx.try_send(event.clone()).is_err() {
                slow.push(id.clone());
            }
        }
    }

    fn resolve(&mut self, user_id: &str, outcome: JoinOutcome) {
        for waiter in self.waiters.remove(user_id).unwrap_or_default() {
            let _ = waiter.send(outcome);
        }
    }

    /// Saves the room if its rev, members, invites or passes changed.
    async fn persist(&mut self) {
        let saved = self.room.save((self.clock)());
        let fp = fingerprint(&saved);
        if fp == self.saved {
            return;
        }
        match self.store.save(&saved).await {
            Ok(()) => self.saved = fp,
            Err(e) => tracing::warn!("Watch Party room {}: save: {e}", self.id),
        }
    }

    /// Saves the room once, whatever changed, as the actor stops.
    async fn save_now(&mut self) {
        let saved = self.room.save((self.clock)());
        if let Err(e) = self.store.save(&saved).await {
            tracing::warn!("Watch Party room {}: save: {e}", self.id);
        }
    }
}
