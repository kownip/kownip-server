//! The Watch Party room socket over a real listener and a real WebSocket client.

use std::net::SocketAddr;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use http::HeaderValue;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use moss_platform::http::origin::origin_allowed;

use super::app_tests::{new_env, Env};
use super::app_tests_watch_party::movie;

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;
/// What a socket runs over.
pub(super) trait Io: AsyncRead + AsyncWrite + Unpin {}
impl<S: AsyncRead + AsyncWrite + Unpin> Io for S {}

type DialError = tokio_tungstenite::tungstenite::Error;

/// Serves the env's router on a free local port.
async fn serve(env: &Env) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let router = env
        .router()
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    addr
}

async fn dial_with(
    addr: SocketAddr,
    room: &str,
    token: &str,
    origin: Option<&str>,
    code: Option<&str>,
) -> Result<Ws, DialError> {
    let query = code.map(|c| format!("?code={c}")).unwrap_or_default();
    let mut request = format!("ws://{addr}/api/v1/watch-party/rooms/{room}/ws{query}")
        .into_client_request()
        .expect("request");
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {token}")).expect("header"),
    );
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert("origin", HeaderValue::from_str(origin).expect("header"));
    }
    tokio_tungstenite::connect_async(request)
        .await
        .map(|(ws, _)| ws)
}

async fn dial(addr: SocketAddr, room: &str, token: &str) -> Ws {
    dial_with(addr, room, token, None, None)
        .await
        .expect("dial")
}

pub(super) async fn send<S: Io>(ws: &mut WebSocketStream<S>, frame: Value) {
    ws.send(Message::Text(frame.to_string().into()))
        .await
        .expect("send");
}

/// The next frame: JSON for a text frame, `Null` for a close or the end.
pub(super) async fn recv<S: Io>(ws: &mut WebSocketStream<S>) -> Value {
    loop {
        let next = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for a frame");
        match next {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(text.as_str()).unwrap(),
            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return Value::Null,
            Some(Ok(_)) => {}
        }
    }
}

/// The next frame of type `t`, skipping others.
async fn recv_t(ws: &mut Ws, t: &str) -> Value {
    for _ in 0..50 {
        let frame = recv(ws).await;
        if frame["t"] == t {
            return frame;
        }
        assert_ne!(frame, Value::Null, "closed while waiting for {t}");
    }
    panic!("no {t} frame");
}

/// Reads until the socket closes; returns the close code, if one came.
async fn closed_with(ws: &mut Ws) -> Option<CloseCode> {
    loop {
        let next = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for the close");
        match next {
            Some(Ok(Message::Close(frame))) => return frame.map(|f| f.code),
            None | Some(Err(_)) => return None,
            Some(Ok(_)) => {}
        }
    }
}

/// Waits until the registry has dropped the room, a moment after its last frame.
async fn dropped(env: &Env, room: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while env.app.watch_party.by_id(room).is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the room is dropped");
}

pub(super) async fn hello<S: Io>(ws: &mut WebSocketStream<S>, device: &str) {
    send(
        ws,
        json!({"t":"hello","device_id":device,"caps":{"rate":true},"engine":"test"}),
    )
    .await;
}

struct Fx {
    _env: Env,
    addr: SocketAddr,
    host_token: String,
    room: String,
    code: String,
    guest_token: String,
    /// A user without library access.
    outsider_token: String,
    outsider_id: String,
}

/// A room of the admin over "Heat"; "guest" has library access, "outsider"
/// has none.
async fn fixture() -> Fx {
    let mut env = new_env().await;
    let lib = env.create_library("Films", moss_catalog::KIND_MOVIES).await;
    let heat = movie(&env, &lib, "Heat").await;
    let guest_token = env.sign_in("guest", false).await;
    let guest_id = env.user_id("guest").await;
    let outsider_token = env.sign_in("outsider", false).await;
    let outsider_id = env.user_id("outsider").await;
    env.app
        .access
        .set_library_access(&lib, std::slice::from_ref(&guest_id))
        .await
        .expect("grant");
    let (status, made, _) = env
        .call(
            http::Method::POST,
            "/api/v1/watch-party/rooms",
            Some(json!({"item_id": heat})),
        )
        .await;
    assert_eq!(status, 201, "{made}");
    let addr = serve(&env).await;
    Fx {
        host_token: env.token.clone(),
        room: made["id"].as_str().unwrap().to_string(),
        code: made["code"].as_str().unwrap().to_string(),
        addr,
        _env: env,
        guest_token,

        outsider_token,
        outsider_id,
    }
}

impl Fx {
    async fn host(&self) -> (Ws, Value) {
        let mut ws = dial(self.addr, &self.room, &self.host_token).await;
        hello(&mut ws, "host-dev").await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome", "{welcome}");
        (ws, welcome)
    }
}

#[tokio::test]
async fn the_origin_must_be_the_servers_own() {
    let fx = fixture().await;
    let own = format!("http://{}", fx.addr);
    for bad in [
        "http://evil.example",
        "http://127.0.0.1:1",
        "null",
        "https://127.0.0.1",
    ] {
        let err = dial_with(fx.addr, &fx.room, &fx.host_token, Some(bad), None)
            .await
            .err()
            .unwrap_or_else(|| panic!("{bad} was accepted"));
        match err {
            DialError::Http(response) => {
                assert_eq!(response.status(), 403, "{bad}");
                let body = String::from_utf8(response.body().clone().unwrap_or_default()).unwrap();
                assert!(body.contains("forbidden_origin"), "{body}");
            }
            other => panic!("{bad}: {other}"),
        }
    }
    // The server's own origin and a client without Origin (not a browser).
    let mut ws = dial_with(fx.addr, &fx.room, &fx.host_token, Some(&own), None)
        .await
        .expect("own origin");
    hello(&mut ws, "d").await;
    assert_eq!(recv(&mut ws).await["t"], "welcome");
    let mut ws = dial_with(fx.addr, &fx.room, &fx.guest_token, None, None)
        .await
        .expect("no origin");
    hello(&mut ws, "d").await;
    assert_eq!(recv(&mut ws).await["t"], "welcome");

    // The sign-in gate still applies, also for an unknown room.
    match dial_with(fx.addr, "nope", "bad-token", None, None).await {
        Err(DialError::Http(response)) => assert_eq!(response.status(), 401),
        other => panic!("{other:?}"),
    }
    match dial_with(fx.addr, &fx.room, "bad-token", None, None).await {
        Err(DialError::Http(response)) => assert_eq!(response.status(), 401),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_member_who_comes_back_to_a_room_that_ended_hears_that_it_ended() {
    let fx = fixture().await;
    let (mut host, _) = fx.host().await;
    let mut guest = dial(fx.addr, &fx.room, &fx.guest_token).await;
    hello(&mut guest, "d").await;
    recv_t(&mut guest, "welcome").await;
    drop(guest); // the guest loses the connection, and the host ends the room
    send(&mut host, json!({"t":"end"})).await;
    recv_t(&mut host, "ended").await;
    closed_with(&mut host).await;

    dropped(&fx._env, &fx.room).await;
    let mut guest = dial(fx.addr, &fx.room, &fx.guest_token).await;
    assert_eq!(recv(&mut guest).await, json!({"t":"ended","reason":"gone"}));
    assert_eq!(closed_with(&mut guest).await, Some(CloseCode::Normal));
}

/// A member who has no access to the next title leaves the room without a word
/// of it. The room's state has a channel of its own, so each round is one
/// chance for the state to come before `removed`.
#[tokio::test]
async fn a_removed_member_does_not_hear_of_the_title_the_room_goes_on_with() {
    let mut env = new_env().await;
    let lib = env.create_library("Films", moss_catalog::KIND_MOVIES).await;
    let heat = movie(&env, &lib, "Heat").await;
    let outsider = env.sign_in("outsider", false).await;
    let host_token = env.token.clone();
    let addr = serve(&env).await;
    for round in 0..12 {
        let (status, made, _) = env
            .call(
                http::Method::POST,
                "/api/v1/watch-party/rooms",
                Some(json!({})),
            )
            .await;
        assert_eq!(status, 201, "{made}");
        let room = made["id"].as_str().unwrap();
        let mut host = dial(addr, room, &host_token).await;
        hello(&mut host, "host-dev").await;
        recv_t(&mut host, "welcome").await;
        let mut guest = dial_with(addr, room, &outsider, None, made["code"].as_str())
            .await
            .expect("dial");
        hello(&mut guest, "tv").await;
        recv_t(&mut guest, "welcome").await;

        send(&mut host, json!({"t":"set_item","item_id":heat})).await;
        recv_t(&mut host, "share_prompt").await;
        send(&mut host, json!({"t":"next_decision","choice":"without"})).await;
        loop {
            let frame = recv(&mut guest).await;
            assert!(!frame.to_string().contains(&heat), "round {round}: {frame}");
            if frame["t"] == "removed" {
                assert_eq!(frame["reason"], "no_access");
                break;
            }
            assert_ne!(frame, Value::Null, "closed with no reason");
        }
        assert_eq!(closed_with(&mut guest).await, Some(CloseCode::Normal));
        send(&mut host, json!({"t":"end"})).await;
        recv_t(&mut host, "ended").await;
        dropped(&env, room).await;
    }
}

#[test]
fn origin_rule_compares_host_and_port() {
    let headers = |pairs: &[(&str, &str)]| {
        let mut map = http::HeaderMap::new();
        for (k, v) in pairs {
            map.insert(
                http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        map
    };
    for good in [
        &[("host", "moss.lan:8080")][..],
        &[
            ("host", "moss.lan:8080"),
            ("origin", "http://moss.lan:8080"),
        ],
        &[("host", "Moss.lan"), ("origin", "https://moss.lan")],
        &[("host", "moss.lan"), ("origin", "http://MOSS.lan")],
        &[("host", "moss.lan:443"), ("origin", "https://moss.lan")],
        &[("host", "moss.lan"), ("origin", "https://moss.lan:443")],
        &[("host", "moss.lan:80"), ("origin", "https://moss.lan")],
    ] {
        assert!(origin_allowed(&headers(good)), "{good:?}");
    }
    for bad in [
        &[("host", "moss.lan"), ("origin", "http://moss.lan:81")][..],
        &[("host", "moss.lan"), ("origin", "http://other.lan")],
        &[("host", "moss.lan:8080"), ("origin", "http://moss.lan")],
        &[("host", "moss.lan"), ("origin", "null")],
        &[("host", "moss.lan"), ("origin", "ftp://moss.lan")],
        &[("origin", "http://moss.lan")],
    ] {
        assert!(!origin_allowed(&headers(bad)), "{bad:?}");
    }
}

#[tokio::test]
async fn a_declined_request_is_need_share() {
    let fx = fixture().await;
    let (mut host, _) = fx.host().await;
    let mut ws = dial_with(fx.addr, &fx.room, &fx.outsider_token, None, Some(&fx.code))
        .await
        .expect("dial");
    hello(&mut ws, "tv").await;
    assert_eq!(recv(&mut ws).await["t"], "pending");
    recv_t(&mut host, "share_prompt").await;
    send(
        &mut host,
        json!({"t":"share_decision","user_id":fx.outsider_id,"allow":false}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["code"], "need_share");
    assert_eq!(recv(&mut ws).await, Value::Null);
}

/// The value of a sample line in the `/metrics` text, if present.
fn sample(env: &Env, name: &str) -> Option<f64> {
    env.app
        .metrics
        .render()
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.parse().ok())
}

async fn eventually(env: &Env, name: &str, want: f64) {
    for _ in 0..200 {
        if sample(env, name) == Some(want) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "{name} never reached {want}: {:?}\n{}",
        sample(env, name),
        env.app.metrics.render()
    );
}

#[tokio::test]
async fn reports_while_playing_feed_the_drift_histogram() {
    let fx = fixture().await;
    let (mut host, welcome) = fx.host().await;
    let now = welcome["server_now"].as_i64().unwrap();
    // Only a watching device's reports count.
    send(&mut host, json!({"t":"here"})).await;

    // Paused: a report is not drift.
    send(&mut host, json!({"t":"report","position_ms":900,"at":now})).await;
    send(&mut host, json!({"t":"ping","c0":1})).await;
    recv_t(&mut host, "pong").await;
    assert_eq!(
        sample(&fx._env, "kownip_watch_party_drift_ms_count"),
        Some(0.0),
        "{}",
        fx._env.app.metrics.render()
    );

    let rev = welcome["room"]["rev"].as_u64().unwrap();
    send(&mut host, json!({"t":"play","seen_rev":rev})).await;
    let mut playing = None;
    for _ in 0..40 {
        let state = recv_t(&mut host, "state").await;
        if state["room"]["phase"] == "waiting" {
            let r = state["room"]["rev"].as_u64().unwrap();
            send(&mut host, json!({"t":"ready","rev":r,"position_ms":0})).await;
        }
        if state["room"]["phase"] == "playing" {
            playing = Some(state);
            break;
        }
    }
    let playing = playing.expect("the room never played");
    let at = playing["room"]["anchor"].as_i64().unwrap_or(now) + 1000;
    let expected = playing["room"]["position_ms"].as_i64().unwrap_or(0);
    // The host is still Joining, so a report is not drift yet.
    send(
        &mut host,
        json!({"t":"report","position_ms":expected,"at":at}),
    )
    .await;
    send(
        &mut host,
        json!({"t":"in_sync","position_ms":expected + 1000,"at":at}),
    )
    .await;
    // Two reports: 40 ms and 3000 ms off.
    send(
        &mut host,
        json!({"t":"report","position_ms":expected + 1040,"at":at}),
    )
    .await;
    send(
        &mut host,
        json!({"t":"report","position_ms":expected + 4000,"at":at}),
    )
    .await;
    eventually(&fx._env, "kownip_watch_party_drift_ms_count", 2.0).await;
    let text = fx._env.app.metrics.render();
    assert!(
        text.contains("kownip_watch_party_drift_ms_bucket{le=\"50\"} 1"),
        "{text}"
    );
    assert!(
        text.contains("kownip_watch_party_drift_ms_bucket{le=\"5000\"} 2"),
        "{text}"
    );
}

#[tokio::test]
async fn end_closes_the_room_for_every_member_and_a_guest_cannot_send_it() {
    let fx = fixture().await;
    let (mut host, _) = fx.host().await;
    let mut guest = dial(fx.addr, &fx.room, &fx.guest_token).await;
    hello(&mut guest, "phone").await;
    recv_t(&mut guest, "welcome").await;
    send(&mut guest, json!({"t":"end"})).await;
    assert_eq!(recv_t(&mut guest, "error").await["code"], "not_allowed");
    send(&mut host, json!({"t":"end"})).await;
    assert_eq!(recv_t(&mut guest, "ended").await["reason"], "host_ended");
    assert_eq!(recv(&mut guest).await, Value::Null, "then it closes");
}

/// The guest joins on "phone" with the fixture's token, and the host sees it.
async fn guest_on(fx: &Fx, token: &str, device: &str) -> Ws {
    let mut ws = dial(fx.addr, &fx.room, token).await;
    hello(&mut ws, device).await;
    recv_t(&mut ws, "welcome").await;
    ws
}

/// The error and the 1008 close a socket gets when its session ends.
async fn assert_unauthenticated(ws: &mut Ws) {
    let frame = recv_t(ws, "error").await;
    assert_eq!(frame["code"], "unauthenticated", "{frame}");
    assert_eq!(closed_with(ws).await, Some(CloseCode::Policy));
}

#[tokio::test]
async fn the_recheck_closes_a_socket_whose_session_ended_without_a_notice() {
    let fx = fixture().await;
    let users = &fx._env.app.users;
    let (session, _) = users
        .lookup_session(&fx.guest_token)
        .await
        .expect("session");
    let mut guest = guest_on(&fx, &fx.guest_token, "phone").await;
    // Revoke in the store, past the service, so nothing is announced.
    users
        .store()
        .revoke_session(&session.id, moss_platform::timestamp::Timestamp::now())
        .await
        .expect("revoke");
    // Move the clock to the recheck in steps shorter than the pong timeout,
    // with an answer from the server between them: it shows that the socket
    // is open and counts as a sign of life. The clock runs normally while
    // anything is sent, because a paused one jumps ahead while data is on
    // its way and closes the socket for silence instead.
    let steps = 4;
    let step = moss_accounts::ws::SESSION_RECHECK / steps;
    assert!(step < moss_accounts::ws::PONG_TIMEOUT);
    for n in 0..steps {
        send(&mut guest, json!({"t":"ping","c0":n})).await;
        assert_eq!(recv_t(&mut guest, "pong").await["c0"], n);
        tokio::time::pause();
        tokio::time::advance(step).await;
        tokio::time::resume();
    }
    assert_unauthenticated(&mut guest).await;
}
