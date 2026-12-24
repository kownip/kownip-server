//! Location (stage 5b, docs/api.md §4/§6).
//!
//! The stream selection travels in the URL, so Location is a pure string
//! builder: the media server can sign the returned path and the manifest it
//! names carries exactly that selection. The path has no leading slash and no
//! mount prefix; the caller prepends its own origin and mount.
//!
//! The token vocabulary is the handler's own:
//!
//! ```text
//! hls+mpegts  hls/<id>/master[-v<V>][-a<A>| -da<A>][-t<T>| -dt<T>| -t[-dt<T>]].m3u8
//! hls+fmp4    hlsfmp4/<id>/master...
//! dash+*      dash/<id>/manifest...mpd
//! ```
use super::capability::{check_audio_transcode_target, check_transcode_target};
use super::types::*;
use crate::capability;
use crate::error::{Error, Result};
use crate::verr;

/// PathEscape escapes a string as one URL path segment, byte for byte like
/// Go's `url.PathEscape`.
pub fn path_escape(id: &str) -> String {
    path_escape_bytes(id.as_bytes())
}

/// [`path_escape`] over raw ID bytes. Go escapes an invalid UTF-8 byte as
/// `%NN`, so a non-UTF-8 item ID yields the same path here.
pub fn path_escape_bytes(id: &[u8]) -> String {
    let mut out = String::with_capacity(id.len());
    for &b in id {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || matches!(b, b'$' | b'&' | b'+' | b':' | b'=' | b'@');
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

/// Location returns the relative path of the manifest for id and t, e.g.
/// "hls/9f3a/master-v1-a2.m3u8". The ID is escaped as one path segment; `id`
/// may be any bytes (a non-UTF-8 Unix name).
pub fn location(id: impl AsRef<[u8]>, target: &Target) -> Result<String> {
    if !capability::valid(&target.protocol, &target.packager) {
        return Err(Error::wrap(
            format!(
                "{}: {}+{} target",
                verr::ERR_UNSUPPORTED_FORMAT.message(),
                target.protocol,
                target.packager
            ),
            &verr::ERR_UNSUPPORTED_FORMAT,
        ));
    }
    for (name, n) in [
        ("video", target.video),
        ("audio", target.audio),
        ("subtitle", target.subtitle),
    ] {
        if n < 0 {
            return Err(Error::new(format!("vod: negative {name} track number {n}")));
        }
    }
    if target.transcode.is_some() {
        if target.audio_transcode.is_some() {
            return Err(Error::new(
                "vod: a target cannot set both Transcode and AudioTranscode",
            ));
        }
        check_transcode_target(target)?;
    }
    if target.audio_transcode.is_some() {
        check_audio_transcode_target(target)?;
    }
    let (dir, mut name, ext) = match target.protocol.as_str() {
        PROTOCOL_HLS => {
            let dir = if target.packager == PACKAGER_FMP4 {
                "hlsfmp4"
            } else {
                "hls"
            };
            (dir, "master".to_string(), ".m3u8")
        }
        PROTOCOL_DASH => ("dash", "manifest".to_string(), ".mpd"),
        _ => ("", String::new(), ""),
    };

    // The first v/a/t token makes the selection explicit: the handler clears
    // every track mask and lists only the tracks the tokens name.
    let mut explicit = false;
    if target.video > 0 {
        name.push_str(&format!("-v{}", target.video));
        explicit = true;
    }
    if target.audio > 0 {
        if target.only_selected || target.transcode.is_some() || target.audio_transcode.is_some() {
            name.push_str(&format!("-a{}", target.audio));
            explicit = true;
        } else {
            name.push_str(&format!("-da{}", target.audio));
        }
    }
    if target.all_subtitles {
        // A bare t lists every subtitle track the route serves. Without an
        // explicit token every track is listed already, and a lone t would
        // drop the video and audio.
        if explicit {
            name.push_str("-t");
        }
        if target.subtitle > 0 {
            name.push_str(&format!("-dt{}", target.subtitle));
        }
    } else if target.subtitle > 0 {
        // OnlySelected narrows the manifest with t<N>; otherwise the track stays
        // listed and dt<N> makes it the default (task B1b).
        if target.only_selected || target.audio_transcode.is_some() {
            name.push_str(&format!("-t{}", target.subtitle));
        } else {
            name.push_str(&format!("-dt{}", target.subtitle));
        }
    }
    if let Some(spec) = &target.transcode {
        name.push('-');
        name.push_str(&spec.to_spec().token());
    }
    if let Some(spec) = &target.audio_transcode {
        name.push('-');
        name.push_str(&spec.to_spec().audio_token());
    }
    Ok(format!(
        "{dir}/{}/{name}{ext}",
        path_escape_bytes(id.as_ref())
    ))
}

/// The segment-index placeholder in [`SubtitleLocation`]'s segment paths: a
/// client puts the 1-based number of a segment of the subtitle playlist there.
pub const SUBTITLE_SEGMENT_INDEX: &str = "{index}";

/// The segmented routes of one embedded text subtitle track, which a client
/// that renders the subtitles itself fetches beside the stream: the playlist
/// whose `#EXTINF` lines give the segment grid, and each segment's cues. A
/// segment holds the cues that start in it, so after a seek the client also
/// fetches the segments [`super::SUBTITLE_LOOKBACK_MS`] before the target.
/// Every path is relative, like [`location`]'s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitleLocation {
    /// The subtitle playlist (`index-tN.m3u8`).
    pub playlist: String,
    /// A WebVTT segment (`seg-{index}-tN.vtt`), for any text track.
    pub vtt_segment: String,
    /// An ASS events segment (`seg-{index}-tN.ass`): the `[Events]` lines
    /// that start in it, for an ASS or SSA track.
    pub ass_segment: String,
    /// A PGS segment (`seg-{index}-tN.sup`): the display sets that start in
    /// it, for a PGS track.
    pub pgs_segment: String,
    /// The ASS header (`sub-tN-head.ass`): the script info and styles, for an
    /// ASS or SSA track. It comes from the track's codec data and reads no
    /// cue.
    pub ass_head: String,
    /// A file attached to the source (`attachment-{index}`), such as a font of
    /// an ASS track: `{index}` is `Attachment::index`.
    pub attachment: String,
}

impl SubtitleLocation {
    /// The path of the attached file with this `Attachment::index`.
    pub fn attachment_path(&self, index: i64) -> String {
        self.attachment
            .replace(SUBTITLE_SEGMENT_INDEX, &index.to_string())
    }
}

/// SubtitleLocation returns the segmented routes of embedded subtitle track
/// `number` (Track.Number as Probe reports it) of id, for the stream
/// [`location`] names for `target`. The routes are on the fMP4 HLS route
/// whatever the target's protocol and packager, and their cue times are
/// media times (a converted stream's WebVTT adds an `X-TIMESTAMP-MAP` that
/// maps LOCAL zero, for a native player). A target that converts the video adds its
/// transcode token, as the master playlist's subtitle rendition does, so the
/// grid is the converted stream's; a remux or audio-only conversion keeps the
/// source's video grid. The target is checked as [`location`] checks it.
/// The path says nothing of whether vod serves the track.
pub fn subtitle_location(
    id: impl AsRef<[u8]>,
    target: &Target,
    number: i64,
) -> Result<SubtitleLocation> {
    if number <= 0 {
        return Err(Error::new(format!(
            "vod: subtitle track number {number} is not positive"
        )));
    }
    location(id.as_ref(), target)?;
    let dir = format!("hlsfmp4/{}", path_escape_bytes(id.as_ref()));
    let token = target
        .transcode
        .as_ref()
        .map(|spec| format!("-{}", spec.to_spec().token()))
        .unwrap_or_default();
    let index = SUBTITLE_SEGMENT_INDEX;
    Ok(SubtitleLocation {
        playlist: format!("{dir}/index-t{number}{token}.m3u8"),
        vtt_segment: format!("{dir}/seg-{index}-t{number}{token}.vtt"),
        ass_segment: format!("{dir}/seg-{index}-t{number}{token}.ass"),
        pgs_segment: format!("{dir}/seg-{index}-t{number}{token}.sup"),
        ass_head: format!("{dir}/sub-t{number}-head.ass"),
        attachment: format!("{dir}/attachment-{index}"),
    })
}
