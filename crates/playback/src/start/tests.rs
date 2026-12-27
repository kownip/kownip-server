//! The playback start endpoint tests, ported from
//! `internal/playback/start/http_test.go` and `audio_only_test.go`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use http::HeaderMap;
use serde::Deserialize;
use serde_json::Value;
use tower::ServiceExt as _;

use super::*;
use crate::NextEpisode;
use moss_platform::api;
use moss_platform::identity;
use moss_platform::timestamp::Timestamp;
use moss_vodengine::{CapabilityEntry, Track, Verdict, VideoInfo};

pub(crate) const TEST_TOKEN: &str = "SECRETTOKEN";

// --- fakes --------------------------------------------------------------

/// Signs every link with the same token, so its bytes never reach a log.
pub(crate) struct FakeSigner;

impl Signer for FakeSigner {
    fn issue_session(&self, _: &str, _: &str, _: Duration, _: Timestamp) -> String {
        TEST_TOKEN.to_string()
    }
}

/// Records each opened session and returns a fixed id (or a failure).
#[derive(Default)]
pub(crate) struct FakeSessions {
    pub(crate) opened: Mutex<Vec<OpenedSession>>,
    pub(crate) id: String,
    pub(crate) err: Option<String>,
}

#[async_trait]
impl Sessions for FakeSessions {
    async fn open(&self, session: OpenedSession, _: Timestamp) -> Result<String, String> {
        self.opened.lock().expect("opened").push(session);
        if let Some(err) = &self.err {
            return Err(err.clone());
        }
        if self.id.is_empty() {
            return Ok("sess-1".to_string());
        }
        Ok(self.id.clone())
    }
}

/// Every item has this saved position.
struct SavedAt(i64);

#[async_trait]
impl Progress for SavedAt {
    async fn resume_position(&self, _: &str, _: &str, _: &str) -> (i64, bool) {
        (self.0, true)
    }
}

/// The item catalog the handler reads, hand-built.
#[derive(Default)]
pub(crate) struct FakeItems {
    /// movie id -> live files.
    pub(crate) files: BTreeMap<String, Vec<VideoFile>>,
    /// episode id -> live files.
    pub(crate) episodes: BTreeMap<String, Vec<VideoFile>>,
    /// episode id -> series id.
    pub(crate) series: BTreeMap<String, String>,
    pub(crate) next: BTreeMap<String, NextEpisode>,
    /// item id -> display data.
    pub(crate) info: BTreeMap<String, ItemInfo>,
    /// The original language of every item.
    pub(crate) original_language: String,
}

#[async_trait]
impl Items for FakeItems {
    async fn item_files(&self, id: &str) -> moss_catalog::Result<ItemFiles> {
        if let Some(files) = self.files.get(id) {
            return Ok(ItemFiles {
                owner_kind: OWNER_MOVIE.to_string(),
                series_id: String::new(),
                files: files.clone(),
                original_language: self.original_language.clone(),
                info: self.info.get(id).cloned().unwrap_or_default(),
            });
        }
        if let Some(files) = self.episodes.get(id) {
            return Ok(ItemFiles {
                owner_kind: OWNER_EPISODE.to_string(),
                series_id: self.series.get(id).cloned().unwrap_or_default(),
                files: files.clone(),
                original_language: self.original_language.clone(),
                info: self.info.get(id).cloned().unwrap_or_default(),
            });
        }
        Err(moss_catalog::Error::NotFound)
    }

    async fn next_episode(&self, episode_id: &str) -> moss_catalog::Result<NextLookup> {
        Ok(self.next.get(episode_id).cloned().into())
    }
}

pub(crate) type CanServeFn = Box<dyn Fn(&MediaInfo, &Target) -> Verdict + Send + Sync>;
pub(crate) type LocateFn =
    Box<dyn Fn(&str, &Target) -> moss_vodengine::Result<String> + Send + Sync>;

/// A canned engine: the start asks it for capabilities, a verdict and a
/// location, all in one conversation (O31).
#[derive(Default)]
pub(crate) struct FakeEngine {
    pub(crate) caps: moss_vodengine::Capabilities,
    pub(crate) can_serve: Option<CanServeFn>,
    pub(crate) locate: Option<LocateFn>,
    /// How many times the start asked for a plan, for the O31 test.
    pub(crate) plans: Arc<Mutex<usize>>,
    /// How many verdicts the plan asked for.
    pub(crate) judgements: Arc<Mutex<usize>>,
    /// How many locations the plan asked for.
    pub(crate) locations: Arc<Mutex<usize>>,
    /// The ffmpeg test of an engine that just started; `None`: it is over.
    pub(crate) testing: Option<Testing>,
}

/// The parts of an ffmpeg test that still run.
pub(crate) struct Testing {
    /// ffmpeg has not said yet what it can do, so nothing converts. The first
    /// wait that sees a part finish ends this too.
    pub(crate) silent: Mutex<bool>,
    pub(crate) running: Mutex<Vec<moss_vodengine::FfmpegTest>>,
    /// A wait sees the part finish; otherwise it runs out of time.
    pub(crate) finishes: bool,
    /// The parts that somebody waited for.
    pub(crate) waits: Mutex<Vec<moss_vodengine::FfmpegTest>>,
}

impl FakeEngine {
    fn still_tests(&self, part: moss_vodengine::FfmpegTest) -> bool {
        (self.testing.as_ref()).is_some_and(|t| t.running.lock().expect("running").contains(&part))
    }
}

/// The fake's synchronous view: every answer is canned, so the conversation
/// runs inline on the calling thread the way the stub's does.
struct FakeSync<'a>(&'a FakeEngine);

impl moss_vodengine::SyncEngine for FakeSync<'_> {
    fn capabilities(&self) -> moss_vodengine::Capabilities {
        if self.0.caps.entries.is_empty() {
            return moss_vodengine::Capabilities {
                entries: vec![CapabilityEntry {
                    target: Target::new(
                        moss_vodengine::PROTOCOL_HLS,
                        moss_vodengine::PACKAGER_FMP4,
                    ),
                    codec: "h264".to_string(),
                    mode: moss_vodengine::MODE_REMUX.to_string(),
                }],
                ..moss_vodengine::Capabilities::default()
            };
        }
        let mut caps = self.0.caps.clone();
        if (self.0.testing.as_ref()).is_some_and(|t| *t.silent.lock().expect("silent")) {
            caps.transcode = None;
            caps.transcode_pending = true;
        }
        if self.0.still_tests(moss_vodengine::FfmpegTest::Encoders) {
            // Only H.264 has an encoder that needs no test.
            if let Some(transcode) = &mut caps.transcode {
                transcode.video_codecs.retain(|codec| codec == "h264");
            }
        }
        caps
    }

    fn can_serve(&self, info: &MediaInfo, target: &Target) -> moss_vodengine::Result<Verdict> {
        *self.0.judgements.lock().expect("judgements") += 1;
        let converts = target.transcode.is_some();
        if let Some(spec) = &target.transcode {
            use moss_vodengine::FfmpegTest::{Encoders, ToneMaps};
            let hdr = |t: &Track| t.video.as_ref().is_some_and(|v| !v.hdr.is_empty());
            let tone_mapped =
                info.tracks.iter().any(hdr) && !moss_vodengine::keeps_hdr(&spec.video_codec);
            for (part, needed) in [(Encoders, true), (ToneMaps, tone_mapped)] {
                if needed && self.0.still_tests(part) {
                    return Err(moss_vodengine::real::not_tested(part));
                }
            }
        }
        let mut verdict = match &self.0.can_serve {
            Some(can_serve) => can_serve(info, target),
            None => Verdict {
                ok: true,
                ..Verdict::default()
            },
        };
        if converts && self.0.still_tests(moss_vodengine::FfmpegTest::Pace) {
            verdict.speed = moss_vodengine::Speed::Measuring;
        }
        Ok(verdict)
    }

    fn wait_tested(&self, part: moss_vodengine::FfmpegTest, _until: std::time::Instant) -> bool {
        let Some(testing) = &self.0.testing else {
            return true;
        };
        testing.waits.lock().expect("waits").push(part);
        if testing.finishes {
            *testing.silent.lock().expect("silent") = false;
            testing
                .running
                .lock()
                .expect("running")
                .retain(|p| *p > part);
        }
        testing.finishes
    }

    fn location(&self, id: &str, target: &Target) -> moss_vodengine::Result<String> {
        *self.0.locations.lock().expect("locations") += 1;
        match &self.0.locate {
            Some(locate) => locate(id, target),
            None => Ok(format!("hls/{id}/master.m3u8")),
        }
    }
}

#[async_trait]
impl Engine for FakeEngine {
    async fn plan(
        &self,
        plan: crate::start::EnginePlan,
    ) -> moss_vodengine::Result<crate::start::EngineAnswers> {
        *self.plans.lock().expect("plans") += 1;
        Ok(crate::start::plan_on(&FakeSync(self), plan))
    }
}

/// Answers `probe_now` with a fixed result and records the calls, and the
/// hand-offs to the background with their limit.
#[derive(Default)]
pub(crate) struct FakeProber {
    pub(crate) file: Option<VideoFile>,
    pub(crate) err: Option<moss_catalog::Error>,
    pub(crate) block: bool,
    pub(crate) calls: Mutex<Vec<String>>,
    pub(crate) hand_offs: Mutex<Vec<(String, Duration)>>,
}

#[async_trait]
impl Prober for FakeProber {
    async fn probe_now(&self, file_id: &str) -> moss_catalog::Result<VideoFile> {
        self.calls.lock().expect("calls").push(file_id.to_string());
        if self.block {
            // Wait out the handler's timeout instead of answering.
            std::future::pending::<()>().await;
        }
        match &self.err {
            Some(moss_catalog::Error::SourceUnavailable(why)) => {
                Err(moss_catalog::Error::SourceUnavailable(*why))
            }
            Some(_) => Err(moss_catalog::Error::Message(
                "moov atom not found".to_string(),
            )),
            None => Ok(self.file.clone().unwrap_or_default()),
        }
    }

    async fn probe_in_background(&self, file_id: &str, max: Duration) {
        self.hand_offs
            .lock()
            .expect("hand-offs")
            .push((file_id.to_string(), max));
    }
}

// --- fixtures -----------------------------------------------------------

pub(crate) fn probed_at() -> Timestamp {
    Timestamp(1_767_225_600_000) // 2026-01-01T00:00:00Z
}

pub(crate) fn test_media_info() -> String {
    serde_json::json!({
        "id": "f1",
        "container": "mp4",
        "tracks": [
            {
                "index": 0,
                "number": 1,
                "type": "video",
                "codec": "avc1.640028",
                "codec_name": "h264",
                "video": {"width": 1920, "height": 1080, "frame_rate": 0, "hdr": ""}
            },
            {
                "index": 1,
                "number": 1,
                "type": "audio",
                "codec": "mp4a.40.2",
                "codec_name": "aac",
                "default": true,
                "audio": {"channels": 2, "sample_rate": 0, "layout": ""}
            }
        ]
    })
    .to_string()
}

pub(crate) fn probed_file(id: &str, edition: &str, rel_path: &str) -> VideoFile {
    VideoFile {
        id: id.to_string(),
        edition: edition.to_string(),
        rel_path: rel_path.to_string(),
        media_info: test_media_info(),
        probed_at: probed_at(),
        ..VideoFile::default()
    }
}

pub(crate) fn unprobed_file(id: &str) -> VideoFile {
    VideoFile {
        id: id.to_string(),
        rel_path: "z.mkv".to_string(),
        ..VideoFile::default()
    }
}

pub(crate) const VALID_BODY: &str = r#"{
	"profile": {
		"protocols": ["hls"],
		"packagers": ["fmp4"],
		"video_codecs": ["h264"],
		"audio_codecs": ["aac"]
	},
	"preferences": {}
}"#;

pub(crate) const TEST_USER_ID: &str = "local";

// --- harness ------------------------------------------------------------

/// Mounts a handler and answers requests as the signed-in user.
pub(crate) struct Harness {
    router: axum::routing::Router,
    signed_in: bool,
}

impl Harness {
    /// Builds a harness over `handler` with a fake signer.
    pub(crate) fn new(handler: Arc<Handler>) -> Harness {
        let mut mux = api::Mux::new();
        handler.routes(&mut mux);
        Harness {
            router: mux.router(),
            signed_in: true,
        }
    }

    pub(crate) async fn post(&self, item_id: &str, body: &str) -> (u16, HeaderMap, Vec<u8>) {
        let mut request = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/items/{item_id}/playback"))
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request");
        if self.signed_in {
            identity::with_user(
                request.extensions_mut(),
                identity::User {
                    id: TEST_USER_ID.to_string(),
                    ..identity::User::default()
                },
            );
        }
        let response: Response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body")
            .to_vec();
        (status, headers, body)
    }

    /// A signed-in GET of `uri`.
    pub(crate) async fn get(&self, uri: &str) -> (u16, Vec<u8>) {
        let mut request = Request::builder()
            .method("GET")
            .uri(uri)
            .body(Body::empty())
            .expect("request");
        identity::with_user(
            request.extensions_mut(),
            identity::User {
                id: TEST_USER_ID.to_string(),
                ..identity::User::default()
            },
        );
        let response: Response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body")
            .to_vec();
        (status, body)
    }
}

/// Builds a handler with the defaults a test usually wants.
pub(crate) fn handler(items: FakeItems, engine: FakeEngine) -> Handler {
    Handler::new(
        Arc::new(items),
        Arc::new(engine),
        Arc::new(FakeSigner),
        Duration(600 * 1_000_000_000),
    )
}

/// Builds a server over `items` and `engine` and returns it with its harness.
pub(crate) fn server(items: FakeItems, engine: FakeEngine) -> Harness {
    Harness::new(Arc::new(handler(items, engine)))
}

pub(crate) async fn post(harness: &Harness, item_id: &str) -> (u16, Vec<u8>) {
    let (status, _, body) = harness.post(item_id, VALID_BODY).await;
    (status, body)
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DecodedResponse {
    #[serde(default)]
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) file_id: String,
    #[serde(default)]
    pub(crate) session_id: Option<String>,
    #[serde(default)]
    pub(crate) subtitle: Option<DecodedSubtitle>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub(crate) struct DecodedSubtitle {
    #[serde(default)]
    pub(crate) number: i64,
    #[serde(default)]
    pub(crate) format: String,
    #[serde(default)]
    pub(crate) codec: String,
    #[serde(default)]
    pub(crate) language: String,
    #[serde(default)]
    pub(crate) segments: Option<DecodedSegments>,
}

/// The `subtitle.segments` object of a start answer.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub(crate) struct DecodedSegments {
    pub(crate) playlist_url: String,
    pub(crate) segment_url: String,
    pub(crate) lookback_ms: u64,
    #[serde(default)]
    pub(crate) header_url: Option<String>,
    #[serde(default)]
    pub(crate) fonts: Option<Value>,
}

pub(crate) fn decode_response(raw: &[u8]) -> DecodedResponse {
    serde_json::from_slice(raw)
        .unwrap_or_else(|e| panic!("decode {}: {e}", String::from_utf8_lossy(raw)))
}

pub(crate) fn decode_error(raw: &[u8]) -> Value {
    serde_json::from_slice(raw)
        .unwrap_or_else(|e| panic!("decode {}: {e}", String::from_utf8_lossy(raw)))
}

pub(crate) fn error_code(raw: &[u8]) -> String {
    decode_error(raw)["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn secs(n: i64) -> Duration {
    Duration(n * 1_000_000_000)
}

// --- the tests ----------------------------------------------------------

#[tokio::test]
async fn probe_failed_every_attempt() {
    let prober = Arc::new(FakeProber {
        err: Some(moss_catalog::Error::Message(
            "moov atom not found".to_string(),
        )),
        ..FakeProber::default()
    });
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![unprobed_file("f1")])]),
            ..FakeItems::default()
        },
        FakeEngine::default(),
    )
    .with_prober(prober.clone(), secs(1));
    let harness = Harness::new(Arc::new(handler));
    for attempt in 0..2 {
        let (status, raw) = post(&harness, "m1").await;
        assert_eq!(
            status,
            422,
            "attempt {attempt}: {}",
            String::from_utf8_lossy(&raw)
        );
        assert_eq!(error_code(&raw), "probe_failed");
        assert!(
            !String::from_utf8_lossy(&raw).contains("moov"),
            "body leaks the probe error"
        );
    }
    assert_eq!(
        prober.calls.lock().expect("calls").len(),
        2,
        "a retry on every play"
    );
}

/// A probe that outlives the timeout is handed to the background and the
/// start answers 503 `preparing` with `Retry-After: 5`.
#[tokio::test]
async fn slow_probe_answers_preparing() {
    let prober = Arc::new(FakeProber {
        block: true,
        ..FakeProber::default()
    });
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![unprobed_file("f1")])]),
            ..FakeItems::default()
        },
        FakeEngine::default(),
    )
    .with_prober(prober.clone(), Duration(20_000_000))
    .with_probe_hand_off(secs(7));
    let harness = Harness::new(Arc::new(handler));
    let (status, headers, raw) = harness.post("m1", VALID_BODY).await;
    assert_eq!(status, 503, "body = {}", String::from_utf8_lossy(&raw));
    assert_eq!(error_code(&raw), "preparing");
    assert_eq!(
        headers
            .get(http::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("5")
    );
    assert_eq!(
        *prober.hand_offs.lock().expect("hand-offs"),
        vec![("f1".to_string(), secs(7))]
    );
}

/// A probe with one video track, one audio track and the given subtitle track as
/// the only subtitle.
fn subtitle_media_info(container: &str, subtitle: Track) -> String {
    let mut tracks = vec![
        serde_json::json!({
            "index": 0, "number": 1, "type": "video", "codec": "avc1.640028",
            "codec_name": "h264", "video": {"width": 1920, "height": 1080}
        }),
        serde_json::json!({
            "index": 1, "number": 1, "type": "audio", "codec": "mp4a.40.2",
            "codec_name": "aac", "default": true, "audio": {"channels": 2}
        }),
    ];
    tracks.push(serde_json::to_value(subtitle).expect("subtitle"));
    serde_json::json!({"id": "f1", "container": container, "tracks": tracks}).to_string()
}

fn subtitle_track(format: &str, language: &str) -> Track {
    Track {
        index: 2,
        number: 1,
        track_type: moss_vodengine::TRACK_SUBTITLE.to_string(),
        codec_name: format.to_string(),
        subtitle_format: format.to_string(),
        language: language.to_string(),
        ..Track::default()
    }
}

/// Asks for the first subtitle track by language, the way a client with
/// `subtitle_mode` "on" does.
const SUBTITLE_BODY: &str = r#"{
	"profile": {
		"protocols": ["hls"],
		"packagers": ["fmp4"],
		"video_codecs": ["h264"],
		"audio_codecs": ["aac"]
	},
	"preferences": {"subtitle_mode": "on", "subtitle_languages": ["eng"]}
}"#;

/// A fake engine that advertises both HLS transcodes on top of a remux matrix,
/// like an ffmpeg-backed engine.
pub(crate) fn engine_with_transcode(can_serve: CanServeFn) -> FakeEngine {
    FakeEngine {
        caps: moss_vodengine::Capabilities {
            entries: vec![CapabilityEntry {
                target: Target::new(moss_vodengine::PROTOCOL_HLS, moss_vodengine::PACKAGER_FMP4),
                codec: "h264".to_string(),
                mode: moss_vodengine::MODE_REMUX.to_string(),
            }],
            transcode: Some(moss_vodengine::TranscodeCapabilities {
                targets: vec![
                    Target::new(moss_vodengine::PROTOCOL_HLS, moss_vodengine::PACKAGER_FMP4),
                    Target::new(
                        moss_vodengine::PROTOCOL_HLS,
                        moss_vodengine::PACKAGER_MPEGTS,
                    ),
                ],
                video_codecs: vec!["h264".to_string()],
                audio_codecs: vec!["aac".to_string()],
                max_height: 2160,
                ..moss_vodengine::TranscodeCapabilities::default()
            }),
            ..moss_vodengine::Capabilities::default()
        },
        can_serve: Some(can_serve),
        locate: None,
        ..FakeEngine::default()
    }
}

/// Answers remux and transcode targets with their own mode.
pub(crate) fn mode_aware() -> CanServeFn {
    Box::new(|_info, target| Verdict {
        ok: true,
        mode: if target.transcode.is_some() {
            moss_vodengine::MODE_TRANSCODE
        } else {
            moss_vodengine::MODE_REMUX
        }
        .to_string(),
        ..Verdict::default()
    })
}

/// Starts playback with the given burn_subtitle, optionally at a quality preset.
fn burn_body(burn: i64, quality: Option<&str>) -> String {
    let quality_field = match quality {
        Some(quality) => format!("\"quality\": {quality:?},"),
        None => String::new(),
    };
    format!(
        r#"{{
		"profile": {{"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"]}},
		{quality_field}
		"burn_subtitle": {burn}
	}}"#
    )
}

#[tokio::test]
async fn burn_subtitle_transcoding_disabled() {
    let mut file = probed_file("f1", "", "a.mkv");
    file.media_info = subtitle_media_info("matroska", subtitle_track("pgs", "eng"));
    let harness = server(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        FakeEngine::default(),
    );
    let (status, _, raw) = harness.post("m1", &burn_body(1, None)).await;
    assert_eq!(status, 422, "body = {}", String::from_utf8_lossy(&raw));
    let env = decode_error(&raw);
    assert_eq!(env["error"]["code"], "cannot_play");
    let reasons = env["error"]["details"]["reasons"]
        .as_array()
        .expect("reasons");
    assert_eq!(reasons.len(), 1);
    assert_eq!(reasons[0]["reason"], "transcode_unavailable");
}

/// A 4K HEVC source with two audio tracks; the second is the one a language
/// preference would pick, so the session must name it.
pub(crate) fn rich_media_info() -> String {
    serde_json::json!({
        "id": "f2",
        "container": "mp4",
        "duration_ms": 5_400_000,
        "tracks": [
            {"index": 0, "number": 1, "type": "video", "codec": "hvc1.2.4.L150", "codec_name": "hevc",
             "video": {"width": 3840, "height": 2160}},
            {"index": 1, "number": 1, "type": "audio", "codec": "mp4a.40.2", "codec_name": "aac",
             "language": "fra", "default": true, "audio": {"channels": 2}},
            {"index": 2, "number": 2, "type": "audio", "codec": "ac-3", "codec_name": "ac3",
             "language": "eng", "audio": {"channels": 6}}
        ]
    })
    .to_string()
}

#[tokio::test]
async fn session_facts_for_transcode() {
    let sessions = Arc::new(FakeSessions::default());
    let mut file = probed_file("f2", "", "a.mp4");
    file.media_info = rich_media_info();
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        engine_with_transcode(mode_aware()),
    )
    .with_sessions(sessions.clone())
    .with_progress(Arc::new(SavedAt(163_000)));
    let harness = Harness::new(Arc::new(handler));
    let body = r#"{
		"profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"]},
		"preferences": {"audio_languages": ["eng"]},
		"quality": "720p"
	}"#;
    let (status, _, raw) = harness.post("m1", body).await;
    assert_eq!(status, 200, "body = {}", String::from_utf8_lossy(&raw));
    // The answer names the session the start opened, for the report and stop calls.
    assert_eq!(decode_response(&raw).session_id.as_deref(), Some("sess-1"));
    let opened = sessions.opened.lock().expect("opened");
    let got = &opened[0];
    assert_eq!(got.protocol, "hls");
    assert_eq!(got.packager, "fmp4");
    assert_eq!(got.duration_ms, 5_400_000);
    assert_eq!(got.start_ms, 163_000);
    assert_eq!(
        got.video,
        Some(VideoFacts {
            codec: "hevc".to_string(),
            width: 3840,
            height: 2160
        })
    );
    assert_eq!(
        got.audio,
        Some(AudioFacts {
            codec: "ac3".to_string(),
            channels: 6,
            language: "eng".to_string()
        })
    );
    let output = got.output.clone().expect("output");
    assert_eq!(output.video_codec, "h264");
    assert_eq!(output.max_height, 720);
}

// --- audio-only conversion ---------------------------------------------

/// A 4K HEVC file with E-AC-3 5.1, the case vod's B7 follow-up names.
pub(crate) fn eac3_file() -> VideoFile {
    let mut file = probed_file("f1", "", "a.mkv");
    file.media_info = serde_json::json!({
        "id": "f1", "container": "matroska",
        "tracks": [
            {"index": 0, "number": 1, "type": "video", "codec_name": "hevc",
             "video": {"width": 3840, "height": 2160}},
            {"index": 1, "number": 1, "type": "audio", "codec_name": "eac3", "default": true,
             "audio": {"channels": 6}}
        ]
    })
    .to_string();
    file
}

/// Advertises the audio-only conversion; the full video transcode is refused as
/// it is for an HDR source.
pub(crate) fn audio_only_engine(
    audio_only_served: bool,
    located: Option<Arc<Mutex<Option<Target>>>>,
) -> FakeEngine {
    let mut engine = engine_with_transcode(Box::new(move |_info, target| {
        if target.audio_transcode.is_some() {
            if audio_only_served {
                return Verdict {
                    ok: true,
                    mode: moss_vodengine::MODE_TRANSCODE.to_string(),
                    ..Verdict::default()
                };
            }
            return Verdict {
                tracks: vec![moss_vodengine::TrackVerdict {
                    index: 1,
                    reason: moss_vodengine::REASON_TRANSCODE_UNAVAILABLE.to_string(),
                    ..moss_vodengine::TrackVerdict::default()
                }],
                ..Verdict::default()
            };
        }
        if target.transcode.is_some() {
            return Verdict {
                tracks: vec![moss_vodengine::TrackVerdict {
                    index: 0,
                    reason: moss_vodengine::REASON_HDR_UNSUPPORTED.to_string(),
                    ..moss_vodengine::TrackVerdict::default()
                }],
                ..Verdict::default()
            };
        }
        Verdict {
            ok: true,
            mode: moss_vodengine::MODE_REMUX.to_string(),
            ..Verdict::default()
        }
    }));
    engine
        .caps
        .transcode
        .as_mut()
        .expect("transcode")
        .audio_only = vec!["aac".to_string()];
    engine.locate = Some(Box::new(move |id, target| {
        if let Some(located) = &located {
            *located.lock().expect("located") = Some(target.clone());
        }
        Ok(format!("hlsfmp4/{id}/master-v1-a1-t-qaac6r384.m3u8"))
    }));
    engine
}

#[tokio::test]
async fn start_excluded_video_refused_is_cannot_play() {
    let harness = server(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![eac3_file()])]),
            ..FakeItems::default()
        },
        audio_only_engine(true, None),
    );
    let (status, _, raw) = harness
        .post(
            "m1",
            r#"{"profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac", "eac3"]}}"#,
        )
        .await;
    assert_eq!(status, 422, "body = {}", String::from_utf8_lossy(&raw));
    let env = decode_error(&raw);
    assert_eq!(env["error"]["code"], "cannot_play");
    assert_eq!(
        env["error"]["message"],
        // The fake engine refuses the video transcode as it does an HDR source.
        "This file's video is HDR, and the server can't tone-map it to SDR for this client."
    );
}

/// The link lifetime and client-name width the handler uses.
#[allow(dead_code)]
fn limits() -> (Duration, usize) {
    (Duration(600 * 1_000_000_000), MAX_CLIENT_NAME)
}

#[allow(dead_code)]
fn unused_video_info() -> VideoInfo {
    VideoInfo::default()
}

// --- one connection per section (handoff O34) ---------------------------

/// A start reads on one connection before the engine hop and one after it: the
/// item, the library check and the user's saved choices, then the saved
/// position and the next episode. Nothing is held while vod works
/// (docs/rust-port-step11-plan.md, P2).
#[tokio::test]
async fn a_start_holds_one_connection_per_section() {
    use moss_catalog::testing::{episode, file_of, season, series, show_library};
    use moss_platform::db::dbtest;

    let db = dbtest::open_test_db().await;
    let store = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let library = show_library(&store).await;
    let series = series(&store, &library, "Delta", 2000).await;
    let season = season(&store, &series, 1).await;
    let pilot = episode(&store, &season, 1, "Pilot").await;
    let mut file = file_of(
        &store,
        moss_catalog::OWNER_EPISODE,
        &pilot.id,
        &library,
        "pilot.mkv",
        false,
    )
    .await;
    file.media_info = test_media_info();
    file.probed_at = probed_at();
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("file");
    // A second episode, so the start's next-episode read has work to do.
    let later = episode(&store, &season, 2, "Next").await;
    let mut later_file = file_of(
        &store,
        moss_catalog::OWNER_EPISODE,
        &later.id,
        &library,
        "next.mkv",
        true,
    )
    .await;
    later_file.media_info = test_media_info();
    store
        .save_video_file(&mut later_file, &mut [])
        .await
        .expect("next file");

    let progress = Arc::new(crate::progress::Store::new(db.db().clone(), None));
    let preferences = Arc::new(moss_accounts::preferences::Store::new(
        db.db().clone(),
        None,
    ));
    // One stored track choice, so the saved-preferences read runs too.
    preferences
        .put(
            TEST_USER_ID,
            moss_accounts::preferences::keys::PLAYBACK,
            r#"{"version":1,"audio":{"language":"eng"}}"#,
        )
        .await
        .expect("preference");

    let handler = Arc::new(
        Handler::new(
            Arc::clone(&store) as Arc<dyn Items>,
            Arc::new(FakeEngine::default()),
            Arc::new(FakeSigner),
            Duration(600 * 1_000_000_000),
        )
        .with_db(db.db().clone())
        .with_progress(Arc::new(crate::progress::resume::ResumeLookup::new(
            Arc::clone(&progress),
        )))
        .with_user_preferences(Arc::new(StoredPreferences::new(preferences))),
    );

    let before = db.db().acquires();
    let (status, _, raw) = Harness::new(handler).post(&pilot.id, VALID_BODY).await;
    assert_eq!(status, 200, "start: {}", String::from_utf8_lossy(&raw));
    assert_eq!(
        db.db().acquires() - before,
        2,
        "one connection before the engine hop and one after it"
    );
}

/// The start answers the chapters of the probe, whatever the container.
#[tokio::test]
async fn a_start_answers_the_files_chapters() {
    for (chapters, want) in [
        (
            serde_json::json!([
                { "start_ms": 0, "title": "Opening" },
                { "start_ms": 1500, "title": "Credits" },
            ]),
            serde_json::json!([
                { "start_ms": 0, "end_ms": 1500, "title": "Opening" },
                { "start_ms": 1500, "end_ms": null, "title": "Credits" },
            ]),
        ),
        (serde_json::json!([]), serde_json::json!([])),
    ] {
        let mut info: Value = serde_json::from_str(&test_media_info()).expect("json");
        info["extra"] = serde_json::json!({ "chapters": chapters });
        let mut file = probed_file("f1", "", "film.mp4");
        file.media_info = info.to_string();
        let items = FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        };
        let (status, raw) = post(&server(items, FakeEngine::default()), "m1").await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&raw));
        let body: Value = serde_json::from_slice(&raw).expect("json");
        assert_eq!(body["chapters"], want);
    }
}

/// The start answers the file's skip segments of its current content, on the
/// second connection (still two acquires), and the item route answers the
/// same list.
#[tokio::test]
async fn a_start_answers_the_files_segments() {
    use moss_catalog::testing::{episode, file_of, season, series, show_library};
    use moss_platform::db::dbtest;

    let db = dbtest::open_test_db().await;
    let store = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let library = show_library(&store).await;
    let series = series(&store, &library, "Epsilon", 2000).await;
    let season = season(&store, &series, 1).await;
    let pilot = episode(&store, &season, 1, "Pilot").await;
    let mut file = file_of(
        &store,
        moss_catalog::OWNER_EPISODE,
        &pilot.id,
        &library,
        "pilot.mkv",
        false,
    )
    .await;
    file.media_info = test_media_info();
    file.probed_at = probed_at();
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("file");
    let file = Items::item_files(store.as_ref(), &pilot.id)
        .await
        .expect("files")
        .files
        .remove(0);
    let key = moss_metadata::segments::content_key(file.size, file.duration_ms);
    for (id, key, kind, start, end, last) in [
        ("s1", key.as_str(), "intro", 1_000, Some(30_000), false),
        ("s2", key.as_str(), "credits", 50_000, None, true),
        ("s3", "stale:1", "recap", 0, Some(5_000), false),
    ] {
        db.db()
            .query(
                "INSERT INTO media_segments (id, file_id, content_key, kind, start_ms, end_ms, \
                 is_final, source, confidence, locked, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, 'chapter', 1, ?, 0)",
            )
            .bind(id)
            .bind(file.id.as_str())
            .bind(key)
            .bind(kind)
            .bind(start)
            .bind(end)
            .bind(last)
            .bind(false)
            .execute(db.db())
            .await
            .expect("segment");
    }

    let handler = Arc::new(
        Handler::new(
            Arc::clone(&store) as Arc<dyn Items>,
            Arc::new(FakeEngine::default()),
            Arc::new(FakeSigner),
            Duration(600 * 1_000_000_000),
        )
        .with_db(db.db().clone())
        .with_segments(),
    );
    let harness = Harness::new(handler);
    let before = db.db().acquires();
    let (status, _, raw) = harness.post(&pilot.id, VALID_BODY).await;
    assert_eq!(status, 200, "start: {}", String::from_utf8_lossy(&raw));
    assert_eq!(db.db().acquires() - before, 2);
    let body: Value = serde_json::from_slice(&raw).expect("json");
    let want = serde_json::json!([
        { "kind": "intro", "start_ms": 1000, "end_ms": 30000, "final": false },
        { "kind": "credits", "start_ms": 50000, "end_ms": null, "final": true },
    ]);
    assert_eq!(body["segments"], want, "the stale recap is left out");

    let (status, raw) = harness
        .get(&format!("/api/v1/items/{}/segments", pilot.id))
        .await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&raw));
    let body: Value = serde_json::from_slice(&raw).expect("json");
    assert_eq!(body["file_id"], file.id);
    assert_eq!(body["segments"], want);

    let (status, _) = harness.get("/api/v1/items/nope/segments").await;
    assert_eq!(status, 404);
}

/// An engine that answers with the manifest path vod itself builds for the
/// target, so a test sees the subtitle tokens moss asks for.
fn engine_with_real_location(mut engine: FakeEngine) -> FakeEngine {
    engine.locate = Some(Box::new(|id, target| moss_vodengine::location(id, target)));
    engine
}

/// The stream lists every text subtitle track, the selected one as the
/// default: off lists them all with no default, a text pick adds dt<N>, and a
/// PGS pick (fetched raw beside the stream) lists them with no default.
#[tokio::test]
async fn stream_lists_every_text_subtitle() {
    let off_body = r#"{"profile":{"protocols":["hls"],"packagers":["fmp4"],"video_codecs":["h264"],"audio_codecs":["aac"]},"preferences":{"subtitle_mode":"off"}}"#;
    for (name, track, body, url, pgs) in [
        (
            "off",
            subtitle_track("ass", "eng"),
            off_body,
            "hlsfmp4/f1/master-v1-a1-t.m3u8",
            false,
        ),
        (
            "text pick",
            subtitle_track("ass", "eng"),
            SUBTITLE_BODY,
            "hlsfmp4/f1/master-v1-a1-t-dt1.m3u8",
            false,
        ),
        (
            "pgs pick",
            subtitle_track("pgs", "eng"),
            SUBTITLE_BODY,
            "hlsfmp4/f1/master-v1-a1-t.m3u8",
            true,
        ),
    ] {
        let mut file = probed_file("f1", "", "a.mkv");
        file.media_info = subtitle_media_info("matroska", track);
        let harness = server(
            FakeItems {
                files: BTreeMap::from([("m1".to_string(), vec![file])]),
                ..FakeItems::default()
            },
            engine_with_real_location(FakeEngine::default()),
        );
        let (status, _, raw) = harness.post("m1", body).await;
        assert_eq!(status, 200, "{name}: {}", String::from_utf8_lossy(&raw));
        let got = decode_response(&raw);
        assert_eq!(got.url, format!("/video/{TEST_TOKEN}/{url}"), "{name}");
        if pgs {
            let subtitle = got.subtitle.expect("the PGS track is offered");
            let segments = subtitle.segments.expect("the PGS track in segments");
            assert_eq!(
                (
                    segments.playlist_url.as_str(),
                    segments.segment_url.as_str(),
                    segments.lookback_ms
                ),
                (
                    &*format!("/video/{TEST_TOKEN}/hlsfmp4/f1/index-t1.m3u8"),
                    &*format!("/video/{TEST_TOKEN}/hlsfmp4/f1/seg-{{index}}-t1.sup"),
                    30_000
                ),
                "{name}"
            );
        }
    }
}

/// An ASS track comes with the fonts attached to the file: other attachments
/// and those vod does not serve are left out, and the numbers are the file's.
#[tokio::test]
async fn an_ass_track_lists_the_attached_fonts() {
    let font = |index: i64, name: &str, mime: &str, size: i64| {
        serde_json::json!({"index": index, "name": name, "mime_type": mime,
            "size_bytes": size, "offset": 100})
    };
    let attached = serde_json::json!([
        font(0, "cover.jpg", "image/jpeg", 10),
        font(1, "Signs.ttf", "application/x-truetype-font", 10),
        font(2, "No type.OTF", "", 10),
        font(3, "", "font/ttf", 10),
        font(4, "huge.ttf", "font/ttf", (64 << 20) + 1),
        font(5, "notes.txt", "application/octet-stream", 10),
    ]);
    let url = |index: i64| format!("/video/{TEST_TOKEN}/hlsfmp4/f1/attachment-{index}");
    let fonts = serde_json::json!([
        {"url": url(1), "name": "Signs.ttf", "mime": "application/x-truetype-font"},
        {"url": url(2), "name": "No type.OTF", "mime": "application/octet-stream"},
        {"url": url(3), "name": "", "mime": "font/ttf"},
    ]);
    for (format, attached, want) in [
        ("ass", Some(&attached), Some(fonts)),
        ("ass", None, Some(serde_json::json!([]))),
        ("srt", Some(&attached), None),
    ] {
        let info = subtitle_media_info("matroska", subtitle_track(format, "eng"));
        let mut info: Value = serde_json::from_str(&info).expect("info");
        if let Some(attached) = attached {
            info["extra"] = serde_json::json!({"attachments": attached});
        }
        let mut file = probed_file("f1", "", "a.mkv");
        file.media_info = info.to_string();
        let harness = server(
            FakeItems {
                files: BTreeMap::from([("m1".to_string(), vec![file])]),
                ..FakeItems::default()
            },
            engine_with_real_location(FakeEngine::default()),
        );
        let (status, _, raw) = harness.post("m1", SUBTITLE_BODY).await;
        assert_eq!(status, 200, "{format}: {}", String::from_utf8_lossy(&raw));
        let subtitle = decode_response(&raw).subtitle.expect("a subtitle");
        let segments = subtitle.segments.expect("segments");
        assert_eq!(segments.fonts, want, "{format}");
    }
}

// --- source checks ------------------------------------------------------

struct FakeSources(Result<(), moss_vodengine::storage::stream::CheckError>);

#[async_trait]
impl Sources for FakeSources {
    async fn check(
        &self,
        _file: &VideoFile,
    ) -> Result<(), moss_vodengine::storage::stream::CheckError> {
        self.0.clone()
    }
}

#[tokio::test]
async fn start_returns_422_invalid_stream_layout_when_source_reports_invalid_layout() {
    let mut file = probed_file("f1", "", "a.mkv");
    file.media_info = test_media_info();
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        FakeEngine::default(),
    )
    .with_sources(Arc::new(FakeSources(Err(
        moss_vodengine::storage::stream::CheckError::InvalidLayout("bad layout".to_string()),
    ))));

    let (status, body) = post(&Harness::new(Arc::new(handler)), "m1").await;
    assert_eq!(status, 422, "{}", String::from_utf8_lossy(&body));
    let json: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(json["error"]["code"], "invalid_stream_layout");
}

#[tokio::test]
async fn start_keeps_503_source_unavailable_for_missing_provider() {
    let mut file = probed_file("f1", "", "a.mkv");
    file.media_info = test_media_info();
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        FakeEngine::default(),
    )
    .with_sources(Arc::new(FakeSources(Err(
        moss_vodengine::storage::stream::Unavailable::ProviderRemoved.into(),
    ))));

    let (status, body) = post(&Harness::new(Arc::new(handler)), "m1").await;
    assert_eq!(status, 503, "{}", String::from_utf8_lossy(&body));
    let json: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(json["error"]["code"], "source_unavailable");
    assert_eq!(json["error"]["details"]["reason"], "provider_removed");
}

/// A file with a `stream_sources` row is checked through the opener: with
/// none, its engine is stopped (503). A file with no row always passes.
#[tokio::test]
async fn stream_sources_checks_on_demand_files_only() {
    use crate::start::Sources;
    use moss_catalog::testing::{file_of, movie};
    use moss_platform::db::dbtest;

    let db = dbtest::open_test_db().await;
    let store = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let mut library = moss_catalog::Library {
        name: "Films".to_string(),
        kind: moss_catalog::KIND_MOVIES.to_string(),
        root_path: std::env::temp_dir().to_string_lossy().into_owned(),
        ..moss_catalog::Library::default()
    };
    store.create_library(&mut library).await.expect("library");
    let film = movie(&store, &library, "Stream", 2024).await;
    let file = file_of(
        &store,
        moss_catalog::OWNER_MOVIE,
        &film.id,
        &library,
        "Stream (2024).mkv",
        false,
    )
    .await;
    let sources = crate::sources::StreamSources::new(Arc::clone(&store));
    sources.check(&file).await.expect("a file on disk passes");

    moss_vodengine::storage::stream_sources::record(
        store.db(),
        &file.id,
        &moss_vodengine::storage::stream::OnDemand::Usenet {
            file_id: file.id.clone(),
            layout_key: "0123456789abcdef01234567".to_string(),
            size: 10,
            name: "a.mkv".to_string(),
            job: None,
            client: None,
        },
        1,
    )
    .await
    .expect("record");
    let got = sources.check(&file).await;
    assert!(
        matches!(
            got,
            Err(moss_vodengine::storage::stream::CheckError::Unavailable(
                moss_vodengine::storage::stream::Unavailable::EngineStopped
            ))
        ),
        "{got:?}"
    );
}

// --- direct play ---------------------------------------------------------

/// A file the profile plays as it is: the URL is the file itself, vod is asked
/// for no manifest, and the session says direct.
#[tokio::test]
async fn direct_play_answers_the_file_link() {
    let sessions = Arc::new(FakeSessions::default());
    let mut file = probed_file("f2", "", "Films/Odd Name (2020).MP4");
    file.media_info = rich_media_info();
    let engine = FakeEngine::default();
    let locations = engine.locations.clone();
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        engine,
    )
    .with_sessions(sessions.clone());
    let harness = Harness::new(Arc::new(handler));
    let body = r#"{
		"profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["hevc", "h264"],
		            "audio_codecs": ["aac", "ac3"], "direct_containers": ["mp4", "mkv"]},
		"preferences": {"audio_languages": ["eng"]}
	}"#;
    let (status, _, raw) = harness.post("m1", body).await;
    assert_eq!(status, 200, "body = {}", String::from_utf8_lossy(&raw));
    let got: Value = serde_json::from_slice(&raw).expect("json");
    assert_eq!(got["mode"], "direct");
    assert_eq!(got["protocol"], "file");
    assert_eq!(got["packager"], "");
    assert_eq!(got["container"], "mp4");
    assert_eq!(
        got["url"],
        format!("/video/{TEST_TOKEN}/file/f2/stream.mp4")
    );
    assert_eq!(got["processing"]["video"], "direct");
    assert_eq!(got["processing"]["audio"], "direct");
    assert_eq!(got["tracks"]["audio"], 2, "the English track");
    assert!(got["subtitle"].is_null());
    assert!(got.get("transcode_reason").is_none());
    assert_eq!(
        *locations.lock().expect("locations"),
        0,
        "no manifest asked for"
    );

    let opened = sessions.opened.lock().expect("opened");
    assert_eq!(opened[0].mode, "direct");
    assert_eq!(opened[0].protocol, "file");
    assert_eq!(opened[0].packager, "");
    assert!(opened[0].output.is_none());
}

/// The same file for a profile without direct containers is a remux, as
/// before.
#[tokio::test]
async fn no_direct_containers_keeps_the_remux() {
    let mut file = probed_file("f2", "", "a.mp4");
    file.media_info = rich_media_info();
    let harness = server(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        FakeEngine::default(),
    );
    let body = r#"{
		"profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["hevc"], "audio_codecs": ["aac"]}
	}"#;
    let (status, _, raw) = harness.post("m1", body).await;
    assert_eq!(status, 200, "body = {}", String::from_utf8_lossy(&raw));
    let got: Value = serde_json::from_slice(&raw).expect("json");
    assert_eq!(got["mode"], "remux");
    assert!(got.get("container").is_none());
}

#[test]
fn direct_location_names_the_files_extension() {
    let info = |container: &str| MediaInfo {
        container: container.to_string(),
        ..MediaInfo::default()
    };
    let cases = [
        ("Show/S01E01.mkv", "matroska", "file/f1/stream.mkv"),
        ("Film.M4V", "mp4", "file/f1/stream.m4v"),
        ("no-extension", "matroska", "file/f1/stream.mkv"),
        ("odd.ex t", "webm", "file/f1/stream.webm"),
        ("odd.verylongext", "mp4", "file/f1/stream.mp4"),
        ("odd", "avi", "file/f1/stream.bin"),
    ];
    for (rel, container, want) in cases {
        let file = probed_file("f1", "", rel);
        assert_eq!(direct_location(&file, &info(container)), want, "{rel}");
    }
}

// --- an explicit audio track ---------------------------------------------

/// An H.264 MKV with two English tracks: E-AC-3 5.1 (the default) and AC-3
/// 2.0.
fn two_english_media_info() -> String {
    serde_json::json!({
        "id": "f3",
        "container": "matroska",
        "duration_ms": 5_400_000,
        "tracks": [
            {"index": 0, "number": 1, "type": "video", "codec": "avc1.640028", "codec_name": "h264",
             "video": {"width": 1920, "height": 1080}},
            {"index": 1, "number": 1, "type": "audio", "codec": "ec-3", "codec_name": "eac3",
             "language": "eng", "default": true, "audio": {"channels": 6}},
            {"index": 2, "number": 2, "type": "audio", "codec": "ac-3", "codec_name": "ac3",
             "language": "eng", "audio": {"channels": 2}},
            {"index": 3, "number": 1, "type": "subtitle", "codec_name": "subrip",
             "subtitle_format": "srt", "language": "eng"}
        ]
    })
    .to_string()
}

fn two_english_movie() -> FakeItems {
    let mut file = probed_file("f3", "", "Films/Two (2020).mkv");
    file.media_info = two_english_media_info();
    FakeItems {
        files: BTreeMap::from([("m1".to_string(), vec![file])]),
        ..FakeItems::default()
    }
}

/// A start body that asks for `audio_track` with the English language
/// preference, and `extra` fields.
fn audio_track_body(track: i64, extra: &str) -> String {
    format!(
        r#"{{
		"profile": {{"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"],
		            "audio_codecs": ["aac", "ac3", "eac3"]{extra}}},
		"preferences": {{"audio_languages": ["eng"]}},
		"audio_track": {track}
	}}"#
    )
}

/// The second track of a language is served when the request names it, as a
/// remux, a direct play and a transcode; the session records that track.
#[tokio::test]
async fn audio_track_picks_the_second_track_of_a_language() {
    let cases = [
        ("remux", "", None, "remux"),
        (
            "direct",
            r#", "direct_containers": ["mkv"]"#,
            None,
            "direct",
        ),
        ("transcode", "", Some("720p"), "transcode"),
    ];
    for (name, extra, quality, mode) in cases {
        let sessions = Arc::new(FakeSessions::default());
        let targets = Arc::new(Mutex::new(Vec::<i64>::new()));
        let seen = targets.clone();
        let judge = mode_aware();
        let engine = engine_with_transcode(Box::new(move |info, target| {
            seen.lock().expect("targets").push(target.audio);
            judge(info, target)
        }));
        let harness = Harness::new(Arc::new(
            handler(two_english_movie(), engine).with_sessions(sessions.clone()),
        ));
        let mut body: Value = serde_json::from_str(&audio_track_body(2, extra)).expect("body");
        if let Some(quality) = quality {
            body["quality"] = quality.into();
        }
        let (status, _, raw) = harness.post("m1", &body.to_string()).await;
        assert_eq!(
            status,
            200,
            "{name}: body = {}",
            String::from_utf8_lossy(&raw)
        );
        let got: Value = serde_json::from_slice(&raw).expect("json");
        assert_eq!(got["mode"], mode, "{name}");
        assert_eq!(got["tracks"]["audio"], 2, "{name}");
        assert!(
            targets
                .lock()
                .expect("targets")
                .iter()
                .all(|audio| *audio == 2),
            "{name}: every target asked about carries track 2"
        );
        let opened = sessions.opened.lock().expect("opened");
        assert_eq!(
            opened[0]
                .audio
                .as_ref()
                .map(|a| (a.codec.as_str(), a.channels)),
            Some(("ac3", 2)),
            "{name}"
        );
    }
}

/// A number that is not an audio track of the file, or one below 1, is a 400
/// that names `audio_track`.
#[tokio::test]
async fn audio_track_unknown_or_out_of_range_is_400() {
    let harness = server(two_english_movie(), FakeEngine::default());
    for (track, got_kind) in [(3, "invalid"), (0, "out_of_range"), (-1, "out_of_range")] {
        let (status, _, raw) = harness.post("m1", &audio_track_body(track, "")).await;
        assert_eq!(
            status,
            400,
            "{track}: body = {}",
            String::from_utf8_lossy(&raw)
        );
        let env = decode_error(&raw);
        assert_eq!(env["error"]["code"], "invalid_audio", "{track}");
        assert_eq!(env["error"]["details"]["field"], "audio_track", "{track}");
        assert_eq!(env["error"]["details"]["got_kind"], got_kind, "{track}");
    }
}

/// An unknown `subtitle_track` names that field, not `burn_subtitle`.
#[tokio::test]
async fn subtitle_track_unknown_names_its_field() {
    let harness = server(two_english_movie(), FakeEngine::default());
    let body = r#"{
		"profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac", "ac3", "eac3"]},
		"subtitle_track": 4
	}"#;
    let (status, _, raw) = harness.post("m1", body).await;
    assert_eq!(status, 400, "body = {}", String::from_utf8_lossy(&raw));
    let env = decode_error(&raw);
    assert_eq!(env["error"]["code"], "invalid_subtitle");
    assert_eq!(env["error"]["details"]["field"], "subtitle_track");
}
