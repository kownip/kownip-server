//! A fake HTTP server on a free local port. Each test hands it a responder
//! that turns a request into a reply; the server records every request a test sends (to `url()`) so the
//! test can check what was sent. Used for indexer and download client tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use http::{HeaderMap, Method, StatusCode, Uri};

/// One request the fake server saw.
#[derive(Debug, Clone)]
pub struct Seen {
    /// The method.
    pub method: Method,
    /// The path, without the query.
    pub path: String,
    /// The query, decoded (`+` as a space).
    pub query: HashMap<String, String>,
    /// The headers.
    pub headers: HeaderMap,
    /// The raw body.
    pub body: Vec<u8>,
}

impl Seen {
    /// The query value `key`, or `""`.
    pub fn q(&self, key: &str) -> &str {
        self.query.get(key).map(String::as_str).unwrap_or("")
    }

    /// The body as text.
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// A reply: status, extra headers and body text.
pub type Reply = (StatusCode, Vec<(&'static str, String)>, String);

/// A `200 OK` reply with `text`.
pub fn ok(text: impl Into<String>) -> Reply {
    (StatusCode::OK, vec![], text.into())
}

/// A reply with `status` and an empty body.
pub fn status(status: StatusCode) -> Reply {
    (status, vec![], String::new())
}

type Responder = Arc<dyn Fn(&Seen) -> Reply + Send + Sync>;

/// A running fake server. It stops with the test's runtime.
pub struct FakeHttp {
    /// The port it listens on, on 127.0.0.1.
    pub port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl FakeHttp {
    /// Starts a server that answers with `responder`.
    pub async fn start(responder: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> FakeHttp {
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let state = (Arc::clone(&seen), Arc::new(responder) as Responder);
        let app = axum::Router::new().fallback(handle).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind a local port");
        let port = listener.local_addr().expect("local address").port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        FakeHttp { port, seen }
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Every request so far, in order.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("lock").clone()
    }
}

/// A port where no server answers: every connection is closed at once, so
/// a request fails as if the port were closed. The port stays taken for the
/// rest of the test run. (A port that was bound and released could be handed
/// to the fake server of a test running alongside, which then saw requests
/// meant to fail.)
pub async fn closed_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind a local port");
    let port = listener.local_addr().expect("local address").port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });
    port
}

fn decode(s: &str) -> String {
    percent_encoding::percent_decode_str(&s.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

async fn handle(
    State((seen, responder)): State<(Arc<Mutex<Vec<Seen>>>, Responder)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // Tests reach the fake only at `url()` (host 127.0.0.1). A request to another host name comes from outside the
    // test, such as a tool on the machine that probes new local ports. It is not recorded and not given to the responder.
    let host = headers
        .get(http::header::HOST)
        .and_then(|h| h.to_str().ok());
    if host.is_some_and(|h| !h.starts_with("127.0.0.1:")) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let query = uri
        .query()
        .map(|q| {
            q.split('&')
                .filter_map(|pair| {
                    let (k, v) = pair.split_once('=')?;
                    Some((decode(k), decode(v)))
                })
                .collect()
        })
        .unwrap_or_default();
    let request = Seen {
        method,
        path: uri.path().to_string(),
        query,
        headers,
        body: body.to_vec(),
    };
    let (status, reply_headers, text) = responder(&request);
    seen.lock().expect("lock").push(request);
    let mut response = (status, text).into_response();
    for (name, value) in reply_headers {
        if let Ok(value) = value.parse() {
            response.headers_mut().append(name, value);
        }
    }
    response
}
