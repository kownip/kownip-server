//! Capabilities and CanServe (stage 5, docs/api.md §4).
//!
//! One rule table (`crate::capability`) answers two questions:
//!
//! - `capability_matrix` advertises every (Target, codec_name) pair this build
//!   can serve, generated from that table rather than hand-written in the DTO.
//! - `can_serve` evaluates one probed MediaInfo against one Target with the same
//!   table, so a caller cannot promise a codec the packager refuses.
//!
//! The table follows the confirmed Packager mapping in docs/api.md §4; where
//! today's handler disagrees (backlog G1-G4, G8) the verdict is deliberately
//! the mapping's answer, not the handler's.
use super::types::*;
use crate::capability;
use crate::error::{Error, Result};
use crate::transcode::ffargs;
use crate::transcode::spec;
use crate::verr;

/// CapabilitiesVersion is bumped whenever the matrix changes.
///
/// 2 (task A1): dash+fmp4 gained MP3, DTS and FLAC (backlog G2/G3 closed).
/// 3 (task B1b): every target gained srt/ass/ssa, served as WebVTT renditions.
/// 4 (task B1c): every target gained mov_text.
/// 5 (B6): transcode rows (Mode "transcode") and the Transcode section.
/// 6 (B6c): hls+fmp4 joined hls+mpegts as a transcode target.
/// 7 (B8): Transcode.HWBackends (the hardware probe report) and a live HWAccel.
/// 8: hls+fmp4 gained VP9, Opus and ALAC.
pub const CAPABILITIES_VERSION: i64 = 8;

/// CapabilityMatrix returns the capability matrix this build advertises.
/// Entries are sorted by protocol, packager and codec name, so the JSON is
/// stable.
pub fn capability_matrix() -> Capabilities {
    let rows = capability::entries();
    let mut out = Capabilities {
        version: CAPABILITIES_VERSION,
        entries: Vec::with_capacity(rows.len()),
        transcode: None,
        transcode_pending: false,
    };
    for row in rows {
        out.entries.push(CapabilityEntry {
            target: Target::new(row.target.protocol.0, row.target.packager.0),
            codec: row.codec.to_string(),
            mode: MODE_REMUX.into(),
        });
    }
    sort_capability_entries(&mut out.entries);
    out
}

/// sortCapabilityEntries orders matrix rows by protocol, packager and codec
/// name. The sort is stable, so the remux row of a codec stays ahead of the
/// transcode row an engine appends for it.
pub fn sort_capability_entries(entries: &mut [CapabilityEntry]) {
    entries.sort_by(|a, b| {
        a.target
            .protocol
            .cmp(&b.target.protocol)
            .then(a.target.packager.cmp(&b.target.packager))
            .then(a.codec.cmp(&b.codec))
    });
}

/// transcodeEntries are the capability rows a transcoding engine adds to the
/// remux matrix: the output codecs on every protocol and packager v1 transcodes
/// to. `extra` lists further output codecs (hevc, hevc10, av1) the hardware encoders
/// passed, offered on the fMP4 target only.
pub fn transcode_entries(extra: &[String]) -> Vec<CapabilityEntry> {
    let mut out = Vec::new();
    for target in transcode_targets() {
        out.push(CapabilityEntry {
            target: target.clone(),
            codec: "aac".into(),
            mode: MODE_TRANSCODE.into(),
        });
        out.push(CapabilityEntry {
            target: target.clone(),
            codec: "h264".into(),
            mode: MODE_TRANSCODE.into(),
        });
        if target.packager == PACKAGER_FMP4 {
            for codec in extra {
                out.push(CapabilityEntry {
                    target: target.clone(),
                    codec: codec.clone(),
                    mode: MODE_TRANSCODE.into(),
                });
            }
        }
    }
    out
}

/// transcodeTargets are the protocol/packager pairs a -q URL can name.
pub fn transcode_targets() -> Vec<Target> {
    vec![
        Target::new(PROTOCOL_HLS, PACKAGER_MPEGTS),
        Target::new(PROTOCOL_HLS, PACKAGER_FMP4),
    ]
}

/// transcodeCapabilitiesFor is the Transcode section an engine advertises once
/// ffmpeg passed Detect and Require.
pub fn transcode_capabilities_for(info: &ffargs::Info) -> TranscodeCapabilities {
    TranscodeCapabilities {
        targets: transcode_targets(),
        video_codecs: vec!["h264".into()],
        audio_codecs: vec!["aac".into()],
        audio_only: audio_only_codecs(info),
        audio_inputs: audio_input_codecs(info),
        burn_in: vec!["pgs".into(), "vobsub".into(), "dvb".into()],
        max_height: 2160,
        hdr: false,
        dolby_vision: false,
        hwaccel: String::new(),
        hw_backends: Vec::new(),
        ffmpeg: info.version.clone(),
    }
}

/// audioOnlyCodecs are the codecs AudioTranscode can write with the detected
/// ffmpeg: AAC is required of every transcoding engine, E-AC-3 is listed when
/// the binary has its encoder.
pub fn audio_only_codecs(info: &ffargs::Info) -> Vec<String> {
    let mut out = vec!["aac".to_string()];
    if info.can_encode_audio("eac3") {
        out.push("eac3".into());
    }
    out
}

/// audioInputCodecs are the source audio codecs AudioTranscode accepts on this
/// build: the static set, narrowed to what the detected ffmpeg can decode.
pub fn audio_input_codecs(info: &ffargs::Info) -> Vec<String> {
    let mut out: Vec<String> = audio_convert_inputs()
        .into_iter()
        .filter(|name| info.can_decode_audio(name))
        .map(str::to_string)
        .collect();
    out.sort();
    out
}

/// missingTranscodeDecoders names the codecs of transcodeVideoInputs that the
/// detected ffmpeg has no decoder for.
pub fn missing_transcode_decoders(info: &ffargs::Info) -> Vec<String> {
    let mut missing: Vec<String> = transcode_video_inputs()
        .into_iter()
        .filter(|name| !info.decoders.contains(*name))
        .map(str::to_string)
        .collect();
    missing.sort();
    missing
}

/// transcodeVideoInputs are the codec names the transcode path decodes with
/// every ffmpeg it accepts. This is the static answer for CanServe.
pub fn transcode_video_inputs() -> Vec<&'static str> {
    vec!["h264", "hevc", "av1", "vp8", "vp9"]
}

/// The older codecs the transcode path decodes when its ffmpeg does. No target
/// packages them, so a client that plays none of them needs a transcode.
pub fn old_video_inputs() -> Vec<&'static str> {
    vec!["mpeg2video", "mpeg4", "vc1"]
}

/// audioConvertInputs are the audio codec names AudioTranscode decodes.
pub fn audio_convert_inputs() -> Vec<&'static str> {
    vec![
        "aac", "ac3", "eac3", "dts", "truehd", "flac", "opus", "vorbis", "mp3", "mp2", "pcm",
        "alac",
    ]
}

/// burnInFormats are the image subtitle formats the filter graph can draw into
/// the picture (plan §6).
pub fn burn_in_formats() -> Vec<&'static str> {
    vec!["pgs", "vobsub", "dvb"]
}

/// CanServe reports whether `target` can serve `info`, with one TrackVerdict
/// per MediaInfo track. It answers for an engine with transcoding available; an
/// Engine answers for its own build through `Engine::can_serve`.
pub fn can_serve(info: &MediaInfo, target: &Target) -> Result<Verdict> {
    can_serve_with(info, target, true, ToneMapping::default(), None)
}

/// What an engine converts to SDR.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToneMapping {
    /// HDR10 and HLG, and Dolby Vision with such a base layer.
    pub hdr: bool,
    /// Dolby Vision without a compatible base layer (profile 5).
    pub dolby_vision: bool,
}

/// canServe is CanServe with the engine's transcode availability made explicit.
/// `ff` is what that ffmpeg reported about itself; None means "assume it has
/// every component the static tables name".
pub fn can_serve_with(
    info: &MediaInfo,
    target: &Target,
    transcode_on: bool,
    tone_map: ToneMapping,
    ff: Option<&ffargs::Info>,
) -> Result<Verdict> {
    if !capability::valid(&target.protocol, &target.packager) {
        return Err(unsupported_target(target));
    }
    for (typ, n) in [
        (TRACK_VIDEO, target.video),
        (TRACK_AUDIO, target.audio),
        (TRACK_SUBTITLE, target.subtitle),
    ] {
        validate_track_number(info, typ, n)?;
    }
    if target.transcode.is_some() {
        return can_serve_transcode(info, target, transcode_on, tone_map, ff);
    }
    if target.audio_transcode.is_some() {
        return can_serve_audio_transcode(info, target, transcode_on, ff);
    }

    let has_av = info
        .tracks
        .iter()
        .any(|t| t.track_type == TRACK_VIDEO || t.track_type == TRACK_AUDIO);

    let mut verdict = Verdict {
        mode: MODE_REMUX.into(),
        tracks: Vec::with_capacity(info.tracks.len()),
        ..Default::default()
    };
    let mut served = vec![false; info.tracks.len()];
    for (i, track) in info.tracks.iter().enumerate() {
        let (ok, reason) = track_verdict(track, &target.protocol, &target.packager, has_av);
        served[i] = ok;
        let mut tv = TrackVerdict {
            index: track.index,
            served: ok,
            reason: reason.into(),
            ..Default::default()
        };
        if ok {
            tv.mode = MODE_REMUX.into();
        }
        verdict.tracks.push(tv);
    }

    let in_scope = selected_indexes(info, target);
    let mut ok = has_av;
    let mut any_av_served = false;
    for (i, track) in info.tracks.iter().enumerate() {
        if served[i] && (track.track_type == TRACK_VIDEO || track.track_type == TRACK_AUDIO) {
            any_av_served = true;
        }
        if in_scope[i] && !served[i] {
            ok = false;
        }
    }
    verdict.ok = ok && any_av_served;
    Ok(verdict)
}

fn unsupported_target(target: &Target) -> Error {
    Error::wrap(
        format!(
            "{}: {}+{} target",
            verr::ERR_UNSUPPORTED_FORMAT.message(),
            target.protocol,
            target.packager
        ),
        &verr::ERR_UNSUPPORTED_FORMAT,
    )
}

/// canServeTranscode decides a Target with Transcode set (plan §4.4).
fn can_serve_transcode(
    info: &MediaInfo,
    target: &Target,
    transcode_on: bool,
    tone_map: ToneMapping,
    ff: Option<&ffargs::Info>,
) -> Result<Verdict> {
    check_transcode_target(target)?;
    if target.audio_transcode.is_some() {
        check_audio_transcode_target(target)?;
    }
    let spec = target.transcode.as_ref().unwrap();
    let burn = spec.burn_subtitle;
    let mut burn_idx: i64 = -1;
    if burn > 0 {
        burn_idx = pick_track(info, TRACK_SUBTITLE, burn);
        if burn_idx < 0 {
            return Err(Error::new(format!(
                "video: transcode burn subtitle {burn} is not a subtitle track"
            )));
        }
        if target.subtitle == burn {
            return Err(Error::new(format!(
                "video: transcode burns subtitle {burn} and also selects it"
            )));
        }
    }

    let mut verdict = Verdict {
        mode: MODE_TRANSCODE.into(),
        tracks: Vec::with_capacity(info.tracks.len()),
        ..Default::default()
    };
    if !transcode_on {
        for track in &info.tracks {
            verdict.tracks.push(TrackVerdict {
                index: track.index,
                reason: REASON_TRANSCODE_UNAVAILABLE.into(),
                ..Default::default()
            });
        }
        return Ok(verdict);
    }

    let video_idx = pick_track(info, TRACK_VIDEO, target.video);
    let audio_idx = if target.audio > 0 {
        pick_track(info, TRACK_AUDIO, target.audio)
    } else {
        -1
    };
    let in_selection = selected_indexes(info, target);

    let mut ok = true;
    for (i, track) in info.tracks.iter().enumerate() {
        let (served, burn_in, in_scope, reason, mode);
        if i as i64 == video_idx {
            let (s, r) = transcode_video_verdict(track, &spec.video_codec, tone_map, ff);
            (served, burn_in, in_scope, reason, mode) = (s, false, true, r, MODE_TRANSCODE);
        } else if i as i64 == audio_idx {
            let (s, r, m) = match &target.audio_transcode {
                None => (true, "", MODE_TRANSCODE),
                Some(audio) if audio.codec == spec::AUDIO_COPY => {
                    let (s, r) = track_verdict(track, &target.protocol, &target.packager, true);
                    (s, r, MODE_REMUX)
                }
                Some(audio) => {
                    let (s, r) = audio_convert_verdict(track, &audio.codec, ff);
                    (s, r, MODE_TRANSCODE)
                }
            };
            (served, burn_in, in_scope, reason, mode) = (s, false, true, r, m);
        } else if track.track_type == TRACK_VIDEO || track.track_type == TRACK_AUDIO {
            (served, burn_in, in_scope, reason, mode) =
                (false, false, false, REASON_NOT_SELECTED, "");
        } else if i as i64 == burn_idx {
            let (s, b, r) = burn_verdict(track);
            (served, burn_in, in_scope, reason, mode) = (s, b, true, r, MODE_TRANSCODE);
        } else if track.track_type == TRACK_SUBTITLE
            && capability::image_based_subtitle(subtitle_format_of(track))
        {
            (served, burn_in, in_scope, reason, mode) =
                (false, false, false, REASON_SUBTITLE_IMAGE_BASED, "");
        } else {
            let (s, r) = track_verdict(track, &target.protocol, &target.packager, true);
            (served, burn_in, in_scope, reason, mode) = (s, false, in_selection[i], r, MODE_REMUX);
        }
        let mut tv = TrackVerdict {
            index: track.index,
            served,
            reason: reason.into(),
            burn_in,
            ..Default::default()
        };
        if served {
            tv.mode = mode.into();
        }
        if in_scope && !served {
            ok = false;
        }
        verdict.tracks.push(tv);
    }
    verdict.ok = ok;
    Ok(verdict)
}

/// canServeAudioTranscode decides a Target with AudioTranscode set (backlog
/// B7). The selected audio is converted; video and subtitles follow the remux
/// rules.
fn can_serve_audio_transcode(
    info: &MediaInfo,
    target: &Target,
    transcode_on: bool,
    ff: Option<&ffargs::Info>,
) -> Result<Verdict> {
    check_audio_transcode_target(target)?;
    let audio_idx = pick_track(info, TRACK_AUDIO, target.audio);
    if audio_idx < 0 {
        return Err(Error::new(
            "video: audio transcode target needs an audio track to convert",
        ));
    }
    // Narrow the other tracks to the selection, as OnlySelected does.
    let mut narrow = target.clone();
    narrow.only_selected = true;
    let in_selection = selected_indexes(info, &narrow);
    let audio_transcode = target.audio_transcode.as_ref().unwrap();

    let mut verdict = Verdict {
        mode: MODE_TRANSCODE.into(),
        tracks: Vec::with_capacity(info.tracks.len()),
        ..Default::default()
    };
    let mut has_video = false;
    let mut ok = true;
    for (i, track) in info.tracks.iter().enumerate() {
        let (served, reason, mode);
        if i as i64 == audio_idx {
            mode = MODE_TRANSCODE;
            if !transcode_on {
                (served, reason) = (false, REASON_TRANSCODE_UNAVAILABLE);
            } else {
                (served, reason) = audio_convert_verdict(track, &audio_transcode.codec, ff);
            }
        } else if track.track_type == TRACK_AUDIO {
            (served, reason, mode) = (false, REASON_NOT_SELECTED, "");
        } else if track.track_type == TRACK_SUBTITLE
            && capability::image_based_subtitle(subtitle_format_of(track))
        {
            (served, reason, mode) = (false, REASON_SUBTITLE_IMAGE_BASED, "");
        } else {
            let (s, r) = track_verdict(track, &target.protocol, &target.packager, true);
            (served, reason, mode) = (s, r, MODE_REMUX);
        }
        if track.track_type == TRACK_VIDEO && served && in_selection[i] {
            has_video = true;
        }
        let mut tv = TrackVerdict {
            index: track.index,
            served,
            reason: reason.into(),
            ..Default::default()
        };
        if served {
            tv.mode = mode.into();
        }
        if (i as i64 == audio_idx || in_selection[i]) && !served {
            ok = false;
        }
        verdict.tracks.push(tv);
    }
    verdict.ok = ok && has_video;
    Ok(verdict)
}

/// Whether this build converts `track` to `codec`.
fn audio_convert_verdict(
    track: &Track,
    codec: &str,
    ff: Option<&ffargs::Info>,
) -> (bool, &'static str) {
    if !audio_convert_inputs().contains(&track.codec_name.as_str()) {
        return (false, REASON_CODEC_UNSUPPORTED_FOR_TARGET);
    }
    let able =
        |ff: &ffargs::Info| ff.can_decode_audio(&track.codec_name) && ff.can_encode_audio(codec);
    if ff.is_some_and(|ff| !able(ff)) {
        return (false, REASON_TRANSCODE_UNAVAILABLE);
    }
    (true, "")
}

/// checkAudioTranscodeTarget holds the input rules that need no MediaInfo, so
/// Location and CanServe refuse the same Targets.
pub fn check_audio_transcode_target(target: &Target) -> Result<()> {
    if target.protocol != PROTOCOL_HLS || target.packager != PACKAGER_FMP4 {
        return Err(Error::wrap(
            format!(
                "{}: audio transcode needs hls+fmp4, not {}+{}",
                verr::ERR_UNSUPPORTED_FORMAT.message(),
                target.protocol,
                target.packager
            ),
            &verr::ERR_UNSUPPORTED_FORMAT,
        ));
    }
    // The URL names the tracks, so the request must too.
    if target.video == 0 || target.audio == 0 {
        return Err(Error::new(
            "video: audio transcode target needs Video and Audio track numbers",
        ));
    }
    let audio = target.audio_transcode.as_ref().unwrap().to_spec();
    if audio.is_copy() && target.transcode.is_none() {
        return Err(Error::new(
            "video: an audio copy goes beside a video transcode; without one it is a remux",
        ));
    }
    if let Err(error) = audio.validate() {
        return Err(Error::wrap(
            format!("video: audio transcode target: {error}"),
            &error,
        ));
    }
    Ok(())
}

/// checkTranscodeTarget holds the input rules that need no MediaInfo, so
/// Location and CanServe refuse the same Targets (plan §4.4 rules 2 and 3).
pub fn check_transcode_target(target: &Target) -> Result<()> {
    if target.protocol != PROTOCOL_HLS
        || (target.packager != PACKAGER_MPEGTS && target.packager != PACKAGER_FMP4)
    {
        return Err(Error::wrap(
            format!(
                "{}: transcode needs hls+mpegts or hls+fmp4, not {}+{}",
                verr::ERR_UNSUPPORTED_FORMAT.message(),
                target.protocol,
                target.packager
            ),
            &verr::ERR_UNSUPPORTED_FORMAT,
        ));
    }
    if target.video == 0 {
        return Err(Error::new(
            "video: transcode target needs a video track; audio 0 means no audio",
        ));
    }
    let spec = target.transcode.as_ref().unwrap().to_spec();
    if let Err(error) = spec.validate() {
        return Err(Error::wrap(
            format!("video: transcode target: {error}"),
            &error,
        ));
    }
    if spec::fmp4_only(&target.transcode.as_ref().unwrap().video_codec)
        && target.packager != PACKAGER_FMP4
    {
        return Err(Error::wrap(
            format!(
                "{}: {} transcode needs hls+fmp4, not {}+{}",
                verr::ERR_UNSUPPORTED_FORMAT.message(),
                target.transcode.as_ref().unwrap().video_codec,
                target.protocol,
                target.packager
            ),
            &verr::ERR_UNSUPPORTED_FORMAT,
        ));
    }
    Ok(())
}

/// transcodeVideoVerdict decides the selected video of a transcode. HDR is
/// refused unless a tone-mapping chain for it passed the probe, or the output
/// keeps it.
fn transcode_video_verdict(
    track: &Track,
    output: &str,
    tone_map: ToneMapping,
    ff: Option<&ffargs::Info>,
) -> (bool, &'static str) {
    let name = track.codec_name.as_str();
    let old =
        old_video_inputs().contains(&name) && ff.is_none_or(|info| info.decoders.contains(name));
    if !old && !transcode_video_inputs().contains(&name) {
        return (false, REASON_CODEC_UNSUPPORTED_FOR_TARGET);
    }
    let converts = match track.video.as_ref().map_or("", |v| v.hdr.as_str()) {
        "" => true,
        "dolby_vision" => tone_map.dolby_vision && !spec::keeps_hdr(output),
        _ if spec::keeps_hdr(output) => true,
        _ => tone_map.hdr,
    };
    if !converts {
        return (false, REASON_HDR_UNSUPPORTED);
    }
    (true, "")
}

/// burnVerdict decides the burn-in subtitle.
fn burn_verdict(track: &Track) -> (bool, bool, &'static str) {
    if burn_in_formats().contains(&subtitle_format_of(track)) {
        return (true, true, "");
    }
    (false, false, REASON_BURN_IN_UNSUPPORTED)
}

/// trackVerdict decides one track.
fn track_verdict(
    track: &Track,
    protocol: &str,
    packager: &str,
    has_av: bool,
) -> (bool, &'static str) {
    match track.track_type.as_str() {
        TRACK_VIDEO | TRACK_AUDIO => {
            if capability::serves(protocol, packager, &track.codec_name) {
                (true, "")
            } else {
                (false, REASON_CODEC_UNSUPPORTED_FOR_TARGET)
            }
        }
        TRACK_SUBTITLE => {
            let format = subtitle_format_of(track);
            if capability::image_based_subtitle(format) {
                return (false, REASON_SUBTITLE_IMAGE_BASED);
            }
            if !capability::serves(protocol, packager, format) {
                return (false, REASON_CODEC_UNSUPPORTED_FOR_TARGET);
            }
            if !has_av && protocol == PROTOCOL_HLS {
                return (false, REASON_SUBTITLE_ONLY);
            }
            (true, "")
        }
        _ => (false, REASON_CONTAINER_UNSUPPORTED),
    }
}

/// subtitleFormatOf is the format name the capability table and the burn-in
/// check use for a subtitle track.
pub fn subtitle_format_of(track: &Track) -> &str {
    let mut format = track.subtitle_format.as_str();
    if format.is_empty() {
        format = &track.codec_name;
    }
    if format == "subrip" {
        format = "srt";
    }
    format
}

/// validateTrackNumber accepts 0 (default) or an existing per-type Number.
pub fn validate_track_number(info: &MediaInfo, typ: &str, n: i64) -> Result<()> {
    if n < 0 {
        return Err(Error::new(format!(
            "video: target {typ} track {n} is not a valid number"
        )));
    }
    if n == 0 {
        return Ok(());
    }
    if info
        .tracks
        .iter()
        .any(|t| t.track_type == typ && t.number == n)
    {
        return Ok(());
    }
    Err(Error::new(format!(
        "video: target {typ} track {n} does not exist"
    )))
}

/// selectedIndexes returns the tracks the Target puts in scope.
pub fn selected_indexes(info: &MediaInfo, target: &Target) -> Vec<bool> {
    let mut sel = vec![false; info.tracks.len()];
    if !target.only_selected {
        sel.fill(true);
        return sel;
    }
    for (typ, n) in [
        (TRACK_VIDEO, target.video),
        (TRACK_AUDIO, target.audio),
        (TRACK_SUBTITLE, target.subtitle),
    ] {
        let i = pick_track(info, typ, n);
        if i >= 0 {
            sel[i as usize] = true;
        }
    }
    sel
}

/// pickTrack returns the index of the Number-n track of typ, or the default
/// (first track flagged Default, else the first of the type) when n is 0.
/// Subtitles have no default: n == 0 selects none.
pub fn pick_track(info: &MediaInfo, typ: &str, n: i64) -> i64 {
    let mut first: i64 = -1;
    let mut def: i64 = -1;
    for (i, track) in info.tracks.iter().enumerate() {
        if track.track_type != typ {
            continue;
        }
        if n > 0 && track.number == n {
            return i as i64;
        }
        if first < 0 {
            first = i as i64;
        }
        if def < 0 && track.default {
            def = i as i64;
        }
    }
    if n > 0 {
        return -1;
    }
    if typ == TRACK_SUBTITLE {
        return -1;
    }
    if def >= 0 {
        return def;
    }
    first
}
