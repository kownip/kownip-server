//! Records what the vod engine serves and loads: a small in-memory ring for
//! `GET /api/v1/activity` plus a rate-limited summary log line. Port of
//! `internal/playback/activity`.
//!
//! The recorder plugs into vod through its hooks. Hooks run on the request
//! path, so they only convert the event and try a non-blocking send: when the
//! queue is full the event is dropped and counted, never waited for.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::response::Response;
use serde::Serialize;
use tokio::sync::{mpsc, oneshot};

use moss_platform::api::{self, Failure, Level};
use moss_platform::timestamp::{Duration, Timestamp};
use moss_vodengine::{transcode_codec_name, Hooks, LoadEvent, RequestEvent, TranscodeEvent};

/// Bounds the hook-to-consumer handoff. Events beyond it are dropped rather
/// than slowing vod down.
const QUEUE_SIZE: usize = 1024;
/// Bounds the recent-activity history and the endpoint's max limit.
pub const RING_SIZE: usize = 256;

const DEFAULT_LOG_INTERVAL: Duration = Duration(10 * 1_000_000_000);

/// The summary log destination. Go took a `*slog.Logger`; the port takes one
/// method so a test can capture the line without a subscriber.
pub trait Log: Send + Sync {
    /// Writes one summary line: `message` plus its integer fields.
    fn info(&self, message: &str, fields: &[(&str, i64)]);
}

/// Writes through `tracing`, which is where moss's process log goes.
pub struct TracingLog;

impl Log for TracingLog {
    fn info(&self, message: &str, fields: &[(&str, i64)]) {
        let mut line = String::from(message);
        for (key, value) in fields {
            line.push(' ');
            line.push_str(key);
            line.push('=');
            line.push_str(&value.to_string());
        }
        tracing::info!("{line}");
    }
}

/// Tunes a [`Recorder`]. The zero value is the production configuration.
#[derive(Default, Clone)]
pub struct Options {
    /// The shortest time between two summary lines. Zero means 10 seconds.
    pub log_interval: Duration,
    /// The clock used for event timestamps and the log interval. `None` means
    /// the wall clock; tests inject a fake so they need not sleep.
    pub now: Option<Arc<dyn Fn() -> Timestamp + Send + Sync>>,
}

/// One request or load, as exposed by `GET /api/v1/activity`. Fields that do
/// not apply to the event's type stay empty and are omitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Event {
    /// RFC3339 with fixed millisecond precision.
    pub time: String,
    /// "request", "load" or "transcode".
    #[serde(rename = "type")]
    pub event_type: String,
    /// The item the event is about.
    pub file_id: String,

    // Requests.
    /// "master", "segment", ...
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// The 1-based segment number, 0 otherwise.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub segment: i64,
    /// The response status.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub status: i64,
    /// The body bytes written.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub bytes: i64,
    /// Whether the request carried a Range header.
    #[serde(skip_serializing_if = "is_false")]
    pub range: bool,

    // Loads.
    /// "index" or "parse".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The bytes read from the file.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub bytes_read: i64,

    // Transcodes.
    /// vod's "start", "end" or "reject".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcode_kind: String,
    /// The opaque stream key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stream: String,
    /// The run id; 0 for a reject.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub run_id: u64,
    /// Why the run ended, or why it was rejected.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The first segment the run produced.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub start_segment: i64,
    /// The segments the run produced.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub segments: i64,
    /// The runs alive after the event.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub running: i64,
    /// The output video codec.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub codec: String,
    /// The height cap in effect.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub max_height: i64,
    /// The bitrate cap in effect.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub max_bitrate_bps: u64,
    /// The burned-in subtitle track, if any.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub burn_subtitle: i64,
    /// The hardware backend a transcode start uses; empty means software.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub encoder: String,

    /// The work's duration in milliseconds. Always present.
    pub duration_ms: i64,
    /// The failure's text, if any.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Consumes vod hooks into a recent-activity ring and a summary log line. It is
/// safe for concurrent use by hooks.
pub struct Recorder {
    log: Option<Arc<dyn Log>>,
    interval: i64,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,

    tx: mpsc::Sender<Event>,
    /// The queue's receiving end, for the test constructor that runs no
    /// consumer. Production hands it to the consumer task instead.
    #[allow(dead_code)]
    rx: Mutex<Option<mpsc::Receiver<Event>>>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    done: Mutex<Option<tokio::task::JoinHandle<()>>>,
    close_lock: tokio::sync::Mutex<()>,
    closed: AtomicBool,
    dropped: AtomicI64,

    ring: Mutex<Ring>,

    // The consumer owns the running totals below; the atomics keep the hook
    // path and the reader from sharing a lock.
    requests: AtomicI64,
    bytes: AtomicI64,
    errors: AtomicI64,
    loads: AtomicI64,
    transcodes: AtomicI64,
    last_dropped: AtomicI64,
    last_log: AtomicI64,
}

#[derive(Default)]
struct Ring {
    events: Vec<Event>,
    pos: usize,
    length: usize,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("dropped", &self.dropped.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// Builds a recorder and starts its consumer task. Call [`Recorder::close`] to
/// stop it. A `None` logger suppresses the summary line. Must run inside a
/// tokio runtime.
pub fn new(log: Option<Arc<dyn Log>>, opts: Options) -> Arc<Recorder> {
    let (tx, rx) = mpsc::channel(QUEUE_SIZE);
    let (stop, stop_rx) = oneshot::channel();
    let recorder = Arc::new(build(log, opts, tx, None, Some(stop)));
    let handle = tokio::spawn(run(Arc::clone(&recorder), rx, stop_rx));
    *recorder.done.lock().expect("activity: lock") = Some(handle);
    recorder
}

/// Builds the recorder without starting the consumer. Tests use it to exercise
/// the hook path while nothing drains the queue.
pub fn new_recorder(log: Option<Arc<dyn Log>>, opts: Options) -> Recorder {
    let (tx, rx) = mpsc::channel(QUEUE_SIZE);
    build(log, opts, tx, Some(rx), None)
}

fn build(
    log: Option<Arc<dyn Log>>,
    opts: Options,
    tx: mpsc::Sender<Event>,
    rx: Option<mpsc::Receiver<Event>>,
    stop: Option<oneshot::Sender<()>>,
) -> Recorder {
    let interval = if opts.log_interval.nanos() <= 0 {
        DEFAULT_LOG_INTERVAL
    } else {
        opts.log_interval
    };
    let now = opts.now.unwrap_or_else(|| Arc::new(Timestamp::now));
    let last_log = (now)().0;
    Recorder {
        log,
        interval: interval.nanos() / 1_000_000,
        now,
        tx,
        rx: Mutex::new(rx),
        stop: Mutex::new(stop),
        done: Mutex::new(None),
        close_lock: tokio::sync::Mutex::new(()),
        closed: AtomicBool::new(false),
        dropped: AtomicI64::new(0),
        ring: Mutex::new(Ring {
            events: vec![Event::default(); RING_SIZE],
            pos: 0,
            length: 0,
        }),
        requests: AtomicI64::new(0),
        bytes: AtomicI64::new(0),
        errors: AtomicI64::new(0),
        loads: AtomicI64::new(0),
        transcodes: AtomicI64::new(0),
        last_dropped: AtomicI64::new(0),
        last_log: AtomicI64::new(last_log),
    }
}

impl Recorder {
    /// Returns the vod hooks to install on the engine.
    pub fn hooks(self: &Arc<Self>) -> Hooks {
        let on_request = Arc::clone(self);
        let on_load = Arc::clone(self);
        let on_transcode = Arc::clone(self);
        Hooks {
            on_request: Some(Arc::new(move |event: &RequestEvent| {
                on_request.on_request(event);
            })),
            on_load: Some(Arc::new(move |event: &LoadEvent| {
                on_load.on_load(event);
            })),
            on_transcode: Some(Arc::new(move |event: &TranscodeEvent| {
                on_transcode.on_transcode(event);
            })),
        }
    }

    /// Returns the number of events dropped because the queue was full.
    pub fn dropped(&self) -> i64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn on_request(&self, event: &RequestEvent) {
        self.push(Event {
            time: self.time(),
            event_type: "request".to_string(),
            file_id: moss_vodengine::id_text(&event.id),
            kind: event.kind.clone(),
            segment: event.segment,
            status: event.status as i64,
            bytes: event.bytes,
            range: event.range,
            duration_ms: event.duration.as_millis() as i64,
            error: err_text(event.err.as_ref()),
            ..Event::default()
        });
    }

    fn on_load(&self, event: &LoadEvent) {
        self.push(Event {
            time: self.time(),
            event_type: "load".to_string(),
            file_id: moss_vodengine::id_text(&event.id),
            source: event.source.clone(),
            bytes_read: event.bytes_read,
            duration_ms: event.duration.as_millis() as i64,
            error: err_text(event.err.as_ref()),
            ..Event::default()
        });
    }

    fn on_transcode(&self, event: &TranscodeEvent) {
        self.push(Event {
            time: self.time(),
            event_type: "transcode".to_string(),
            file_id: moss_vodengine::id_text(&event.id),
            transcode_kind: event.kind.clone(),
            stream: event.stream.clone(),
            run_id: event.run_id,
            reason: event.reason.clone(),
            start_segment: event.start_segment,
            segments: event.segments,
            running: event.running,
            codec: transcode_codec_name(&event.spec.video_codec).to_string(),
            max_height: event.spec.max_height,
            max_bitrate_bps: event.spec.max_bitrate_bps,
            burn_subtitle: event.spec.burn_subtitle,
            encoder: event.encoder.clone(),
            duration_ms: event.duration.as_millis() as i64,
            error: err_text(event.err.as_ref()),
            ..Event::default()
        });
    }

    fn time(&self) -> String {
        (self.now)().rfc3339_millis()
    }

    /// Never blocks: a full queue drops the event and counts it.
    fn push(&self, event: Event) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        match self.tx.try_send(event) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            // No consumer left (only the test constructor has none): the event
            // is dropped silently, as a late hook is in Go.
            Err(mpsc::error::TrySendError::Closed(_)) => {}
        }
    }

    /// Adds `event` to the ring, updates the log counters and flushes the
    /// summary line when the interval has passed.
    fn record(&self, event: Event) {
        {
            let mut ring = self.ring.lock().expect("activity: lock");
            let pos = ring.pos;
            ring.events[pos] = event.clone();
            ring.pos = (pos + 1) % RING_SIZE;
            if ring.length < RING_SIZE {
                ring.length += 1;
            }
        }

        match event.event_type.as_str() {
            "request" => {
                self.requests.fetch_add(1, Ordering::Relaxed);
                self.bytes.fetch_add(event.bytes, Ordering::Relaxed);
                if event.status >= 400 || !event.error.is_empty() {
                    self.errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            "load" => {
                self.loads.fetch_add(1, Ordering::Relaxed);
                if !event.error.is_empty() {
                    self.errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            "transcode" => {
                self.transcodes.fetch_add(1, Ordering::Relaxed);
                if !event.error.is_empty() {
                    self.errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            _ => {}
        }
        self.maybe_log();
    }

    /// Writes at most one line per interval. It is called only from the
    /// consumer, so an idle recorder prints nothing.
    fn maybe_log(&self) {
        let now = (self.now)();
        let last = self.last_log.load(Ordering::Relaxed);
        if now.0 - last < self.interval {
            return;
        }
        let dropped = self.dropped.load(Ordering::Relaxed);
        let since_dropped = dropped - self.last_dropped.load(Ordering::Relaxed);
        let requests = self.requests.load(Ordering::Relaxed);
        let bytes = self.bytes.load(Ordering::Relaxed);
        let errors = self.errors.load(Ordering::Relaxed);
        let loads = self.loads.load(Ordering::Relaxed);
        let transcodes = self.transcodes.load(Ordering::Relaxed);
        if requests == 0
            && bytes == 0
            && errors == 0
            && loads == 0
            && transcodes == 0
            && since_dropped == 0
        {
            return;
        }
        self.last_log.store(now.0, Ordering::Relaxed);
        self.last_dropped.store(dropped, Ordering::Relaxed);
        if let Some(log) = &self.log {
            log.info(
                "playback activity",
                &[
                    ("requests", requests),
                    ("bytes", bytes),
                    ("errors", errors),
                    ("loads", loads),
                    ("transcodes", transcodes),
                    ("dropped", since_dropped),
                ],
            );
        }
        for counter in [
            &self.requests,
            &self.bytes,
            &self.errors,
            &self.loads,
            &self.transcodes,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
    }

    /// Returns up to `limit` events, newest first, and the total number of
    /// dropped events.
    pub fn snapshot(&self, limit: usize) -> (Vec<Event>, i64) {
        let ring = self.ring.lock().expect("activity: lock");
        let n = limit.min(ring.length);
        let mut items = Vec::with_capacity(n);
        for i in 0..n {
            let idx = (ring.pos + RING_SIZE - 1 - i) % RING_SIZE;
            items.push(ring.events[idx].clone());
        }
        (items, self.dropped.load(Ordering::Relaxed))
    }

    /// Returns up to `limit` events, newest first, and the total number of
    /// dropped events. Other packages use it to summarise activity.
    pub fn recent(&self, limit: usize) -> (Vec<Event>, i64) {
        self.snapshot(limit)
    }

    /// Stops the consumer, after recording the events already queued, and
    /// waits for it. It is idempotent; hooks after close are dropped silently.
    pub async fn close(&self) {
        let _running = self.close_lock.lock().await;
        self.closed.store(true, Ordering::Relaxed);
        if let Some(stop) = self.stop.lock().expect("activity: lock").take() {
            let _ = stop.send(());
        }
        let done = self.done.lock().expect("activity: lock").take();
        if let Some(handle) = done {
            let _ = handle.await;
        }
    }
}

/// The consumer loop: record until the stop signal, then keep what the hooks
/// already handed over before shutting down.
async fn run(
    recorder: Arc<Recorder>,
    mut rx: mpsc::Receiver<Event>,
    mut stop: oneshot::Receiver<()>,
) {
    loop {
        tokio::select! {
            event = rx.recv() => match event {
                Some(event) => recorder.record(event),
                None => break,
            },
            _ = &mut stop => {
                while let Ok(event) = rx.try_recv() {
                    recorder.record(event);
                }
                break;
            }
        }
    }
}

/// A request or load event's error text, flattened to one string.
fn err_text(err: Option<&moss_vodengine::Error>) -> String {
    err.map(|e| e.message().to_string()).unwrap_or_default()
}

// --- HTTP --------------------------------------------------------------

const DEFAULT_LIMIT: usize = 50;

#[derive(Serialize)]
struct ActivityResponse {
    items: Vec<Event>,
    dropped: i64,
}

impl Recorder {
    /// Registers `GET /api/v1/activity` on `mux`.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self)).add("GET /api/v1/activity", Level::Admin, list);
    }
}

async fn list(
    State(recorder): State<Arc<Recorder>>,
    request: Request,
) -> Result<Response, Failure> {
    // Parse the query ourselves so a malformed one is a 400 instead of
    // silently falling back to the default.
    let query = api::Query::parse(request.uri().query().unwrap_or_default())?;
    let limit = parse_limit(query.get("limit"))?;
    let (items, dropped) = recorder.snapshot(limit);
    Ok(api::write_json(
        http::StatusCode::OK,
        &ActivityResponse { items, dropped },
    ))
}

fn parse_limit(raw: Option<&str>) -> Result<usize, Failure> {
    let Some(raw) = raw.filter(|v| !v.is_empty()) else {
        return Ok(DEFAULT_LIMIT);
    };
    match raw.parse::<i64>() {
        Ok(n) if (1..=RING_SIZE as i64).contains(&n) => Ok(n as usize),
        _ => Err(
            api::Invalid::new("limit", api::Expected::Integer, api::Got::of_integer(raw))
                .range(1, RING_SIZE)
                .error(
                    api::codes::INVALID_LIMIT,
                    format!("limit must be between 1 and {RING_SIZE}"),
                )
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests;
