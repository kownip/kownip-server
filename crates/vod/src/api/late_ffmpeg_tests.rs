//! An ffmpeg that does not answer in time when the engine starts. The stand-in
//! prints its own listings, so nothing here depends on an installed ffmpeg.
use super::engine::*;
use super::types::*;
use crate::database::{Database, Dialect};
use crate::transcode::child::write_program;
use crate::transcode::{ffargs, session};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Far more than a retry takes. A test ends as soon as it sees what it waits
/// for.
const PLENTY: Duration = Duration::from_secs(60);

struct StandIn {
    dir: tempfile::TempDir,
}

impl StandIn {
    /// Answers like an ffmpeg with `encoders`. While `hang` exists it does not
    /// answer at all. Each launch adds a line to `launches`.
    fn new(encoders: &[&str], before_answer: &str) -> StandIn {
        let dir = tempfile::tempdir().expect("dir");
        let list = |flags: &str, names: &[&str]| -> String {
            let lines = names.iter().map(|name| format!("echo ' {flags} {name} x'"));
            lines.collect::<Vec<_>>().join("; ")
        };
        let at = |name: &str| dir.path().join(name).display().to_string();
        let script = format!(
            "echo \"$2\" >> '{launches}'\n\
             while [ -e '{hang}' ]; do sleep 0.05; done\n\
             {before_answer}\n\
             case \"$2\" in\n\
             -version) echo 'ffmpeg version stand-in';;\n\
             -encoders) {encoders};;\n\
             -decoders) {decoders};;\n\
             -filters) {filters};;\n\
             *) exit 1;;\n\
             esac",
            launches = at("launches"),
            hang = at("hang"),
            encoders = list("V.....", encoders),
            decoders = list("V.....", &["h264", "hevc", "av1", "vp8", "vp9", "aac"]),
            filters = list("...", &["scale", "overlay", "format"]),
        );
        write_program(&dir.path().join("ffmpeg"), &script);
        StandIn { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn hang(&self) {
        std::fs::write(self.path("hang"), "").expect("hang");
    }

    fn answer(&self) {
        std::fs::remove_file(self.path("hang")).expect("answer");
    }

    fn launches(&self) -> usize {
        std::fs::read_to_string(self.path("launches")).map_or(0, |text| text.lines().count())
    }

    fn engine(&self, patience: Patience) -> crate::error::Result<Engine> {
        self.engine_with(patience, Options::default())
    }

    fn engine_with(&self, patience: Patience, more: Options) -> crate::error::Result<Engine> {
        let options = Options {
            root: self.dir.path().display().to_string(),
            transcode: TranscodeOptions {
                ffmpeg_path: self.path("ffmpeg").display().to_string(),
                work_dir: self.path("work").display().to_string(),
                hw_accel: HW_ACCEL_NONE.into(),
                ..Default::default()
            },
            ..more
        };
        new_with(options, patience)
    }
}

/// The start gives up soon, a later attempt does not.
fn soon() -> Patience {
    Patience {
        start: Duration::from_millis(200),
        later: PLENTY,
        pause: Duration::from_millis(50),
        longest_pause: Duration::from_millis(50),
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + PLENTY;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn converts(engine: &Engine) -> bool {
    engine.capabilities().transcode.is_some()
}

/// Four launches that each keep to the limit, and together do not.
#[test]
fn each_launch_has_its_own_time() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "sleep 1.3");
    let limit = Duration::from_secs(5);
    let started = Instant::now();
    let info = ffargs::detect(
        &crate::context::Context::background(),
        &ffmpeg.path("ffmpeg").display().to_string(),
        limit,
    )
    .expect("an answer");
    assert!(started.elapsed() > limit, "the launches were not slow");
    assert!(info.encoders.contains("libx264"));
}

#[test]
fn an_ffmpeg_that_was_slow_at_the_start_converts_later() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("an engine without conversion");
    assert!(!converts(&engine));
    assert!(!engine.handler_converts());

    ffmpeg.answer();
    until("conversion never came", || converts(&engine));
    assert!(engine.handler_converts());
    engine.close().expect("close");
}

#[test]
fn a_setting_changed_while_ffmpeg_is_silent_is_kept() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    let wanted = HWSettings {
        accel: HW_ACCEL_SMART.into(),
        max_sessions: 3,
        ..Default::default()
    };
    engine.set_hardware(&wanted).expect("kept for later");
    ffmpeg.answer();
    until("conversion never came", || converts(&engine));
    assert_eq!(
        engine.hardware_mode(),
        Some((HW_ACCEL_SMART.to_string(), 3))
    );
    engine.close().expect("close");
}

#[test]
fn an_ffmpeg_that_cannot_convert_is_refused_at_once() {
    let ffmpeg = StandIn::new(&["aac"], "");
    let patience = Patience {
        start: PLENTY,
        ..soon()
    };
    let error = ffmpeg.engine(patience).err().expect("refused");
    assert!(error.message().contains("libx264"), "{}", error.message());
}

#[test]
fn a_late_no_is_a_no() {
    let ffmpeg = StandIn::new(&["aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    ffmpeg.answer();
    until("the question stayed open", || !engine.asks_ffmpeg());
    let launches = ffmpeg.launches();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ffmpeg.launches(), launches, "it was asked again");
    assert!(!converts(&engine));
    let refused = engine.set_hardware(&HWSettings::default()).err();
    assert!(refused.expect("off").is(&ERR_TRANSCODE_OFF));
}

#[test]
fn close_ends_the_wait_for_an_answer() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    // The second launch is the later attempt, which may take a minute.
    until("no later attempt", || ffmpeg.launches() > 1);
    let started = Instant::now();
    engine.close().expect("close");
    assert!(started.elapsed() < PLENTY / 2, "close waited for ffmpeg");
    assert!(!engine.asks_ffmpeg());
    ffmpeg.answer();
    assert!(!converts(&engine));
    assert!(!ffmpeg.path("work").exists(), "a transcoder was built");
}

/// Options with a logger that calls `hook` with each line.
fn logged(hook: impl Fn(&str) + Send + Sync + 'static) -> Options {
    Options {
        logger: Some(session::Logger::new(Arc::new(move |_, line| hook(line)))),
        ..Default::default()
    }
}

/// The line that a transcoder logs as the last step of its build.
const BUILT: &str = "transcode enabled";

/// Options that stop the first build at its last step. The receiver hears of
/// it, and a word to the sender (or its end) lets the build go on.
fn held_build() -> (Options, Receiver<()>, Sender<()>) {
    let (at_the_step, reached) = channel();
    let (go_on, wait) = channel::<()>();
    let once = Mutex::new(Some((at_the_step, wait)));
    let options = logged(move |line| {
        if line.starts_with(BUILT) {
            let first = once.lock().unwrap().take();
            if let Some((at_the_step, wait)) = first {
                let _ = at_the_step.send(());
                let _ = wait.recv();
            }
        }
    });
    (options, reached, go_on)
}

/// The engine's database, and a second connection that can lock it.
fn database(ffmpeg: &StandIn) -> (Arc<Database>, rusqlite::Connection) {
    let path = ffmpeg.path("index.db");
    let own = rusqlite::Connection::open(&path).expect("open");
    own.busy_timeout(Duration::from_millis(20)).expect("limit");
    let other = rusqlite::Connection::open(&path).expect("open");
    let db = Arc::new(Database::from_sqlite(own));
    // The tables are there already, as on every start but the first.
    crate::indexstore::Store::new(db.clone()).expect("index tables");
    new_init_cache(Some(&db), Some(Dialect::SQLite), None).expect("init tables");
    (db, other)
}

fn with_database(db: Arc<Database>, options: Options) -> Options {
    Options {
        index_db: Some(db),
        index_dialect: IndexDialect::Sqlite,
        ..options
    }
}

/// Options that count the lines that name a locked database.
fn count_locked() -> (Options, impl Fn() -> usize) {
    let lines = Arc::new(Mutex::new(0));
    let seen = lines.clone();
    let options = logged(move |line| {
        if line.contains("database is locked") {
            *seen.lock().unwrap() += 1;
        }
    });
    (options, move || *lines.lock().unwrap())
}

#[test]
fn a_late_build_that_meets_a_locked_database_is_tried_again() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    let (db, other) = database(&ffmpeg);
    let (options, locked) = count_locked();
    ffmpeg.hang();
    let engine = ffmpeg
        .engine_with(soon(), with_database(db, options))
        .expect("engine");
    other.execute_batch("BEGIN IMMEDIATE").expect("lock");
    ffmpeg.answer();
    until("the build never met the lock", || locked() > 0);
    assert!(!converts(&engine));
    other.execute_batch("ROLLBACK").expect("unlock");
    until("conversion never came", || converts(&engine));
    engine.close().expect("close");
}

/// The same lock while ffmpeg answers at once, so the first build meets it.
#[test]
fn a_locked_database_at_the_start_is_tried_again() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    let (db, other) = database(&ffmpeg);
    other.execute_batch("BEGIN IMMEDIATE").expect("lock");
    let patience = Patience {
        start: PLENTY,
        ..soon()
    };
    let engine = ffmpeg
        .engine_with(patience, with_database(db, Options::default()))
        .expect("an engine without conversion");
    assert!(!converts(&engine));
    other.execute_batch("ROLLBACK").expect("unlock");
    until("conversion never came", || converts(&engine));
    engine.close().expect("close");
}

fn vaapi() -> HWSettings {
    HWSettings {
        accel: "vaapi".into(),
        ..Default::default()
    }
}

/// The names in the finished hardware report.
fn probed(engine: &Engine) -> Vec<String> {
    let report = || {
        engine
            .capabilities()
            .transcode
            .expect("section")
            .hw_backends
    };
    until("the probe never finished", || !report().is_empty());
    report().into_iter().map(|backend| backend.name).collect()
}

/// The probe tries the backend that the setting names, also on a machine that
/// would not try it by itself.
#[test]
fn a_backend_chosen_while_ffmpeg_is_silent_is_probed() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    engine.set_hardware(&vaapi()).expect("kept for later");
    ffmpeg.answer();
    until("conversion never came", || converts(&engine));
    let names = probed(&engine);
    assert!(names.contains(&"vaapi".to_string()), "{names:?}");
    engine.close().expect("close");
}

#[test]
fn a_backend_chosen_during_the_late_build_is_probed() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let (options, reached, go_on) = held_build();
    let engine = ffmpeg.engine_with(soon(), options).expect("engine");
    ffmpeg.answer();
    reached.recv_timeout(PLENTY).expect("a build");
    engine.set_hardware(&vaapi()).expect("kept for later");
    drop(go_on);
    until("conversion never came", || converts(&engine));
    let names = probed(&engine);
    assert!(names.contains(&"vaapi".to_string()), "{names:?}");
    engine.close().expect("close");
}

#[test]
fn a_late_build_that_panics_is_tried_again() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let panics = Mutex::new(1);
    let options = logged(move |line| {
        if line.starts_with(BUILT) {
            let left = {
                let mut panics = panics.lock().unwrap();
                std::mem::take(&mut *panics)
            };
            assert_eq!(left, 0, "the build breaks once");
        }
    });
    let engine = ffmpeg.engine_with(soon(), options).expect("engine");
    ffmpeg.answer();
    until("conversion never came", || converts(&engine));
    assert!(!engine.asks_ffmpeg());
    engine.close().expect("close");
}

#[test]
fn a_transcoder_that_arrives_during_close_is_closed() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let (options, reached, go_on) = held_build();
    let engine = Arc::new(ffmpeg.engine_with(soon(), options).expect("engine"));
    ffmpeg.answer();
    reached.recv_timeout(PLENTY).expect("a build");
    let closing = engine.clone();
    let closed = std::thread::spawn(move || closing.close());
    until("close did not end the wait", || !engine.asks_ffmpeg());
    drop(go_on);
    closed.join().expect("no panic").expect("close");
    assert!(!converts(&engine));
    assert!(!engine.handler_converts());
}

#[test]
fn an_engine_dropped_without_close_stops_asking() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    until("no later attempt", || ffmpeg.launches() > 1);
    let started = Instant::now();
    drop(engine);
    assert!(started.elapsed() < PLENTY / 2, "drop waited for ffmpeg");
    let launches = ffmpeg.launches();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ffmpeg.launches(), launches, "it was asked again");
}

/// A start that needs a conversion waits for this before it is answered.
#[test]
fn a_wait_for_the_ffmpeg_test_waits_for_a_silent_ffmpeg_too() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    let short = Instant::now() + Duration::from_millis(100);
    assert!(!engine.wait_tested(FfmpegTest::Encoders, short));
    ffmpeg.answer();
    assert!(engine.wait_tested(FfmpegTest::Encoders, Instant::now() + PLENTY));
    assert!(converts(&engine));
    engine.close().expect("close");
}

/// Killed from outside (out of memory, say): that is not ffmpeg's answer.
#[test]
fn an_ffmpeg_that_was_killed_has_not_answered() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "kill -9 $$");
    let background = crate::context::Context::background();
    let path = ffmpeg.path("ffmpeg").display().to_string();
    let error = ffargs::detect(&background, &path, PLENTY).expect_err("killed");
    assert!(error.is(&ffargs::ERR_NO_ANSWER), "{}", error.message());
}

#[test]
fn a_poisoned_lock_does_not_break_close() {
    let ffmpeg = StandIn::new(&["libx264", "aac"], "");
    ffmpeg.hang();
    let engine = ffmpeg.engine(soon()).expect("engine");
    engine.break_the_lock();
    engine.close().expect("close");
    assert!(!engine.asks_ffmpeg());
}
