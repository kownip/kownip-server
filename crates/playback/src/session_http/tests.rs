//! The stop and report endpoints over a real database and registry.

use std::sync::Arc;

use http::HeaderMap;

use super::*;
use crate::history::logic::Row;
use crate::progress::testenv::request_as;
use crate::sessions::{self, Liveness};
use moss_platform::db::dbtest;
use moss_platform::timestamp::{Duration, SECOND};

const T0: i64 = 1_800_000_000_000;

struct Env {
    _db: dbtest::TestDb,
    registry: Arc<Registry>,
    history: HistoryStore,
    reports: ReportStore,
    router: axum::routing::Router,
}

impl Env {
    async fn new() -> Env {
        let db = dbtest::open_test_db().await;
        let registry = Arc::new(Registry::new(
            Duration(30 * SECOND.0),
            Duration(300 * SECOND.0),
        ));
        registry.follow();
        let history = HistoryStore::new(db.db().clone());
        let reports = ReportStore::new(db.db().clone());
        let handler = Arc::new(
            Handler::new(Arc::clone(&registry), history.clone(), reports.clone())
                .with_clock(Arc::new(|| Timestamp(T0 + 1_000))),
        );
        let mut mux = api::Mux::new();
        handler.routes(&mut mux);
        Env {
            _db: db,
            registry,
            history,
            reports,
            router: mux.router(),
        }
    }

    /// A session of `user` in the registry, with its history row.
    async fn session(&self, user: &str) -> String {
        let mut session = sessions::Session::default();
        session.user.id = user.to_string();
        session.expires_at = Timestamp(T0 + 3_600_000);
        let id = self.registry.start(session, Timestamp(T0));
        self.history
            .save(&Row {
                session_id: id.clone(),
                user_id: user.to_string(),
                owner_kind: "movie".to_string(),
                mode: "remux".to_string(),
                owner_id: "m1".to_string(),
                started_at: Timestamp(T0),
                last_seen_at: Timestamp(T0),
                ..Row::default()
            })
            .await
            .expect("row");
        id
    }

    async fn call(&self, method: &str, path: &str, body: &str, user: &str) -> (u16, String) {
        let (status, body) =
            request_as(&self.router, method, path, body, &HeaderMap::new(), user).await;
        (status, String::from_utf8_lossy(&body).to_string())
    }
}

fn states(env: &Env, now: i64) -> Vec<(Liveness, bool)> {
    env.registry
        .states(Timestamp(now))
        .into_iter()
        .map(|s| (s.liveness, s.stopped))
        .collect()
}

#[tokio::test]
async fn the_player_stops_its_own_session() {
    let env = Env::new().await;
    let id = env.session("u1").await;
    assert_eq!(states(&env, T0 + 1_000), vec![(Liveness::Live, false)]);
    let (status, _) = env
        .call(
            "DELETE",
            &format!("/api/v1/playback/sessions/{id}"),
            "",
            "u1",
        )
        .await;
    assert_eq!(status, 204);
    // Stopped at once: not listed, and the history reads it as expired.
    assert_eq!(env.registry.counts(Timestamp(T0 + 1_000)), (0, 0));
    assert_eq!(states(&env, T0 + 1_000), vec![(Liveness::Expired, true)]);
    // Stopping again is fine.
    let (status, _) = env
        .call(
            "DELETE",
            &format!("/api/v1/playback/sessions/{id}"),
            "",
            "u1",
        )
        .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn another_users_or_an_unknown_session_is_not_found() {
    let env = Env::new().await;
    let id = env.session("u1").await;
    for path in [
        format!("/api/v1/playback/sessions/{id}"),
        "/api/v1/playback/sessions/nope".to_string(),
    ] {
        let (status, body) = env.call("DELETE", &path, "", "u2").await;
        assert_eq!((status, body.contains("not_found")), (404, true), "{path}");
    }
    assert_eq!(states(&env, T0 + 1_000), vec![(Liveness::Live, false)]);
    let (status, _) = env
        .call(
            "POST",
            &format!("/api/v1/playback/sessions/{id}/report"),
            r#"{"first_frame":true}"#,
            "u2",
        )
        .await;
    assert_eq!(status, 404);
    assert_eq!(env.reports.get(&id).await.expect("get"), None);
}

#[tokio::test]
async fn a_finished_session_can_still_be_stopped_and_reported_by_its_user() {
    let env = Env::new().await;
    let id = env.session("u1").await;
    // The registry no longer holds it; the history row says whose it was.
    let other = Arc::new(Registry::new(
        Duration(30 * SECOND.0),
        Duration(300 * SECOND.0),
    ));
    let handler = Arc::new(Handler::new(
        other,
        env.history.clone(),
        env.reports.clone(),
    ));
    let mut mux = api::Mux::new();
    handler.routes(&mut mux);
    let router = mux.router();
    let (status, _) = request_as(
        &router,
        "DELETE",
        &format!("/api/v1/playback/sessions/{id}"),
        "",
        &HeaderMap::new(),
        "u1",
    )
    .await;
    assert_eq!(status, 204);
    let (status, _) = request_as(
        &router,
        "POST",
        &format!("/api/v1/playback/sessions/{id}/report"),
        r#"{"first_frame":false}"#,
        &HeaderMap::new(),
        "u2",
    )
    .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_report_is_stored_and_the_newest_replaces_it() {
    let env = Env::new().await;
    let id = env.session("u1").await;
    let path = format!("/api/v1/playback/sessions/{id}/report");
    let (status, body) = env
        .call(
            "POST",
            &path,
            r#"{"first_frame":true,"first_frame_ms":850,"stall_count":2,"stall_ms":1500,
                "played_ms":60000,"error":{"code":"MEDIA_ERR_DECODE","message":"bad frame"}}"#,
            "u1",
        )
        .await;
    assert_eq!((status, body.as_str()), (204, ""));
    let report = env.reports.get(&id).await.expect("get").expect("report");
    assert_eq!(report.user_id, "u1");
    assert_eq!(report.reported_at, Timestamp(T0 + 1_000));
    assert!(report.first_frame);
    assert_eq!(report.first_frame_ms, Some(850));
    assert_eq!((report.stall_count, report.stall_ms), (2, 1500));
    assert_eq!(report.played_ms, 60_000);
    assert_eq!(report.error_code, "MEDIA_ERR_DECODE");
    assert_eq!(report.error_message, "bad frame");
    // A later report replaces it; a player that never showed a frame says so.
    let (status, _) = env
        .call("POST", &path, r#"{"first_frame":false}"#, "u1")
        .await;
    assert_eq!(status, 204);
    let report = env.reports.get(&id).await.expect("get").expect("report");
    assert!(!report.first_frame);
    assert_eq!(report.first_frame_ms, None);
    assert_eq!(report.error_code, "");
}

#[tokio::test]
async fn a_report_is_checked() {
    let env = Env::new().await;
    let id = env.session("u1").await;
    let path = format!("/api/v1/playback/sessions/{id}/report");
    let long_code = "c".repeat(MAX_ERROR_CODE + 1);
    let long_message = "m".repeat(MAX_ERROR_MESSAGE + 1);
    let bodies = [
        ("no first_frame", "{}".to_string(), "invalid_player_report"),
        (
            "negative time",
            r#"{"first_frame":true,"first_frame_ms":-1}"#.to_string(),
            "invalid_player_report",
        ),
        (
            "time for no frame",
            r#"{"first_frame":false,"first_frame_ms":10}"#.to_string(),
            "invalid_player_report",
        ),
        (
            "huge stall time",
            format!(r#"{{"first_frame":true,"stall_ms":{}}}"#, MAX_MS + 1),
            "invalid_player_report",
        ),
        (
            "too many stalls",
            format!(r#"{{"first_frame":true,"stall_count":{}}}"#, MAX_STALLS + 1),
            "invalid_player_report",
        ),
        (
            "negative played time",
            r#"{"first_frame":true,"played_ms":-5}"#.to_string(),
            "invalid_player_report",
        ),
        (
            "long code",
            format!(r#"{{"first_frame":true,"error":{{"code":"{long_code}"}}}}"#),
            "invalid_player_report",
        ),
        (
            "long message",
            format!(r#"{{"first_frame":true,"error":{{"message":"{long_message}"}}}}"#),
            "invalid_player_report",
        ),
        (
            "unknown field",
            r#"{"first_frame":true,"bogus":1}"#.to_string(),
            "invalid_json",
        ),
    ];
    for (name, body, code) in bodies {
        let (status, answer) = env.call("POST", &path, &body, "u1").await;
        assert_eq!(status, 400, "{name}");
        assert!(answer.contains(code), "{name}: {answer}");
    }
    assert_eq!(env.reports.get(&id).await.expect("get"), None);
    // The limits themselves are fine.
    let ok = format!(
        r#"{{"first_frame":true,"first_frame_ms":{MAX_MS},"stall_count":{MAX_STALLS},"stall_ms":{MAX_MS},"played_ms":{MAX_MS},"error":{{"code":"{}","message":"{}"}}}}"#,
        "c".repeat(MAX_ERROR_CODE),
        "m".repeat(MAX_ERROR_MESSAGE)
    );
    let (status, _) = env.call("POST", &path, &ok, "u1").await;
    assert_eq!(status, 204);
}

/// A report of a playback error says that nobody watches: the session's
/// conversion no longer counts. A report of a good playback changes nothing, and
/// a player that tries again counts again.
#[tokio::test]
async fn a_reported_error_ends_the_watching() {
    use crate::sessions::Watching;
    let env = Env::new().await;
    let id = env.session("u1").await;
    let path = format!("/api/v1/playback/sessions/{id}/report");
    let now = Timestamp(T0 + 1_000);
    let watched = |at: i64| Watching::Until(Timestamp(at + 300_000));

    let (status, _) = env
        .call("POST", &path, r#"{"first_frame":true}"#, "u1")
        .await;
    assert_eq!(status, 204);
    assert_eq!(env.registry.watching(&id, now), watched(T0));

    let error = r#"{"first_frame":false,"error":{"message":"the picture did not load"}}"#;
    let (status, _) = env.call("POST", &path, error, "u1").await;
    assert_eq!(status, 204);
    assert_eq!(env.registry.watching(&id, now), Watching::Quiet);

    assert!(env.registry.touch(&id, now));
    assert_eq!(env.registry.watching(&id, now), watched(T0 + 1_000));
}
