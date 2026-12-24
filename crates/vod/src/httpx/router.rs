use super::{
    bad_request, RequestClass, RequestDesc, REQ_FLAG_PARSE_ALL_CLIPS, REQ_FLAG_SINGLE_TRACK,
    REQ_FLAG_TIME_DEPENDENT_ON_LIVE,
};
use crate::{
    error::Result,
    hls,
    media::{self, CodecId},
};
use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Hls,
    HlsFmp4,
    Dash,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    HlsMaster,
    HlsIndex,
    HlsIframes,
    HlsTs,
    HlsFmp4,
    /// `iframe-N-vK.m4s`: the key frame that fMP4 segment N starts with, for an
    /// I-frame playlist.
    HlsKeyFrame,
    HlsInit,
    HlsEncryptionKey,
    HlsVtt,
    /// `seg-K-tN.ass`: the `Dialogue:` rows of an ASS/SSA track that start
    /// in segment K (`Engine::ass_segment_body`).
    HlsAss,
    /// `seg-K-tN.sup`: the display sets of a PGS track that start in segment
    /// K (`Engine::pgs_segment_body`).
    HlsPgs,
    DashManifest,
    DashInit,
    DashFragment,
    DashWebmInit,
    DashWebmFragment,
    DashVtt,
    DashTtml,
    Attachment,
    SubtitleAss,
    /// `sub-tN-head.ass`: the document head of an ASS/SSA track, from its
    /// CodecPrivate.
    SubtitleAssHead,
}
const EXPECT_SEGMENT: u32 = 1;
const MULTI_STREAMS: u32 = 2;
const ALLOW_CLIP: u32 = 4;
fn match_name<'a>(name: &'a [u8], prefix: &[u8], suffix: &[u8]) -> Option<&'a [u8]> {
    name.strip_prefix(prefix)?.strip_suffix(suffix)
}
fn mask(ids: &[CodecId]) -> u64 {
    ids.iter().fold(0, |v, &id| v | media::codec_flag(id))
}

/// `name` is bytes: one that is not valid UTF-8 still matches the ASCII
/// prefixes and suffixes.
pub fn select_descriptor(proto: Proto, name: &[u8]) -> Result<(Kind, &[u8], u32, RequestDesc)> {
    if proto != Proto::Dash {
        use hls::RequestKind as H;
        let found = if let Some(r) = match_name(name, b"seg", b".ts") {
            Some((Kind::HlsTs, r, EXPECT_SEGMENT, H::TsSegment))
        } else if let Some(r) = match_name(name, b"seg", b".m4s") {
            Some((Kind::HlsFmp4, r, EXPECT_SEGMENT, H::Fmp4Segment))
        } else if let Some(r) = match_name(name, b"iframe", b".m4s") {
            Some((Kind::HlsKeyFrame, r, EXPECT_SEGMENT, H::Fmp4Segment))
        } else if let Some(r) = match_name(name, b"seg", b".vtt") {
            Some((Kind::HlsVtt, r, EXPECT_SEGMENT, H::VttSegment))
        } else if let Some(r) = match_name(name, b"seg", b".ass") {
            Some((Kind::HlsAss, r, EXPECT_SEGMENT, H::VttSegment))
        } else if let Some(r) = match_name(name, b"seg", b".sup") {
            Some((Kind::HlsPgs, r, EXPECT_SEGMENT, H::VttSegment))
        } else if let Some(n) = name.strip_suffix(b".m3u8") {
            if let Some(r) = n.strip_prefix(b"index") {
                Some((Kind::HlsIndex, r, 0, H::Index))
            } else if let Some(r) = n.strip_prefix(b"iframes") {
                Some((Kind::HlsIframes, r, 0, H::Iframes))
            } else if let Some(r) = n.strip_prefix(b"master") {
                Some((Kind::HlsMaster, r, MULTI_STREAMS, H::Master))
            } else {
                return Err(bad_request(format!(
                    "unidentified m3u8 request {:?}",
                    OsStr::from_bytes(name)
                )));
            }
        } else if let Some(r) = match_name(name, b"encryption", b".key") {
            Some((Kind::HlsEncryptionKey, r, 0, H::EncryptionKey))
        } else {
            match_name(name, b"init", b".mp4").map(|r| (Kind::HlsInit, r, ALLOW_CLIP, H::Fmp4Init))
        };
        if let Some((kind, rest, flags, desc)) = found {
            let mut desc: RequestDesc = hls::descriptor(desc).into();
            if kind == Kind::HlsEncryptionKey {
                desc.codecs_mask = hls::supported_codecs_ts();
            }
            return Ok((kind, rest, flags, desc));
        }
    } else {
        let mp4 = mask(&[
            CodecId::AVC,
            CodecId::HEVC,
            CodecId::AAC,
            CodecId::AC3,
            CodecId::EAC3,
            CodecId::MP3,
            CodecId::DTS,
            CodecId::FLAC,
        ]);
        let webm = mask(&[
            CodecId::VP8,
            CodecId::VP9,
            CodecId::AV1,
            CodecId::Vorbis,
            CodecId::Opus,
        ]);
        let subtitle = media::codec_flag(CodecId::WebVTT);
        let make = |flags, parse_type, class, codecs_mask, timescale| RequestDesc {
            flags,
            parse_type,
            class,
            codecs_mask,
            timescale,
        };
        let fragment = media::PARSE_FLAG_FRAMES_ALL | media::PARSE_FLAG_INITIAL_PTS_DELAY;
        let subparse = media::PARSE_FLAG_FRAMES_ALL | media::PARSE_FLAG_EXTRA_DATA;
        if let Some(r) = match_name(name, b"fragment", b".m4s") {
            return Ok((
                Kind::DashFragment,
                r,
                EXPECT_SEGMENT,
                make(
                    REQ_FLAG_SINGLE_TRACK,
                    fragment,
                    RequestClass::Segment,
                    mp4,
                    media::DASH_TIMESCALE,
                ),
            ));
        }
        if let Some(r) = match_name(name, b"init", b".mp4") {
            return Ok((
                Kind::DashInit,
                r,
                ALLOW_CLIP,
                make(
                    REQ_FLAG_SINGLE_TRACK,
                    media::PARSE_BASIC_METADATA_ONLY | media::PARSE_FLAG_SAVE_RAW_ATOMS,
                    RequestClass::Other,
                    mp4,
                    media::DASH_TIMESCALE,
                ),
            ));
        }
        if let Some(r) = match_name(name, b"fragment", b".webm") {
            return Ok((
                Kind::DashWebmFragment,
                r,
                EXPECT_SEGMENT,
                make(
                    REQ_FLAG_SINGLE_TRACK,
                    fragment,
                    RequestClass::Segment,
                    webm,
                    media::DASH_TIMESCALE,
                ),
            ));
        }
        if let Some(r) = match_name(name, b"init", b".webm") {
            return Ok((
                Kind::DashWebmInit,
                r,
                ALLOW_CLIP,
                make(
                    REQ_FLAG_SINGLE_TRACK,
                    media::PARSE_BASIC_METADATA_ONLY,
                    RequestClass::Other,
                    webm,
                    media::DASH_TIMESCALE,
                ),
            ));
        }
        if let Some(r) = match_name(name, b"manifest", b".mpd") {
            return Ok((
                Kind::DashManifest,
                r,
                MULTI_STREAMS,
                make(
                    REQ_FLAG_TIME_DEPENDENT_ON_LIVE,
                    media::PARSE_FLAG_DURATION_LIMITS_AND_TOTAL_SIZE
                        | media::PARSE_FLAG_INITIAL_PTS_DELAY
                        | media::PARSE_FLAG_CODEC_NAME,
                    RequestClass::Manifest,
                    mp4 | webm | subtitle,
                    media::DASH_TIMESCALE,
                ),
            ));
        }
        if let Some(r) = match_name(name, b"fragment", b".ttml") {
            return Ok((
                Kind::DashTtml,
                r,
                EXPECT_SEGMENT,
                make(
                    REQ_FLAG_SINGLE_TRACK,
                    subparse,
                    RequestClass::Segment,
                    subtitle,
                    1000,
                ),
            ));
        }
        if let Some(r) = match_name(name, b"sub", b".vtt") {
            return Ok((
                Kind::DashVtt,
                r,
                ALLOW_CLIP,
                make(
                    REQ_FLAG_SINGLE_TRACK | REQ_FLAG_PARSE_ALL_CLIPS,
                    subparse,
                    RequestClass::Other,
                    subtitle,
                    1000,
                ),
            ));
        }
    }
    Err(bad_request(format!(
        "unidentified request {:?}",
        OsStr::from_bytes(name)
    )))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackSelection {
    pub masks: [media::TrackMask; media::MEDIA_TYPE_COUNT],
    pub default_audio: u32,
    pub default_subtitle: u32,
    pub explicit: bool,
}
impl TrackSelection {
    pub fn new(multi: bool) -> Self {
        let mut result = Self {
            masks: Default::default(),
            default_audio: 0,
            default_subtitle: 0,
            explicit: false,
        };
        for mask in &mut result.masks {
            if multi {
                media::track_mask_set_all(mask);
            } else {
                media::track_mask_set_bit(mask, 0);
            }
        }
        result
    }
}
fn skip_dash(s: &[u8]) -> &[u8] {
    s.strip_prefix(b"-").unwrap_or(s)
}
/// The number at the start of `s`. It is `None` over 32 bits: the reference cuts
/// it to 32 bits, and a request for segment 4294967297 gets segment 1.
fn uint_token(s: &[u8]) -> Option<(u32, &[u8])> {
    let n = s.iter().take_while(|b| b.is_ascii_digit()).count();
    let value = std::str::from_utf8(&s[..n]).ok()?.parse().ok()?;
    Some((value, &s[n..]))
}
pub fn parse_segment_index(input: &[u8]) -> Result<(u32, &[u8])> {
    let input = skip_dash(input);
    let (v, rest) = uint_token(input)
        .filter(|x| x.0 > 0)
        .ok_or_else(|| bad_request("failed to parse segment index"))?;
    let mut segment = v - 1;
    let mut rest = skip_dash(rest);
    if let Some(r) = rest.strip_prefix(b"i") {
        let (shift, r) = uint_token(r)
            .filter(|x| x.0 > 0)
            .ok_or_else(|| bad_request("failed to parse segment index shift"))?;
        segment = segment
            .checked_add(shift)
            .ok_or_else(|| bad_request("failed to parse segment index shift"))?;
        rest = skip_dash(r);
    }
    Ok((segment, rest))
}
pub fn parse_clip_index(input: &[u8]) -> Result<(u32, &[u8])> {
    let (v, rest) = input
        .get(1..)
        .and_then(uint_token)
        .filter(|x| x.0 > 0)
        .ok_or_else(|| bad_request("failed to parse clip index"))?;
    Ok((v - 1, skip_dash(rest)))
}
pub fn parse_track_tokens<'a>(mut s: &'a [u8], selection: &mut TrackSelection) -> Result<&'a [u8]> {
    let mut cleared = false;
    while !s.is_empty() {
        if s.starts_with(b"da") || s.starts_with(b"dt") {
            let default_audio = s.starts_with(b"da");
            let original = s;
            let (index, rest) = uint_token(&s[2..])
                .filter(|(n, _)| *n > 0 && *n <= media::MAX_TRACK_COUNT as u32)
                .ok_or_else(|| {
                    bad_request(format!(
                        "failed to parse default {} track in {:?}",
                        if default_audio { "audio" } else { "subtitle" },
                        OsStr::from_bytes(original)
                    ))
                })?;
            if default_audio {
                selection.default_audio = index;
            } else {
                selection.default_subtitle = index;
            }
            s = rest;
        } else {
            let mt = match s[0] {
                b'v' => 0,
                b'a' => 1,
                b't' => 2,
                _ => return Ok(s),
            };
            if !cleared {
                cleared = true;
                selection.explicit = true;
                selection.masks = Default::default();
            }
            s = &s[1..];
            let (index, rest) = if s.first().is_some_and(u8::is_ascii_digit) {
                uint_token(s).ok_or_else(|| bad_request("the track number is too large"))?
            } else {
                (0, s)
            };
            s = rest;
            if index == 0 {
                media::track_mask_set_all(&mut selection.masks[mt]);
            } else if index <= media::MAX_TRACK_COUNT as u32 {
                media::track_mask_set_bit(&mut selection.masks[mt], index - 1);
            }
        }
        if s.is_empty() {
            break;
        }
        if let Some(rest) = s.strip_prefix(b"-") {
            s = rest;
        } else {
            return Ok(s);
        }
    }
    Ok(b"")
}

fn is_track_token(s: &[u8]) -> bool {
    s.first().is_some_and(|b| matches!(b, b'v' | b'a' | b't'))
        || s.starts_with(b"da")
        || s.starts_with(b"dt")
}
pub fn parse_sequence_selectors<'a>(
    mut s: &'a [u8],
    selection: &mut TrackSelection,
) -> Result<&'a [u8]> {
    let mut ids = 0;
    loop {
        if let Some(rest) = s.strip_prefix(b"f") {
            let bytes = rest;
            if bytes.first().is_none_or(|b| !(b'1'..=b'9').contains(b)) {
                return Err(bad_request("missing index following sequence selector"));
            }
            let mut n = (bytes[0] - b'0') as u32;
            let mut consumed = 1;
            if bytes.get(1).is_some_and(u8::is_ascii_digit) {
                n = n * 10 + (bytes[1] - b'0') as u32;
                consumed = 2;
                if n > 32 {
                    return Err(bad_request("sequence index too big"));
                }
            }
            s = &rest[consumed..];
        } else if let Some(rest) = s.strip_prefix(b"s") {
            ids += 1;
            if ids > 4 {
                return Err(bad_request("too many sequence ids"));
            }
            let end = rest.iter().position(|&b| b == b'-').unwrap_or(rest.len());
            s = &rest[end..];
        } else {
            return Ok(s);
        }
        s = skip_dash(s);
        if is_track_token(s) {
            s = parse_track_tokens(s, selection)?;
        }
        if !s.starts_with(b"f") && !s.starts_with(b"s") {
            return Ok(s);
        }
    }
}

pub fn parse_decimal(s: &[u8]) -> Result<usize> {
    if s.is_empty() {
        return Err(super::not_found("no number in the route"));
    }
    if !s.iter().all(|b| b.is_ascii_digit()) {
        return Err(super::not_found(format!(
            "{:?} is not a number",
            OsStr::from_bytes(s)
        )));
    }
    // Every byte is an ASCII digit, so the slice is valid UTF-8.
    let text = std::str::from_utf8(s).expect("digits are UTF-8");
    let n = text
        .parse::<u64>()
        .ok()
        .filter(|&v| v <= i64::MAX as u64)
        .ok_or_else(|| super::not_found(format!("{:?} is out of range", OsStr::from_bytes(s))))?;
    usize::try_from(n)
        .map_err(|_| super::not_found(format!("{:?} is out of range", OsStr::from_bytes(s))))
}
pub fn parse_subtitle_track_index(rest: &[u8]) -> Result<usize> {
    let digits = rest.strip_prefix(b"-t").ok_or_else(|| {
        super::not_found(format!(
            "{:?} is not a subtitle track",
            OsStr::from_bytes(rest)
        ))
    })?;
    let n = parse_decimal(digits)?;
    if n == 0 {
        return Err(super::not_found("subtitle track 0 does not exist"));
    }
    Ok(n)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub tracks: TrackSelection,
    pub segment_index: u32,
    pub clip_index: u32,
    pub version: u32,
    pub transcode: Option<crate::transcode::spec::Spec>,
    pub audio_transcode: Option<crate::transcode::spec::AudioSpec>,
}
fn transcode_kind(proto: Proto, kind: Kind) -> bool {
    match kind {
        Kind::HlsMaster | Kind::HlsIndex | Kind::HlsVtt | Kind::HlsAss | Kind::HlsPgs => {
            proto != Proto::Dash
        }
        Kind::HlsTs => proto == Proto::Hls,
        Kind::HlsFmp4 | Kind::HlsInit => proto == Proto::HlsFmp4,
        _ => false,
    }
}
fn audio_transcode_kind(proto: Proto, kind: Kind) -> bool {
    proto == Proto::HlsFmp4
        && matches!(
            kind,
            Kind::HlsMaster | Kind::HlsIndex | Kind::HlsFmp4 | Kind::HlsInit
        )
}
pub fn tokenize(rest: &[u8], flags: u32, proto: Proto, kind: Kind) -> Result<Tokens> {
    let mut out = Tokens {
        tracks: TrackSelection::new(flags & MULTI_STREAMS != 0),
        segment_index: 0,
        clip_index: u32::MAX,
        version: 0,
        transcode: None,
        audio_transcode: None,
    };
    let mut s = rest;
    if flags & EXPECT_SEGMENT != 0 {
        let (index, next) = parse_segment_index(s)?;
        out.segment_index = index;
        s = next;
    } else {
        s = skip_dash(s);
    }
    if s.starts_with(b"c") && flags & ALLOW_CLIP != 0 {
        let (index, next) = parse_clip_index(s)?;
        out.clip_index = index;
        s = next;
    }
    if s.starts_with(b"f") || s.starts_with(b"s") {
        s = parse_sequence_selectors(s, &mut out.tracks)?;
    }
    if is_track_token(s) {
        s = parse_track_tokens(s, &mut out.tracks)?;
    }
    while s.starts_with(b"q") {
        let (token, next) = s
            .iter()
            .position(|&b| b == b'-')
            .map_or((s, &b""[..]), |i| (&s[..i], &s[i..]));
        if crate::transcode::spec::is_audio_token(token) {
            let spec = crate::transcode::spec::parse_audio_token_bytes(token).map_err(|e| {
                bad_request(format!(
                    "failed to parse audio transcode spec in {:?}: {e}",
                    OsStr::from_bytes(rest)
                ))
            })?;
            if out.audio_transcode.is_some() {
                return Err(bad_request("a request has one audio transcode spec"));
            }
            if !audio_transcode_kind(proto, kind) {
                return Err(super::unsupported_format(
                    "audio transcoding is not supported for this request",
                ));
            }
            // Beside a converted video, the audio has its own playlist: only the
            // master names both. A copy is the remux's own playlist.
            let master = kind == Kind::HlsMaster;
            if (out.transcode.is_some() && !master) || (out.transcode.is_none() && spec.is_copy()) {
                return Err(super::unsupported_format(
                    "this audio spec is only for the master playlist of a transcode",
                ));
            }
            out.audio_transcode = Some(spec);
        } else {
            let spec = crate::transcode::spec::parse_token_bytes(token).map_err(|e| {
                bad_request(format!(
                    "failed to parse transcode spec in {:?}: {e}",
                    OsStr::from_bytes(rest)
                ))
            })?;
            if out.transcode.is_some() || out.audio_transcode.is_some() {
                return Err(bad_request(
                    "a request has one transcode spec, before the audio's",
                ));
            }
            if !transcode_kind(proto, kind) {
                return Err(super::unsupported_format(
                    "transcoding is not supported for this request",
                ));
            }
            if !out.tracks.explicit {
                out.tracks.masks = Default::default();
            }
            out.transcode = Some(spec);
        }
        s = skip_dash(next);
    }
    if s.starts_with(b"p") || s.starts_with(b"l") {
        return Err(bad_request(format!(
            "unsupported token in {:?}",
            OsStr::from_bytes(rest)
        )));
    }
    if let Some(next) = s.strip_prefix(b"x") {
        let (v, next) = uint_token(next).filter(|(v, _)| *v > 0).ok_or_else(|| {
            bad_request(format!(
                "failed to parse version in {:?}",
                OsStr::from_bytes(rest)
            ))
        })?;
        out.version = v - 1;
        s = skip_dash(next);
    }
    if !s.is_empty() {
        return Err(bad_request(format!(
            "did not consume the whole name {:?}",
            OsStr::from_bytes(rest)
        )));
    }
    Ok(out)
}
/// Decodes the `%XX` escapes of a whole request path: separators stay
/// separators, and `%2F` becomes a literal `/`. A malformed escape stays as it
/// is; `handle_request` refuses such a path before.
pub fn percent_decode(path: &str) -> Vec<u8> {
    let input = path.as_bytes();
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            if let (Some(a), Some(b)) = (hex_digit(input.get(i + 1)), hex_digit(input.get(i + 2))) {
                out.push(a * 16 + b);
                i += 3;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

fn hex_digit(b: Option<&u8>) -> Option<u8> {
    match *b? {
        c @ b'0'..=b'9' => Some(c - b'0'),
        c @ b'a'..=b'f' => Some(c - b'a' + 10),
        c @ b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Whether a request path carries a `%` that is not followed by two hex digits.
/// `handle_request` answers 400 for it.
pub fn invalid_percent_escape(path: &str) -> bool {
    let input = path.as_bytes();
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            if hex_digit(input.get(i + 1)).is_none() || hex_digit(input.get(i + 2)).is_none() {
                return true;
            }
            i += 3;
            continue;
        }
        i += 1;
    }
    false
}

/// Decodes a part of a query: `+` becomes a space and `%XX` is decoded; a
/// malformed escape fails the whole string.
pub fn query_unescape(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        match input[i] {
            b'%' => {
                let a = hex_digit(input.get(i + 1))?;
                let b = hex_digit(input.get(i + 2))?;
                out.push(a * 16 + b);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Some(out)
}

/// Splits a raw query on `&`. A pair that contains `;` or has a malformed
/// escape is dropped, not the whole query. A missing `=` is an empty value; a
/// repeated key appends in order.
pub fn parse_query(query: &[u8]) -> std::collections::BTreeMap<Vec<u8>, Vec<Vec<u8>>> {
    let mut out = std::collections::BTreeMap::new();
    for pair in query.split(|&b| b == b'&') {
        if pair.is_empty() || pair.contains(&b';') {
            continue;
        }
        let (key, value) = match pair.iter().position(|&b| b == b'=') {
            Some(i) => (&pair[..i], &pair[i + 1..]),
            None => (pair, &b""[..]),
        };
        let (Some(key), Some(value)) = (query_unescape(key), query_unescape(value)) else {
            continue;
        };
        out.entry(key).or_insert_with(Vec::new).push(value);
    }
    out
}

fn unescape_path_segment(segment: &str) -> Option<Vec<u8>> {
    let input = segment.as_bytes();
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' {
            let a = hex_digit(input.get(i + 1))?;
            let b = hex_digit(input.get(i + 2))?;
            out.push(a * 16 + b);
            i += 3;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    Some(out)
}
pub fn split_path(escaped_path: &str) -> Result<(Proto, Vec<u8>, Vec<u8>)> {
    let path = if escaped_path.starts_with('/') {
        escaped_path.to_owned()
    } else {
        format!("/{escaped_path}")
    };
    let raw: Vec<_> = path[1..].split('/').collect();
    if raw.len() != 3 {
        return Err(super::not_found(format!("no location for {:?}", path)));
    }
    let parts: Vec<_> = raw
        .iter()
        .map(|s| {
            unescape_path_segment(s).ok_or_else(|| super::not_found(format!("bad path {:?}", path)))
        })
        .collect::<Result<_>>()?;
    if parts
        .iter()
        .any(|s| s.is_empty() || s == b"." || s == b".." || s.contains(&0))
    {
        return Err(super::not_found(format!("bad path {:?}", path)));
    }
    let proto = match parts[0].as_slice() {
        b"hls" => Proto::Hls,
        b"hlsfmp4" => Proto::HlsFmp4,
        b"dash" => Proto::Dash,
        _ => return Err(super::not_found(format!("no location for {:?}", path))),
    };
    Ok((proto, parts[1].clone(), parts[2].clone()))
}
#[cfg(test)]
mod query_tests {

    use std::collections::BTreeMap;

    fn values(rows: &[(&[u8], &[&[u8]])]) -> BTreeMap<Vec<u8>, Vec<Vec<u8>>> {
        rows.iter()
            .map(|(key, values)| {
                (
                    key.to_vec(),
                    values.iter().map(|v| v.to_vec()).collect::<Vec<_>>(),
                )
            })
            .collect()
    }
}

/// A request target after its path and filename grammar have been parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub proto: Proto,
    pub id: Vec<u8>,
    pub kind: Kind,
    pub desc: RequestDesc,
    pub tokens: Option<Tokens>,
    pub attachment_index: usize,
    pub subtitle_index: usize,
}
pub fn parse_route(escaped_path: &str) -> Result<Route> {
    let (proto, id, name) = split_path(escaped_path)?;
    if let Some(rest) = match_name(&name, b"sub", b"-head.ass") {
        return Ok(Route {
            proto,
            id,
            kind: Kind::SubtitleAssHead,
            desc: RequestDesc::default(),
            tokens: None,
            attachment_index: 0,
            subtitle_index: parse_subtitle_track_index(rest)?,
        });
    }
    if let Some(rest) = match_name(&name, b"sub", b".ass") {
        return Ok(Route {
            proto,
            id,
            kind: Kind::SubtitleAss,
            desc: RequestDesc::default(),
            tokens: None,
            attachment_index: 0,
            subtitle_index: parse_subtitle_track_index(rest)?,
        });
    }
    if let Some(rest) = name.strip_prefix(b"attachment-") {
        return Ok(Route {
            proto,
            id,
            kind: Kind::Attachment,
            desc: RequestDesc::default(),
            tokens: None,
            attachment_index: parse_decimal(rest)?,
            subtitle_index: 0,
        });
    }
    let (kind, rest, flags, desc) = select_descriptor(proto, &name)?;
    let tokens = tokenize(rest, flags, proto, kind)?;
    Ok(Route {
        proto,
        id,
        kind,
        desc,
        tokens: Some(tokens),
        attachment_index: 0,
        subtitle_index: 0,
    })
}

#[cfg(test)]
mod route_tests {
    use super::*;
    #[test]
    fn malformed_routes() {
        for uri in [
            "/hlsfmp4/file/seg-0-v1-a1.m4s",
            "/hlsfmp4/file/seg-1-v1-a1.foo",
            "/hlsfmp4/file/masterx-v1.m3u8",
            "/hlsfmp4/file/index-v1-a1-zzz.m3u8",
            "/dash/file/fragment-1-f0-v1-x3.m4s",
            "/dash/file/fragment-1-f33-v1-x3.m4s",
        ] {
            assert_eq!(
                super::super::status_code(&parse_route(uri).unwrap_err()),
                400,
                "{uri}"
            );
        }
        for uri in [
            "",
            "/",
            "/hls",
            "/hls/file",
            "/hls/file/",
            "/hls//master.m3u8",
            "/hls/./master.m3u8",
            "/hls/%2e%2e/master.m3u8",
            "/hls/a%00b/master.m3u8",
            "/hls/file/master.m3u8/extra",
            "/HLS/file/master.m3u8",
            "/hls/%zz/master.m3u8",
            "/hls/file/attachment--1",
            "/hls/file/attachment-1.ttf",
        ] {
            assert_eq!(
                super::super::status_code(&parse_route(uri).unwrap_err()),
                404,
                "{uri}"
            );
        }
    }
}
