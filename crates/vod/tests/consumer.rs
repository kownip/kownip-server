//! The embedding test for the public `vod` API: a separate crate that can name
//! only `vod`'s public items.
//!
//! Unlike the tests in `src/api/*_tests.rs`, this file deliberately
//! builds its own `Source`/`File`
//! and opens its own index database, so the public surface is exercised the way
//! a media server uses it. The byte-oracle test at the bottom compares the
//! public output with recordings captured from the Go implementation
//! (`testdata/probe` and the handler snapshots).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use vod::api::{
    new, Engine, Hooks, IndexDialect, LoadEvent, MediaInfo, Options, Request, Response, Target,
    ERR_CLOSE_TIMEOUT, ERR_NOT_FOUND, MODE_REMUX, PACKAGER_FMP4, PACKAGER_MPEGTS, PACKAGER_WEBM,
    PROTOCOL_DASH, PROTOCOL_HLS, TRACK_AUDIO,
};
use vod::context::Context;
use vod::database::Database;
use vod::error::Error;
use vod::gotime::Time;
use vod::test_support::json_numbers_as_f64;
use vod::{File, Id, Source};

/// corpusDir resolves the repository corpus, two levels above this crate.
fn corpus_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("VOD_TEST_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/files"));
    dir.join("avc_aac.mp4").is_file().then_some(dir)
}

/// corpusSource is a media server's own Source: the test implements the public
/// interface rather than using `DirSource`.
/// `""`, `.`, `..` and anything that is not a base name are not found.
struct CorpusSource {
    root: PathBuf,
}

impl Source for CorpusSource {
    fn open(&self, _ctx: &Context, id: &Id) -> vod::error::Result<Box<dyn File>> {
        let name = id.as_bytes();
        if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
            return Err(ERR_NOT_FOUND.clone());
        }
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            self.root.join(std::ffi::OsStr::from_bytes(name))
        };
        #[cfg(not(unix))]
        let path = self.root.join(String::from_utf8_lossy(name).into_owned());
        let file = std::fs::File::open(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ERR_NOT_FOUND.clone()
            } else {
                Error::from_io(&error)
            }
        })?;
        let metadata = file.metadata().map_err(|error| Error::from_io(&error))?;
        Ok(Box::new(OsFile {
            file,
            size: metadata.len() as i64,
            mod_time: metadata.modified().map(Time::from).unwrap_or_default(),
        }))
    }
}

/// A file plus the size and mtime the media server captured at open time.
struct OsFile {
    file: std::fs::File,
    size: i64,
    mod_time: Time,
}

impl File for OsFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if off < 0 {
            return (0, Some(Error::new("readat: negative offset")));
        }
        #[cfg(unix)]
        let result = {
            use std::os::unix::fs::FileExt;
            self.file.read_at(buf, off as u64)
        };
        #[cfg(not(unix))]
        let result = {
            use std::os::windows::fs::FileExt;
            self.file.seek_read(buf, off as u64)
        };
        match result {
            Ok(n) if n < buf.len() => (n, Some(vod::error::EOF.clone())),
            Ok(n) => (n, None),
            Err(error) => (0, Some(Error::from_io(&error))),
        }
    }

    fn close(&self) -> vod::error::Result<()> {
        Ok(())
    }

    fn size(&self) -> i64 {
        self.size
    }

    fn mod_time(&self) -> Time {
        self.mod_time
    }

    fn version(&self) -> String {
        format!("{}-{}", self.size, self.mod_time.unix_nano())
    }
}

fn engine_over(source: Arc<dyn Source>, options: Options) -> Engine {
    new(Options {
        source: Some(source),
        close_timeout: Duration::from_secs(1),
        ..options
    })
    .expect("vod engine")
}

/// serveLocal sends one request through the handler and returns the response.
fn serve_local(engine: &Engine, target: &str) -> Response {
    engine.handler().handle(&Request {
        method: "GET".into(),
        path: target.into(),
        ..Default::default()
    })
}

fn status(engine: &Engine, target: &str) -> u16 {
    serve_local(engine, target).status
}

/// Close must succeed, and the one tolerated error is
/// ErrCloseTimeout (a lease outlived the timeout and was force-closed).
fn close_engine(engine: &Engine) {
    match engine.close() {
        Ok(()) => {}
        Err(error) if error.is(&ERR_CLOSE_TIMEOUT) => {}
        Err(error) => panic!("Close: {error}"),
    }
}

// ---------------------------------------------------------------------------
// TestHeadersFromWire (out-of-module embedding: the public header contract)
// ---------------------------------------------------------------------------

/// An out-of-module consumer builds `Request::headers` from the `(name, value)`
/// lines its own HTTP front end parsed. Collecting must keep every value in
/// wire order so `get` returns the *first* one. Collecting with set semantics made
/// the last `Authorization` win, which flips an accept to a reject.
#[test]
fn request_headers_for_embedding() {
    let wire: &[(&str, &[u8])] = &[
        ("Authorization", b"Bearer first"),
        ("Range", b"bytes=0-0"),
        ("authorization", b"Bearer second"),
        ("X-Raw", b"caf\xff.mp4"),
    ];
    let headers: vod::api::Headers = wire.iter().map(|(name, value)| (*name, *value)).collect();
    assert_eq!(headers.get("authorization"), Some(&b"Bearer first"[..]));
    let all: Vec<&[u8]> = headers.get_all("AUTHORIZATION").collect();
    assert_eq!(all, vec![&b"Bearer first"[..], &b"Bearer second"[..]]);
    assert_eq!(headers.get("range"), Some(&b"bytes=0-0"[..]));
    // obs-text survives: an Authorizer compares bytes, not text.
    assert_eq!(headers.get("x-raw"), Some(&b"caf\xff.mp4"[..]));
    assert_eq!(headers.get_str("x-raw"), None);

    // `insert` is still `Header.Set` when a caller means to replace.
    let mut headers = headers;
    headers.insert("authorization", "Bearer third");
    assert_eq!(headers.get("authorization"), Some(&b"Bearer third"[..]));
    assert_eq!(headers.get_all("authorization").count(), 1);
}

/// A panic in the request hook must not reach the server or swallow the
/// request line.
#[test]
fn panicking_request_hook_is_recovered() {
    let Some(root) = corpus_dir() else {
        eprintln!("skipping panicking_request_hook_is_recovered: corpus not built");
        return;
    };
    let lines = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let sink = lines.clone();
    let logger = vod::transcode::log::Logger::new(Arc::new(move |level: &str, message: &str| {
        sink.lock()
            .unwrap()
            .push((level.to_string(), message.to_string()));
    }));
    let engine = engine_over(
        Arc::new(CorpusSource { root }),
        Options {
            hooks: Hooks {
                on_request: Some(Arc::new(|_| panic!("boom"))),
                ..Default::default()
            },
            logger: Some(logger),
            ..Default::default()
        },
    );
    let handler = engine.handler();
    let request = Request {
        method: "GET".into(),
        path: "/hls/avc_aac.mp4/master.m3u8".into(),
        ..Default::default()
    };
    assert_eq!(handler.handle(&request).status, 200);
    let lines = lines.lock().unwrap();
    assert!(
        lines
            .iter()
            .any(|(level, message)| level == "WARN" && message.contains("OnRequest hook panic")),
        "the recovered panic is logged: {lines:?}"
    );
    assert!(
        lines.iter().any(
            |(_, message)| message.contains("video: request") && message.contains("status=200")
        ),
        "the request line still goes out: {lines:?}"
    );
    drop(lines);
    close_engine(&engine);
}

// ---------------------------------------------------------------------------
// TestProbePublicAPI
// ---------------------------------------------------------------------------
#[test]
fn probe_public_api() {
    let Some(root) = corpus_dir() else {
        eprintln!("skipping probe_public_api: corpus not built");
        return;
    };
    let engine = engine_over(Arc::new(CorpusSource { root }), Options::default());
    let ctx = Context::background();

    let info = engine.probe(&ctx, "avc_aac_2audio.mp4").expect("Probe MP4");
    assert_eq!(info.container, "mp4", "MP4 container");
    let audio = info
        .tracks
        .iter()
        .filter(|track| track.track_type == TRACK_AUDIO)
        .count();
    assert_eq!(audio, 2, "MP4 audio tracks");

    let mkv = engine.probe(&ctx, "avc_aac.mkv").expect("Probe MKV");
    assert_eq!(mkv.container, "matroska", "MKV container");
    assert_eq!(mkv.tracks.len(), 2, "MKV tracks");

    let error = engine.probe(&ctx, "nope.mp4").expect_err("missing Probe");
    assert!(
        error.is(&ERR_NOT_FOUND),
        "missing Probe error = {error}, want ErrNotFound"
    );
    close_engine(&engine);
}

// ---------------------------------------------------------------------------
// TestTargetsAndLocations
// ---------------------------------------------------------------------------

fn target(protocol: &str, packager: &str, video: i64, audio: i64, only: bool) -> Target {
    Target {
        protocol: protocol.into(),
        packager: packager.into(),
        video,
        audio,
        only_selected: only,
        ..Default::default()
    }
}

/// Walks every supported (protocol, packager) pair on a file each one can
/// serve, asking CanServe and building the manifest path with Location.
#[test]
fn targets_and_locations() {
    let Some(root) = corpus_dir() else {
        eprintln!("skipping targets_and_locations: corpus not built");
        return;
    };
    let engine = engine_over(Arc::new(CorpusSource { root }), Options::default());
    let ctx = Context::background();
    let avc = engine.probe(&ctx, "avc_aac_2audio.mp4").expect("Probe avc");
    let vp9 = engine.probe(&ctx, "vp9_opus.mkv").expect("Probe vp9");

    let cases: [(&MediaInfo, Target); 4] = [
        (&avc, target(PROTOCOL_HLS, PACKAGER_MPEGTS, 1, 1, true)),
        (&avc, target(PROTOCOL_HLS, PACKAGER_FMP4, 1, 1, true)),
        (&avc, target(PROTOCOL_DASH, PACKAGER_FMP4, 0, 2, false)),
        (&vp9, target(PROTOCOL_DASH, PACKAGER_WEBM, 0, 0, false)),
    ];
    for (info, target) in cases {
        let label = format!("{}+{}", target.protocol, target.packager);
        let verdict = engine
            .can_serve(info, &target)
            .unwrap_or_else(|error| panic!("CanServe {label}: {error}"));
        assert!(verdict.ok, "{label}: verdict {verdict:?}, want OK");
        assert_eq!(verdict.mode, MODE_REMUX, "{label}: mode");
        let location = engine
            .location(&info.id, &target)
            .unwrap_or_else(|error| panic!("Location {label}: {error}"));
        assert!(!location.is_empty(), "{label}: empty Location");
        assert!(
            !location.starts_with('/'),
            "{label}: Location {location:?} must be relative"
        );
        assert_eq!(
            status(&engine, &format!("/{location}")),
            200,
            "{label}: GET /{location}"
        );
    }
    close_engine(&engine);
}

// ---------------------------------------------------------------------------
// TestInvalidateAfterReplace
// ---------------------------------------------------------------------------

/// Proves the public invalidate path observes a replaced file without
/// restarting the engine.
#[test]
fn invalidate_after_replace() {
    let Some(root) = corpus_dir() else {
        eprintln!("skipping invalidate_after_replace: corpus not built");
        return;
    };
    let work = tempfile::tempdir().expect("tempdir");
    let item = work.path().join("item.mp4");
    std::fs::copy(root.join("avc_aac.mp4"), &item).expect("copy avc_aac");

    let loads = Arc::new(AtomicUsize::new(0));
    let sink = loads.clone();
    let engine = engine_over(
        Arc::new(CorpusSource {
            root: work.path().to_path_buf(),
        }),
        Options {
            hooks: Hooks {
                on_load: Some(Arc::new(move |_: &LoadEvent| {
                    sink.fetch_add(1, Ordering::SeqCst);
                })),
                ..Default::default()
            },
            ..Default::default()
        },
    );

    let before = serve_local(&engine, "/hls/item.mp4/master.m3u8");
    assert_eq!(before.status, 200, "before");

    std::fs::copy(root.join("hevc_aac.mp4"), &item).expect("replace with hevc_aac");
    engine.invalidate("item.mp4");

    let after = serve_local(&engine, "/hls/item.mp4/master.m3u8");
    assert_eq!(after.status, 200, "after");
    assert_ne!(
        before.body, after.body,
        "master body did not change after replacing the file and Invalidate"
    );
    assert!(
        loads.load(Ordering::SeqCst) >= 2,
        "load events = {}, want at least 2 (before and after Invalidate)",
        loads.load(Ordering::SeqCst)
    );
    close_engine(&engine);
}

// ---------------------------------------------------------------------------
// TestIndexDBFromConsumer
// ---------------------------------------------------------------------------

/// Proves `Options.IndexDB` works from another crate: the caller opens the
/// database with its own driver, vod owns only the table.
#[test]
fn index_db_from_consumer() {
    let Some(root) = corpus_dir() else {
        eprintln!("skipping index_db_from_consumer: corpus not built");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let database = Arc::new(
        Database::sqlite(dir.path().join("index.db")).expect("open sqlite index database"),
    );

    let new_indexed = || {
        let (sender, receiver) = mpsc::channel::<LoadEvent>();
        let engine = engine_over(
            Arc::new(CorpusSource { root: root.clone() }),
            Options {
                index_db: Some(database.clone()),
                index_dialect: IndexDialect::Sqlite,
                hooks: Hooks {
                    on_load: Some(Arc::new(move |event: &LoadEvent| {
                        // The engine fires the hook on its own thread; a
                        // closed receiver just drops the event.
                        let _ = sender.send(event.clone());
                    })),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        (engine, receiver)
    };
    let wait_load = |receiver: &mpsc::Receiver<LoadEvent>| {
        receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("no load event")
    };

    let (cold, cold_loads) = new_indexed();
    assert_eq!(status(&cold, "/hls/avc_aac.mkv/master.m3u8"), 200, "cold");
    let event = wait_load(&cold_loads);
    assert_eq!(event.source, "parse", "cold load source");
    assert!(event.index_saved, "cold load must save the index");

    let (warm, warm_loads) = new_indexed();
    assert_eq!(status(&warm, "/hls/avc_aac.mkv/master.m3u8"), 200, "warm");
    let event = wait_load(&warm_loads);
    assert_eq!(event.source, "index", "warm load source");

    close_engine(&warm);
    close_engine(&cold);
}

// ---------------------------------------------------------------------------
// Byte oracles: the public output against recordings from the Go build.
// ---------------------------------------------------------------------------

/// The public API must produce the bytes Go produced for the same requests.
/// The recordings are plain files captured from the Go implementation (see
/// `tests/capture_goldens.sh` and `testdata/snapshots/index.json`), so this is
/// an oracle independent of this crate's own writers.
#[test]
fn public_output_matches_go_recordings() {
    let Some(root) = corpus_dir() else {
        eprintln!("skipping public_output_matches_go_recordings: corpus not built");
        return;
    };
    // The Go server ignores MP4 edit lists; so must the engine compared with it.
    let engine = engine_over(
        Arc::new(CorpusSource { root }),
        Options {
            ignore_edit_list: true,
            ..Options::default()
        },
    );
    let ctx = Context::background();

    // The version is the File's (size, mtime) fingerprint, which a golden must
    // not depend on.
    let mut info = engine
        .probe(&ctx, "avc_aac_2audio.mp4")
        .expect("Probe avc_aac_2audio");
    info.version = "normalised".into();
    let got = serde_json::to_value(&info).expect("encode MediaInfo");
    let mut golden: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/probe/avc_aac_2audio.mp4.json")).unwrap();
    // The golden is the default (edit list honoured) probe, and the recording
    // has no last frame starts. The edit list of each AAC track cuts its 1024
    // priming samples; ignored, they stay on the timeline, so the last frame
    // starts 1024 ticks later.
    for track in golden["tracks"].as_array_mut().unwrap() {
        if track["codec"].as_str().unwrap().starts_with("mp4a") {
            let ticks = &mut track["last_frame_start"]["at"]["ticks"];
            *ticks = (ticks.as_i64().unwrap() + 1024).into();
        }
    }
    assert_eq!(
        json_numbers_as_f64(got),
        json_numbers_as_f64(golden),
        "MediaInfo JSON differs from the recording"
    );

    let recordings: [(&str, &[u8]); 3] = [
        (
            "/hls/avc_aac_2audio.mp4/master.m3u8",
            include_bytes!("../testdata/snapshots/bodies/hls/avc_aac_2audio.mp4/master.m3u8"),
        ),
        (
            "/dash/avc_aac_2audio.mp4/manifest.mpd",
            include_bytes!("../testdata/snapshots/bodies/dash/avc_aac_2audio.mp4/manifest.mpd"),
        ),
        (
            "/hlsfmp4/avc_aac_2audio.mp4/master.m3u8",
            include_bytes!("../testdata/snapshots/bodies/hlsfmp4/avc_aac_2audio.mp4/master.m3u8"),
        ),
    ];
    for (path, want) in recordings {
        let response = serve_local(&engine, path);
        assert_eq!(response.status, 200, "{path}: status");
        assert_eq!(
            response.body, want,
            "{path}: body differs from the Go recording"
        );
    }

    close_engine(&engine);
}
