//! The room socket (plan 3.10 and 4.1): `GET /api/v1/watch-party/rooms/{id}/ws`.
//!
//! Before the upgrade the request is checked (Origin, room, wrong codes).
//! After it, the first frame must be `hello`; then the connection forwards
//! room state and events to the device and the device's commands to the room.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::response::{IntoResponse, Response};
use futures_util::FutureExt as _;
use tokio::time::{interval_at, sleep_until, timeout, Instant, MissedTickBehavior};

use super::actor::{ConnectRequest, Connection, JoinError, JoinOutcome, RoomHandle, ServerEvent};
use super::http::Handler;
use super::registry::{normalize_code, Registry};
use super::wire::{ClientMsg, RoomOut, ServerMsg};
use moss_accounts::ws::{
    close, send_within, Session, GOING_AWAY, NORMAL, PING_EVERY, POLICY, PONG_TIMEOUT,
    SESSION_RECHECK, TOO_BIG, TRY_AGAIN, UNSUPPORTED,
};
use moss_platform::api::{self, Failure, Level};
use moss_platform::http::origin::origin_allowed;
use moss_platform::identity::{self, CurrentUser, User};
use moss_platform::timestamp::Timestamp;

/// How long a new socket has to send `hello`.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest message (plan 3.10).
pub const MAX_MESSAGE: usize = 4 * 1024;
/// Messages a connection may send per second.
pub const MESSAGES_PER_SECOND: f64 = 20.0;

/// A token bucket: [`MESSAGES_PER_SECOND`] with a burst of the same size.
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn new() -> Bucket {
        Bucket {
            tokens: MESSAGES_PER_SECOND,
            at: Instant::now(),
        }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        let gained = now.duration_since(self.at).as_secs_f64() * MESSAGES_PER_SECOND;
        self.tokens = (self.tokens + gained).min(MESSAGES_PER_SECOND);
        self.at = now;
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> bool {
    send_within(socket, Message::Text(msg.to_json().into())).await
}

/// Sends `error {code}` and closes.
async fn refuse(mut socket: WebSocket, code: &str, close_code: u16) {
    send(&mut socket, &ServerMsg::error(code)).await;
    close(socket, close_code).await;
}

fn join_error_code(e: JoinError) -> &'static str {
    match e {
        JoinError::Full => "full",
        JoinError::NeedCode => "need_code",
        JoinError::NeedShare => "need_share",
        JoinError::Removed => "removed",
        JoinError::UserInRoom => crate::codes::USER_IN_ROOM.as_str(),
        JoinError::Refused => "refused",
    }
}

impl Handler {
    /// Registers the socket route.
    pub fn socket_route(self: &std::sync::Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, std::sync::Arc::clone(self)).add(
            "GET|CONNECT /api/v1/watch-party/rooms/{id}/ws",
            Level::User,
            ws,
        );
    }
}

/// Opens the socket. The upgrade is read by hand, after the checks: as an
/// argument it would answer before them.
async fn ws(
    State(h): State<std::sync::Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    if !origin_allowed(request.headers()) {
        return Err(Failure::Api(api::error(
            crate::codes::FORBIDDEN_ORIGIN,
            "this origin may not open a Watch Party socket",
        )));
    }
    let session_id = identity::session_from(request.extensions())
        .map(str::to_string)
        .ok_or_else(identity::sign_in_required)?;
    let Some(room) = h.registry.by_id(&id).filter(|room| !room.is_closed()) else {
        // The room can end while a member has no connection. A browser does not tell the page the status of a refused
        // upgrade, so the page would try again for ever: the answer is the frame that a member with a connection got.
        let (mut parts, _body) = request.into_parts();
        return match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(upgrade) => Ok(upgrade.on_upgrade(|mut socket| async move {
                let ended = ServerEvent::Ended("gone");
                send(&mut socket, &ServerMsg::from_event(&ended)).await;
                close(socket, NORMAL).await;
            })),
            Err(_) => Err(Failure::Api(api::not_found(
                "watch_party_room",
                &id,
                "no such Watch Party room",
            ))),
        };
    };
    let query = api::Query::parse(request.uri().query().unwrap_or(""))?;
    let has_code = match query.get("code") {
        Some(code) if !code.is_empty() => {
            if normalize_code(code) == normalize_code(room.code()) {
                true
            } else {
                // A wrong code counts like one at the lookup, so the
                // socket is no way around the limit.
                if h.code_limited(&user.id) {
                    return Err(Handler::rate_limited());
                }
                h.code_missed(&user.id);
                false
            }
        }
        _ => false,
    };
    // Subscribe before the check, so a sign-out in between is not missed.
    let session = Session::watch(&h.users, session_id, user.id.clone());
    if !session.open().await {
        return Err(identity::sign_in_required());
    }
    let rooms = h.registry.clone();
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
        .on_upgrade(move |socket| async move {
            // The stream is a request in flight until the tunnel ends.
            let _tunnel = tunnel;
            let task = run(rooms, room, user, session, has_code, socket);
            if let Err(panic) = AssertUnwindSafe(task).catch_unwind().await {
                let message = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".to_string());
                tracing::error!(panic = %message, "Watch Party socket task panicked");
            }
        }))
}

/// The first text frame, within [`HELLO_TIMEOUT`]. `None` for anything else.
async fn read_hello(socket: &mut WebSocket, bucket: &mut Bucket) -> Option<ClientMsg> {
    let wait = async {
        loop {
            match socket.recv().await? {
                Ok(Message::Text(text)) => {
                    if !bucket.take() {
                        return None;
                    }
                    return ClientMsg::parse(text.as_str()).ok();
                }
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                _ => return None,
            }
        }
    };
    timeout(HELLO_TIMEOUT, wait).await.ok().flatten()
}

async fn run(
    rooms: Registry,
    room: RoomHandle,
    user: User,
    mut session: Session,
    has_code: bool,
    mut socket: WebSocket,
) {
    let mut bucket = Bucket::new();
    let Some(ClientMsg::Hello {
        device_id,
        caps,
        engine: _,
    }) = read_hello(&mut socket, &mut bucket).await
    else {
        return refuse(socket, "bad_hello", POLICY).await;
    };
    if device_id.is_empty() || device_id.len() > 64 || device_id.contains(':') {
        return refuse(socket, "bad_hello", POLICY).await;
    }
    let name = if user.display_name.is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    };
    let request = ConnectRequest {
        member_id: format!("{}:{device_id}", user.id),
        user_id: user.id.clone(),
        name: name.clone(),
        caps: ClientMsg::caps(caps),
        has_code,
    };
    let mut conn = match rooms.connect(&room, request.clone()).await {
        Ok(conn) => conn,
        Err(JoinError::NeedShare) if has_code => {
            if !send(
                &mut socket,
                &ServerMsg::Pending {
                    reason: "approval".to_string(),
                },
            )
            .await
            {
                return;
            }
            let join = room.request_join(&user.id, &name);
            tokio::pin!(join);
            let outcome = loop {
                tokio::select! {
                    outcome = &mut join => break outcome,
                    _ = session.ended() => {
                        return refuse(socket, "unauthenticated", POLICY).await;
                    }
                    frame = socket.recv() => match frame {
                        None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
                        Some(Ok(Message::Text(_))) if !bucket.take() => {
                            return refuse(socket, "rate_limited", POLICY).await;
                        }
                        Some(Ok(_)) => {}
                    },
                }
            };
            if outcome == JoinOutcome::Denied {
                return refuse(socket, "need_share", POLICY).await;
            }
            match rooms.connect(&room, request).await {
                Ok(conn) => conn,
                Err(e) => return refuse(socket, join_error_code(e), POLICY).await,
            }
        }
        Err(e) => return refuse(socket, join_error_code(e), POLICY).await,
    };
    let code = serve(&mut socket, &mut conn, &mut bucket, &mut session).await;
    // Dropping the connection tells the room the device is gone.
    drop(conn);
    close(socket, code).await;
}

/// Runs a joined connection until it ends; returns the close code.
async fn serve(
    socket: &mut WebSocket,
    conn: &mut Connection,
    bucket: &mut Bucket,
    session: &mut Session,
) -> u16 {
    let welcome = ServerMsg::Welcome {
        member_id: conn.member_id().to_string(),
        user_id: conn.user_id().to_string(),
        server_now: Timestamp::now().0,
        room: RoomOut::from(&*conn.snapshot.borrow_and_update()),
    };
    if !send(socket, &welcome).await {
        return NORMAL;
    }
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut ping_sent: Option<Instant> = None;
    let mut last_alive = Instant::now();
    let mut recheck = interval_at(Instant::now() + SESSION_RECHECK, SESSION_RECHECK);
    recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = sleep_until(last_alive + PONG_TIMEOUT) => return GOING_AWAY,
            _ = session.ended() => {
                send(socket, &ServerMsg::error("unauthenticated")).await;
                return POLICY;
            }
            _ = recheck.tick() => {
                if !session.open().await {
                    send(socket, &ServerMsg::error("unauthenticated")).await;
                    return POLICY;
                }
            }
            _ = ping.tick() => {
                if !send_within(socket, Message::Ping(Vec::new().into())).await {
                    return NORMAL;
                }
                ping_sent.get_or_insert_with(Instant::now);
            }
            changed = conn.snapshot.changed() => {
                if changed.is_err() {
                    // The room stopped. Its last events are still queued.
                    while let Ok(event) = conn.events.try_recv() {
                        send(socket, &ServerMsg::from_event(&event)).await;
                    }
                    return NORMAL;
                }
                // The room let go of this device before this change. Its last
                // events say why, and what the room does without it (a title
                // that the person has no access to) is not for it.
                if conn.events.is_closed() {
                    continue;
                }
                let room = RoomOut::from(&*conn.snapshot.borrow_and_update());
                if !send(socket, &ServerMsg::State { room }).await {
                    return NORMAL;
                }
            }
            event = conn.events.recv() => {
                let Some(event) = event else { return TRY_AGAIN };
                if !send(socket, &ServerMsg::from_event(&event)).await {
                    return NORMAL;
                }
                if matches!(event, ServerEvent::Removed(_) | ServerEvent::Ended(_)) {
                    return NORMAL;
                }
            }
            frame = socket.recv() => {
                let received = Timestamp::now();
                let message = match frame {
                    None | Some(Ok(Message::Close(_))) => return NORMAL,
                    Some(Err(e)) => {
                        let text = e.to_string().to_ascii_lowercase();
                        return if text.contains("limit") || text.contains("capacity") {
                            TOO_BIG
                        } else {
                            NORMAL
                        };
                    }
                    Some(Ok(message)) => message,
                };
                last_alive = Instant::now();
                match message {
                    Message::Text(text) => {
                        if !bucket.take() {
                            send(socket, &ServerMsg::error("rate_limited")).await;
                            return POLICY;
                        }
                        if !handle_text(socket, conn, text.as_str(), received).await {
                            return NORMAL;
                        }
                    }
                    Message::Pong(_) => {
                        if let Some(sent) = ping_sent.take() {
                            conn.rtt(sent.elapsed()).await;
                        }
                    }
                    Message::Ping(_) => {}
                    Message::Binary(_) => return UNSUPPORTED,
                    Message::Close(_) => return NORMAL,
                }
            }
        }
    }
}

/// Handles one text frame; false when the socket is gone.
async fn handle_text(
    socket: &mut WebSocket,
    conn: &Connection,
    text: &str,
    received: Timestamp,
) -> bool {
    let msg = match ClientMsg::parse(text) {
        Ok(msg) => msg,
        Err(_) => return send(socket, &ServerMsg::error("bad_message")).await,
    };
    match msg {
        ClientMsg::Ping { c0 } => {
            let pong = ServerMsg::Pong {
                c0,
                s1: received.0,
                s2: Timestamp::now().0,
            };
            // s2 is taken as late as possible, so render after it.
            send(socket, &pong).await
        }
        ClientMsg::Hello { .. } => send(socket, &ServerMsg::error("bad_message")).await,
        other => {
            if let Some(command) = other.into_command() {
                conn.send(command).await;
            }
            true
        }
    }
}
