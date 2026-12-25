//! Per-request cancellation (Go's `r.Context()`), ported from
//! `internal/httpx/server/transcode_test.go:TestTranscodeClientDisconnect` and
//! the contract in `internal/httpx/engine.go` (`LoadAsset`, `openSource`,
//! `TranscodeOpener`):
//!
//! * a request whose context ends while it waits for a transcoded segment is
//!   released at once, writes nothing, fires one status-0 event with the
//!   context's error and writes no request line — the encoder run it started
//!   keeps going for the reaper;
//! * a request whose context ends during a cold parse still serves normally,
//!   because Go detaches the source open and the parse from the request
//!   (`context.WithoutCancel`).
//!
//! The fake ffmpeg is a `proc::Starter` that starts a process which never
//! uploads, so the wait is deterministic: only the context (or the segment
//! timeout) can end it.
use super::*;
use crate::context::Context;
use crate::error::{Error, Result, CONTEXT_CANCELED};
use crate::transcode::log::Logger;
use crate::transcode::proc::{Process, Starter};
use crate::transcode::{initcache, loopback, session, store};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn corpus_dir() -> Option<String> {
    let dir = std::env::var_os("VOD_TEST_CORPUS")?;
    let dir = dir.to_string_lossy().into_owned();
    std::path::Path::new(&dir)
        .join("avc_aac.mp4")
        .is_file()
        .then_some(dir)
}

/// A process that never exits and never uploads: the run stays alive, so the
/// request can only stop waiting through its context or the segment timeout.
struct IdleProc {
    stopped: Mutex<bool>,
    ready: Condvar,
    /// A wedged encoder: SIGTERM is accepted and ignored, so only a shutdown
    /// timeout can release `Manager::close` while the run is alive.
    wedged: bool,
}

impl Process for IdleProc {
    fn wait(&self) -> Option<Error> {
        // Block until `stop` runs, like a real process that is still encoding.
        let mut stopped = self.stopped.lock().unwrap();
        while !*stopped {
            stopped = self.ready.wait(stopped).unwrap();
        }
        None
    }
    fn stop(&self, _grace: Duration) -> Result<()> {
        if self.wedged {
            return Ok(());
        }
        self.exit();
        Ok(())
    }
    fn pause(&self) -> Result<()> {
        Ok(())
    }
    fn resume(&self) -> Result<()> {
        Ok(())
    }
    fn stderr_tail(&self) -> String {
        String::new()
    }
    fn pid(&self) -> i32 {
        0
    }
}

impl IdleProc {
    fn new(wedged: bool) -> IdleProc {
        IdleProc {
            stopped: Mutex::new(false),
            ready: Condvar::new(),
            wedged,
        }
    }
    /// The wedged process finally exits, so its supervisor can end the run.
    fn exit(&self) {
        *self.stopped.lock().unwrap() = true;
        self.ready.notify_all();
    }
}

struct IdleStarter {
    started: Arc<AtomicI64>,
    wedged: bool,
    procs: Arc<Mutex<Vec<Arc<IdleProc>>>>,
}

impl Starter for IdleStarter {
    fn start(&self, _ctx: &Context, _argv: &[String], _dir: &str) -> Result<Arc<dyn Process>> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let proc = Arc::new(IdleProc::new(self.wedged));
        self.procs.lock().unwrap().push(proc.clone());
        Ok(proc as Arc<dyn Process>)
    }
}

struct Rig {
    engine: Arc<Engine>,
    manager: Arc<session::Manager>,
    started: Arc<AtomicI64>,
    events: Arc<Mutex<Vec<super::RequestEvent>>>,
    lines: Arc<Mutex<Vec<(String, String)>>>,
    procs: Arc<Mutex<Vec<Arc<IdleProc>>>>,
}

impl Rig {
    /// An engine over the corpus whose transcoding waits on the idle starter.
    /// `segment_timeout` is the Manager's, so a cancellation test can prove the
    /// wait did not run to the timeout.
    fn new(corpus: &str, segment_timeout: Duration) -> Rig {
        Rig::new_with(corpus, segment_timeout, false)
    }

    /// `wedged` builds the starter over encoders whose SIGTERM is ignored.
    fn new_with(corpus: &str, segment_timeout: Duration, wedged: bool) -> Rig {
        let started = Arc::new(AtomicI64::new(0));
        let procs: Arc<Mutex<Vec<Arc<IdleProc>>>> = Arc::new(Mutex::new(Vec::new()));
        let cache = Arc::new(
            store::Cache::new(store::Config {
                storage: "memory".into(),
                logger: Some(Logger::discard()),
                ..Default::default()
            })
            .unwrap(),
        );
        let loop_server = Arc::new(loopback::Server::new().unwrap());
        let lines = Arc::new(Mutex::new(Vec::new()));
        let logger = Logger::new({
            let lines = lines.clone();
            Arc::new(move |level: &str, line: &str| {
                lines
                    .lock()
                    .unwrap()
                    .push((level.to_string(), line.to_string()));
            })
        });
        let manager = session::Manager::new(session::Config {
            ffmpeg: "ffmpeg".into(),
            cache: Some(cache.clone()),
            inits: Some(Arc::new(initcache::Memory::default())),
            ffmpeg_version: "fake".into(),
            segment_timeout,
            preset: "veryfast".into(),
            starter: Some(Arc::new(IdleStarter {
                started: started.clone(),
                wedged,
                procs: procs.clone(),
            })),
            loopback: Some(loop_server.clone() as Arc<dyn session::Registrar>),
            logger: Some(Logger::discard()),
            ..Default::default()
        })
        .unwrap();
        let mut engine = Engine::new(
            Arc::new(crate::source::DirSource::new(corpus.to_string())),
            4000,
        )
        .unwrap();
        engine.set_logger(logger);
        let events = Arc::new(Mutex::new(Vec::new()));
        engine.set_on_request({
            let events = events.clone();
            Arc::new(move |event: &super::RequestEvent| {
                events.lock().unwrap().push(event.clone());
            })
        });
        engine.set_transcode(TranscodeRuntime {
            manager: manager.clone(),
            loopback: loop_server,
            cache,
        });
        Rig {
            engine: Arc::new(engine),
            manager,
            started,
            events,
            lines,
            procs,
        }
    }

    fn wait_for_run(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.started.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "no ffmpeg run was started");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The request lines the logger saw (Go's `video: request`).
    fn request_lines(&self) -> Vec<(String, String)> {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, line)| line.contains("video: request"))
            .cloned()
            .collect()
    }
}

#[test]
fn transcode_wait_resolves_with_the_request_context() {
    let Some(corpus) = corpus_dir() else {
        return;
    };
    // A generous timeout: a request released by its context must return far
    // sooner, so this pins the waiter release rather than the timeout.
    let rig = Rig::new(&corpus, Duration::from_secs(30));
    let (ctx, cancel) = Context::background().with_cancel();
    let request = Request {
        method: "GET".into(),
        path: "/hls/avc_aac.mp4/seg-1-v1-a1-qh0r0.ts".into(),
        ..Default::default()
    }
    .with_context(ctx);
    let started = Instant::now();
    let engine = rig.engine.clone();
    let worker = {
        let request = request.clone();
        std::thread::spawn(move || engine.handle_request(&request))
    };
    // Cancel from another thread the moment the encoder run exists, which is
    // exactly the window Go's background read fires in.
    rig.wait_for_run();
    cancel.cancel();
    let response = worker.join().unwrap();

    assert!(
        response.cancelled,
        "a request its context ended is not a response"
    );
    assert!(response.body.is_empty(), "nothing was written");
    assert!(
        response.headers.is_empty(),
        "no header was chosen: {:?}",
        response.headers
    );

    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the waiter was released by the context, not the {:?} timeout: {:?}",
        Duration::from_secs(30),
        started.elapsed()
    );
    let events = rig.events.lock().unwrap();
    assert_eq!(events.len(), 1, "one event per served request: {events:?}");
    let event = &events[0];
    assert_eq!(event.status, 0, "Go's emit(0, 0, nil, err): {event:?}");
    assert_eq!(event.bytes, 0);
    assert_eq!((event.start_ms, event.end_ms), (0, 0), "no media window");
    assert_eq!(event.kind, "segment");
    assert!(
        event
            .err
            .as_ref()
            .is_some_and(|error| error.is(&CONTEXT_CANCELED)),
        "the event carries the context's error: {:?}",
        event.err
    );
    assert!(
        rig.request_lines().is_empty(),
        "a status-0 request writes no line: {:?}",
        rig.request_lines()
    );
    // The run the request started is not the request's to stop: the reaper
    // owns it (Go: "The run keeps going").
    assert_eq!(rig.manager.running(), 1, "the encoder run keeps going");
    drop(events);
    rig.manager.close(&Context::background()).unwrap();
}

/// A file that exists only in this test. The close tests below start their run
/// straight on the manager, so the engine's metadata cache holds no lease for it
/// and the manager's error is what `close_report` sees.
struct MemFile(Vec<u8>);
impl crate::source::File for MemFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if off < 0 || off as usize >= self.0.len() {
            return (0, Some(crate::error::EOF.clone()));
        }
        let n = buf.len().min(self.0.len() - off as usize);
        buf[..n].copy_from_slice(&self.0[off as usize..off as usize + n]);
        (
            n,
            if n < buf.len() {
                Some(crate::error::EOF.clone())
            } else {
                None
            },
        )
    }
    fn close(&self) -> Result<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.0.len() as i64
    }
    fn mod_time(&self) -> crate::gotime::Time {
        crate::gotime::Time::zero()
    }
    fn version(&self) -> String {
        "1".into()
    }
}

fn direct_key() -> session::StreamKey {
    session::StreamKey {
        id: "item-1".into(),
        version: "v1".into(),
        spec: crate::transcode::spec::Spec {
            video_codec: "h264".into(),
            ..Default::default()
        },
        video_pos: 0,
        audio_pos: 1,
        burn_pos: -1,
        src_width: 1280,
        src_height: 720,
        segment_ms: 4000,
        duration_ms: 400_000,
        ..Default::default()
    }
}

/// Starts an always-waiting run on the rig's manager from a test-local source,
/// then returns once the encoder exists.
fn start_run_on_manager(rig: &Rig) {
    let opener: session::Opener = Arc::new(|_ctx| {
        Ok((
            Arc::new(MemFile(b"source".to_vec())) as Arc<dyn crate::source::File>,
            crate::gotime::Time::zero(),
            Box::new(|| {}) as Box<dyn FnOnce() + Send>,
        ))
    });
    let manager = rig.manager.clone();
    std::thread::spawn(move || {
        let _ = manager.segment(&Context::background(), "", direct_key(), opener, 0, &|| {});
    });
    rig.wait_for_run();
}

/// Releases every wedged encoder and waits for its supervisor.
fn release_runs(rig: &Rig) {
    for proc in rig.procs.lock().unwrap().iter() {
        proc.exit();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while rig.manager.running() > 0 {
        assert!(Instant::now() < deadline, "the supervisor never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
}
