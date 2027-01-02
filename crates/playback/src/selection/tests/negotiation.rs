//! The negotiation promise: when [`select_with_defaults`] answers with a
//! stream, the client decodes every part of that stream, as its profile
//! states it.
//!
//! Selection runs against vod's own rules, not a fake: the capability matrix,
//! `can_serve_with` and, for what a transcode puts out, vod's `output_size`,
//! `level`, `codecs_attr` and the `-c:a aac -ac 2` audio of `ffargs::build`.
//! The oracle ([`fits`]) is written apart from selection's own matching
//! (`codec_allowed`, `limits::video_misfit`), and the generators make each
//! track's facts first and then write the probe's codec string from them, so
//! the oracle knows the truth without selection's parser.
//!
//! Run by `.agents/skills/verify-stream-negotiation/scripts/check.sh`. Each
//! property names the harm it guards in its doc comment.

use std::collections::{BTreeMap, HashSet};

use proptest::prelude::*;
use proptest::sample::{select, subsequence};
use proptest::test_runner::{Config, TestCaseError, TestRunner};

use moss_vodengine::real::{
    can_serve_with, capability_matrix, codecs_attr, default_bitrate, level, not_tested,
    output_size, pick_track, sort_capability_entries, transcode_capabilities_for,
    transcode_entries, FfmpegInfo, ToneMapping,
};
use moss_vodengine::{
    AudioInfo, Capabilities, FfmpegTest, MediaInfo, Speed, Target, Track, TranscodeSpec, Verdict,
    VideoInfo, PACKAGER_FMP4, PACKAGER_MPEGTS, PACKAGER_WEBM, PROTOCOL_DASH, PROTOCOL_HLS,
    TRACK_AUDIO, TRACK_SUBTITLE, TRACK_VIDEO, TRANSCODE_HEVC10,
};

use crate::selection::{
    select_with_defaults, AudioLimit, ClientProfile, Defaults, Error, Preferences, Selection,
    VideoLimit, MODE_DIRECT, QUALITY_1080P, QUALITY_480P, QUALITY_720P, QUALITY_AUTO,
    QUALITY_ORIGINAL,
};

// ---------------------------------------------------------------------------
// The engine: vod's real rules, as `vod::api::Engine` assembles them.
// ---------------------------------------------------------------------------

/// One build of vod: whether it transcodes, whether a tone-map chain passed
/// its probe, and what its ffmpeg has.
#[derive(Debug, Clone)]
struct Engine {
    transcode_on: bool,
    hdr_ok: bool,
    /// Whether that chain applies a Dolby Vision RPU.
    dovi_ok: bool,
    eac3_encoder: bool,
    /// Whether a hardware encoder passed the probe for 10-bit HEVC.
    hevc10_encoder: bool,
    /// An audio decoder this ffmpeg lacks, by vod's decoder name.
    missing_decoder: Option<&'static str>,
    /// How fast a conversion to 1080 lines is, as a multiple of real time;
    /// `None` is a server that has not measured it.
    speed: Option<f64>,
    /// The speed is only the most it can be: the host was too slow to be timed.
    speed_is_limit: bool,
    /// A speed that is not known is that of a software conversion.
    software: bool,
}

impl Engine {
    fn ffmpeg(&self) -> FfmpegInfo {
        let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<HashSet<_>>();
        let mut encoders = set(&["libx264", "aac"]);
        if self.eac3_encoder {
            encoders.insert("eac3".into());
        }
        let mut decoders = set(&[
            "h264",
            "hevc",
            "av1",
            "vp8",
            "vp9",
            "mpeg2video",
            "aac",
            "ac3",
            "eac3",
            "dca",
            "truehd",
            "flac",
            "opus",
            "vorbis",
            "mp3",
            "mp2",
            "pcm_s16le",
            "alac",
        ]);
        if let Some(missing) = self.missing_decoder {
            decoders.remove(missing);
        }
        FfmpegInfo {
            version: "test".into(),
            encoders,
            decoders,
            filters: set(&["scale", "overlay", "format"]),
        }
    }

    /// `HWState::codecs`: of the codecs that need a hardware encoder, selection
    /// asks for 10-bit HEVC only.
    fn hardware_codecs(&self) -> Vec<String> {
        self.hevc10_encoder
            .then(|| TRANSCODE_HEVC10.to_string())
            .into_iter()
            .collect()
    }

    /// `vod::api::Engine::capabilities`.
    fn capabilities(&self) -> Capabilities {
        let mut caps = capability_matrix();
        if !self.transcode_on {
            return caps;
        }
        caps.entries
            .extend(transcode_entries(&self.hardware_codecs()));
        sort_capability_entries(&mut caps.entries);
        let mut section = transcode_capabilities_for(&self.ffmpeg());
        section.video_codecs.extend(self.hardware_codecs());
        section.hdr = self.hdr_ok;
        section.dolby_vision = self.dovi_ok;
        caps.transcode = Some(section);
        caps
    }

    /// `vod::api::Engine::can_serve`, with its `check_codec` step. The encoder
    /// is always free here: a refusal only moves selection on to H.264.
    fn can_serve(&self, info: &MediaInfo, target: &Target) -> moss_vodengine::Result<Verdict> {
        if let Some(spec) = &target.transcode {
            if spec.video_codec != "h264" && !self.hardware_codecs().contains(&spec.video_codec) {
                return Err(moss_vodengine::Error::new("no hardware encoder"));
            }
        }
        let ff = self.transcode_on.then(|| self.ffmpeg());
        let tone_map = ToneMapping {
            hdr: self.hdr_ok,
            dolby_vision: self.dovi_ok,
        };
        let mut verdict = can_serve_with(info, target, self.transcode_on, tone_map, ff.as_ref())?;
        if let (true, Some(spec)) = (verdict.ok, &target.transcode) {
            let source = (info.tracks.iter())
                .find(|t| t.track_type == "video" && t.number == target.video)
                .and_then(|t| t.video.as_ref())
                .expect("a video track");
            let (_, height) = output_size(source.width, source.height, spec.max_height);
            verdict.speed = self.speed_at(height);
        }
        Ok(verdict)
    }

    /// The expected speed of a conversion to `height` lines.
    fn speed_at(&self, height: i64) -> Speed {
        let unknown = if self.software {
            Speed::NotMeasured
        } else {
            Speed::Unknown
        };
        self.speed.map_or(unknown, |speed| {
            let speed = speed * 1080.0 / height as f64;
            if self.speed_is_limit {
                Speed::AtMost(speed)
            } else {
                Speed::Times(speed)
            }
        })
    }
}

// ---------------------------------------------------------------------------
// What a track is, before it is written as a probe answer.
// ---------------------------------------------------------------------------

/// The decoder facts of a video track. `None` is a fact the probe's codec
/// string does not carry; the contract takes it to fit.
#[derive(Debug, Clone, PartialEq)]
struct VideoFacts {
    family: &'static str,
    profile: Option<String>,
    level: Option<i64>,
    depth: Option<i64>,
    hdr: &'static str,
    width: i64,
    height: i64,
}

#[derive(Debug, Clone, PartialEq)]
struct AudioFacts {
    family: &'static str,
    channels: i64,
}

/// A video track as vod's probe reports it: the short name, the RFC 6381
/// string, and the facts that string carries.
fn video_track(index: i64, number: i64, facts: &VideoFacts, default: bool) -> (Track, VideoFacts) {
    let mut shown = facts.clone();
    let codec = match facts.family {
        "h264" => {
            let idc = match facts.profile.as_deref() {
                Some("baseline") => 66,
                Some("main") => 77,
                Some("high10") => 110,
                Some("high422") => 122,
                Some("high444") => 244,
                _ => 100,
            };
            format!("avc1.{idc:02x}00{:02x}", facts.level.unwrap_or(40))
        }
        "hevc" if facts.hdr == "dolby_vision" && facts.profile.is_none() => {
            // vod names a Dolby Vision sample entry by its own profile, which
            // the limits cannot read.
            "dvh1.05.06".to_string()
        }
        "hevc" => {
            let idc = match facts.profile.as_deref() {
                Some("main10") => 2,
                Some("rext") => 4,
                _ => 1,
            };
            let level = facts.level.unwrap_or(41);
            // Both names a file can have; the odd levels get the second.
            let entry = ["hvc1", "hev1"][(level % 2) as usize];
            format!("{entry}.{idc}.6.L{}.B0", level * 3)
        }
        "av1" => {
            let p = match facts.profile.as_deref() {
                Some("high") => 1,
                Some("professional") => 2,
                _ => 0,
            };
            let level = facts.level.unwrap_or(40);
            let idx = (level / 10 - 2) * 4 + level % 10;
            format!("av01.{p}.{idx:02}M.{:02}", facts.depth.unwrap_or(8))
        }
        // vod writes VP8 and VP9 without detail.
        "vp8" | "vp9" => {
            shown.profile = None;
            shown.level = None;
            shown.depth = None;
            facts.family.to_string()
        }
        _ => {
            shown.profile = None;
            shown.level = None;
            shown.depth = None;
            String::new()
        }
    };
    let name = if facts.family == "mpeg2video" {
        "mpeg2video"
    } else {
        facts.family
    };
    let track = Track {
        index,
        number,
        track_type: TRACK_VIDEO.into(),
        codec_name: name.into(),
        codec,
        default,
        video: Some(VideoInfo {
            width: facts.width,
            height: facts.height,
            hdr: facts.hdr.into(),
            ..VideoInfo::default()
        }),
        ..Track::default()
    };
    (track, shown)
}

fn audio_codec_string(family: &str) -> &'static str {
    match family {
        "aac" => "mp4a.40.2",
        "mp3" => "mp4a.6B",
        "ac3" => "ac-3",
        "eac3" => "ec-3",
        "flac" => "fLaC",
        "opus" => "opus",
        "vorbis" => "vorbis",
        "dts" => "mp4a.A9",
        _ => "",
    }
}

fn audio_track(
    index: i64,
    number: i64,
    facts: &AudioFacts,
    language: &str,
    default: bool,
) -> Track {
    Track {
        index,
        number,
        track_type: TRACK_AUDIO.into(),
        codec_name: facts.family.into(),
        codec: audio_codec_string(facts.family).into(),
        language: language.into(),
        default,
        audio: Some(AudioInfo {
            channels: facts.channels,
            ..AudioInfo::default()
        }),
        ..Track::default()
    }
}

fn subtitle_track(index: i64, number: i64, format: &str, language: &str) -> Track {
    let (codec_name, subtitle_format) = match format {
        "srt" => ("subrip", "srt"),
        "ass" => ("ass", "ass"),
        "pgs" => ("hdmv_pgs_subtitle", "pgs"),
        _ => ("dvd_subtitle", "vobsub"),
    };
    Track {
        index,
        number,
        track_type: TRACK_SUBTITLE.into(),
        codec_name: codec_name.into(),
        subtitle_format: subtitle_format.into(),
        language: language.into(),
        ..Track::default()
    }
}

/// A file: its probe answer and, per track index, the facts its codec
/// strings carry.
#[derive(Debug, Clone)]
struct File {
    info: MediaInfo,
    video: BTreeMap<i64, VideoFacts>,
    audio: BTreeMap<i64, AudioFacts>,
}

// ---------------------------------------------------------------------------
// The stream the client gets, by vod's rules.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct VideoOut {
    name: String,
    codec: String,
    facts: VideoFacts,
}

#[derive(Debug, Clone, PartialEq)]
struct AudioOut {
    name: String,
    codec: String,
    channels: i64,
}

#[derive(Debug, Clone, PartialEq)]
struct Stream {
    /// The file's container, for a direct play.
    container: Option<String>,
    protocol: String,
    packager: String,
    video: Option<VideoOut>,
    audio: Option<AudioOut>,
    /// Bits per second; 0 is unknown.
    bitrate: u64,
}

/// The transcode's audio: `ffargs::build` writes `-c:a aac -ac 2 -b:a 160k`.
const TRANSCODE_AUDIO_BPS: u64 = 160_000;

fn source_video(file: &File, number: i64) -> Option<VideoOut> {
    let idx = pick_track(&file.info, TRACK_VIDEO, number);
    let track = file.info.tracks.get(usize::try_from(idx).ok()?)?;
    Some(VideoOut {
        name: track.codec_name.clone(),
        codec: track.codec.clone(),
        facts: file.video.get(&track.index)?.clone(),
    })
}

fn source_audio(file: &File, number: i64) -> Option<AudioOut> {
    let idx = pick_track(&file.info, TRACK_AUDIO, number);
    let track = file.info.tracks.get(usize::try_from(idx).ok()?)?;
    Some(AudioOut {
        name: track.codec_name.clone(),
        codec: track.codec.clone(),
        channels: file.audio.get(&track.index)?.channels,
    })
}

/// What vod sends for `selection`: the file itself for a direct play, the
/// selected tracks copied for a remux, the audio converted for an audio
/// transcode, and for a transcode vod's H.264 with the source audio beside it
/// or stereo AAC in it.
fn delivered(file: &File, selection: &Selection) -> Stream {
    let target = &selection.target;
    let mut stream = Stream {
        container: None,
        protocol: target.protocol.clone(),
        packager: target.packager.clone(),
        video: source_video(file, target.video),
        audio: source_audio(file, target.audio),
        bitrate: file.info.bitrate_bps,
    };
    if selection.mode == MODE_DIRECT {
        stream.container = Some(file.info.container.clone());
        return stream;
    }
    if let Some(spec) = &target.transcode {
        let source = stream.video.take().expect("a transcode has a source video");
        let (width, height) = output_size(source.facts.width, source.facts.height, spec.max_height);
        let codec = codecs_attr(&spec.video_codec, height, false);
        let level = level(height)
            .replace('.', "")
            .parse::<i64>()
            .expect("level");
        // `pixel_filter` ends the chain in yuv420p (or nv12), and a tone map
        // ends in SDR. For 10-bit HEVC it ends in p010 and there is no tone map.
        let deep = spec.video_codec == TRANSCODE_HEVC10;
        let (family, profile, depth) = if deep {
            ("hevc", "main10", 10)
        } else {
            ("h264", "high", 8)
        };
        stream.video = Some(VideoOut {
            name: family.into(),
            codec,
            facts: VideoFacts {
                family,
                profile: Some(profile.into()),
                level: Some(level),
                depth: Some(depth),
                hdr: if deep { source.facts.hdr } else { "" },
                width,
                height,
            },
        });
        // Without a spec for the audio, `ffargs::build` mixes it to stereo.
        let source_bps = file
            .info
            .tracks
            .iter()
            .find(|t| t.track_type == TRACK_AUDIO && t.number == target.audio)
            .map_or(0, |t| t.bitrate_bps);
        let audio_bps = match &target.audio_transcode {
            Some(audio) if audio.codec == "copy" => source_bps,
            Some(audio) => {
                stream.audio = Some(AudioOut {
                    name: audio.codec.clone(),
                    codec: audio_codec_string(&audio.codec).into(),
                    channels: audio.channels,
                });
                audio.bitrate_bps
            }
            None => {
                // `ffargs::build` maps audio only when the target names a track.
                stream.audio = (target.audio > 0).then(|| AudioOut {
                    name: "aac".into(),
                    codec: "mp4a.40.2".into(),
                    channels: 2,
                });
                TRANSCODE_AUDIO_BPS
            }
        };
        let video_bps = if spec.max_bitrate_bps == 0 {
            default_bitrate(height)
        } else {
            spec.max_bitrate_bps
        };
        stream.bitrate = video_bps + if stream.audio.is_some() { audio_bps } else { 0 };
        return stream;
    }
    if let Some(audio) = &target.audio_transcode {
        stream.audio = Some(AudioOut {
            name: audio.codec.clone(),
            codec: audio_codec_string(&audio.codec).into(),
            channels: audio.channels,
        });
    }
    stream
}

// ---------------------------------------------------------------------------
// The oracle: what the profile says the client plays.
// ---------------------------------------------------------------------------

/// The short codec name behind a spelling, as the API documents the
/// spellings a profile may use. Written apart from `selection::codec_family`.
fn family(spelling: &str) -> &'static str {
    let s = spelling.trim().to_lowercase().replace("h.26", "h26");
    let mut parts = s.split('.');
    let head = parts.next().unwrap_or_default();
    if head == "mp4a" {
        return match parts.next().unwrap_or_default() {
            "40" if parts.next() == Some("34") => "mp3",
            "" | "40" => "aac",
            "69" | "6b" => "mp3",
            "a5" => "ac3",
            "a6" => "eac3",
            _ => "",
        };
    }
    match head {
        "h264" | "avc" | "avc1" | "avc3" => "h264",
        "hevc" | "h265" | "hvc1" | "hev1" | "dvh1" | "dvhe" => "hevc",
        "av1" | "av01" => "av1",
        "vp8" => "vp8",
        "vp9" | "vp09" => "vp9",
        "mpeg2video" | "mpeg2" => "mpeg2video",
        "aac" => "aac",
        "mp3" => "mp3",
        "ac3" | "ac-3" => "ac3",
        "eac3" | "ec-3" | "ec3" | "e-ac-3" => "eac3",
        "dts" | "dca" | "dtsc" | "dtse" | "dtsh" | "dtsl" => "dts",
        "truehd" | "mlpa" => "truehd",
        "flac" => "flac",
        "opus" => "opus",
        "vorbis" => "vorbis",
        _ => "",
    }
}

/// Whether a spelling names a profile or level ("avc1.640028"), not only a
/// codec. "mp4a.40" names AAC by its object type and is not detailed.
fn detailed(spelling: &str) -> bool {
    let s = spelling.trim().to_lowercase().replace("h.26", "h26");
    match s.split_once('.') {
        None => false,
        Some((head, rest)) => !(head == "mp4a" && !rest.contains('.')),
    }
}

/// Whether one entry of a profile's codec list admits a stream track. A bare
/// codec name admits every stream of that codec; a detailed string admits
/// only that exact string, or a stream whose string carries no detail to
/// compare (a fact the probe does not give is taken to fit).
fn admits(entry: &str, name: &str, codec: &str, fam: &str) -> bool {
    let e = entry.trim().to_lowercase();
    if e.is_empty() {
        return false;
    }
    if e == name.to_lowercase() || (!codec.is_empty() && e == codec.to_lowercase()) {
        return true;
    }
    !family(&e).is_empty() && family(&e) == fam && (!detailed(&e) || !detailed(codec))
}

fn list_admits(list: &[String], name: &str, codec: &str, fam: &str) -> bool {
    list.is_empty() || list.iter().any(|entry| admits(entry, name, codec, fam))
}

fn container_name(spelling: &str) -> Option<&'static str> {
    match spelling.trim().to_lowercase().as_str() {
        "mp4" => Some("mp4"),
        "mkv" | "matroska" => Some("matroska"),
        "webm" => Some("webm"),
        _ => None,
    }
}

/// Why the client cannot play `stream`, or `Ok` when every part of it is in
/// the profile.
fn fits(profile: &ClientProfile, stream: &Stream) -> Result<(), String> {
    match &stream.container {
        Some(container) => {
            let ok = container_name(container).is_some_and(|c| {
                profile
                    .direct_containers
                    .iter()
                    .any(|listed| container_name(listed) == Some(c))
            });
            if !ok {
                return Err(format!(
                    "direct play of a {container} file the profile does not list"
                ));
            }
        }
        None => {
            if !profile.protocols.contains(&stream.protocol)
                || !profile.packagers.contains(&stream.packager)
            {
                return Err(format!(
                    "{}+{} is not in the profile's protocols and packagers",
                    stream.protocol, stream.packager
                ));
            }
        }
    }
    if let Some(video) = &stream.video {
        let f = &video.facts;
        if !list_admits(&profile.video_codecs, &video.name, &video.codec, f.family) {
            return Err(format!(
                "video {} ({}) is not in video_codecs",
                video.name, video.codec
            ));
        }
        // A remux is `hvc1`. A file keeps its own name, which a list that
        // says only `hvc1` does not take.
        let mut hevc = profile
            .video_codecs
            .iter()
            .filter(|c| family(c) == "hevc")
            .peekable();
        if stream.container.is_some()
            && video.codec.starts_with("hev1")
            && hevc.peek().is_some()
            && hevc.all(|c| c.starts_with("hvc1"))
        {
            return Err("direct play of an hev1 file to a client of hvc1".into());
        }
        let (long, short) = (f.width.max(f.height), f.width.min(f.height));
        if (profile.max_width > 0 && long > profile.max_width)
            || (profile.max_height > 0 && short > profile.max_height)
        {
            return Err(format!(
                "video is {}x{}, over the profile's {}x{}",
                f.width, f.height, profile.max_width, profile.max_height
            ));
        }
        let limit = profile
            .video_limits
            .iter()
            .find(|limit| family(&limit.codec) == f.family);
        // A picture without a compatible base layer is purple and green on any
        // decoder but a Dolby Vision one, so the profile has to claim it.
        let claimed = limit
            .and_then(|limit| limit.hdr.as_ref())
            .is_some_and(|list| list.iter().any(|h| h.trim() == "dolby_vision"));
        if f.hdr == "dolby_vision" && !claimed {
            return Err(format!(
                "video {} is dolby_vision, which the profile does not claim",
                f.family
            ));
        }
        if let Some(limit) = limit {
            if let Some(p) = &f.profile {
                if !limit.profiles.is_empty()
                    && !limit
                        .profiles
                        .iter()
                        .any(|a| a.trim().eq_ignore_ascii_case(p))
                {
                    return Err(format!(
                        "video {} profile {p} is not in {:?}",
                        f.family, limit.profiles
                    ));
                }
            }
            if let Some(l) = f.level {
                if limit.max_level > 0 && l > limit.max_level {
                    return Err(format!(
                        "video {} level {l} is over {}",
                        f.family, limit.max_level
                    ));
                }
            }
            if let Some(d) = f.depth {
                if limit.max_bit_depth > 0 && d > limit.max_bit_depth {
                    return Err(format!(
                        "video {} is {d}-bit, over {}",
                        f.family, limit.max_bit_depth
                    ));
                }
            }
            if let Some(hdr) = &limit.hdr {
                if !f.hdr.is_empty() && !hdr.iter().any(|h| h.trim().eq_ignore_ascii_case(f.hdr)) {
                    return Err(format!("video {} is {}, not in {hdr:?}", f.family, f.hdr));
                }
            }
        }
    }
    if let Some(audio) = &stream.audio {
        let fam = family(&audio.name);
        if !list_admits(&profile.audio_codecs, &audio.name, &audio.codec, fam) {
            return Err(format!(
                "audio {} ({}) is not in audio_codecs",
                audio.name, audio.codec
            ));
        }
        let mut mp3 = profile.audio_codecs.iter().filter(|c| family(c) == "mp3");
        if fam == "mp3"
            && stream.packager != PACKAGER_MPEGTS
            && !profile.audio_codecs.is_empty()
            && mp3.all(|c| c.ends_with(".34"))
        {
            return Err("mp3 to a client that has it in MPEG-TS only".into());
        }
        let limit = profile
            .audio_limits
            .iter()
            .find(|limit| !fam.is_empty() && family(&limit.codec) == fam);
        if let Some(limit) = limit {
            if limit.max_channels > 0 && audio.channels > limit.max_channels {
                return Err(format!(
                    "audio {} has {} channels, over {}",
                    audio.name, audio.channels, limit.max_channels
                ));
            }
        }
    }
    if profile.max_bitrate_bps > 0
        && stream.bitrate > 0
        && stream.bitrate > profile.max_bitrate_bps as u64
    {
        return Err(format!(
            "stream is {} bit/s, over the profile's {}",
            stream.bitrate, profile.max_bitrate_bps
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Generators.
// ---------------------------------------------------------------------------

const VIDEO_FAMILIES: [&str; 6] = ["h264", "hevc", "av1", "vp9", "vp8", "mpeg2video"];
const AUDIO_FAMILIES: [&str; 12] = [
    "aac", "ac3", "eac3", "dts", "truehd", "flac", "opus", "mp3", "vorbis", "mp2", "pcm", "alac",
];
const SIZES: [(i64, i64); 10] = [
    (720, 576),
    (640, 360),
    (1280, 720),
    (1440, 1080),
    (1920, 800),
    (1920, 1080),
    (2560, 1440),
    (3840, 1608),
    (3840, 2160),
    (7680, 4320),
];

fn video_facts() -> impl Strategy<Value = VideoFacts> {
    (
        select(&VIDEO_FAMILIES[..]),
        0usize..6,
        0usize..9,
        0usize..3,
        0usize..4,
        select(&SIZES[..]),
        0u8..10,
    )
        .prop_map(|(family, p, l, d, h, (width, height), plain)| {
            let pick = |list: &[&str], i: usize| list[i % list.len()].to_string();
            let (profile, depth) = match family {
                "h264" => {
                    let profile = pick(
                        &["baseline", "main", "high", "high10", "high422", "high444"],
                        p,
                    );
                    let depth = match profile.as_str() {
                        "high10" => Some(10),
                        "high422" | "high444" => None,
                        _ => Some(8),
                    };
                    (Some(profile), depth)
                }
                "hevc" => {
                    let profile = pick(&["main", "main10", "rext"], p);
                    let depth = match profile.as_str() {
                        "main" => Some(8),
                        "main10" => Some(10),
                        _ => None,
                    };
                    (Some(profile), depth)
                }
                "av1" => (
                    Some(pick(&["main", "high", "professional"], p)),
                    Some([8, 10, 12][d]),
                ),
                _ => (None, None),
            };
            let levels: &[i64] = match family {
                "h264" => &[30, 31, 40, 41, 42, 50, 51, 52, 40],
                "hevc" => &[31, 40, 41, 50, 51, 52, 60, 61, 41],
                "av1" => &[30, 31, 40, 41, 50, 51, 52, 53, 60],
                _ => &[0],
            };
            let level = (family != "vp8" && family != "vp9" && family != "mpeg2video")
                .then(|| levels[l % levels.len()]);
            let deep = depth.is_none_or(|d| d >= 10) && family != "vp8" && family != "mpeg2video";
            let hdr = if deep {
                ["", "hdr10", "hlg", "dolby_vision"][h]
            } else {
                ""
            };
            let mut facts = VideoFacts {
                family,
                profile,
                level,
                depth,
                hdr,
                width,
                height,
            };
            // A Dolby Vision sample entry (dvh1) carries no HEVC detail.
            if family == "hevc" && hdr == "dolby_vision" && plain < 3 {
                facts.profile = None;
                facts.level = None;
                facts.depth = None;
            }
            facts
        })
}

fn audio_facts() -> impl Strategy<Value = AudioFacts> {
    (select(&AUDIO_FAMILIES[..]), select(&[1i64, 2, 6, 8][..]))
        .prop_map(|(family, channels)| AudioFacts { family, channels })
}

fn file() -> impl Strategy<Value = File> {
    (
        prop::collection::vec(video_facts(), 0..=2),
        prop::collection::vec(
            (
                audio_facts(),
                select(&["en", "fr", "ja"][..]),
                any::<bool>(),
                select(&["", "", "Commentary"][..]),
            ),
            0..=3,
        ),
        prop::collection::vec(
            (
                select(&["srt", "ass", "pgs", "vobsub"][..]),
                select(&["en", "fr"][..]),
            ),
            0..=3,
        ),
        select(&["matroska", "mp4", "webm", "mpegts", "avi"][..]),
        select(&[0u64, 800_000, 3_000_000, 8_000_000, 25_000_000, 60_000_000][..]),
    )
        .prop_map(|(videos, audios, subs, container, bitrate)| {
            let mut info = MediaInfo {
                id: moss_vodengine::Id::new("file"),
                container: container.into(),
                bitrate_bps: bitrate,
                ..MediaInfo::default()
            };
            let mut file = File {
                info: MediaInfo::default(),
                video: BTreeMap::new(),
                audio: BTreeMap::new(),
            };
            let mut index = 0;
            for (n, facts) in videos.iter().enumerate() {
                let (track, shown) = video_track(index, n as i64 + 1, facts, n == 0);
                file.video.insert(index, shown);
                info.tracks.push(track);
                index += 1;
            }
            for (n, (facts, language, default, title)) in audios.iter().enumerate() {
                let mut track = audio_track(index, n as i64 + 1, facts, language, *default);
                track.title = title.to_string();
                info.tracks.push(track);
                file.audio.insert(index, facts.clone());
                index += 1;
            }
            for (n, (format, language)) in subs.iter().enumerate() {
                info.tracks
                    .push(subtitle_track(index, n as i64 + 1, format, language));
                index += 1;
            }
            file.info = info;
            file
        })
}

/// The spellings a client may use for a codec, the bare name first.
fn spellings(family: &str) -> &'static [&'static str] {
    match family {
        "h264" => &["h264", "avc1", "H.264", "avc1.640028", "avc1.4d401f"],
        "hevc" => &[
            "hevc",
            "hvc1",
            "h265",
            "hvc1.1.6.L93.B0",
            "hvc1.2.4.L153.B0",
        ],
        "av1" => &["av1", "av01", "av01.0.08M.08"],
        "vp9" => &["vp9", "vp09"],
        "vp8" => &["vp8"],
        "aac" => &["aac", "mp4a.40.2", "mp4a.40"],
        "ac3" => &["ac3", "ac-3"],
        "eac3" => &["eac3", "ec-3"],
        "dts" => &["dts", "dtsc"],
        "truehd" => &["truehd"],
        "flac" => &["flac"],
        "opus" => &["opus"],
        "mp3" => &["mp3", "mp4a.6b", "mp4a.40.34"],
        "vorbis" => &["vorbis"],
        _ => &["h264"],
    }
}

fn codec_list(families: &'static [&'static str]) -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec((select(families), 0usize..8), 0..=4).prop_map(|picks| {
        let mut out: Vec<String> = Vec::new();
        for (family, spelling) in picks {
            let all = spellings(family);
            // Mostly the bare name, as clients write it.
            let s = if spelling < 5 {
                all[0]
            } else {
                all[spelling % all.len()]
            };
            if !out.iter().any(|known| known == s) {
                out.push(s.to_string());
            }
        }
        out
    })
}

fn video_limit() -> impl Strategy<Value = VideoLimit> {
    (
        select(&["h264", "hevc", "av1"][..]),
        subsequence(
            &["baseline", "main", "high", "main10", "high10", "rext"][..],
            0..=3,
        ),
        select(&[0i64, 31, 40, 41, 42, 51, 52][..]),
        select(&[0i64, 8, 10][..]),
        prop::option::of(subsequence(&["hdr10", "hlg", "dolby_vision"][..], 0..=2)),
    )
        .prop_map(
            |(codec, profiles, max_level, max_bit_depth, hdr)| VideoLimit {
                codec: codec.into(),
                profiles: profiles.iter().map(|p| p.to_string()).collect(),
                max_level,
                max_bit_depth,
                hdr: hdr.map(|list| list.iter().map(|h| h.to_string()).collect()),
            },
        )
}

fn profile() -> impl Strategy<Value = ClientProfile> {
    (
        subsequence(&[PROTOCOL_HLS, PROTOCOL_DASH][..], 0..=2),
        subsequence(&[PACKAGER_FMP4, PACKAGER_MPEGTS, PACKAGER_WEBM][..], 0..=3),
        codec_list(&["h264", "hevc", "av1", "vp9", "vp8"]),
        codec_list(&[
            "aac", "ac3", "eac3", "dts", "truehd", "flac", "opus", "mp3", "vorbis",
        ]),
        (
            select(&[0i64, 1280, 1920, 3840][..]),
            select(&[0i64, 720, 1080, 2160][..]),
        ),
        subsequence(&["mp4", "mkv", "matroska", "webm"][..], 0..=2),
        prop::collection::vec(video_limit(), 0..=2),
        prop::collection::vec(
            // AAC first and often stereo: an audio-only transcode writes AAC,
            // and its channel cap is only tested when this limit is there.
            (
                select(&["aac", "aac", "aac", "ac3", "eac3", "opus"][..]),
                select(&[0i64, 2, 2, 6][..]),
            ),
            0..=2,
        ),
        select(&[0i64, 0, 2_000_000, 5_000_000, 10_000_000, 40_000_000][..]),
    )
        .prop_map(
            |(protocols, packagers, video_codecs, audio_codecs, (w, h), direct, vl, al, rate)| {
                ClientProfile {
                    protocols: protocols.iter().map(|p| p.to_string()).collect(),
                    packagers: packagers.iter().map(|p| p.to_string()).collect(),
                    video_codecs,
                    audio_codecs,
                    max_width: w,
                    max_height: h,
                    subtitle_formats: Vec::new(),
                    direct_containers: direct.iter().map(|c| c.to_string()).collect(),
                    video_limits: vl,
                    audio_limits: al
                        .into_iter()
                        .map(|(codec, max_channels)| AudioLimit {
                            codec: codec.into(),
                            max_channels,
                        })
                        .collect(),
                    max_bitrate_bps: rate,
                }
            },
        )
}

fn engine() -> impl Strategy<Value = Engine> {
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        select(&[None, None, Some("truehd"), Some("dca")][..]),
        select(&[None, Some(0.1), Some(0.7), Some(1.0), Some(1.5), Some(9.0)][..]),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                transcode_on,
                hdr_ok,
                dovi_ok,
                eac3_encoder,
                hevc10_encoder,
                missing_decoder,
                speed,
                speed_is_limit,
                software,
            )| Engine {
                transcode_on,
                hdr_ok,
                dovi_ok,
                eac3_encoder,
                hevc10_encoder,
                missing_decoder,
                speed,
                speed_is_limit,
                software,
            },
        )
}

/// A request: the quality, the burn-in track, the subtitle mode, the audio
/// language and an explicit audio track (0 for none; a number past the file's
/// audio tracks is a request error), and the height of a conversion that did
/// not keep up (0 for none).
#[derive(Debug, Clone)]
struct Request {
    quality: &'static str,
    burn: i64,
    subtitle_mode: &'static str,
    audio_language: Option<&'static str>,
    audio_track: i64,
    below_height: i64,
}

fn request() -> impl Strategy<Value = Request> {
    (
        select(
            &[
                QUALITY_AUTO,
                QUALITY_AUTO,
                QUALITY_ORIGINAL,
                QUALITY_1080P,
                QUALITY_720P,
                QUALITY_480P,
            ][..],
        ),
        select(&[0i64, 0, 0, 1, 2][..]),
        select(&["off", "on", "forced"][..]),
        select(&[None, Some("en"), Some("ja")][..]),
        select(&[0i64, 0, 0, 1, 2, 3][..]),
        select(&[0i64, 0, 0, 480, 720, 1080, 2160][..]),
    )
        .prop_map(
            |(quality, burn, subtitle_mode, audio_language, audio_track, below_height)| Request {
                quality,
                burn,
                subtitle_mode,
                audio_language,
                audio_track,
                below_height,
            },
        )
}

// ---------------------------------------------------------------------------
// The check.
// ---------------------------------------------------------------------------

/// Runs selection as `start::plan_on` does, on an engine whose ffmpeg test
/// still runs the part `testing`.
fn select_on(
    engine: &Engine,
    profile: &ClientProfile,
    file: &File,
    request: &Request,
    testing: Option<FfmpegTest>,
) -> Result<Selection, Error> {
    // What the engine has not tested yet, it does not list.
    let tested = |part| testing.is_none_or(|running| running > part);
    let engine = &Engine {
        hevc10_encoder: engine.hevc10_encoder && tested(FfmpegTest::Encoders),
        hdr_ok: engine.hdr_ok && tested(FfmpegTest::ToneMaps),
        dovi_ok: engine.dovi_ok && tested(FfmpegTest::ToneMaps),
        ..engine.clone()
    };
    let caps = engine.capabilities();
    let can_serve = |info: &MediaInfo, target: &Target| {
        if let Some(spec) = target.transcode.as_ref().filter(|_| engine.transcode_on) {
            let hdr = (info.tracks.iter())
                .find(|t| t.track_type == TRACK_VIDEO && t.number == target.video)
                .and_then(|t| t.video.as_ref())
                .is_some_and(|video| !video.hdr.is_empty());
            let tone_mapped = hdr && spec.video_codec != TRANSCODE_HEVC10;
            if !tested(FfmpegTest::Encoders) {
                return Err(not_tested(FfmpegTest::Encoders));
            }
            if tone_mapped && !tested(FfmpegTest::ToneMaps) {
                return Err(not_tested(FfmpegTest::ToneMaps));
            }
        }
        let mut verdict = engine.can_serve(info, target)?;
        if target.transcode.is_some() && testing == Some(FfmpegTest::Pace) {
            verdict.speed = Speed::Measuring;
        }
        Ok(verdict)
    };
    let prefs = Preferences {
        audio_languages: request
            .audio_language
            .map(|l| vec![l.to_string()])
            .unwrap_or_default(),
        subtitle_languages: Vec::new(),
        subtitle_mode: request.subtitle_mode.into(),
        subtitle_track: 0,
        audio_track: request.audio_track,
        below_height: request.below_height,
    };
    select_with_defaults(
        &file.info,
        &caps,
        profile,
        prefs,
        request.quality,
        request.burn,
        &can_serve,
        &Defaults::default(),
    )
}

/// The stream selection chose on an engine that has tested its ffmpeg, or
/// `None` for a refusal or a request error.
fn negotiate(
    engine: &Engine,
    profile: &ClientProfile,
    file: &File,
    request: &Request,
) -> Option<(Selection, Stream)> {
    match select_on(engine, profile, file, request, None) {
        Ok(selection) => {
            let stream = delivered(file, &selection);
            Some((selection, stream))
        }
        Err(
            Error::CannotPlay(_)
            | Error::InvalidSubtitle(_)
            | Error::InvalidAudio(_)
            | Error::Invalid(_),
        ) => None,
        Err(Error::NotTested(part)) => panic!("not tested: {part:?}"),
    }
}

/// N5: while a part of the ffmpeg test runs, selection says that it needs the
/// part, or it answers what it answers once the part is over.
fn no_guess(
    engine: &Engine,
    profile: &ClientProfile,
    file: &File,
    request: &Request,
) -> Result<(), String> {
    let settled = select_on(engine, profile, file, request, None).map(|s| s.target);
    for part in [FfmpegTest::Encoders, FfmpegTest::ToneMaps, FfmpegTest::Pace] {
        let early = select_on(engine, profile, file, request, Some(part)).map(|s| s.target);
        if early != Err(Error::NotTested(part)) && early != settled {
            return Err(format!("{part:?}: {early:?}, and later {settled:?}"));
        }
    }
    Ok(())
}

/// The open findings: violations of N1 the current code is known to make.
/// Each names the one part of a stream it excuses; every other part of that
/// stream is still checked. When a finding is fixed, delete its arm here and
/// its entry in `open_findings_still_reproduce`, and move it to "Fixed" in the
/// skill.
///
/// - **F1.** A full transcode outputs H.264 video and AAC audio without
///   checking that `video_codecs` and `audio_codecs` admit them
///   (`Picker::try_transcode`).
/// - **F2.** A full transcode outputs H.264 High at level 4.1 (5.1 over 1088
///   lines) without checking the profile's H.264 limit (`transcode_spec`
///   has no profile or level; vod's `spec::level` picks them).
fn open_findings(
    profile: &ClientProfile,
    selection: &Selection,
    stream: &Stream,
) -> Vec<&'static str> {
    if selection.target.transcode.is_none() {
        return Vec::new();
    }
    let mut excused = profile.clone();
    let mut found = Vec::new();
    // Both are about H.264. Selection checks the profile before it asks for HEVC.
    if let Some(video) = stream.video.as_ref().filter(|v| v.name == "h264") {
        if !list_admits(
            &profile.video_codecs,
            &video.name,
            &video.codec,
            video.facts.family,
        ) {
            excused.video_codecs.clear();
            found.push("F1");
        }
        let before = excused.video_limits.len();
        excused
            .video_limits
            .retain(|limit| family(&limit.codec) != video.facts.family);
        if excused.video_limits.len() != before && fits(&excused, stream).is_ok() {
            let mut only_f1 = excused.clone();
            only_f1.video_limits = profile.video_limits.clone();
            if fits(&only_f1, stream).is_err() {
                found.push("F2");
            }
        }
    }
    if let Some(audio) = &stream.audio {
        if !list_admits(
            &profile.audio_codecs,
            &audio.name,
            &audio.codec,
            family(&audio.name),
        ) {
            excused.audio_codecs.clear();
            if !found.contains(&"F1") {
                found.push("F1");
            }
        }
    }
    if found.is_empty() || fits(&excused, stream).is_err() {
        return Vec::new();
    }
    found
}

/// What one negotiation came to.
#[derive(Debug)]
enum Outcome {
    /// Refused, or a stream the client plays.
    Fine,
    /// A stream the client cannot play, for an open finding only.
    Known(Vec<&'static str>),
    /// A stream the client cannot play, for a reason no open finding covers.
    Broken(String),
}

/// N3: with no audio track named, the audio is not converted when the client
/// plays another track of that language as it is. The other track is asked for
/// by its number, so the code under test says itself that it plays. A
/// commentary does not count, and is not picked in place of another track. Nor
/// does a stereo track, which can be one, or one with less of the surround
/// sound than a conversion keeps.
fn needless_conversion(
    engine: &Engine,
    profile: &ClientProfile,
    file: &File,
    request: &Request,
    selection: &Selection,
) -> Option<String> {
    if request.audio_track > 0 || selection.audio == 0 {
        return None;
    }
    // With a quality or a burned subtitle that was asked for, another track
    // plays as it is only where the server gave up on converting the picture.
    let as_asked = ![QUALITY_AUTO, QUALITY_ORIGINAL].contains(&request.quality) || request.burn > 0;
    if as_asked && selection.target.transcode.is_some() {
        return None;
    }
    let audio = || {
        file.info
            .tracks
            .iter()
            .filter(|t| t.track_type == TRACK_AUDIO)
    };
    let picked = audio().find(|t| t.number == selection.audio)?;
    let twins = || audio().filter(|t| t.language == picked.language && t.number != picked.number);
    if !picked.title.is_empty() {
        // The commentary may only be the track the language and default pick.
        let first = twins().all(|t| t.number > picked.number);
        return (!first && !picked.default)
            .then(|| format!("commentary {} was picked over another track", picked.number));
    }
    selection.target.audio_transcode.as_ref()?;
    let channels = |t: &Track| t.audio.as_ref().map_or(0, |a| a.channels);
    let enough = channels(picked).clamp(3, 6);
    let mut same_sound = twins().filter(|t| t.title.is_empty() && channels(t) >= enough);
    same_sound.find_map(|twin| {
        let named = Request {
            audio_track: twin.number,
            ..request.clone()
        };
        let (other, _) = negotiate(engine, profile, file, &named)?;
        let as_it_is = other.target.transcode.is_none() && other.target.audio_transcode.is_none();
        as_it_is.then(|| {
            format!(
                "audio track {} is converted, but track {} of the same language plays as it is",
                picked.number, twin.number
            )
        })
    })
}

/// N4: a conversion of the quality `auto` is one the server makes in time, or
/// the lowest one, and is lower than it has to be only for that reason. A
/// quality picked by hand is never lowered.
fn in_time(
    engine: &Engine,
    file: &File,
    request: &Request,
    selection: &Selection,
    stream: &Stream,
) -> Result<(), String> {
    if selection.target.transcode.is_none() || request.quality != QUALITY_AUTO {
        return match selection.lowered_for_speed {
            true => Err("lowered without a conversion of the quality auto".into()),
            false => Ok(()),
        };
    }
    let height = |video: &Option<VideoOut>| video.as_ref().map_or(0, |v| v.facts.height);
    let source = height(&source_video(file, selection.target.video));
    let height = height(&stream.video);
    // The definition of "in time": a fifth faster than the film plays.
    let slow = |height: i64| {
        matches!(engine.speed_at(height), Speed::Times(speed) | Speed::AtMost(speed) if speed < 1.2)
            // Nothing says that a software conversion of a larger one is in time.
            || (engine.speed_at(height) == Speed::NotMeasured && height > 1080)
            || (request.below_height > 0 && height >= request.below_height)
    };
    if slow(height) && height > 480 {
        return Err(format!("{height} lines are too slow, and 480 are left"));
    }
    if !selection.lowered_for_speed {
        return Ok(());
    }
    let above = [480, 720, 1080, source].into_iter().find(|h| *h > height);
    match above {
        Some(above) if slow(above) => Ok(()),
        _ => Err(format!("lowered to {height}, and {above:?} is in time")),
    }
}

/// N6: `auto` lowers a conversion in its size only. The codec, the HDR, the
/// audio and the packaging are those of the conversion at the full height. One
/// that keeps HDR may stand in for one that cannot: a client can show HDR up to
/// a level that only the smaller picture has.
fn only_smaller(
    engine: &Engine,
    profile: &ClientProfile,
    file: &File,
    request: &Request,
    selection: &Selection,
) -> Result<(), String> {
    if !selection.lowered_for_speed {
        return Ok(());
    }
    let fast = Engine {
        speed: None,
        software: false,
        ..engine.clone()
    };
    let first = Request {
        below_height: 0,
        ..request.clone()
    };
    let hdr = |s: &Selection| {
        let spec = s.target.transcode.as_ref();
        spec.is_some_and(|spec| spec.video_codec == TRANSCODE_HEVC10)
    };
    let full = negotiate(&fast, profile, file, &first).map(|(full, _)| full);
    if hdr(selection) && !full.as_ref().is_some_and(hdr) {
        return Ok(());
    }
    let Some(full) = full else {
        return Err("nothing plays at the full height".into());
    };
    let but_size = |target: &Target| Target {
        transcode: target.transcode.as_ref().map(|spec| TranscodeSpec {
            max_height: 0,
            max_bitrate_bps: 0,
            ..spec.clone()
        }),
        ..target.clone()
    };
    let (low, full) = (but_size(&selection.target), but_size(&full.target));
    if low == full {
        return Ok(());
    }
    Err(format!("{low:?} in place of {full:?}"))
}

fn outcome(engine: &Engine, profile: &ClientProfile, file: &File, request: &Request) -> Outcome {
    if let Err(why) = no_guess(engine, profile, file, request) {
        return Outcome::Broken(format!("the answer guesses during the ffmpeg test: {why}"));
    }
    let Some((selection, stream)) = negotiate(engine, profile, file, request) else {
        return Outcome::Fine;
    };
    // N2: an explicit audio track is the one the stream carries.
    if request.audio_track > 0
        && (selection.audio != request.audio_track || selection.target.audio != request.audio_track)
    {
        return Outcome::Broken(format!(
            "the request named audio track {}, the stream carries {} (target {})",
            request.audio_track, selection.audio, selection.target.audio,
        ));
    }
    if let Some(why) = needless_conversion(engine, profile, file, request, &selection) {
        return Outcome::Broken(why);
    }
    if let Err(why) = in_time(engine, file, request, &selection, &stream) {
        return Outcome::Broken(format!("the conversion is not in time: {why}"));
    }
    if let Err(why) = only_smaller(engine, profile, file, request, &selection) {
        return Outcome::Broken(format!(
            "the lower conversion changes more than its size: {why}"
        ));
    }
    let Err(why) = fits(profile, &stream) else {
        return Outcome::Fine;
    };
    let known = open_findings(profile, &selection, &stream);
    if !known.is_empty() && !strict() {
        return Outcome::Known(known);
    }
    Outcome::Broken(format!(
        "the client cannot play what it was sent: {why}\n\
         mode {} (reason {:?}), target {}+{}, transcode {:?}, audio transcode {:?}\n\
         stream {stream:?}",
        selection.mode,
        selection.transcode_reason,
        selection.target.protocol,
        selection.target.packager,
        selection.target.transcode,
        selection.target.audio_transcode,
    ))
}

fn cases() -> u32 {
    std::env::var("NEGOTIATION_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        // `make check` builds without optimisation; the skill's check.sh runs
        // a release build with the full count.
        .unwrap_or(if cfg!(debug_assertions) {
            1_000
        } else {
            3_000_000
        })
}

/// `NEGOTIATION_STRICT=1` fails on the open findings too.
fn strict() -> bool {
    std::env::var("NEGOTIATION_STRICT").is_ok_and(|v| v == "1")
}

/// **N1. The client plays what it is sent.** When selection answers with a
/// stream, its transport, video codec, profile, level, bit depth, HDR format,
/// picture size, audio codec, channels and bitrate are each in the client's
/// profile. *Harm:* the player gets a stream it cannot decode and shows an
/// error (or a black picture, or silence) where a transcode or a clear
/// refusal was possible.
#[test]
fn prop_client_plays_what_it_is_sent() {
    let mut runner = TestRunner::new(Config {
        cases: cases(),
        failure_persistence: None,
        ..Config::default()
    });
    let known = std::sync::Mutex::new(BTreeMap::<&'static str, u64>::new());
    let result = runner.run(
        &(engine(), profile(), file(), request()),
        |(engine, profile, file, request)| match outcome(&engine, &profile, &file, &request) {
            Outcome::Fine => Ok(()),
            Outcome::Known(ids) => {
                let mut known = known.lock().unwrap();
                for id in ids {
                    *known.entry(id).or_default() += 1;
                }
                Ok(())
            }
            Outcome::Broken(why) => Err(TestCaseError::fail(why)),
        },
    );
    println!(
        "N1 prop: {} cases; open findings seen: {:?}",
        cases(),
        known.lock().unwrap()
    );
    if let Err(e) = result {
        panic!("N1 prop_client_plays_what_it_is_sent: {e}");
    }
}

/// **N1, every codec name.** The same promise for every combination, within
/// these bounds, of: the file's video codec (6) and audio codec (11, or
/// none), its container (3), every subset of the bare video names
/// {h264, hevc, av1, vp9} and audio names {aac, ac3, eac3, flac, opus, mp3}
/// that a profile can list (kow's profiles are among them), the transports
/// kow and a DASH client send, with and without direct play, and the engine
/// with transcoding on or off: 1,327,104 negotiations. Profile details, sizes
/// and limits stay at their defaults: [`prop_client_plays_what_it_is_sent`]
/// varies them.
#[test]
#[ignore = "1.3 million negotiations: run by the verify-stream-negotiation skill's check.sh"]
fn exhaustive_client_plays_what_it_is_sent() {
    let videos = ["h264", "hevc", "av1", "vp9", "vp8", "mpeg2video"];
    let audios = [
        None,
        Some("aac"),
        Some("ac3"),
        Some("eac3"),
        Some("dts"),
        Some("truehd"),
        Some("flac"),
        Some("opus"),
        Some("mp3"),
        Some("vorbis"),
        Some("pcm"),
        Some("alac"),
    ];
    let video_names = ["h264", "hevc", "av1", "vp9"];
    let audio_names = ["aac", "ac3", "eac3", "flac", "opus", "mp3"];
    let transports: [(&[&str], &[&str], &[&str]); 3] = [
        (&[PROTOCOL_HLS], &[PACKAGER_MPEGTS, PACKAGER_FMP4], &[]),
        (
            &[PROTOCOL_HLS],
            &[PACKAGER_MPEGTS, PACKAGER_FMP4],
            &["mp4", "mkv"],
        ),
        (&[PROTOCOL_DASH], &[PACKAGER_FMP4, PACKAGER_WEBM], &["webm"]),
    ];
    let engines = [
        Engine {
            transcode_on: true,
            hdr_ok: false,
            dovi_ok: false,
            eac3_encoder: false,
            hevc10_encoder: false,
            missing_decoder: None,
            speed: None,
            speed_is_limit: false,
            software: false,
        },
        Engine {
            transcode_on: false,
            hdr_ok: false,
            dovi_ok: false,
            eac3_encoder: false,
            hevc10_encoder: false,
            missing_decoder: None,
            speed: None,
            speed_is_limit: false,
            software: false,
        },
    ];
    let request = Request {
        quality: QUALITY_ORIGINAL,
        burn: 0,
        subtitle_mode: "off",
        audio_language: None,
        audio_track: 0,
        below_height: 0,
    };
    let subset = |names: &[&'static str], mask: u32| -> Vec<String> {
        names
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, n)| n.to_string())
            .collect()
    };
    let mut checked = 0u64;
    let mut known = BTreeMap::<&'static str, u64>::new();
    let mut failures = Vec::new();
    for video in videos {
        for audio in audios {
            for container in ["matroska", "mp4", "webm"] {
                let mut info = MediaInfo {
                    id: moss_vodengine::Id::new("file"),
                    container: container.into(),
                    ..MediaInfo::default()
                };
                let mut file = File {
                    info: MediaInfo::default(),
                    video: BTreeMap::new(),
                    audio: BTreeMap::new(),
                };
                let facts = VideoFacts {
                    family: video,
                    profile: match video {
                        "h264" => Some("high".into()),
                        "hevc" | "av1" => Some("main".into()),
                        _ => None,
                    },
                    level: matches!(video, "h264" | "hevc" | "av1").then_some(40),
                    depth: matches!(video, "h264" | "hevc" | "av1").then_some(8),
                    hdr: "",
                    width: 1920,
                    height: 1080,
                };
                let (track, shown) = video_track(0, 1, &facts, true);
                file.video.insert(0, shown);
                info.tracks.push(track);
                if let Some(audio) = audio {
                    let facts = AudioFacts {
                        family: audio,
                        channels: 6,
                    };
                    info.tracks.push(audio_track(1, 1, &facts, "en", true));
                    file.audio.insert(1, facts);
                }
                file.info = info;
                for (protocols, packagers, direct) in transports {
                    for vmask in 0..(1u32 << video_names.len()) {
                        for amask in 0..(1u32 << audio_names.len()) {
                            let profile = ClientProfile {
                                protocols: protocols.iter().map(|p| p.to_string()).collect(),
                                packagers: packagers.iter().map(|p| p.to_string()).collect(),
                                video_codecs: subset(&video_names, vmask),
                                audio_codecs: subset(&audio_names, amask),
                                direct_containers: direct.iter().map(|c| c.to_string()).collect(),
                                ..ClientProfile::default()
                            };
                            for engine in &engines {
                                checked += 1;
                                match outcome(engine, &profile, &file, &request) {
                                    Outcome::Fine => {}
                                    Outcome::Known(ids) => {
                                        for id in ids {
                                            *known.entry(id).or_default() += 1;
                                        }
                                    }
                                    Outcome::Broken(why) if failures.len() < 5 => failures.push(format!(
                                        "{video}/{audio:?} in {container}, profile video {:?} audio {:?} via {protocols:?}+{packagers:?} direct {direct:?}, transcode on {}: {why}",
                                        profile.video_codecs, profile.audio_codecs, engine.transcode_on
                                    )),
                                    Outcome::Broken(_) => {}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    println!("N1 exhaustive: {checked} negotiations; open findings seen: {known:?}");
    assert!(
        failures.is_empty(),
        "N1 exhaustive_client_plays_what_it_is_sent: {checked} negotiations; first failures:\n{}",
        failures.join("\n")
    );
}

/// The open findings still happen on the real code. When one stops
/// reproducing, it was fixed: delete its arm in [`open_findings`], delete it
/// here, and move it to "Fixed findings" in the skill.
#[test]
fn open_findings_still_reproduce() {
    let engine = Engine {
        transcode_on: true,
        hdr_ok: false,
        dovi_ok: false,
        eac3_encoder: false,
        hevc10_encoder: false,
        missing_decoder: None,
        speed: None,
        speed_is_limit: false,
        software: false,
    };
    let request = Request {
        quality: QUALITY_ORIGINAL,
        burn: 0,
        subtitle_mode: "off",
        audio_language: None,
        audio_track: 0,
        below_height: 0,
    };
    let one_file = |video: VideoFacts, audio: Option<AudioFacts>| {
        let (track, shown) = video_track(0, 1, &video, true);
        let mut file = File {
            info: MediaInfo {
                id: moss_vodengine::Id::new("file"),
                container: "matroska".into(),
                tracks: vec![track],
                ..MediaInfo::default()
            },
            video: BTreeMap::from([(0, shown)]),
            audio: BTreeMap::new(),
        };
        if let Some(audio) = audio {
            file.info.tracks.push(audio_track(1, 1, &audio, "en", true));
            file.audio.insert(1, audio);
        }
        file
    };
    let hls = |video: &[&str], audio: &[&str]| ClientProfile {
        protocols: vec![PROTOCOL_HLS.into()],
        packagers: vec![PACKAGER_FMP4.into(), PACKAGER_MPEGTS.into()],
        video_codecs: video.iter().map(|c| c.to_string()).collect(),
        audio_codecs: audio.iter().map(|c| c.to_string()).collect(),
        ..ClientProfile::default()
    };
    let violation = |profile: &ClientProfile, file: &File| {
        let (selection, stream) = negotiate(&engine, profile, file, &request).expect("a stream");
        fits(profile, &stream)
            .err()
            .map(|why| (open_findings(profile, &selection, &stream), why))
    };

    // F1, video: a client of HEVC only gets an AV1 file as H.264.
    let av1 = VideoFacts {
        family: "av1",
        profile: Some("main".into()),
        level: Some(40),
        depth: Some(8),
        hdr: "",
        width: 1920,
        height: 1080,
    };
    let opus = AudioFacts {
        family: "opus",
        channels: 2,
    };
    let found = violation(
        &hls(&["hevc"], &["opus"]),
        &one_file(av1, Some(opus.clone())),
    );
    assert!(
        matches!(&found, Some((ids, _)) if ids == &["F1"]),
        "F1 no longer reproduces ({found:?}): it is fixed; update open_findings and the skill"
    );

    // F2: a 1080p H.264 file at level 5.1 is transcoded for a client whose
    // H.264 limit is level 4.0, and comes back at level 4.1.
    let high51 = VideoFacts {
        family: "h264",
        profile: Some("high".into()),
        level: Some(51),
        depth: Some(8),
        hdr: "",
        width: 1920,
        height: 1080,
    };
    let mut limited = hls(&["h264"], &["aac"]);
    limited.video_limits = vec![VideoLimit {
        codec: "h264".into(),
        max_level: 40,
        ..VideoLimit::default()
    }];
    let aac = AudioFacts {
        family: "aac",
        channels: 2,
    };
    let found = violation(&limited, &one_file(high51, Some(aac)));
    assert!(
        matches!(&found, Some((ids, _)) if ids == &["F2"]),
        "F2 no longer reproduces ({found:?}): it is fixed; update open_findings and the skill"
    );
}
