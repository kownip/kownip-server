//! A conversion slower than the time a request may wait: the viewer gets the
//! film late, not an error. ffmpeg is a script here, but it talks to the real
//! loopback server and the requests go through the engine, as a player's do.
use super::*;
use crate::context::Context;
use crate::error::{Error, Result};
use crate::transcode::log::Logger;
use crate::transcode::proc::{Process, Starter};
use crate::transcode::{initcache, loopback, session, store};
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const INIT: &str = "/hlsfmp4/avc_aac.mp4/init-v1-a1-qh0r0.mp4";
const FMP4: &str = "/hlsfmp4/avc_aac.mp4/seg-1-v1-a1-qh0r0.m4s";
/// The time without progress after which a request gives up. The scripts move
/// every tenth of it.
const PATIENCE: Duration = Duration::from_secs(1);
const SEGMENT: &str = "/hls/avc_aac.mp4/seg-1-v1-a1-qh0r0.ts";

fn corpus_dir() -> Option<String> {
    let dir = std::env::var_os("VOD_TEST_CORPUS")?;
    let dir = dir.to_string_lossy().into_owned();
    std::path::Path::new(&dir)
        .join("avc_aac.mp4")
        .is_file()
        .then_some(dir)
}

/// The exit of the scripted ffmpeg: `None` while it runs.
#[derive(Default)]
struct Script {
    exit: Mutex<Option<Option<Error>>>,
    exited: Condvar,
}

impl Script {
    fn exit(&self, error: Option<Error>) {
        self.exit.lock().unwrap().get_or_insert(error);
        self.exited.notify_all();
    }
    /// Lets `time` pass. False when the process was stopped meanwhile.
    fn pass(&self, time: Duration) -> bool {
        let exit = self.exit.lock().unwrap();
        let (exit, _) = self
            .exited
            .wait_timeout_while(exit, time, |exit| exit.is_none())
            .unwrap();
        exit.is_none()
    }
}

impl Process for Script {
    fn wait(&self) -> Option<Error> {
        let exit = self.exit.lock().unwrap();
        let exit = self.exited.wait_while(exit, |exit| exit.is_none()).unwrap();
        exit.clone().flatten()
    }
    fn stop(&self, _grace: Duration) -> Result<()> {
        self.exit(Some(Error::new("signal: terminated")));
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

/// What a script needs of the command line it was started with.
struct Ffmpeg {
    script: Arc<Script>,
    input: String,
    segments: String,
    progress: Option<String>,
}

impl Ffmpeg {
    fn new(argv: &[String]) -> Ffmpeg {
        let after = |flag: &str| {
            let at = argv.iter().position(|arg| arg == flag)?;
            argv.get(at + 1).cloned()
        };
        Ffmpeg {
            script: Arc::default(),
            input: after("-i").unwrap(),
            segments: after("-hls_segment_filename").unwrap(),
            progress: after("-progress"),
        }
    }

    /// The report that ffmpeg keeps open while it runs.
    fn report(&self) -> Report {
        Report(self.progress.as_deref().map(|url| {
            let (mut to, host, path) = connect(url);
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: {host}\r\nTransfer-Encoding: chunked\r\n\r\n"
            );
            to.write_all(head.as_bytes()).unwrap();
            to
        }))
    }

    /// Takes `len` bytes of the source from `at` on.
    fn read(&self, at: u64, len: u64) {
        let (mut from, host, path) = connect(&self.input);
        let last = at + len - 1;
        let head = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes={at}-{last}\r\nConnection: close\r\n\r\n"
        );
        from.write_all(head.as_bytes()).unwrap();
        from.read_to_end(&mut Vec::new()).unwrap();
    }

    fn upload_first_segment(&self) {
        let (mut to, host, path) = connect(&self.segments.replace("%d", "0"));
        let head = format!(
            "PUT {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 4\r\nConnection: close\r\n\r\nlate"
        );
        to.write_all(head.as_bytes()).unwrap();
        to.read_to_end(&mut Vec::new()).unwrap();
    }
}

struct Report(Option<TcpStream>);

impl Report {
    fn frames(&mut self, frames: u64) {
        if let Some(to) = &mut self.0 {
            let text = format!(
                "frame={frames}\nout_time_us={}\nprogress=continue\n",
                frames * 41_667
            );
            write!(to, "{:x}\r\n{text}\r\n", text.len()).unwrap();
        }
    }
}

fn connect(url: &str) -> (TcpStream, String, String) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    (
        TcpStream::connect(host).unwrap(),
        host.into(),
        format!("/{path}"),
    )
}

struct Scripted(Arc<dyn Fn(Ffmpeg) + Send + Sync>);

impl Starter for Scripted {
    fn start(&self, _ctx: &Context, argv: &[String], _dir: &str) -> Result<Arc<dyn Process>> {
        let ffmpeg = Ffmpeg::new(argv);
        let process = ffmpeg.script.clone();
        let script = self.0.clone();
        std::thread::spawn(move || script(ffmpeg));
        Ok(process)
    }
}

struct Server {
    /// The pieces sent early: to whole requests, and to ranges.
    told: Arc<[AtomicUsize; 2]>,
    engine: Arc<Engine>,
    manager: Arc<session::Manager>,
}

impl Server {
    fn scripted(script: impl Fn(Ffmpeg) + Send + Sync + 'static) -> Option<Server> {
        Server::new("ffmpeg", PATIENCE, Arc::new(Scripted(Arc::new(script))))
    }

    fn new(ffmpeg: &str, patience: Duration, starter: Arc<dyn Starter>) -> Option<Server> {
        let corpus = corpus_dir()?;
        let cache = store::Cache::new(store::Config {
            storage: "memory".into(),
            logger: Some(Logger::discard()),
            ..Default::default()
        });
        let cache = Arc::new(cache.unwrap());
        let loopback = Arc::new(loopback::Server::new().unwrap());
        let manager = session::Manager::new(session::Config {
            ffmpeg: ffmpeg.into(),
            cache: Some(cache.clone()),
            inits: Some(Arc::new(initcache::Memory::default())),
            ffmpeg_version: "fake".into(),
            segment_timeout: patience,
            starter: Some(starter),
            loopback: Some(loopback.clone() as Arc<dyn session::Registrar>),
            logger: Some(Logger::discard()),
            ..Default::default()
        });
        let manager = manager.unwrap();
        let source = Arc::new(crate::source::DirSource::new(corpus));
        let mut engine = Engine::new(source, 4000).unwrap();
        engine.set_logger(Logger::discard());
        engine.set_transcode(TranscodeRuntime {
            manager: manager.clone(),
            loopback,
            cache,
        });
        let engine = Arc::new(engine);
        Some(Server {
            told: Arc::default(),
            engine,
            manager,
        })
    }

    /// Asks as a player does. Returns the response, and the bytes that the
    /// player got before it.
    fn play(&self, path: &str) -> (Response, Vec<u8>) {
        self.play_from(path, None)
    }

    /// `at`: the bytes that the player has already.
    fn play_from(&self, path: &str, at: Option<usize>) -> (Response, Vec<u8>) {
        let early = Arc::new(Mutex::new(Vec::new()));
        let pieces = early.clone();
        let told = self.told.clone();
        let mut request = Request {
            method: "GET".into(),
            path: path.into(),
            viewer: "anna".into(),
            on_wait: Some(Arc::new(move |piece| {
                assert_eq!(piece.status, 200);
                told[usize::from(at.is_some())].fetch_add(1, Ordering::SeqCst);
                pieces.lock().unwrap().extend(piece.body);
            })),
            ..Default::default()
        };
        if let Some(at) = at {
            request.headers.insert("range", format!("bytes={at}-"));
        }
        let response = self.engine.handle_request(&request);
        let early = std::mem::take(&mut *early.lock().unwrap());
        (response, early)
    }

    fn close(self) {
        self.manager.close(&Context::background()).unwrap();
    }
}

fn text(response: &Response) -> String {
    String::from_utf8_lossy(&response.body).into_owned()
}

/// Finding 69 of the iPad test: a 4K film on a server without hardware
/// conversion. ffmpeg needed more than 30 s for one segment and was making it
/// all the time.
#[test]
fn a_slow_conversion_gives_the_segment_late() {
    let server = Server::scripted(|ffmpeg| {
        let mut report = ffmpeg.report();
        for tenth in 0..35 {
            report.frames(tenth);
            if !ffmpeg.script.pass(PATIENCE / 10) {
                return;
            }
        }
        ffmpeg.upload_first_segment();
    });
    let Some(server) = server else { return };
    let started = Instant::now();
    let (response, early) = server.play(SEGMENT);
    assert_eq!((response.status, text(&response).as_str()), (200, "late"));
    assert!(started.elapsed() > PATIENCE * 3);
    assert!(!early.is_empty(), "silent for {:?}", started.elapsed());
    for packet in early.chunks(188) {
        assert_eq!((packet.len(), &packet[..3]), (188, &[0x47, 0x1f, 0xff][..]));
    }
    server.close();
}

/// AVPlayer counts every byte it got, also those that were sent early. When the
/// line breaks it asks for the rest from that count on.
#[test]
fn a_range_continues_an_answer_that_began_early() {
    let told: Arc<[AtomicUsize; 2]> = Arc::default();
    let heard = |who: usize, told: &[AtomicUsize; 2]| told[who].load(Ordering::SeqCst) > 0;
    let script_told = told.clone();
    let server = Server::scripted(move |ffmpeg| {
        let mut report = ffmpeg.report();
        let mut frames = 0;
        while !heard(1, &script_told) {
            frames += 1;
            report.frames(frames);
            if !ffmpeg.script.pass(PATIENCE / 10) {
                return;
            }
        }
        ffmpeg.upload_first_segment();
    });
    let Some(mut server) = server else { return };
    server.told = told.clone();
    // Cut while nothing but these bytes had come: silence is what a player
    // drops, so the answer begins at once again. It is whole, as a server may
    // answer a range, and the player skips what it has.
    let (cut, second) = std::thread::scope(|requests| {
        let cut = requests.spawn(|| server.play(SEGMENT));
        while !heard(0, &told) && !cut.is_finished() {
            std::thread::yield_now();
        }
        let second = requests.spawn(|| server.play_from(SEGMENT, Some(188)));
        (cut.join().unwrap(), second.join().unwrap())
    });
    let whole = |(response, early): (Response, Vec<u8>)| {
        assert_eq!(response.status, 200);
        assert!(!early.is_empty());
        [early, response.body].concat()
    };
    let got = whole(cut);
    assert_eq!(whole(second), got);
    for at in [1, 188, got.len() - 4, got.len() - 3] {
        let (rest, early) = server.play_from(SEGMENT, Some(at));
        assert_eq!((rest.status, early.len()), (206, 0));
        assert_eq!(rest.body, got[at..], "from {at}");
    }
    let (again, early) = server.play(SEGMENT);
    assert_eq!((again.status, early.len()), (200, 0));
    assert_eq!(again.body, got);
    server.close();
}

/// After a seek ffmpeg decodes from the keyframe before the place and reports
/// nothing until its first output. That it takes more of the source shows that
/// it goes on.
#[test]
fn decoding_up_to_the_place_is_progress() {
    let server = Server::scripted(|ffmpeg| {
        for tenth in 0..25 {
            ffmpeg.read(tenth * 1000, 1000);
            if !ffmpeg.script.pass(PATIENCE / 10) {
                return;
            }
        }
        ffmpeg.upload_first_segment();
    });
    let Some(server) = server else { return };
    let (response, _) = server.play(SEGMENT);
    assert_eq!((response.status, text(&response).as_str()), (200, "late"));
    server.close();
}

/// Reports go on while an encoder hangs, always with the same frame. The
/// player hears nothing before the error, so the error has its status.
#[test]
fn a_hung_conversion_ends_the_wait() {
    let server = Server::scripted(|ffmpeg| {
        let mut report = ffmpeg.report();
        ffmpeg.read(0, 1000);
        while ffmpeg.script.pass(PATIENCE / 10) {
            report.frames(7);
        }
    });
    let Some(server) = server else { return };
    let started = Instant::now();
    let (response, early) = server.play(SEGMENT);
    assert_eq!((response.status, early.len()), (503, 0));
    assert_eq!(response.headers["retry-after"], "2");
    assert!(started.elapsed() >= PATIENCE);
    server.close();
}

/// It worked for a while first, so the answer had begun.
#[test]
fn a_conversion_that_hangs_later_ends_the_wait() {
    let server = Server::scripted(|ffmpeg| {
        let mut report = ffmpeg.report();
        let mut frames = 0;
        while ffmpeg.script.pass(PATIENCE / 10) {
            frames = (frames + 1).min(22);
            report.frames(frames);
        }
    });
    let Some(server) = server else { return };
    let (response, early) = server.play(SEGMENT);
    assert_eq!((response.status, early.is_empty()), (503, false));
    server.close();
}

#[test]
fn a_conversion_that_dies_ends_the_wait() {
    let server = Server::scripted(|ffmpeg| {
        ffmpeg.report().frames(1);
        ffmpeg.script.pass(PATIENCE / 10);
        ffmpeg.script.exit(Some(Error::new("exit status 1")));
    });
    let Some(server) = server else { return };
    let (response, _) = server.play(SEGMENT);
    assert_eq!(response.status, 502);
    server.close();
}

const MASTER: &str = "/hlsfmp4/avc_aac.mp4/master-v1-a1-qh0r0.m3u8";

fn is_refused(response: &Response) -> bool {
    let why = response.status_error.as_ref();
    let refused = why.is_some_and(|err| err.is(&session::ERR_REFUSED));
    assert_eq!(response.status, 502, "{}", text(response));
    refused
}

/// The real ffmpeg with `edit` applied to its arguments, and how often it ran.
fn edited_ffmpeg(
    edit: impl Fn(&mut Vec<String>, usize) + Send + Sync + 'static,
) -> (Option<Server>, Arc<AtomicUsize>) {
    struct Edited<F>(F, Arc<AtomicUsize>);
    impl<F: Fn(&mut Vec<String>, usize) + Send + Sync> Starter for Edited<F> {
        fn start(&self, ctx: &Context, argv: &[String], dir: &str) -> Result<Arc<dyn Process>> {
            let mut argv = argv.to_vec();
            (self.0)(&mut argv, self.1.fetch_add(1, Ordering::SeqCst));
            crate::transcode::proc::exec_starter().start(ctx, &argv, dir)
        }
    }
    let runs = Arc::new(AtomicUsize::new(0));
    let found = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output();
    if !found.is_ok_and(|found| found.status.success()) {
        eprintln!("no ffmpeg: skipped");
        return (None, runs);
    }
    let starter = Arc::new(Edited(edit, runs.clone()));
    let server = Server::new("ffmpeg", Duration::from_secs(20), starter);
    (server, runs)
}

/// The size that x264 refused before kownip made every size even (a film of
/// 720x405).
fn odd_size(argv: &mut Vec<String>) {
    let filter = argv.iter().position(|arg| arg == "-vf").unwrap() + 1;
    argv[filter] = "scale=321:181,format=yuv420p".into();
}

#[test]
fn a_film_the_encoder_refuses_is_refused_at_once_and_from_then_on() {
    let _slot = crate::test_support::child_slot();
    let (server, runs) = edited_ffmpeg(|argv, _| odd_size(argv));
    let Some(server) = server else { return };
    assert_eq!(server.play(MASTER).0.status, 200);
    assert!(is_refused(&server.play(INIT).0));
    assert_eq!(runs.load(Ordering::SeqCst), 2, "a second run confirms it");
    for path in [INIT, FMP4, SEGMENT, MASTER] {
        assert!(is_refused(&server.play(path).0), "{path}");
    }
    assert_eq!(runs.load(Ordering::SeqCst), 2, "no more tries");
    // A new session finds out for itself.
    server.engine.release("anna");
    assert_eq!(server.play(MASTER).0.status, 200);
    server.close();
}

#[test]
fn a_failure_that_passes_is_not_a_refusal() {
    let _slot = crate::test_support::child_slot();
    let (server, runs) = edited_ffmpeg(|argv, run| {
        if run == 0 {
            odd_size(argv);
        }
    });
    let Some(server) = server else { return };
    assert!(!is_refused(&server.play(FMP4).0));
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert_eq!(server.play(MASTER).0.status, 200);
    server.close();
}

/// The real ffmpeg, held to half the speed of the film: 8 s for a segment. What
/// the player gets, with the bytes sent early, is a segment like any other.
#[test]
fn real_ffmpeg_slower_than_the_film() {
    struct HalfSpeed;
    impl Starter for HalfSpeed {
        fn start(&self, ctx: &Context, argv: &[String], dir: &str) -> Result<Arc<dyn Process>> {
            let mut argv = argv.to_vec();
            let input = argv.iter().position(|arg| arg == "-i").unwrap();
            argv.splice(input..input, ["-readrate", "0.5"].map(String::from));
            crate::transcode::proc::exec_starter().start(ctx, &argv, dir)
        }
    }
    let _encoder = crate::test_support::serial_slot("real-encoder");
    let _slot = crate::test_support::child_slot();
    let found = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output();
    if found.is_err() {
        return;
    }
    let patience = Duration::from_secs(30);
    let Some(server) = Server::new("ffmpeg", patience, Arc::new(HalfSpeed)) else {
        return;
    };
    let get = |path| {
        let (response, early) = server.play(path);
        assert_eq!(response.status, 200, "{path}: {}", text(&response));
        assert!(!early.is_empty(), "{path}");
        let got = [early, response.body].concat();
        let half = got.len() / 2;
        let (rest, _) = server.play_from(path, Some(half));
        assert!(rest.body == got[half..], "{path}");
        got
    };
    let (ts, init, fmp4) = std::thread::scope(|requests| {
        let [ts, init, fmp4] = [SEGMENT, INIT, FMP4].map(|path| requests.spawn(move || get(path)));
        (
            ts.join().unwrap(),
            init.join().unwrap(),
            fmp4.join().unwrap(),
        )
    });
    assert_eq!(&init[4..8], b"ftyp");
    assert_eq!(init.windows(4).filter(|name| name == b"ftyp").count(), 1);
    let frames = frames(&ts);
    assert!(frames > 90, "4 s of film: {frames}");
    assert_eq!(self::frames(&[init, fmp4].concat()), frames);
    server.close();
}

/// The video frames that ffmpeg decodes from `media`, which must have no error.
fn frames(media: &[u8]) -> usize {
    let file = std::env::temp_dir().join(format!("kownip-slow-{}", std::process::id()));
    std::fs::write(&file, media).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&file)
        .args(["-map", "0:v", "-f", "framecrc", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    let lines = String::from_utf8(out.stdout).unwrap();
    lines.lines().filter(|line| !line.starts_with('#')).count()
}
