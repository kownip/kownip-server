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
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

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
        Some(Server { engine, manager })
    }

    fn play(&self, path: &str) -> Response {
        self.engine.handle_request(&Request {
            method: "GET".into(),
            path: path.into(),
            ..Default::default()
        })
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
    let response = server.play(SEGMENT);
    assert_eq!((response.status, text(&response).as_str()), (200, "late"));
    assert!(started.elapsed() > PATIENCE * 3);
    server.close();
}
