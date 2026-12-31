//! `TestBinary` from `cmd/moss/main_test.go`: the real program, configuration
//! from the environment, HTTP over a real socket, and a clean exit on SIGTERM.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A free loopback port, as Go's `freeAddr` found one.
fn free_addr() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    addr.to_string()
}

fn wait_for(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn get(url: &str) -> Option<(u16, Vec<u8>)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let mut stream = TcpStream::connect(authority).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())?;
    let body = match text.find("\r\n\r\n") {
        Some(index) => response[index + 4..].to_vec(),
        None => Vec::new(),
    };
    Some((status, body))
}

/// A POST with a JSON body, answered as `(status, body)`.
fn post(url: &str, body: &str) -> Option<(u16, Vec<u8>)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let mut stream = TcpStream::connect(authority).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())?;
    let body = match text.find("\r\n\r\n") {
        Some(index) => response[index + 4..].to_vec(),
        None => Vec::new(),
    };
    Some((status, body))
}

/// `TestBinary`.
#[test]
fn binary() {
    let bin = env!("CARGO_BIN_EXE_moss");

    // It serves and shuts down cleanly, with no signing key set.
    let addr = free_addr();
    let root = tempfile::tempdir().expect("library dir");
    let data_dir = tempfile::tempdir().expect("data dir");
    let mut child = Command::new(bin)
        .env_clear()
        .env("KOWNIP_SERVER_HTTP_ADDR", &addr)
        .env("KOWNIP_SERVER_DATA_DIR", data_dir.path())
        .env("KOWNIP_LOCAL_DISCOVERY", "false")
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start");

    let base = format!("http://{addr}");
    wait_for("the server to answer /healthz", || {
        matches!(get(&format!("{base}/healthz")), Some((200, _)))
    });

    let setup =
        r#"{"username":"admin","display_name":"Binary test","password":"correct horse battery"}"#;
    let (status, body) = post(&format!("{base}/api/v1/auth/setup"), setup).expect("setup");
    assert_eq!(status, 200, "setup: {}", String::from_utf8_lossy(&body));
    let session: serde_json::Value = serde_json::from_slice(&body).expect("setup json");
    let token = session["token"].as_str().unwrap_or_default().to_string();
    assert!(!token.is_empty(), "setup answered no token");

    let create = format!(
        r#"{{"name":"Films","kind":"movies","root_path":{}}}"#,
        serde_json::to_string(root.path().to_str().expect("root path")).expect("json")
    );
    let (status, body) =
        post_with_token(&format!("{base}/api/v1/libraries"), &create, Some(&token))
            .expect("create library");
    let library: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    assert_eq!(
        status,
        201,
        "create library: {}",
        String::from_utf8_lossy(&body)
    );
    assert!(
        library["id"].as_str().is_some_and(|id| !id.is_empty()),
        "create library answered no id"
    );
    assert!(
        data_dir.path().join("moss.db").exists(),
        "the default database file was not created in the data dir"
    );

    // SIGTERM stops it cleanly.
    let pid = child.id();
    let status = Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status()
        .expect("kill");
    assert!(status.success(), "could not send SIGTERM");

    let deadline = Instant::now() + Duration::from_secs(15);
    let exit = loop {
        match child.try_wait().expect("wait") {
            Some(exit) => break exit,
            None => {
                assert!(Instant::now() < deadline, "still running 15s after SIGTERM");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    assert!(
        exit.success(),
        "exit after SIGTERM: {exit}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("shutting down"),
        "no shutdown log line:\n{stderr}"
    );
}

/// HTTPS that cannot start stops the start, and the message says what is wrong
/// and how to start without it.
#[test]
fn https_that_cannot_start_stops_the_start() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let cert = data_dir.path().join("cert.pem");
    let output = Command::new(env!("CARGO_BIN_EXE_moss"))
        .env_clear()
        .env("KOWNIP_SERVER_HTTP_ADDR", "127.0.0.1:0")
        .env("KOWNIP_SERVER_DATA_DIR", data_dir.path())
        .env("KOWNIP_LOCAL_DISCOVERY", "false")
        .env("KOWNIP_SERVER_TLS", "true")
        .env("KOWNIP_SERVER_TLS_CERT", &cert)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let problem = format!("KOWNIP_SERVER_TLS_CERT: {}: No such file", cert.display());
    assert!(stderr.contains(&problem), "{stderr}");
    assert!(
        stderr.contains("set KOWNIP_SERVER_TLS=false in the environment"),
        "{stderr}"
    );
    assert!(!stderr.contains("server listening"), "{stderr}");
}

/// A POST with a bearer token.
fn post_with_token(url: &str, body: &str, token: Option<&str>) -> Option<(u16, Vec<u8>)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let mut stream = TcpStream::connect(authority).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let auth = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\n{auth}\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())?;
    let body = match text.find("\r\n\r\n") {
        Some(index) => response[index + 4..].to_vec(),
        None => Vec::new(),
    };
    Some((status, body))
}
