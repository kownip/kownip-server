//! The Go tests of `cmd/moss/main_test.go` that need the binary's internals.

use std::sync::{Arc, Mutex};

use super::*;
use moss_platform::config;
use moss_platform::logging::Level;

/// Collects the note lines, as Go's `syncBuf` logger did.
#[derive(Default, Clone)]
struct Notes(Arc<Mutex<Vec<String>>>);

impl Notes {
    fn note(&self) -> Note {
        let lines = Arc::clone(&self.0);
        Arc::new(move |line: &str, _warn: bool| {
            lines.lock().expect("notes lock").push(line.to_string());
        })
    }

    fn captured(&self) -> String {
        self.0.lock().expect("notes lock").join("\n")
    }
}

/// A valid configuration over a fresh data directory.
fn test_config(dir: &std::path::Path) -> Config {
    let mut cfg = Config {
        http_addr: "127.0.0.1:0".to_string(),
        data_dir: dir.to_string_lossy().into_owned(),
        db_driver: "sqlite".to_string(),
        db_dsn: dir.join("moss.db").to_string_lossy().into_owned(),
        log_level: "info".to_string(),
        session_idle: moss_config::DEFAULT_SESSION_IDLE,
        session_drop: moss_config::DEFAULT_SESSION_DROP,
        auth_session_ttl: config::DEFAULT_AUTH_SESSION_TTL,
        auth_session_max_age: config::DEFAULT_AUTH_SESSION_MAX_AGE,
        playback_link_ttl: moss_config::DEFAULT_PLAYBACK_LINK_TTL,
        library_scan_schedule: "manual".to_string(),
        ..Config::default()
    };
    let _ = &mut cfg;
    cfg
}

async fn serve_test(
    addr: &str,
) -> (
    Notes,
    tokio::task::JoinHandle<Result<Ended, String>>,
    CancellationToken,
) {
    let dir = tempfile::tempdir().expect("temp dir");
    let cfg = Config {
        http_addr: addr.to_string(),
        ..test_config(dir.path())
    };
    let notes = Notes::default();
    let shutdown = CancellationToken::new();
    let note = notes.note();
    let token = shutdown.clone();
    let handle = tokio::spawn(async move {
        // The temp directory lives with the task.
        let _dir = dir;
        serve_until(cfg, Arc::new(NoLevel), note, token, false).await
    });
    (notes, handle, shutdown)
}

struct NoLevel;

impl Handle for NoLevel {
    fn set_level(&self, _level: Level) {}
}

/// A server on any address (here all interfaces) logs its listening line and
/// returns after cancel.
#[tokio::test]
async fn serve_on_any_address_stops_on_cancel() {
    let (notes, handle, shutdown) = serve_test("0.0.0.0:0").await;
    let notes_seen = notes.clone();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if notes_seen.captured().contains("server listening") {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the listening line");
    shutdown.cancel();
    let result = tokio::time::timeout(std::time::Duration::from_secs(10), handle)
        .await
        .expect("serve did not return after cancel")
        .expect("join");
    assert_eq!(result, Ok(Ended::Stopped), "serve after cancel");
}

/// The restart hook marks the run as a restart and stops the server.
#[test]
fn restart_hook_marks_the_run_and_stops_the_server() {
    let restarting = Arc::new(AtomicBool::new(false));
    let shutdown = CancellationToken::new();
    let hook = restart_hook(&restarting, &shutdown);
    assert!(!restarting.load(Ordering::SeqCst));
    assert!(!shutdown.is_cancelled());
    hook();
    assert!(restarting.load(Ordering::SeqCst));
    assert!(shutdown.is_cancelled());
}

/// The server answers a searching app on the number of its HTTP port, and the
/// port is free again after the stop. Loopback only.
#[tokio::test]
async fn a_searching_app_finds_the_running_server() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cfg = Config {
        local_discovery: true,
        server_name: "Living room".to_string(),
        ..test_config(dir.path())
    };
    let notes = Notes::default();
    let shutdown = CancellationToken::new();
    let served = tokio::spawn(serve_until(
        cfg,
        Arc::new(NoLevel),
        notes.note(),
        shutdown.clone(),
        false,
    ));
    let question = format!(
        "{:<512}",
        r#"{"q":"kownip","v":1,"n":"00112233445566778899aabbccddeeff"}"#
    );
    let app = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let mut buf = [0u8; 512];
    let found = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let line = notes.captured();
            let Some((_, rest)) = line.split_once("server listening addr=") else {
                continue;
            };
            let addr = rest.split(' ').next().expect("address").to_string();
            // Not open yet: the system may refuse it.
            let _ = app.send_to(question.as_bytes(), &addr).await;
            let wait = std::time::Duration::from_millis(500);
            if let Ok(Ok(len)) = tokio::time::timeout(wait, app.recv(&mut buf)).await {
                let text = std::str::from_utf8(&buf[..len]).expect("text");
                return (addr, text.to_string());
            }
        }
    });
    let (addr, answer) = found.await.expect("an answer");
    let port = addr.rsplit(':').next().expect("port");
    assert!(answer.contains(r#""name":"Living room""#), "{answer}");
    assert!(
        answer.contains(&format!(r#""port":{port},"https":false"#)),
        "{answer}"
    );
    shutdown.cancel();
    let ended = served.await.expect("join");
    assert_eq!(ended, Ok(Ended::Stopped));
    tokio::net::UdpSocket::bind(&addr)
        .await
        .expect("the port is free again");
}
