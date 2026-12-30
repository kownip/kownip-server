//! The `/video/` mount over the real engine (moss_vodengine::adapter): it needs
//! the server and playback, so it lives here rather than in the engine crate.

use moss_vodengine::{adapter, Context, File, Id, Result, Source, ERR_NOT_FOUND};

/// A source with no media that records the ids vod asks for.
#[derive(Default)]
struct Asked(std::sync::Mutex<Vec<String>>);

impl Source for Asked {
    fn open(&self, _ctx: &Context, id: &Id) -> Result<Box<dyn File>> {
        self.0.lock().unwrap().push(format!("{id:?}"));
        Err((*ERR_NOT_FOUND).clone())
    }
}

/// The `/video/` mount over the real engine: a signed link makes vod open its
/// own file only, however the path steps away from it. Nothing before the
/// mount cleans a path.
#[tokio::test]
async fn a_signed_link_opens_only_its_own_file() {
    use moss_platform::timestamp::{Timestamp, HOUR};
    use std::sync::Arc;
    use tower::ServiceExt as _;

    let asked = Arc::new(Asked::default());
    let engine = adapter::engine_over_source(Arc::clone(&asked) as Arc<dyn Source>);
    let engine = Arc::new(adapter::VodAdapter::new(engine.expect("engine")));
    let key = moss_platform::secrets::Secret::new("test-signing-key-0123456789");
    let signer = Arc::new(moss_playback::signedlink::Signer::new(&key).expect("signer"));
    let counter = moss_playback::mediabytes::Counter::new(None);
    let mut mux = moss_platform::api::Mux::new();
    Arc::new(crate::server::video::VideoMount::new(
        Arc::clone(&signer),
        engine,
        counter,
        None,
    ))
    .routes(&mut mux);
    let router = mux.router();
    let token = signer.issue("own", HOUR, Timestamp::now());
    let get = |path: String| {
        let request = http::Request::builder()
            .uri(format!("/video/{token}{path}"))
            .body(axum::body::Body::empty())
            .expect("request");
        let router = router.clone();
        async move { router.oneshot(request).await.expect("response").status() }
    };

    assert_eq!(get("/hls/own/master.m3u8".to_string()).await, 404);
    let own = asked.0.lock().unwrap().clone();
    assert!(!own.is_empty(), "the good path reaches the source");
    asked.0.lock().unwrap().clear();

    for step in [
        "/../",
        "/%2e%2e/",
        "/..%2f",
        "%2f..%2f",
        "//../",
        "/./../",
        "/x/../../",
        "%2f%2e%2e%2f",
    ] {
        for path in [
            format!("/hls/own{step}other/master.m3u8"),
            format!("/hls{step}hls/other/master.m3u8"),
            format!("{step}hls/other/master.m3u8"),
        ] {
            let status = get(path.clone()).await;
            assert!(
                matches!(status.as_u16(), 401 | 403 | 404),
                "{path}: {status}"
            );
        }
    }
    assert_eq!(get("/hls/own//master.m3u8".to_string()).await, 404);
    assert_eq!(*asked.0.lock().unwrap(), Vec::<String>::new());
}

/// Every media request names its session to vod, by the id a stop releases, and
/// says where the session begins.
#[tokio::test]
async fn a_media_request_names_its_session() {
    use moss_platform::timestamp::{Timestamp, HOUR};
    use moss_playback::start::{OpenedSession, Sessions as _};
    use std::sync::Arc;
    use tower::ServiceExt as _;

    let engine = Arc::new(kownip_mocks::vod::new(Default::default()).build());
    let sessions = Arc::new(moss_playback::sessions::Registry::new(HOUR, HOUR));
    let key = moss_platform::secrets::Secret::new("test-signing-key-0123456789");
    let signer = Arc::new(moss_playback::signedlink::Signer::new(&key).expect("signer"));
    let mut mux = moss_platform::api::Mux::new();
    Arc::new(crate::server::video::VideoMount::new(
        Arc::clone(&signer),
        Arc::clone(&engine) as Arc<dyn moss_vodengine::Engine>,
        moss_playback::mediabytes::Counter::new(None),
        Some(Arc::clone(&sessions)),
    ))
    .routes(&mut mux);
    let router = mux.router();
    let now = Timestamp::now();
    let opened = OpenedSession {
        start_ms: 163_000,
        expires_at: now.add(HOUR),
        ..OpenedSession::default()
    };
    let resumed = crate::server::playback::StartSessions::new(sessions)
        .open(opened, now)
        .await
        .expect("open");
    for token in [
        signer.issue_session("f1", &resumed, HOUR, now),
        signer.issue_session("f1", "5e55", HOUR, now),
        signer.issue("f1", HOUR, now),
    ] {
        let request = http::Request::builder()
            .uri(format!("/video/{token}/hls/f1/seg-1.ts"))
            .body(axum::body::Body::empty())
            .expect("request");
        router.clone().oneshot(request).await.expect("response");
    }
    let of = |viewer: &str, start_ms| (viewer.to_string(), start_ms);
    assert_eq!(
        engine.viewers(),
        [of(&resumed, 163_000), of("5e55", 0), of("", 0)]
    );
}

/// A player on a page of another origin (a Cast receiver) can read that its
/// link is dead, also in the answer to a preflight.
#[tokio::test]
async fn a_refused_link_is_readable_from_another_origin() {
    use moss_platform::timestamp::{Timestamp, HOUR};
    use std::sync::Arc;
    use tower::ServiceExt as _;

    let source = Arc::new(Asked::default()) as Arc<dyn Source>;
    let engine = adapter::VodAdapter::new(adapter::engine_over_source(source).expect("engine"));
    let key = moss_platform::secrets::Secret::new("test-signing-key-0123456789");
    let signer = Arc::new(moss_playback::signedlink::Signer::new(&key).expect("signer"));
    let mut mux = moss_platform::api::Mux::new();
    Arc::new(crate::server::video::VideoMount::new(
        Arc::clone(&signer),
        Arc::new(engine),
        moss_playback::mediabytes::Counter::new(None),
        None,
    ))
    .routes(&mut mux);
    let router = mux.router();
    let now = Timestamp::now();
    let good = signer.issue("own", HOUR, now);
    let ended = signer.issue("own", HOUR, Timestamp(now.0 - 2 * 60 * 60 * 1000));
    for (method, path, status) in [
        ("GET", format!("/video/{ended}/hls/own/master.m3u8"), 401),
        ("HEAD", format!("/video/{ended}/hls/own/master.m3u8"), 401),
        ("OPTIONS", format!("/video/{ended}/hls/own/seg-1.ts"), 401),
        ("GET", format!("/video/{good}/hls/other/master.m3u8"), 403),
        ("GET", "/video/".to_string(), 404),
        ("GET", format!("/video/{good}/hls/own/master.m3u8"), 404),
    ] {
        let request = http::Request::builder()
            .method(method)
            .uri(&path)
            .header("origin", "https://receiver.example")
            .header("access-control-request-method", "GET")
            .body(axum::body::Body::empty())
            .expect("request");
        let response = router.clone().oneshot(request).await.expect("response");
        assert_eq!(response.status(), status, "{method}");
        let headers = response.headers();
        assert_eq!(
            headers
                .get("access-control-allow-origin")
                .map(|v| v.as_bytes()),
            Some(&b"*"[..]),
            "{method} {status}"
        );
        assert!(!headers.contains_key("access-control-allow-credentials"));
    }
}
