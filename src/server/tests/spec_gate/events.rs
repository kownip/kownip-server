//! The event stream, over a real listener: the handshake answers and the
//! frames against `EventFrame`.

use super::watch_party::{dial, frame, serve};
use super::world::World;
use super::{get, Report};
use moss_platform::changes::Change;

pub(super) async fn run() -> Report {
    let w = World::build().await;
    let g = &w.g;
    let addr = serve(g).await;
    let stream = || get("/api/v1/events");
    dial(
        g,
        addr,
        stream().header("origin", "https://elsewhere.example"),
        403,
    )
    .await;
    let mut admin = dial(g, addr, stream(), 101).await.expect("a socket");
    let mut viewer = dial(g, addr, stream().viewer(), 101)
        .await
        .expect("a socket");
    for socket in [&mut admin, &mut viewer] {
        let reset = frame(socket, "reset").await;
        g.check_schema("the reset frame", "EventFrame", &reset);
    }
    let viewer_id = g.env.user_id("viewer").await;
    g.env
        .app
        .db
        .announce(vec![Change::job("j1"), Change::request("r1", &viewer_id)]);
    let job = frame(&mut admin, "change").await;
    g.check_schema("a change frame", "EventFrame", &job);
    let request = frame(&mut viewer, "change").await;
    g.check_schema("a change frame", "EventFrame", &request);
    assert_eq!(
        request["kind"], "request",
        "the viewer hears only their request"
    );
    g.env
        .app
        .db
        .announce(vec![Change::calendar(&viewer_id, "s1")]);
    let calendar = frame(&mut viewer, "change").await;
    g.check_schema("a change frame", "EventFrame", &calendar);
    assert_eq!(calendar["kind"], "calendar");
    g.env
        .app
        .db
        .announce(vec![Change::progress(&viewer_id, "e1")]);
    let progress = frame(&mut viewer, "change").await;
    g.check_schema("a change frame", "EventFrame", &progress);
    assert_eq!(progress["kind"], "progress");
    assert_eq!(progress["ids"], serde_json::json!(["e1"]));
    // The administrator hears the viewer's request, and then nothing of the
    // viewer's calendar or progress: the next change is the library's.
    let theirs = frame(&mut admin, "change").await;
    assert_eq!(theirs["kind"], "request");
    g.env.app.db.announce(vec![Change::library("films")]);
    let library = frame(&mut admin, "change").await;
    g.check_schema("a change frame", "EventFrame", &library);
    assert_eq!(library["kind"], "library");
    g.env
        .app
        .users
        .revoke_user_sessions(&viewer_id)
        .await
        .expect("revoke");
    let error = frame(&mut viewer, "error").await;
    g.check_schema("the error frame", "EventFrame", &error);
    w.g.report()
}
