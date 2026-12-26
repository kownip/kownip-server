//! Starts right after the server started, while the engine still tests its
//! ffmpeg: what is not known yet is not a refusal.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moss_vodengine::FfmpegTest::{self, Encoders, Pace, ToneMaps};
use moss_vodengine::{
    AudioInfo, MediaInfo, Speed, Target, Track, Verdict, VideoInfo, MODE_REMUX, MODE_TRANSCODE,
    PACKAGER_FMP4, PROTOCOL_HLS, TRACK_AUDIO, TRACK_VIDEO, TRANSCODE_HEVC10,
};

use super::tests::{engine_with_transcode, FakeEngine, Testing};
use super::{plan_on, Engine, EngineAnswers, EnginePlan};
use crate::selection::{ClientProfile, Defaults, Error, Preferences};

/// A plan for a 4K HDR10 film on a client that decodes `video_codec`.
fn plan(video_codec: &str, quality: &str, wait: Duration) -> EnginePlan {
    let track = |index: i64, track_type: &str, codec: &str| Track {
        index,
        number: index + 1,
        track_type: track_type.to_string(),
        codec: codec.to_string(),
        codec_name: codec.to_string(),
        ..Track::default()
    };
    let mut video = track(0, TRACK_VIDEO, "hevc");
    video.video = Some(VideoInfo {
        width: 3840,
        height: 2160,
        frame_rate: 24.0,
        hdr: "hdr10".to_string(),
        ..VideoInfo::default()
    });
    let mut audio = track(1, TRACK_AUDIO, "aac");
    audio.audio = Some(AudioInfo {
        channels: 2,
        sample_rate: 48_000,
        ..AudioInfo::default()
    });
    let list = |values: &[&str]| values.iter().map(|v| v.to_string()).collect();
    EnginePlan {
        file_id: "f1".into(),
        info: MediaInfo {
            id: "f1".into(),
            container: "mkv".to_string(),
            duration_ms: 60_000,
            tracks: vec![video, audio],
            ..MediaInfo::default()
        },
        profile: ClientProfile {
            protocols: list(&[PROTOCOL_HLS]),
            packagers: list(&[PACKAGER_FMP4]),
            video_codecs: list(&[video_codec]),
            audio_codecs: list(&["aac"]),
            ..ClientProfile::default()
        },
        preferences: Preferences::default(),
        quality: quality.to_string(),
        burn: 0,
        defaults: Defaults::default(),
        wait_until: Instant::now() + wait,
    }
}

/// An engine that converts 4K at half the speed of the film, and 1080p at
/// twice, once it has measured it.
fn engine(running: &[FfmpegTest], finishes: bool) -> FakeEngine {
    let judge = |_: &MediaInfo, target: &Target| {
        let height = target.transcode.as_ref().map(|t| t.max_height);
        Verdict {
            ok: true,
            mode: match height {
                Some(_) => MODE_TRANSCODE,
                None => MODE_REMUX,
            }
            .to_string(),
            speed: match height {
                None => Speed::Unknown,
                Some(0) => Speed::Times(0.5),
                Some(_) => Speed::Times(2.0),
            },
            ..Verdict::default()
        }
    };
    let mut engine = engine_with_transcode(Box::new(judge));
    engine.testing = Some(Testing {
        silent: Mutex::new(false),
        running: Mutex::new(running.to_vec()),
        finishes,
        waits: Mutex::default(),
    });
    engine
}

/// The answer of `engine`, and what the plan waited for.
async fn ask(engine: &FakeEngine, plan: EnginePlan) -> (EngineAnswers, Vec<FfmpegTest>) {
    let answers = engine.plan(plan).await.expect("a plan");
    let testing = engine.testing.as_ref().expect("a test");
    let waits = testing.waits.lock().expect("waits").clone();
    (answers, waits)
}

const WAIT: Duration = Duration::from_secs(1);

#[tokio::test]
async fn a_start_that_converts_waits_for_what_it_needs() {
    let (got, waits) = ask(
        &engine(&[Encoders, ToneMaps, Pace], true),
        plan("h264", "auto", WAIT),
    )
    .await;
    let got = got.selection.expect("a conversion");
    assert_eq!(got.target.transcode.expect("a transcode").max_height, 1080);
    assert_eq!(waits, [Encoders, ToneMaps, Pace]);

    // A quality picked by hand does not depend on the pace.
    let (got, waits) = ask(
        &engine(&[Encoders, ToneMaps, Pace], true),
        plan("h264", "original", WAIT),
    )
    .await;
    assert_eq!(got.selection.expect("a conversion").mode, MODE_TRANSCODE);
    assert_eq!(waits, [Encoders, ToneMaps]);
}

/// A conversion that keeps the HDR needs no tone map. That the server can make
/// one is known once the encoders are tested, and no sooner.
#[tokio::test]
async fn a_film_that_keeps_its_hdr_does_not_wait_for_the_tone_maps() {
    let hevc_engine = |running: &[FfmpegTest]| {
        let mut engine = engine(running, true);
        let transcode = engine.caps.transcode.as_mut().expect("transcoding");
        transcode.video_codecs.push(TRANSCODE_HEVC10.to_string());
        engine
    };
    let codec = |got: EngineAnswers| {
        let target = got.selection.expect("a conversion").target;
        target.transcode.expect("a transcode").video_codec
    };
    let testing = hevc_engine(&[Encoders, ToneMaps, Pace]);
    let (got, waits) = ask(&testing, plan("hevc", "1080p", WAIT)).await;
    assert_eq!(codec(got), TRANSCODE_HEVC10);
    assert_eq!(waits, [Encoders]);

    let (got, waits) = ask(&testing, plan("h264", "1080p", WAIT)).await;
    assert_eq!(codec(got), "h264");
    assert_eq!(waits, [Encoders, ToneMaps]);
}

#[tokio::test]
async fn a_start_that_converts_nothing_does_not_wait() {
    let (got, waits) = ask(
        &engine(&[Encoders, ToneMaps, Pace], false),
        plan("hevc", "auto", WAIT),
    )
    .await;
    assert_eq!(got.selection.expect("a remux").mode, MODE_REMUX);
    assert_eq!(waits, []);
}

#[tokio::test]
async fn a_wait_that_ran_out_is_no_refusal() {
    let (got, _) = ask(
        &engine(&[Encoders, ToneMaps, Pace], false),
        plan("h264", "auto", WAIT),
    )
    .await;
    assert_eq!(got.selection, Err(Error::NotTested(Encoders)));

    // The conversion is known to work, so an unknown pace holds nothing back.
    let (got, waits) = ask(&engine(&[Pace], false), plan("h264", "auto", WAIT)).await;
    let got = got.selection.expect("a conversion");
    assert_eq!(got.target.transcode.expect("a transcode").max_height, 0);
    assert_eq!(waits, [Pace]);
}

/// An engine whose ffmpeg has not said yet what it can do.
fn silent(finishes: bool) -> FakeEngine {
    let engine = engine(&[], finishes);
    let testing = engine.testing.as_ref().expect("a test");
    *testing.silent.lock().expect("silent") = true;
    engine
}

#[tokio::test]
async fn a_start_that_must_convert_waits_for_a_silent_ffmpeg() {
    let (got, waits) = ask(&silent(true), plan("h264", "auto", WAIT)).await;
    assert_eq!(got.selection.expect("a conversion").mode, MODE_TRANSCODE);
    assert_eq!(waits, [Encoders]);

    let (got, _) = ask(&silent(false), plan("h264", "auto", WAIT)).await;
    assert_eq!(got.selection, Err(Error::NotTested(Encoders)));
}

#[tokio::test]
async fn a_film_that_plays_as_it_is_does_not_wait_for_a_silent_ffmpeg() {
    for quality in ["auto", "1080p"] {
        let (got, waits) = ask(&silent(false), plan("hevc", quality, WAIT)).await;
        assert_eq!(got.selection.expect("a remux").mode, MODE_REMUX);
        assert_eq!(waits, []);
    }
}

/// The path of an ffmpeg with an HDR to SDR chain; `None` skips the test.
#[cfg(unix)]
fn ffmpeg() -> Option<std::path::PathBuf> {
    let path = std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join("ffmpeg"))
        .find(|p| p.is_file())?;
    let filters = std::process::Command::new(&path)
        .args(["-hide_banner", "-filters"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&filters.stdout)
        .contains(" zscale ")
        .then_some(path)
}

/// A plan reads no file.
struct NoFiles;

impl moss_vodengine::Source for NoFiles {
    fn open(
        &self,
        _: &moss_vodengine::Context,
        _: &moss_vodengine::Id,
    ) -> moss_vodengine::Result<Box<dyn moss_vodengine::File>> {
        Err(moss_vodengine::ERR_NOT_FOUND.clone())
    }
}

/// The real engine: a start in the first moment, before any ffmpeg of the test
/// has run.
#[cfg(unix)]
#[test]
fn an_hdr_film_plays_right_after_the_engine_started() {
    use std::os::unix::fs::PermissionsExt;

    let Some(ffmpeg) = ffmpeg() else {
        return;
    };
    let dir = tempfile::tempdir().expect("a folder");
    let gate = dir.path().join("gate");
    let slow = dir.path().join("ffmpeg");
    // Questions about the build are answered at once; a run waits for the gate.
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in *\" -i \"*) while [ ! -e {gate:?} ]; do sleep 0.05; done;; esac\nexec {ffmpeg:?} \"$@\"\n"
    );
    std::fs::write(&slow, script).expect("the script");
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).expect("executable");

    let engine = moss_vodengine::adapter::open_engine(moss_vodengine::adapter::EngineOptions {
        source: Arc::new(NoFiles),
        transcode: moss_vodengine::TranscodeOptions {
            ffmpeg_path: slow.to_string_lossy().into_owned(),
            storage: "memory".to_string(),
            ..Default::default()
        },
        ..Default::default()
    })
    .expect("an engine");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let ask = |plan| {
        runtime
            .block_on(moss_vodengine::run_on_engine(&engine, move |sync| {
                plan_on(sync, plan)
            }))
            .expect("a plan")
            .selection
    };

    let soon = Duration::from_millis(50);
    // With hardware encoding off, only the tone map is a question.
    assert_eq!(
        ask(plan("h264", "1080p", soon)),
        Err(Error::NotTested(ToneMaps))
    );
    let remux = ask(plan("hevc", "auto", soon)).expect("a remux");
    assert_eq!(remux.mode, MODE_REMUX);

    let opener = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(gate, "").expect("the gate");
    });
    let got = ask(plan("h264", "1080p", Duration::from_secs(120))).expect("a conversion");
    assert_eq!(got.mode, MODE_TRANSCODE);
    opener.join().expect("the opener");
    runtime
        .block_on(moss_vodengine::Engine::close(&engine))
        .expect("closed");
}
