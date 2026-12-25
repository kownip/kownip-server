//! The HTTP server of the tests: the goldens, `tests/` and `vod-test`.
//!
//! Nobody runs vod alone: moss embeds it. This server turns each request into
//! the `api::Engine` call that moss's adapter makes
//! (`moss/src/vodengine/adapter.rs`, `moss/src/server/video.rs`), so the tests
//! cover the code that moss runs. hyper does all of the HTTP work.
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{HeaderName, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use hyper::service::service_fn;
use hyper::{Method, StatusCode};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::signal::unix::{signal, SignalKind};
use vod::api::{
    Authorizer, CancelFunc, Context, Engine, Headers, Hooks, Options, Request, Response,
    Revalidate, ERR_FORBIDDEN, ERR_UNAUTHORIZED,
};
use vod::transcode::log::{Level, Logger};

type Error = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: vod-test-server -root DIR -listen HOST:PORT
  -ignore-edit-list           ignore MP4 edit lists, as the nginx reference does
  -mkv-cues-min-size N        serve MKV files of N bytes or more through their Cues
  -revalidate-ms N            re-check a cached file after N ms (default 2000)
  -auth-token TOKEN           require `Authorization: Bearer TOKEN`
  -ffmpeg PATH                turn transcoding on
  -transcode-dir DIR          work directory for segments on disk
  -transcode-storage KIND     disk or memory
  -transcode-max N            most ffmpeg processes at once
  -hwaccel BACKEND            hardware encoder";

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("vod-test-server: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Error> {
    let (listen, options) = parse_args(std::env::args().skip(1))?;
    let engine = Arc::new(vod::api::new(options)?);
    let listener = TcpListener::bind(&listen).await?;
    // The tests stop the server with SIGTERM. Closing the engine stops its
    // ffmpeg processes and empties the work directory.
    let mut stop = signal(SignalKind::terminate())?;
    eprintln!("listening on http://{listen}");
    loop {
        let stream = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    eprintln!("accept: {error}");
                    continue;
                }
            },
            _ = stop.recv() => break,
        };
        let engine = engine.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request| {
                let engine = engine.clone();
                async move { Ok::<_, Infallible>(serve(engine, request).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                // vod-test checks that its client keeps the case of the names.
                .title_case_headers(true)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
    tokio::task::spawn_blocking(move || engine.close()).await??;
    Ok(())
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<(String, Options), Error> {
    let mut listen = None;
    let mut options = Options {
        logger: Some(Logger::text(Level::Debug)),
        hooks: Hooks {
            on_request: Some(Arc::new(|event| {
                // The engine's log has no line for a cancelled request.
                if event.status == 0 {
                    eprintln!("cancelled {}", event.kind);
                }
            })),
            ..Hooks::default()
        },
        ..Options::default()
    };
    while let Some(flag) = args.next() {
        if flag == "-ignore-edit-list" {
            options.ignore_edit_list = true;
            continue;
        }
        let value = args.next().ok_or(USAGE)?;
        match flag.as_str() {
            "-listen" => listen = Some(value),
            "-root" => options.root = value,
            "-revalidate-ms" => {
                options.revalidate_after = Revalidate::After(Duration::from_millis(value.parse()?));
            }
            "-mkv-cues-min-size" => options.mkv_cues_min_size = value.parse()?,
            "-auth-token" => options.authorizer = Some(bearer(value)),
            "-ffmpeg" => options.transcode.ffmpeg_path = value,
            "-transcode-dir" => options.transcode.work_dir = value,
            "-transcode-storage" => options.transcode.storage = value,
            "-transcode-max" => options.transcode.max_concurrent = value.parse()?,
            "-hwaccel" => options.transcode.hw_accel = value,
            _ => return Err(USAGE.into()),
        }
    }
    Ok((listen.ok_or(USAGE)?, options))
}

/// No bearer token is 401, a wrong one is 403.
fn bearer(token: String) -> Authorizer {
    Arc::new(move |request, _id| {
        let header = request.headers.get(AUTHORIZATION.as_str());
        match header.and_then(|value| value.strip_prefix(b"Bearer ")) {
            Some(sent) if sent == token.as_bytes() => Ok(()),
            Some(_) => Err(ERR_FORBIDDEN.clone()),
            None => Err(ERR_UNAUTHORIZED.clone()),
        }
    })
}

/// Cancels the request's context when hyper drops the request, which it does
/// when the client goes away.
struct CancelOnDrop(CancelFunc);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

async fn serve(
    engine: Arc<Engine>,
    request: hyper::Request<Incoming>,
) -> hyper::Response<Full<Bytes>> {
    let (context, cancel) = Context::background().with_cancel();
    let _cancel = CancelOnDrop(cancel);
    let head = request.method() == Method::HEAD;
    let request = engine_request(&request, context);
    match tokio::task::spawn_blocking(move || engine.handler().handle(&request)).await {
        Ok(response) => http_response(response, head),
        Err(error) => {
            let mut response = hyper::Response::new(Full::from(format!("{error}\n")));
            *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
            response
        }
    }
}

fn engine_request(request: &hyper::Request<Incoming>, context: Context) -> Request {
    let mut headers = Headers::new();
    for (name, value) in request.headers() {
        headers.add(name.as_str(), value.as_bytes());
    }
    Request {
        method: request.method().to_string(),
        path: engine_path(request.uri().path()),
        query: request.uri().query().unwrap_or_default().into(),
        headers,
        context,
        // The test clients have no sessions.
        viewer: String::new(),
        start_ms: 0,
        // It sends whole answers only.
        on_wait: None,
    }
}

/// The goldens use the paths of the nginx reference,
/// `/local/<proto>/content/<id>/<artifact>`. The engine's are
/// `/<proto>/<id>/<artifact>`.
fn engine_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    match parts[..] {
        ["", "local", proto, "content", id, artifact] => format!("/{proto}/{id}/{artifact}"),
        _ => path.to_string(),
    }
}

fn http_response(answer: Response, head: bool) -> hyper::Response<Full<Bytes>> {
    let body = if head { Vec::new() } else { answer.body };
    let mut response = hyper::Response::new(Full::from(body));
    *response.status_mut() = StatusCode::from_u16(answer.status).expect("a valid status");
    for (name, value) in answer.headers {
        response.headers_mut().insert(
            HeaderName::try_from(name).expect("a valid header name"),
            HeaderValue::try_from(value).expect("a valid header value"),
        );
    }
    response
}
