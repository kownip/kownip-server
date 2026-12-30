//! What `handle_request` reports: one `OnRequest` event and one request line
//! per request.
use super::*;
use crate::transcode::log::Logger;
use std::sync::{Arc, Mutex};

type Events = Arc<Mutex<Vec<RequestEvent>>>;
type Lines = Arc<Mutex<Vec<(String, String)>>>;

fn engine_over(root: &str) -> (Arc<Engine>, Events, Lines) {
    let source = Arc::new(crate::source::DirSource::new(root.to_string()));
    let mut engine = Engine::new(source, 4000).unwrap();
    let (events, lines) = (Events::default(), Lines::default());
    let sink = lines.clone();
    engine.set_logger(Logger::new(Arc::new(move |level: &str, line: &str| {
        sink.lock().unwrap().push((level.into(), line.into()));
    })));
    let sink = events.clone();
    engine.set_on_request(Arc::new(move |event| {
        sink.lock().unwrap().push(event.clone());
    }));
    (Arc::new(engine), events, lines)
}

fn request(method: &str, path: &str, headers: &[(&str, &str)]) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        headers: headers.iter().copied().collect(),
        ..Default::default()
    }
}

/// A source that is there, and whose provider does not answer.
struct Unreachable;

impl crate::source::Source for Unreachable {
    fn open(
        &self,
        _ctx: &crate::context::Context,
        _id: &crate::Id,
    ) -> crate::error::Result<Box<dyn crate::source::File>> {
        Err(crate::error::Error::new("provider refused the connection"))
    }
}

/// A player on a page of another origin (a Cast receiver) reads why a stream
/// failed only when the error page is open to it as the good answers are.
#[test]
fn an_error_page_is_open_to_other_origins() {
    let origin = [("Origin", "https://receiver.example")];
    let (missing, _, _) = engine_over("/nonexistent");
    let unreachable = Arc::new(Engine::new(Arc::new(Unreachable), 4000).unwrap());
    for (engine, method, path, status) in [
        (&missing, "GET", "/hls/gone.mp4/master.m3u8", 404),
        (&missing, "HEAD", "/hls/gone.mp4/master.m3u8", 404),
        (&missing, "GET", "/hls/gone.mp4/seg-1.ts", 404),
        (&missing, "GET", "/no-such-route", 404),
        (&missing, "POST", "/hls/gone.mp4/master.m3u8", 405),
        (&unreachable, "GET", "/hls/film.mp4/master.m3u8", 502),
    ] {
        let response = engine.handle_request(&request(method, path, &origin));
        assert_eq!(response.status, status, "{method} {path}");
        assert_eq!(
            response
                .headers
                .get("access-control-allow-origin")
                .map(String::as_str),
            Some("*"),
            "{method} {path}"
        );
        assert!(!response
            .headers
            .contains_key("access-control-allow-credentials"));
    }
}
