//! What a start does with a Dolby Vision picture that has no compatible base
//! layer: an ordinary decoder shows it in purple and green.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use super::tests::*;
use super::*;
use moss_catalog::probe::PROBE_VERSION;
use moss_vodengine::{TrackVerdict, Verdict};

/// A probed 2160p Matroska file: `hdr` as the probe reports it, its audio in
/// `language`.
fn file(id: &str, hdr: &str, language: &str) -> VideoFile {
    let codec = match hdr {
        "dolby_vision" => "dvh1.05.06",
        _ => "hvc1.2.4.L150.B0",
    };
    let info = json!({
        "container": "matroska",
        "probe_version": PROBE_VERSION,
        "tracks": [
            {"index": 0, "number": 1, "type": "video", "codec": codec, "codec_name": "hevc",
             "video": {"width": 3840, "height": 2160, "hdr": hdr}},
            {"index": 1, "number": 1, "type": "audio", "codec": "mp4a.40.2", "codec_name": "aac",
             "language": language, "default": true, "audio": {"channels": 2}},
        ],
    });
    VideoFile {
        media_info: info.to_string(),
        ..probed_file(id, "", &format!("{id}.mkv"))
    }
}

/// The same file as an older prober stored it.
fn stale_file(id: &str) -> VideoFile {
    let mut file = file(id, "", "eng");
    let mut info: Value = serde_json::from_str(&file.media_info).expect("media info");
    info.as_object_mut()
        .expect("object")
        .remove("probe_version");
    file.media_info = info.to_string();
    file
}

/// An engine that converts HDR10, and Dolby Vision when `dovi`.
fn engine(dovi: bool) -> FakeEngine {
    let served = mode_aware();
    engine_with_transcode(Box::new(move |info, target| {
        let refused = !dovi
            && target.transcode.is_some()
            && crate::selection::needs_dolby_vision(info, target.video);
        if !refused {
            return served(info, target);
        }
        Verdict {
            tracks: vec![TrackVerdict {
                index: 0,
                reason: moss_vodengine::REASON_HDR_UNSUPPORTED.to_string(),
                ..TrackVerdict::default()
            }],
            ..Verdict::default()
        }
    }))
}

struct Case {
    files: Vec<VideoFile>,
    /// Whether the client lists `dolby_vision`.
    claims: bool,
    /// Whether the server converts it.
    converts: bool,
    /// Fields added to the request.
    extra: Value,
}

impl Case {
    fn of(files: Vec<VideoFile>) -> Case {
        Case {
            files,
            claims: false,
            converts: true,
            extra: json!({}),
        }
    }

    fn service(self) -> (Handler, Value) {
        let mut hdr = vec!["hdr10", "hlg"];
        if self.claims {
            hdr.push("dolby_vision");
        }
        let mut body = json!({"profile": {
            "protocols": ["hls"], "packagers": ["fmp4"],
            "video_codecs": ["h264", "hevc"], "audio_codecs": ["aac"],
            "video_limits": [{"codec": "hevc", "hdr": hdr}],
        }});
        for (key, value) in self.extra.as_object().expect("fields") {
            body[key] = value.clone();
        }
        let items = FakeItems {
            files: BTreeMap::from([("m1".to_string(), self.files)]),
            ..FakeItems::default()
        };
        (handler(items, engine(self.converts)), body)
    }

    /// The file, the mode and the reason of the answer, or the error message.
    async fn start(self) -> Result<(String, String, String), String> {
        let (handler, body) = self.service();
        answer(handler, body).await
    }
}

async fn answer(handler: Handler, body: Value) -> Result<(String, String, String), String> {
    let harness = Harness::new(Arc::new(handler));
    let (status, _, raw) = harness.post("m1", &body.to_string()).await;
    let got: Value = serde_json::from_slice(&raw).expect("json");
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    if status != 200 {
        return Err(text(&got["error"]["message"]));
    }
    Ok((
        text(&got["file_id"]),
        text(&got["mode"]),
        text(&got["transcode_reason"]),
    ))
}

fn ok(file: &str, mode: &str, reason: &str) -> Result<(String, String, String), String> {
    Ok((file.into(), mode.into(), reason.into()))
}

#[tokio::test]
async fn a_client_that_claims_it_gets_it_unchanged() {
    let case = Case {
        claims: true,
        ..Case::of(vec![
            file("dv", "dolby_vision", "eng"),
            file("hdr", "hdr10", "eng"),
        ])
    };
    assert_eq!(case.start().await, ok("dv", "remux", ""));
}

#[tokio::test]
async fn another_file_that_plays_comes_before_a_conversion() {
    let files = vec![
        file("dv", "dolby_vision", "eng"),
        file("hdr", "hdr10", "eng"),
    ];
    assert_eq!(Case::of(files).start().await, ok("hdr", "remux", ""));
}

#[tokio::test]
async fn it_is_converted_when_no_other_file_stands_in() {
    let dv = || file("dv", "dolby_vision", "eng");
    let converted = ok("dv", "transcode", "hdr");
    assert_eq!(Case::of(vec![dv()]).start().await, converted);
    // Another cut, or another spoken language, is not the same thing to watch.
    let mut cut = file("cut", "hdr10", "eng");
    cut.edition = "Director's Cut".into();
    assert_eq!(Case::of(vec![dv(), cut]).start().await, converted);
    let french = file("fr", "hdr10", "fra");
    assert_eq!(Case::of(vec![dv(), french]).start().await, converted);
    // A file the viewer picked is the one that plays.
    let picked = Case {
        extra: json!({"file_id": "dv"}),
        ..Case::of(vec![dv(), file("hdr", "hdr10", "eng")])
    };
    assert_eq!(picked.start().await, converted);
}

#[tokio::test]
async fn a_server_that_cannot_convert_it_plays_another_file_or_says_so() {
    let refused = |files| Case {
        converts: false,
        ..Case::of(files)
    };
    let dv = || file("dv", "dolby_vision", "eng");
    let french = file("fr", "hdr10", "fra");
    let got = refused(vec![dv(), french]).start().await;
    assert_eq!(got, ok("fr", "remux", ""));
    let message = refused(vec![dv()]).start().await.expect_err("refused");
    assert_eq!(
        message,
        "This file's video is Dolby Vision, which this device can't show in the right colours, \
         and the server can't convert it."
    );
}

/// A file an older prober read is probed again when it is played, so its
/// picture is never sent unchanged by mistake.
#[tokio::test]
async fn a_stale_probe_is_read_again_before_the_file_plays() {
    let prober = Arc::new(FakeProber {
        file: Some(file("dv", "dolby_vision", "eng")),
        ..FakeProber::default()
    });
    let (handler, body) = Case::of(vec![stale_file("dv")]).service();
    let handler = handler.with_prober(prober.clone(), secs(1));
    assert_eq!(answer(handler, body).await, ok("dv", "transcode", "hdr"));
    assert_eq!(*prober.calls.lock().expect("calls"), ["dv"]);

    let prober = Arc::new(FakeProber::default());
    let (handler, body) = Case::of(vec![file("hdr", "hdr10", "eng")]).service();
    let handler = handler.with_prober(prober.clone(), secs(1));
    assert_eq!(answer(handler, body).await, ok("hdr", "remux", ""));
    assert!(prober.calls.lock().expect("calls").is_empty());
}
