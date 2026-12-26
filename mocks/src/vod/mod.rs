//! A canned in-memory [`Engine`] for tests and for development before the real
//! engine is wired in. Port of `internal/vodengine/stub`.
//!
//! The answers are fixed: a probe map built from fixtures, a capability matrix
//! with remux and HLS-transcode rows, and a handler that serves an empty master
//! manifest per known item. Nothing touches the filesystem except
//! [`load_probe_dir`].

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use tokio_util::sync::CancellationToken;

use moss_vodengine::{
    Capabilities, CapabilityEntry, Error, MediaInfo, Result, Speed, Target, TrackVerdict, Verdict,
    VideoInfo, VodRequest, VodResponse, MODE_REMUX, MODE_TRANSCODE, PACKAGER_FMP4, PACKAGER_MPEGTS,
    PACKAGER_WEBM, PROTOCOL_DASH, PROTOCOL_HLS, REASON_BURN_IN_UNSUPPORTED,
    REASON_CODEC_UNSUPPORTED_FOR_TARGET, REASON_HDR_UNSUPPORTED, REASON_NOT_SELECTED,
    REASON_NO_AV_TRACKS, REASON_SUBTITLE_IMAGE_BASED, REASON_SUBTITLE_ONLY, TRACK_AUDIO,
    TRACK_SUBTITLE, TRACK_VIDEO,
};

/// A fake [`Engine`] backed by canned [`MediaInfo`] values.
pub struct Engine {
    probes: Mutex<BTreeMap<String, MediaInfo>>,
    invalidated: Mutex<Vec<String>>,
    released: Mutex<Vec<String>>,
    viewers: Mutex<Vec<(String, u64)>>,
    source: Option<std::sync::Arc<dyn moss_vodengine::Source>>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("stub::Engine").finish_non_exhaustive()
    }
}

/// Builds a stub engine, as Go's functional options do.
pub struct Builder {
    probes: BTreeMap<String, MediaInfo>,
    source: Option<std::sync::Arc<dyn moss_vodengine::Source>>,
}

impl Builder {
    /// Attaches a Source; the stub does not read from it.
    pub fn with_source(mut self, source: std::sync::Arc<dyn moss_vodengine::Source>) -> Builder {
        self.source = Some(source);
        self
    }

    /// Builds the engine.
    pub fn build(self) -> Engine {
        Engine {
            probes: Mutex::new(self.probes),
            invalidated: Mutex::new(Vec::new()),
            released: Mutex::new(Vec::new()),
            viewers: Mutex::new(Vec::new()),
            source: self.source,
        }
    }
}

/// Starts a stub engine serving `probes` keyed by item ID, as Go's `New`.
pub fn new(probes: BTreeMap<String, MediaInfo>) -> Builder {
    let mut canned = BTreeMap::new();
    for (id, info) in probes {
        canned.insert(id, clone_info(&info));
    }
    Builder {
        probes: canned,
        source: None,
    }
}

/// Reads `*.json` probe fixtures from `dir` into a map keyed by ID, as Go's
/// `LoadProbeDir`.
pub fn load_probe_dir(
    dir: &std::path::Path,
) -> std::result::Result<BTreeMap<String, MediaInfo>, String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("vodengine/stub: read probe dir: {e}"))?;
    let mut names: Vec<_> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("vodengine/stub: read probe dir: {e}"))?;
        names.push(entry.path());
    }
    // Go's os.ReadDir sorts by file name; do the same so a duplicate-id error
    // names the same file in both trees.
    names.sort();
    let mut probes = BTreeMap::new();
    for path in names {
        if path.is_dir() || path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let data = std::fs::read(&path).map_err(|e| format!("vodengine/stub: read {name}: {e}"))?;
        let info: MediaInfo = serde_json::from_slice(&data)
            .map_err(|e| format!("vodengine/stub: decode {name}: {e}"))?;
        let id = match info.id.as_str() {
            Some(id) if !id.is_empty() => id.to_string(),
            _ => return Err(format!("vodengine/stub: {name} has no id")),
        };
        if probes.contains_key(&id) {
            return Err(format!("vodengine/stub: duplicate id {id:?} in {name}"));
        }
        probes.insert(id, info);
    }
    Ok(probes)
}

impl Engine {
    /// The Source passed to the builder, if any.
    pub fn source(&self) -> Option<&std::sync::Arc<dyn moss_vodengine::Source>> {
        self.source.as_ref()
    }

    /// Serves `info` as the probe of `id` from now on.
    pub fn add(&self, id: &str, info: MediaInfo) {
        if let Ok(mut probes) = self.probes.lock() {
            probes.insert(id.to_string(), info);
        }
    }

    /// The viewers `release` was called with, in order.
    pub fn released(&self) -> Vec<String> {
        self.released
            .lock()
            .map(|list| list.clone())
            .unwrap_or_default()
    }

    /// The viewer of each request `serve` got and where it begins, in order.
    pub fn viewers(&self) -> Vec<(String, u64)> {
        self.viewers
            .lock()
            .map(|list| list.clone())
            .unwrap_or_default()
    }

    /// The IDs passed to [`Engine::invalidate`], in order, for assertions.
    pub fn invalidated(&self) -> Vec<String> {
        self.invalidated
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    /// This engine as a shared trait object.
    pub fn shared(self) -> std::sync::Arc<dyn moss_vodengine::Engine> {
        std::sync::Arc::new(self)
    }
}

#[async_trait]
impl moss_vodengine::Engine for Engine {
    async fn serve(&self, request: VodRequest) -> VodResponse {
        if let Ok(mut list) = self.viewers.lock() {
            list.push((request.viewer.clone(), request.start_ms));
        }
        let not_found = || VodResponse {
            status: 404,
            headers: [(
                "content-type".to_string(),
                "text/plain; charset=utf-8".to_string(),
            )]
            .into_iter()
            .collect(),
            body: b"404 page not found\n".to_vec(),
            ..VodResponse::default()
        };
        let trimmed = request.path.trim_matches('/');
        let parts: Vec<&str> = trimmed.split('/').collect();
        if parts.len() != 3 {
            return not_found();
        }
        let (prefix, id, artifact) = (parts[0], parts[1], parts[2]);

        let (body, content_type) = match prefix {
            "hls" | "hlsfmp4" => {
                if !artifact.starts_with("master") || !artifact.ends_with(".m3u8") {
                    return not_found();
                }
                (
                    "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXT-X-ENDLIST\n",
                    "application/vnd.apple.mpegurl",
                )
            }
            "dash" => {
                if artifact != "manifest.mpd" {
                    return not_found();
                }
                (
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"/>",
                    "application/dash+xml",
                )
            }
            _ => return not_found(),
        };

        let known = self
            .probes
            .lock()
            .map(|p| p.contains_key(id))
            .unwrap_or(false);
        if !known {
            return not_found();
        }

        let mut response = VodResponse {
            status: 200,
            body: body.as_bytes().to_vec(),
            ..VodResponse::default()
        };
        response
            .headers
            .insert("content-type".to_string(), content_type.to_string());
        response
    }

    async fn probe(&self, id: &str, cancel: &CancellationToken) -> Result<MediaInfo> {
        if cancel.is_cancelled() {
            return Err(moss_vodengine::CONTEXT_CANCELED.clone());
        }
        let found = self
            .probes
            .lock()
            .map(|p| p.get(id).cloned())
            .unwrap_or_default();
        found.ok_or_else(|| moss_vodengine::ERR_NOT_FOUND.clone())
    }

    async fn capabilities(&self) -> Capabilities {
        synchronous_capabilities()
    }

    async fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict> {
        can_serve(info, target)
    }

    async fn location(&self, id: &str, target: &Target) -> Result<String> {
        synchronous_location(id, target)
    }

    async fn with_engine(
        &self,
        task: moss_vodengine::EngineTask,
    ) -> Result<moss_vodengine::TaskOutput> {
        Ok(task(&SYNC_STUB))
    }

    async fn invalidate(&self, id: &str) {
        if let Ok(mut list) = self.invalidated.lock() {
            list.push(id.to_string());
        }
    }

    async fn release(&self, viewer: &str) {
        if let Ok(mut list) = self.released.lock() {
            list.push(viewer.to_string());
        }
    }

    async fn set_hardware(&self, _settings: &moss_vodengine::HWSettings) -> Result<()> {
        // The stub was built without ffmpeg, like a real engine started with
        // transcoding off.
        Err(moss_vodengine::ERR_TRANSCODE_OFF.clone())
    }

    async fn close(&self) -> Result<()> {
        Ok(())
    }
}

/// The stub's synchronous view.
///
/// The stub holds no engine state and never blocks, so `with_engine` answers its
/// task inline on the calling thread and the async calls delegate here.
struct SyncStub;

/// The one synchronous view there is; the stub is stateless.
const SYNC_STUB: SyncStub = SyncStub;

impl moss_vodengine::SyncEngine for SyncStub {
    fn capabilities(&self) -> Capabilities {
        synchronous_capabilities()
    }

    fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict> {
        can_serve(info, target)
    }

    fn location(&self, id: &str, target: &Target) -> Result<String> {
        synchronous_location(id, target)
    }
}

/// The capability matrix the stub advertises.
fn synchronous_capabilities() -> Capabilities {
    let target = |protocol: &str, packager: &str| Target {
        protocol: protocol.to_string(),
        packager: packager.to_string(),
        ..Target::default()
    };
    let mut entries = vec![
        CapabilityEntry {
            target: target(PROTOCOL_HLS, PACKAGER_MPEGTS),
            codec: "h264".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_HLS, PACKAGER_MPEGTS),
            codec: "aac".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_HLS, PACKAGER_FMP4),
            codec: "h264".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_HLS, PACKAGER_FMP4),
            codec: "aac".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_HLS, PACKAGER_FMP4),
            codec: "hevc".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_DASH, PACKAGER_FMP4),
            codec: "h264".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_DASH, PACKAGER_FMP4),
            codec: "aac".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_DASH, PACKAGER_WEBM),
            codec: "vp9".into(),
            mode: MODE_REMUX.into(),
        },
        CapabilityEntry {
            target: target(PROTOCOL_DASH, PACKAGER_WEBM),
            codec: "opus".into(),
            mode: MODE_REMUX.into(),
        },
    ];
    for t in transcode_targets() {
        entries.push(CapabilityEntry {
            target: t.clone(),
            codec: "h264".into(),
            mode: MODE_TRANSCODE.into(),
        });
        entries.push(CapabilityEntry {
            target: t,
            codec: "aac".into(),
            mode: MODE_TRANSCODE.into(),
        });
    }
    Capabilities {
        version: 2,
        entries,
        transcode_pending: false,
        transcode: Some(moss_vodengine::TranscodeCapabilities {
            targets: transcode_targets(),
            video_codecs: vec!["h264".into()],
            audio_codecs: vec!["aac".into()],
            burn_in: vec!["pgs".into(), "vobsub".into()],
            max_height: 2160,
            hdr: false,
            dolby_vision: false,
            hwaccel: String::new(),
            ffmpeg: "stub".into(),
            ..moss_vodengine::TranscodeCapabilities::default()
        }),
    }
}

/// The manifest location of `id` for `target`.
fn synchronous_location(id: &str, target: &Target) -> Result<String> {
    if id.is_empty() {
        return Err(moss_vodengine::ERR_NOT_FOUND.clone());
    }
    let (prefix, artifact) = location_parts(target)?;
    let artifact = match &target.transcode {
        None => artifact.to_string(),
        Some(spec) => {
            check_transcode_target(target)?;
            format!("master-{}.m3u8", transcode_token(spec))
        }
    };
    Ok(format!("{prefix}/{}/{artifact}", path_escape(id)))
}

/// `url.PathEscape`: everything outside unreserved plus `$&+=:@` is escaped,
/// including `/`, `;` and `,`.
fn path_escape(id: &str) -> String {
    const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~')
        .remove(b'$')
        .remove(b'&')
        .remove(b'+')
        .remove(b'=')
        .remove(b':')
        .remove(b'@');
    utf8_percent_encode(id, PATH_SEGMENT).to_string()
}

/// The HLS locations a transcode Target can name.
fn transcode_targets() -> Vec<Target> {
    vec![
        Target {
            protocol: PROTOCOL_HLS.into(),
            packager: PACKAGER_MPEGTS.into(),
            ..Target::default()
        },
        Target {
            protocol: PROTOCOL_HLS.into(),
            packager: PACKAGER_FMP4.into(),
            ..Target::default()
        },
    ]
}

/// `CanServe`, shared with the tests.
fn can_serve(info: &MediaInfo, target: &Target) -> Result<Verdict> {
    location_parts(target)?;
    if target.transcode.is_some() {
        check_transcode_target(target)?;
    }
    for (track_type, number) in [
        (TRACK_VIDEO, target.video),
        (TRACK_AUDIO, target.audio),
        (TRACK_SUBTITLE, target.subtitle),
    ] {
        if number > 0 && !has_track(info, track_type, number) {
            return Err(Error::new(format!(
                "vodengine/stub: no {track_type} track {number}"
            )));
        }
    }
    if let Some(burn) = &target.transcode {
        if burn.burn_subtitle > 0 {
            if !has_track(info, TRACK_SUBTITLE, burn.burn_subtitle) {
                return Err(Error::new(format!(
                    "vodengine/stub: no subtitle track {} to burn in",
                    burn.burn_subtitle
                )));
            }
            if burn.burn_subtitle == target.subtitle {
                return Err(Error::new(format!(
                    "vodengine/stub: burn subtitle {} is also selected",
                    burn.burn_subtitle
                )));
            }
        }
    }
    if target.transcode.is_some() {
        return Ok(transcode_verdict(info, target));
    }

    let mut verdict = Verdict {
        ok: true,
        mode: MODE_REMUX.into(),
        tracks: Vec::new(),
        speed: Speed::Unknown,
    };
    let (mut av_tracks, mut served_av) = (0, 0);
    for track in &info.tracks {
        if track.track_type == TRACK_VIDEO || track.track_type == TRACK_AUDIO {
            av_tracks += 1;
        }
        let mut tv = TrackVerdict {
            index: track.index,
            served: true,
            ..TrackVerdict::default()
        };
        if track.track_type == TRACK_SUBTITLE && is_image_subtitle(&track.subtitle_format) {
            tv.served = false;
            tv.reason = REASON_SUBTITLE_IMAGE_BASED.into();
        } else if track.codec_name == "hevc"
            && target.protocol == PROTOCOL_HLS
            && target.packager == PACKAGER_MPEGTS
        {
            tv.served = false;
            tv.reason = REASON_CODEC_UNSUPPORTED_FOR_TARGET.into();
        } else if track.track_type == TRACK_VIDEO || track.track_type == TRACK_AUDIO {
            served_av += 1;
        }
        verdict.tracks.push(tv);
    }
    if served_av == 0 {
        verdict.ok = false;
        let reason = if av_tracks == 0 {
            REASON_SUBTITLE_ONLY
        } else {
            REASON_NO_AV_TRACKS
        };
        for tv in &mut verdict.tracks {
            if tv.reason.is_empty() {
                tv.served = false;
                tv.reason = reason.into();
            }
        }
    }
    Ok(verdict)
}

/// The transcode input rules that need no MediaInfo, so `can_serve` and
/// `location` refuse the same Targets.
fn check_transcode_target(target: &Target) -> Result<()> {
    if target.protocol != PROTOCOL_HLS
        || (target.packager != PACKAGER_MPEGTS && target.packager != PACKAGER_FMP4)
    {
        return Err(unsupported(format!(
            "vodengine/stub: transcode needs hls+mpegts or hls+fmp4, not {}+{}",
            target.protocol, target.packager
        )));
    }
    if target.video == 0 {
        return Err(Error::new("vodengine/stub: transcode needs a video track"));
    }
    let codec = target
        .transcode
        .as_ref()
        .map(|t| t.video_codec.as_str())
        .unwrap_or("");
    if codec != "h264" {
        return Err(Error::new(format!(
            "vodengine/stub: transcode video codec {codec:?}: only h264 is supported"
        )));
    }
    Ok(())
}

/// `fmt.Errorf("...: %w", vodengine.ErrUnsupportedFormat)`.
fn unsupported(message: String) -> Error {
    Error::wrap(
        format!(
            "{message}: {}",
            moss_vodengine::ERR_UNSUPPORTED_FORMAT.message()
        ),
        &moss_vodengine::ERR_UNSUPPORTED_FORMAT,
    )
}

/// The transcode half of `can_serve`: only the selected video, the selected
/// audio and the burn-in subtitle are re-encoded; other A/V tracks are
/// `not_selected` and text subtitles keep the remux rules.
fn transcode_verdict(info: &MediaInfo, target: &Target) -> Verdict {
    let video_idx = track_index(info, TRACK_VIDEO, target.video);
    let audio_idx = if target.audio > 0 {
        track_index(info, TRACK_AUDIO, target.audio)
    } else {
        usize::MAX
    };
    let burn_number = target
        .transcode
        .as_ref()
        .map(|t| t.burn_subtitle)
        .unwrap_or(0);
    let burn_idx = if burn_number > 0 {
        track_index(info, TRACK_SUBTITLE, burn_number)
    } else {
        usize::MAX
    };

    let mut verdict = Verdict {
        ok: true,
        mode: MODE_TRANSCODE.into(),
        tracks: Vec::new(),
        speed: Speed::Unknown,
    };
    for (i, track) in info.tracks.iter().enumerate() {
        let mut tv = TrackVerdict {
            index: track.index,
            ..TrackVerdict::default()
        };
        if i == video_idx {
            tv.served = transcode_input(&track.codec_name)
                && track
                    .video
                    .as_ref()
                    .map(|v| v.hdr.is_empty())
                    .unwrap_or(true);
            if tv.served {
                tv.mode = MODE_TRANSCODE.into();
            } else if track
                .video
                .as_ref()
                .map(|v| !v.hdr.is_empty())
                .unwrap_or(false)
            {
                tv.reason = REASON_HDR_UNSUPPORTED.into();
            } else {
                tv.reason = REASON_CODEC_UNSUPPORTED_FOR_TARGET.into();
            }
            if !tv.served {
                verdict.ok = false;
            }
        } else if i == audio_idx {
            tv.served = true;
            tv.mode = MODE_TRANSCODE.into();
        } else if track.track_type == TRACK_VIDEO || track.track_type == TRACK_AUDIO {
            tv.reason = REASON_NOT_SELECTED.into();
        } else if i == burn_idx {
            match subtitle_format(track).as_str() {
                "pgs" | "vobsub" => {
                    tv.served = true;
                    tv.burn_in = true;
                    tv.mode = MODE_TRANSCODE.into();
                }
                _ => {
                    tv.reason = REASON_BURN_IN_UNSUPPORTED.into();
                    verdict.ok = false;
                }
            }
        } else if track.track_type == TRACK_SUBTITLE && is_image_subtitle(&subtitle_format(track)) {
            tv.reason = REASON_SUBTITLE_IMAGE_BASED.into();
        } else {
            tv.served = true;
            tv.mode = MODE_REMUX.into();
        }
        verdict.tracks.push(tv);
    }
    verdict
}

/// The `-q` part of vod's URL grammar.
fn transcode_token(spec: &moss_vodengine::TranscodeSpec) -> String {
    let mut token = format!("qh{}r{}", spec.max_height, spec.max_bitrate_bps / 1000);
    if spec.burn_subtitle != 0 {
        token.push_str(&format!("b{}", spec.burn_subtitle));
    }
    token
}

fn transcode_input(codec: &str) -> bool {
    matches!(codec, "h264" | "hevc" | "av1" | "vp8" | "vp9")
}

fn track_index(info: &MediaInfo, track_type: &str, number: i64) -> usize {
    info.tracks
        .iter()
        .position(|t| t.track_type == track_type && t.number == number)
        .unwrap_or(usize::MAX)
}

fn subtitle_format(track: &moss_vodengine::Track) -> String {
    let format = if track.subtitle_format.is_empty() {
        track.codec_name.as_str()
    } else {
        track.subtitle_format.as_str()
    };
    format.to_lowercase()
}

fn location_parts(target: &Target) -> Result<(&'static str, &'static str)> {
    match (target.protocol.as_str(), target.packager.as_str()) {
        (PROTOCOL_HLS, PACKAGER_MPEGTS) => Ok(("hls", "master.m3u8")),
        (PROTOCOL_HLS, PACKAGER_FMP4) => Ok(("hlsfmp4", "master.m3u8")),
        (PROTOCOL_DASH, PACKAGER_FMP4) => Ok(("dash", "manifest.mpd")),
        (PROTOCOL_DASH, PACKAGER_WEBM) => Ok(("dash", "manifest.mpd")),
        _ => Err(unsupported(format!(
            "vodengine/stub: target {}/{}",
            target.protocol, target.packager
        ))),
    }
}

fn has_track(info: &MediaInfo, track_type: &str, number: i64) -> bool {
    info.tracks
        .iter()
        .any(|t| t.track_type == track_type && t.number == number)
}

fn is_image_subtitle(format: &str) -> bool {
    matches!(
        format.to_lowercase().as_str(),
        "pgs"
            | "pgssub"
            | "hdmv_pgs_subtitle"
            | "dvdsub"
            | "dvd_subtitle"
            | "vobsub"
            | "dvb_subtitle"
            | "xsub"
    )
}

/// Go's `cloneInfo`: the canned value must never be handed out by reference.
fn clone_info(info: &MediaInfo) -> MediaInfo {
    info.clone()
}

/// A [`VideoInfo`] for the fixtures, so a test spells the same fields Go's
/// `baseInfo` does.
pub fn video_info(width: i64, height: i64, frame_rate: f64, hdr: &str) -> VideoInfo {
    VideoInfo {
        width,
        height,
        frame_rate,
        hdr: hdr.to_string(),
        dolby_vision: None,
    }
}
