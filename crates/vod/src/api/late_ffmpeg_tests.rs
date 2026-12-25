//! An ffmpeg that does not answer in time when the engine starts. The stand-in
//! prints its own listings, so nothing here depends on an installed ffmpeg.
use super::engine::*;
use super::types::*;
use crate::transcode::child::write_program;
use crate::transcode::ffargs;
use std::path::PathBuf;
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
        let options = Options {
            root: self.dir.path().display().to_string(),
            transcode: TranscodeOptions {
                ffmpeg_path: self.path("ffmpeg").display().to_string(),
                work_dir: self.path("work").display().to_string(),
                hw_accel: HW_ACCEL_NONE.into(),
                ..Default::default()
            },
            ..Default::default()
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
