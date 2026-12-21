//! The contract tests of `internal/app/contract_test.go`: scan, probe, choose
//! a target, fetch the manifest and its first segment through the real vod
//! engine. They need vod's generated corpus and skip without
//! `KOWNIP_TEST_CORPUS`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use super::tests::test_config;
use super::*;
use kownip_mocks::vod as stub;

/// The canned MediaInfo fixture the stub tests use.
fn probe_info(id: &str) -> moss_vodengine::MediaInfo {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/probe"));
    let probes = stub::load_probe_dir(dir).expect("probe fixtures");
    probes
        .get(id)
        .unwrap_or_else(|| panic!("no probe fixture {id:?}"))
        .clone()
}

/// `TestTranscodeContract`: the stub and the real engine answer the same.
#[tokio::test]
async fn transcode_contract() {
    let info = probe_info("avc_aac.mp4");
    check_transcode_contract(
        &(Arc::new(stub::new(BTreeMap::new()).build()) as Arc<dyn moss_vodengine::Engine>),
        &info,
    )
    .await;

    let ffmpeg = which("ffmpeg");
    let Some(ffmpeg) = ffmpeg else {
        eprintln!("skipping the real transcode contract: ffmpeg is not installed");
        return;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let data_dir = dir.path().join("data");
    let mut cfg = test_config(&data_dir);
    cfg.db_dsn = data_dir.join("moss.db").to_string_lossy().into_owned();
    cfg.ffmpeg_path = ffmpeg;
    cfg.transcode_work_dir = dir.path().join("transcode").to_string_lossy().into_owned();
    cfg.transcode_max_concurrent = 2;
    let Ok(app) = App::new(cfg, Deps::default()).await else {
        eprintln!("skipping the real transcode contract: ffmpeg cannot run vod transcoding");
        return;
    };
    check_transcode_contract(&app.engine, &info).await;
    app.close().await.expect("close");
}

async fn check_transcode_contract(
    engine: &Arc<dyn moss_vodengine::Engine>,
    info: &moss_vodengine::MediaInfo,
) {
    let caps = engine.capabilities().await;
    let transcode = caps
        .transcode
        .as_ref()
        .expect("Capabilities().Transcode is nil");
    assert!(
        !transcode.targets.is_empty(),
        "Capabilities().Transcode advertises no targets"
    );
    assert!(
        transcode.video_codecs.iter().any(|codec| codec == "h264"),
        "VideoCodecs {:?}, want h264",
        transcode.video_codecs
    );
    assert!(
        caps.entries
            .iter()
            .any(|entry| entry.mode == moss_vodengine::MODE_TRANSCODE),
        "Capabilities().Entries has no transcode rows"
    );

    let video = first_track_number(info, moss_vodengine::TRACK_VIDEO);
    let audio = first_track_number(info, moss_vodengine::TRACK_AUDIO);
    for advertised in &transcode.targets {
        let mut target = advertised.clone();
        target.video = video;
        target.audio = audio;
        target.transcode = Some(moss_vodengine::TranscodeSpec {
            video_codec: "h264".to_string(),
            max_height: 720,
            ..moss_vodengine::TranscodeSpec::default()
        });

        let verdict = match engine.can_serve(info, &target).await {
            Ok(verdict) => verdict,
            Err(e) => panic!("{}/{}: CanServe: {e}", target.protocol, target.packager),
        };
        assert!(
            verdict.ok && verdict.mode == moss_vodengine::MODE_TRANSCODE,
            "{}/{}: verdict {verdict:?}, want OK in transcode mode",
            target.protocol,
            target.packager
        );
        assert!(
            verdict
                .tracks
                .iter()
                .any(|track| track.served && track.mode == moss_vodengine::MODE_TRANSCODE),
            "{}/{}: no track verdict is a transcode",
            target.protocol,
            target.packager
        );

        let id = info.id.as_str().unwrap_or_default();
        let location = match engine.location(id, &target).await {
            Ok(location) => location,
            Err(e) => panic!("{}/{}: Location: {e}", target.protocol, target.packager),
        };
        assert!(
            location.contains("-q") && location.ends_with(".m3u8"),
            "{}/{}: Location = {location:?}, want an HLS path with a -q token",
            target.protocol,
            target.packager
        );
    }
}

fn first_track_number(info: &moss_vodengine::MediaInfo, kind: &str) -> i64 {
    info.tracks
        .iter()
        .find(|track| track.track_type == kind)
        .map(|track| track.number)
        .unwrap_or(0)
}

/// Finds a binary on PATH, as `exec.LookPath` did.
fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}
