//! Watch Party: the REST routes, and the socket over a real listener.

use std::net::SocketAddr;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::{Error, Message};

use super::world::World;
use super::{get, post, put, Answer, Gate, Report, Req, UNKNOWN};

pub(super) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) async fn serve(g: &Gate) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let router = g
        .env
        .router()
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, router).await });
    addr
}

/// Opens the socket of `req` and checks the answer to the handshake.
pub(super) async fn dial(g: &Gate, addr: SocketAddr, req: Req, status: u16) -> Option<Socket> {
    let mut request = format!("ws://{addr}{}", req.path())
        .into_client_request()
        .expect("request");
    request
        .headers_mut()
        .extend(g.request(&req).headers().clone());
    let (socket, response) = match tokio_tungstenite::connect_async(request).await {
        Ok((socket, response)) => (Some(socket), response),
        Err(Error::Http(response)) => (None, *response),
        Err(error) => panic!("{}: {error}", req.path()),
    };
    let bytes = response.body().clone().unwrap_or_default();
    let answer = Answer {
        status: response.status().as_u16(),
        headers: response.headers().clone(),
        json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        bytes,
    };
    g.record(&req, &answer, status);
    socket
}

/// The next frame of type `t`.
pub(super) async fn frame(socket: &mut Socket, t: &str) -> Value {
    loop {
        let next = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        let message = next.unwrap_or_else(|_| panic!("no {t} frame in 5 s"));
        let Some(Ok(Message::Text(text))) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(text.as_str()).expect("a JSON frame");
        if frame["t"] == t {
            return frame;
        }
    }
}

async fn join(g: &Gate, addr: SocketAddr, req: Req, device: &str) -> Socket {
    let mut socket = dial(g, addr, req, 101).await.expect("a socket");
    let hello =
        json!({"t": "hello", "device_id": device, "caps": {"rate": true}, "engine": "gate"});
    socket
        .send(Message::Text(hello.to_string().into()))
        .await
        .expect("hello");
    let welcome = frame(&mut socket, "welcome").await;
    g.check_schema("the welcome frame", "WatchPartyRoom", &welcome["room"]);
    socket
}

pub(super) async fn run() -> Report {
    let w = World::build().await;
    let g = &w.g;
    let everyone = json!({"user_ids": [g.env.user_id("viewer").await]});
    g.send(
        put("/api/v1/admin/libraries/{id}/access")
            .p("id", &w.films)
            .json(everyone),
        200,
    )
    .await;
    g.send(get("/api/v1/watch-party/rooms/current"), 404).await;
    let create = post("/api/v1/watch-party/rooms");
    g.send(create.clone().json(json!({"item_id": UNKNOWN})), 404)
        .await;
    g.send(create.clone().json(json!({"item": 1})), 400).await;
    g.send(
        create
            .clone()
            .json(json!({"item_id": w.batman, "name": " "})),
        422,
    )
    .await;
    let room = json!({"item_id": w.batman, "file_id": w.batman_file, "position_ms": 5, "name": "Film night"});
    let room = g.send(create.clone().json(room), 201).await;
    g.send(create.json(json!({})), 409).await;
    let id = room.s("id");

    let addr = serve(g).await;
    let socket = |id: &str| get("/api/v1/watch-party/rooms/{id}/ws").p("id", id);
    let mut gone = dial(g, addr, socket(UNKNOWN), 101).await.expect("a socket");
    assert_eq!(frame(&mut gone, "ended").await["reason"], "gone");
    g.send(socket(UNKNOWN), 404).await;
    dial(
        g,
        addr,
        socket(&id).header("origin", "https://elsewhere.example"),
        403,
    )
    .await;
    let mut host = join(g, addr, socket(&id), "host").await;
    let guest = socket(&id).q(&format!("code={}", room.s("code"))).viewer();
    let mut guest = join(g, addr, guest, "guest").await;
    let members = frame(&mut host, "members").await;
    for member in members["members"].as_array().expect("members") {
        g.check_schema("the members frame", "WatchPartyMember", member);
    }
    let mut stream = dial(g, addr, get("/api/v1/events").viewer(), 101)
        .await
        .expect("a socket");
    frame(&mut stream, "reset").await;
    let name = json!({"t": "set_settings", "name": "Late film night"});
    host.send(Message::Text(name.to_string().into()))
        .await
        .expect("settings");
    let state = frame(&mut host, "state").await;
    g.check_schema("the state frame", "WatchPartyRoom", &state["room"]);
    let change = frame(&mut stream, "change").await;
    g.check_schema("a change frame", "EventFrame", &change);
    assert_eq!(change["kind"], "watch_party");
    assert_eq!(change["ids"], json!([id]));

    let users = &g.env.app.users;
    let friend = users.create("frank", "Frank", "long enough 1", false);
    friend.await.expect("user");
    g.send(get("/api/v1/watch-party/rooms"), 200).await;
    g.send(get("/api/v1/watch-party/rooms").viewer(), 200).await;
    g.send(get("/api/v1/watch-party/rooms/current"), 200).await;
    g.send(
        get("/api/v1/watch-party/rooms/{id}/invitable").p("id", &id),
        200,
    )
    .await;
    g.send(get("/api/v1/admin/watch-party/rooms"), 200).await;
    let preview = get("/api/v1/watch-party/rooms/by-code/{code}");
    g.send(preview.clone().p("code", room.s("code")), 200).await;
    let kick = json!({"t": "kick", "user_id": g.env.user_id("viewer").await});
    host.send(Message::Text(kick.to_string().into()))
        .await
        .expect("kick");
    frame(&mut guest, "removed").await;
    g.send(preview.clone().p("code", room.s("code")).viewer(), 403)
        .await;
    for _ in 0..5 {
        g.send(preview.clone().p("code", "wrong-code").viewer(), 404)
            .await;
    }
    g.send(preview.p("code", "wrong-code").viewer(), 429).await;
    dial(g, addr, socket(&id).q("code=wrong-code").viewer(), 429).await;

    // What a member sees of playback in the room.
    g.send(
        get("/api/v1/items/{id}/segments")
            .p("id", &w.batman)
            .q(&format!("watch_party={id}")),
        200,
    )
    .await;
    w.g.report()
}
