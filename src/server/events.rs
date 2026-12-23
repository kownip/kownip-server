//! The event stream: `GET /api/v1/events`, a WebSocket that says which rows
//! changed, so a client refetches what it shows instead of polling.
//!
//! Frames go one way, server to client, as JSON text with the Watch Party
//! envelope `{"t": "<type>", ...}`:
//!
//! - `reset {reason}`: refetch everything you show. The first frame of every
//!   socket (`reason: "connected"`, so a client that reconnects catches up),
//!   and again when this socket fell more than [`moss_platform::changes::BACKLOG`] commits
//!   behind and lost changes (`reason: "overflow"`).
//! - `change {kind, ids}`: rows of `kind` changed (made, updated or deleted).
//!   Ids only; the client refetches. Changes that arrive while a frame is
//!   written are merged into the next frames, one per kind.
//! - `error {code: "unauthenticated"}`, then a close with 1008: the sign-in
//!   session ended (sign-out, revoked, password change, user disabled or
//!   demoted, expired).
//!
//! What a user hears is decided here, per change ([`moss_platform::changes::Audience`]):
//! an administrator hears every change, anyone else only the changes of rows
//! they own (their own requests) and of the libraries they may see. The admin
//! flag is read once, at the upgrade; a demotion ends the session, and so the
//! socket. The visible libraries are read again after they may have changed.
//!
//! A Watch Party room has no fixed audience: who may know of it follows from
//! its settings, its members and each user's access. So the bus names a room
//! to the server only, and each stream compares the list of rooms its user had
//! with the list they have now ([`RoomLists`]). A `watch_party` change names
//! the rooms that differ. A room that the user's list hides, before and after,
//! makes no difference and is never told of.
//!
//! The client sends nothing but Pong and Close; any data frame closes the
//! socket with 1003.

use std::collections::{BTreeMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request, State};
use axum::response::{IntoResponse, Response};
use futures_util::FutureExt as _;
use serde::Serialize;
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};
use tokio::time::{interval_at, sleep_until, Instant, MissedTickBehavior};

use moss_accounts::users;
use moss_accounts::ws::{
    close, send_within, Session, GOING_AWAY, NORMAL, PING_EVERY, POLICY, PONG_TIMEOUT,
    SESSION_RECHECK, TOO_BIG, UNSUPPORTED,
};
use moss_platform::api::{self, Failure, Level};
use moss_platform::changes::{Audience, Batch, Bus, Change, Kind};
use moss_platform::http::origin::origin_allowed;
use moss_platform::identity::{self, CurrentUser, LibraryFilter, User};

/// The largest frame a client may send (it sends none but control frames).
const MAX_MESSAGE: usize = 1024;

/// A frame of the stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Frame {
    /// Refetch everything.
    Reset {
        /// `connected` or `overflow`.
        reason: &'static str,
    },
    /// Rows of one kind changed.
    Change {
        /// What changed.
        kind: Kind,
        /// Their ids, each once.
        ids: Vec<String>,
    },
    /// The socket is about to close.
    Error {
        /// `unauthenticated`.
        code: &'static str,
    },
}

impl Frame {
    fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a frame is JSON")
    }
}

/// What the next read of a [`Feed`] gives.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Frames to send, one per kind.
    Frames(Vec<Frame>),
    /// Changes were lost: send `reset`.
    Overflow,
    /// The bus is gone (the server stops).
    Closed,
}

/// Which Watch Party rooms a user's list shows.
#[async_trait::async_trait]
pub trait RoomLists: Send + Sync {
    /// The rooms in `user_id`'s list, each with a number that changes when
    /// what the list says of the room changes.
    async fn listed(&self, user_id: &str) -> BTreeMap<String, u64>;
}

#[async_trait::async_trait]
impl RoomLists for moss_playback::watch_party::registry::Registry {
    async fn listed(&self, user_id: &str) -> BTreeMap<String, u64> {
        self.listed_revs(user_id).await
    }
}

/// One recipient's view of the bus: the changes they may hear, merged.
pub struct Feed {
    rx: broadcast::Receiver<Batch>,
    user: User,
    access: Option<Arc<dyn identity::Access>>,
    /// Batches taken from the bus and not handed on yet.
    waiting: Vec<Batch>,
    /// Which libraries the user may see; `None` until it is needed, and after
    /// it may have changed.
    sees: Option<LibraryFilter>,
    /// What the user could see before an in-flight `Kind::Access` change, so
    /// revocation notifies them of the library whose access was just removed.
    access_prev: Option<LibraryFilter>,
    /// Number of `Kind::Access` batches in `waiting`; >1 means an HTTP read
    /// between two rapid changes may have cached a transiently granted
    /// library, and the read answers [`Next::Overflow`].
    access_batches: usize,
    rooms: Option<Arc<dyn RoomLists>>,
    /// The rooms in the user's list when they were last told of a change.
    listed: BTreeMap<String, u64>,
}

impl Feed {
    /// Hears what `user` may hear of `bus`, from now on.
    pub fn new(
        bus: &Bus,
        user: User,
        access: Option<Arc<dyn identity::Access>>,
        rooms: Option<Arc<dyn RoomLists>>,
    ) -> Feed {
        Feed {
            rx: bus.subscribe(),
            user,
            access,
            waiting: Vec::new(),
            sees: None,
            access_prev: None,
            access_batches: 0,
            rooms,
            listed: BTreeMap::new(),
        }
    }

    /// Reads the list of rooms that later changes are compared with. Call it
    /// before each `reset`: the client reads its list after that, so no change
    /// falls between the two.
    pub async fn warm_rooms(&mut self) {
        if let Some(rooms) = &self.rooms {
            self.listed = rooms.listed(&self.user.id).await;
        }
    }

    /// Snapshots the initial library filter so a subsequent revocation knows
    /// which libraries were previously visible.
    pub async fn warm_access(&mut self) -> bool {
        if self.sees.is_some() {
            return true;
        }
        match identity::visible(Some(&self.user), self.access.as_deref()).await {
            Ok(sees) => {
                self.sees = Some(sees);
                true
            }
            Err(error) => {
                tracing::warn!(%error, "event stream: cannot read initial visible libraries");
                false
            }
        }
    }

    /// Waits for changes this recipient may hear and returns them with
    /// every other batch already waiting, merged per kind. A call that is
    /// dropped before it returns loses nothing: the next one goes on.
    pub async fn next(&mut self) -> Next {
        loop {
            if self.waiting.is_empty() {
                match self.rx.recv().await {
                    Ok(batch) => self.take(batch),
                    Err(RecvError::Lagged(_)) => return self.overflow(),
                    Err(RecvError::Closed) => return Next::Closed,
                }
            }
            loop {
                match self.rx.try_recv() {
                    Ok(batch) => self.take(batch),
                    Err(TryRecvError::Lagged(_)) => return self.overflow(),
                    Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                }
            }
            // Two or more changes of this user's access wait in one read: a
            // request between them may have cached a library that was
            // granted and taken away again, and neither the filter before
            // nor the one after names it. The client is told to read
            // everything again. Passing every library's changes through
            // instead would name rows of libraries the user may not see.
            if self.access_batches > 1 {
                return self.overflow();
            }
            if self.sees.is_none()
                && (self.access_prev.is_some()
                    || self.waiting.iter().any(|b| b.iter().any(names_library)))
            {
                let access = self.access.as_deref();
                match identity::visible(Some(&self.user), access).await {
                    Ok(sees) => self.sees = Some(sees),
                    Err(error) => {
                        tracing::warn!(%error, "event stream: cannot read the visible libraries");
                        return self.overflow();
                    }
                }
            }
            let listed = match &self.rooms {
                Some(rooms) if self.waiting.iter().any(|b| self.moves_rooms(b)) => {
                    Some(rooms.listed(&self.user.id).await)
                }
                _ => None,
            };
            let prev = self.access_prev.take();
            self.access_batches = 0;
            let mut merged = Merged::default();
            for change in self.waiting.drain(..).flat_map(|b| b.to_vec()) {
                let sees = |id: &str| {
                    self.sees.as_ref().is_some_and(|sees| sees(id))
                        || prev.as_ref().is_some_and(|was| was(id))
                };
                if change
                    .audience
                    .reaches(&self.user.id, self.user.is_admin, sees)
                {
                    merged.add(change);
                }
            }
            if let Some(now) = listed {
                for id in differing(&self.listed, &now) {
                    merged.add(Change::watch_party(id));
                }
                self.listed = now;
            }
            if !merged.kinds.is_empty() {
                return Next::Frames(merged.frames());
            }
        }
    }

    /// Which libraries this user may see may have changed.
    fn moves_access(&self, change: &Change) -> bool {
        change.kind == Kind::Access && (change.id.is_empty() || change.id == self.user.id)
    }

    /// This user's list of rooms may have changed.
    fn moves_rooms(&self, batch: &Batch) -> bool {
        batch
            .iter()
            .any(|c| c.kind == Kind::WatchParty || self.moves_access(c))
    }

    fn take(&mut self, batch: Batch) {
        if batch.iter().any(|c| self.moves_access(c)) {
            self.access_batches += 1;
            if self.access_prev.is_none() {
                self.access_prev = self.sees.take();
            } else {
                self.sees = None;
            }
        }
        self.waiting.push(batch);
    }

    /// Changes were lost: what waits is covered by the `reset`, and a change
    /// of access may be among the lost ones.
    fn overflow(&mut self) -> Next {
        self.waiting.clear();
        self.sees = None;
        self.access_prev = None;
        self.access_batches = 0;
        Next::Overflow
    }
}

fn names_library(change: &Change) -> bool {
    matches!(change.audience, Audience::Library(_))
}

/// The rooms that one list has and the other has not, or that say something
/// else.
fn differing(was: &BTreeMap<String, u64>, now: &BTreeMap<String, u64>) -> Vec<String> {
    let mut ids: Vec<String> = was
        .iter()
        .filter(|(id, rev)| now.get(*id) != Some(rev))
        .map(|(id, _)| id.clone())
        .collect();
    ids.extend(now.keys().filter(|id| !was.contains_key(*id)).cloned());
    ids
}

/// Ids per kind, each once, in the order first seen.
#[derive(Default)]
struct Merged {
    kinds: BTreeMap<Kind, (Vec<String>, HashSet<String>)>,
}

impl Merged {
    fn add(&mut self, change: Change) {
        let (ids, seen) = self.kinds.entry(change.kind).or_default();
        if seen.insert(change.id.clone()) {
            ids.push(change.id);
        }
    }

    fn frames(self) -> Vec<Frame> {
        self.kinds
            .into_iter()
            .map(|(kind, (ids, _))| Frame::Change { kind, ids })
            .collect()
    }
}

/// Serves the stream.
#[derive(Clone)]
pub struct Handler {
    bus: Bus,
    users: Arc<users::Service>,
    access: Option<Arc<dyn identity::Access>>,
    rooms: Option<Arc<dyn RoomLists>>,
}

impl Handler {
    /// The stream of `bus`, for sessions of `users`, who see the libraries
    /// `access` allows and the Watch Party rooms `rooms` lists for them.
    pub fn new(
        bus: Bus,
        users: Arc<users::Service>,
        access: Option<Arc<dyn identity::Access>>,
        rooms: Option<Arc<dyn RoomLists>>,
    ) -> Handler {
        Handler {
            bus,
            users,
            access,
            rooms,
        }
    }

    /// Registers the route.
    pub fn routes(self, mux: &mut api::Mux) {
        api::routes(mux, self).add("GET|CONNECT /api/v1/events", Level::User, open);
    }
}

/// Checks the request, then upgrades. The upgrade is read by hand, after the
/// checks: as an argument it would answer before them.
async fn open(
    State(h): State<Handler>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    if !origin_allowed(request.headers()) {
        return Err(Failure::Api(api::error(
            moss_playback::codes::FORBIDDEN_ORIGIN,
            "this origin may not open the event stream",
        )));
    }
    let session_id = identity::session_from(request.extensions())
        .map(str::to_string)
        .ok_or_else(identity::sign_in_required)?;
    // Subscribe to the session's end and to the bus before the check, so
    // neither a sign-out nor a change in between is missed.
    let session = Session::watch(&h.users, session_id, user.id.clone());
    let feed = Feed::new(&h.bus, user, h.access.clone(), h.rooms.clone());
    if !session.open().await {
        return Err(identity::sign_in_required());
    }
    let tunnel = request
        .extensions()
        .get::<moss_platform::http::idle::Tunnel>()
        .cloned();
    let (mut parts, _body) = request.into_parts();
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(upgrade) => upgrade,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    Ok(upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |mut socket| async move {
            // The stream is a request in flight until the tunnel ends.
            let _tunnel = tunnel;
            let task = async move {
                let code = serve(&mut socket, feed, session).await;
                close(socket, code).await;
            };
            if let Err(panic) = AssertUnwindSafe(task).catch_unwind().await {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".to_string());
                tracing::error!(panic = %message, "event stream task panicked");
            }
        }))
}

async fn send(socket: &mut WebSocket, frame: &Frame) -> bool {
    send_within(socket, Message::Text(frame.to_json().into())).await
}

/// Runs the socket until it ends; returns the close code.
async fn serve(socket: &mut WebSocket, mut feed: Feed, mut session: Session) -> u16 {
    feed.warm_rooms().await;
    if !send(
        socket,
        &Frame::Reset {
            reason: "connected",
        },
    )
    .await
    {
        return NORMAL;
    }
    let _ = feed.warm_access().await;
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_alive = Instant::now();
    let mut recheck = interval_at(Instant::now() + SESSION_RECHECK, SESSION_RECHECK);
    recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let unauthenticated = Frame::Error {
        code: "unauthenticated",
    };
    loop {
        tokio::select! {
            _ = sleep_until(last_alive + PONG_TIMEOUT) => return GOING_AWAY,
            _ = session.ended() => {
                send(socket, &unauthenticated).await;
                return POLICY;
            }
            _ = recheck.tick() => {
                if !session.open().await {
                    send(socket, &unauthenticated).await;
                    return POLICY;
                }
            }
            _ = ping.tick() => {
                if !send_within(socket, Message::Ping(Vec::new().into())).await {
                    return NORMAL;
                }
            }
            next = feed.next() => match next {
                Next::Frames(frames) => {
                    for frame in &frames {
                        if !send(socket, frame).await {
                            return NORMAL;
                        }
                    }
                }
                Next::Overflow => {
                    feed.warm_rooms().await;
                    if !send(socket, &Frame::Reset { reason: "overflow" }).await {
                        return NORMAL;
                    }
                }
                Next::Closed => return GOING_AWAY,
            },
            frame = socket.recv() => match frame {
                None | Some(Ok(Message::Close(_))) => return NORMAL,
                Some(Err(e)) => {
                    let text = e.to_string().to_ascii_lowercase();
                    return if text.contains("limit") || text.contains("capacity") {
                        TOO_BIG
                    } else {
                        NORMAL
                    };
                }
                Some(Ok(Message::Pong(_) | Message::Ping(_))) => last_alive = Instant::now(),
                Some(Ok(Message::Text(_) | Message::Binary(_))) => return UNSUPPORTED,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moss_accounts::{access, users};
    use moss_platform::db::dbtest;

    #[tokio::test]
    async fn feed_notifies_both_granted_and_revoked_users_on_access_change() {
        let db = dbtest::open_test_db().await;
        let users = Arc::new(users::Service::new(users::Store::new(db.db().clone())));
        let access = Arc::new(access::Service::new(
            access::Store::new(db.db().clone()),
            Arc::clone(&users),
        ));
        let family = users
            .create("family", "Family", "correct horse", false)
            .await
            .expect("family");
        let outsider = users
            .create("outsider", "Outsider", "correct horse", false)
            .await
            .expect("outsider");
        db.db()
            .query("INSERT INTO libraries (id, name, kind, storage_type, root_path, created_at) VALUES ('films', 'Films', 'movies', 'local', '/films', 1)")
            .execute(db.db())
            .await
            .expect("lib");

        let mut family_feed = Feed::new(
            db.db().changes(),
            User {
                id: family.id.clone(),
                username: family.username.clone(),
                display_name: family.display_name.clone(),
                is_admin: false,
            },
            Some(Arc::clone(&access) as Arc<dyn identity::Access>),
            None,
        );
        let mut outsider_feed = Feed::new(
            db.db().changes(),
            User {
                id: outsider.id.clone(),
                username: outsider.username.clone(),
                display_name: outsider.display_name.clone(),
                is_admin: false,
            },
            Some(Arc::clone(&access) as Arc<dyn identity::Access>),
            None,
        );
        assert!(family_feed.warm_access().await);
        assert!(outsider_feed.warm_access().await);

        // Grant `films` to `family` -> `family` hears `library: ["films"]`.
        access
            .set_user_libraries(&family.id, &["films".to_string()])
            .await
            .expect("grant");
        assert_eq!(
            family_feed.next().await,
            Next::Frames(vec![Frame::Change {
                kind: Kind::Library,
                ids: vec!["films".to_string()],
            }])
        );

        // Revoke `films` from `family` -> `family` STILL hears `library: ["films"]`
        // so the UI drops cached entries immediately; `outsider` hears nothing.
        access
            .set_user_libraries(&family.id, &[])
            .await
            .expect("revoke");
        assert_eq!(
            family_feed.next().await,
            Next::Frames(vec![Frame::Change {
                kind: Kind::Library,
                ids: vec!["films".to_string()],
            }])
        );

        // Subsequent library edits on `films` do not reach `family` or `outsider`.
        let mut tx = db.db().begin().await.expect("tx");
        tx.announce(Change::library("films"));
        tx.commit().await.expect("commit");
        tx = db.db().begin().await.expect("tx2");
        tx.announce(Change::preference(&family.id, "theme"));
        tx.commit().await.expect("commit2");
        assert_eq!(
            family_feed.next().await,
            Next::Frames(vec![Frame::Change {
                kind: Kind::Preference,
                ids: vec!["theme".to_string()],
            }])
        );
        // `outsider` never saw `films`, so none of those library events reach them.
        tx = db.db().begin().await.expect("tx3");
        tx.announce(Change::preference(&outsider.id, "theme"));
        tx.commit().await.expect("commit3");
        assert_eq!(
            outsider_feed.next().await,
            Next::Frames(vec![Frame::Change {
                kind: Kind::Preference,
                ids: vec!["theme".to_string()],
            }])
        );
    }

    /// Two changes of a user's access that wait in one read answer with a
    /// reset, not with every library's changes: a library the user may not
    /// see is never named.
    #[tokio::test]
    async fn two_waiting_access_changes_reset_the_stream() {
        let db = dbtest::open_test_db().await;
        let users = Arc::new(users::Service::new(users::Store::new(db.db().clone())));
        let access = Arc::new(access::Service::new(
            access::Store::new(db.db().clone()),
            Arc::clone(&users),
        ));
        let family = users
            .create("family", "Family", "correct horse", false)
            .await
            .expect("family");
        for id in ["films", "secret"] {
            db.db()
                .query("INSERT INTO libraries (id, name, kind, storage_type, root_path, created_at) VALUES (?, ?, 'movies', 'local', ?, 1)")
                .bind(id)
                .bind(id)
                .bind(format!("/{id}"))
                .execute(db.db())
                .await
                .expect("lib");
        }
        let mut feed = Feed::new(
            db.db().changes(),
            User {
                id: family.id.clone(),
                username: family.username.clone(),
                display_name: family.display_name.clone(),
                is_admin: false,
            },
            Some(Arc::clone(&access) as Arc<dyn identity::Access>),
            None,
        );
        assert!(feed.warm_access().await);
        access
            .set_user_libraries(&family.id, &["films".to_string()])
            .await
            .expect("grant");
        let mut tx = db.db().begin().await.expect("tx");
        tx.announce(Change::library("secret"));
        tx.commit().await.expect("commit");
        access
            .set_user_libraries(&family.id, &[])
            .await
            .expect("revoke");
        assert_eq!(feed.next().await, Next::Overflow);
    }

    /// The rooms each user's list shows, set by the test.
    #[derive(Default)]
    struct Lists(std::sync::Mutex<BTreeMap<String, BTreeMap<String, u64>>>);

    impl Lists {
        fn set(&self, user: &str, rooms: &[(&str, u64)]) {
            let rooms = rooms.iter().map(|(id, rev)| (id.to_string(), *rev));
            let mut all = self.0.lock().expect("lock");
            all.insert(user.to_string(), rooms.collect());
        }
    }

    #[async_trait::async_trait]
    impl RoomLists for Lists {
        async fn listed(&self, user_id: &str) -> BTreeMap<String, u64> {
            let all = self.0.lock().expect("lock");
            all.get(user_id).cloned().unwrap_or_default()
        }
    }

    /// A room is told of to the users whose list it changes, whether it came,
    /// changed or went, and to nobody else, an administrator included.
    #[tokio::test]
    async fn a_room_reaches_only_the_users_whose_list_it_changes() {
        let bus = Bus::new();
        let lists = Arc::new(Lists::default());
        let feed = |id: &str, is_admin| {
            let user = User {
                id: id.to_string(),
                username: id.to_string(),
                display_name: id.to_string(),
                is_admin,
            };
            Feed::new(
                &bus,
                user,
                None,
                Some(Arc::clone(&lists) as Arc<dyn RoomLists>),
            )
        };
        let told = |ids: &[&str]| {
            Next::Frames(vec![Frame::Change {
                kind: Kind::WatchParty,
                ids: ids.iter().map(|id| id.to_string()).collect(),
            }])
        };
        let mut guest = feed("guest", false);
        let mut admin = feed("admin", true);
        guest.warm_rooms().await;
        admin.warm_rooms().await;

        for (rooms, about) in [
            (&[("r1", 0)][..], "opened"),
            (&[("r1", 1)][..], "changed"),
            (&[][..], "went"),
        ] {
            lists.set("guest", rooms);
            bus.publish(vec![Change::watch_party("r1")]);
            assert_eq!(guest.next().await, told(&["r1"]), "{about}");
        }
        // A change of access opens a room to the user with no change of the room.
        lists.set("guest", &[("r2", 5)]);
        bus.publish(vec![Change::access_for("guest")]);
        assert_eq!(guest.next().await, told(&["r2"]));

        // The administrator's list never had one of them.
        bus.publish(vec![Change::job("j1")]);
        let job = Next::Frames(vec![Frame::Change {
            kind: Kind::Job,
            ids: vec!["j1".to_string()],
        }]);
        assert_eq!(admin.next().await, job);
    }
}
