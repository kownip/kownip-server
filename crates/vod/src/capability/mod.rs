//! Package capability is the one rule table behind Capabilities and CanServe:
//! which codec_name can be carried by a (protocol, packager) target.
//!
//! The table transcribes the confirmed Packager mapping in docs/api.md §4 and
//! audit §5.2. It is deliberately pure (no httpx, no media) so the HTTP handler
//! and the public verdict can both be checked against the same data. The
//! handler's own codec masks stay where they are for now (stage 5 must not
//! change handler behaviour); this table is the contract the handler is expected
//! to match, and capabilities_test.go measures the drift.

/// Protocol is a streaming protocol a target asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Protocol(pub &'static str);

pub const PROTOCOL_HLS: Protocol = Protocol("hls");
pub const PROTOCOL_DASH: Protocol = Protocol("dash");

/// Packager is the segment container a target asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Packager(pub &'static str);

pub const PACKAGER_MPEGTS: Packager = Packager("mpegts");
pub const PACKAGER_FMP4: Packager = Packager("fmp4");
pub const PACKAGER_WEBM: Packager = Packager("webm");

/// Target is the protocol/packager pair the table is keyed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Target {
    pub protocol: Protocol,
    pub packager: Packager,
}

/// SubtitleWebVTT is the one subtitle format every DASH target and the HLS
/// master can carry (audit §5.2). It is a codec_name in MediaInfo terms.
pub const SUBTITLE_WEBVTT: &str = "webvtt";

/// Order of the target list is the order Entries renders (protocol then
/// packager, each in the documented order). Entries additionally sorts by
/// codec name, so the matrix is stable regardless of map iteration.
const TARGETS: [Target; 4] = [
    Target {
        protocol: PROTOCOL_HLS,
        packager: PACKAGER_FMP4,
    },
    Target {
        protocol: PROTOCOL_HLS,
        packager: PACKAGER_MPEGTS,
    },
    Target {
        protocol: PROTOCOL_DASH,
        packager: PACKAGER_FMP4,
    },
    Target {
        protocol: PROTOCOL_DASH,
        packager: PACKAGER_WEBM,
    },
];

/// table is the confirmed Packager mapping. Codec names are MediaInfo
/// CodecName values (internal/codec.TrackName), lower case.
///
///    hls+fmp4   every codec in the HLS MP4 mask
///    hls+mpegts the TS mask minus HEVC: /hls/ is AUTO and silently emits fMP4
///               for an HEVC first track, so mpegts cannot promise HEVC; FLAC is
///               excluded for the same reason (task A1 made FLAC force fMP4;
///               MPEG-TS cannot carry it, backlog G1/G4), and so are VP9, AV1,
///               Opus and ALAC
///    dash+fmp4  the DASH MP4 mask, aligned with the MPD writer's codecInfoFor
///               (task A1 closed backlog G2/G3: MP3, DTS and FLAC audio are
///               served as audio/mp4; FLAC uses the shared fLaC+dfLa entry)
///    dash+webm  the DASH WebM mask
///
/// WebVTT and the embedded text subtitle formats are listed for every target:
/// HLS serves subtitles as side-file renditions (WebVTT per segment) and DASH
/// as a whole-file Representation, neither of which is tied to the A/V segment
/// packager. SRT/ASS/SSA are Matroska input formats and mov_text is the ISO
/// BMFF one (task B1c): the engine converts them to WebVTT, so a caller that
/// probed a container subtitle gets a truthful verdict. Image-based formats and
/// the recognised-but-unconverted MP4 text entries (webvtt-in-MP4, TTML, CEA)
/// are never in the table.
fn table(t: Target) -> Option<&'static [&'static str]> {
    const HLS_FMP4: &[&str] = &[
        "h264",
        "hevc",
        "vp9",
        "av1",
        "aac",
        "ac3",
        "eac3",
        "mp3",
        "dts",
        "flac",
        "alac",
        "opus",
        SUBTITLE_WEBVTT,
        "srt",
        "ass",
        "ssa",
        "mov_text",
    ];
    const HLS_MPEGTS: &[&str] = &[
        "h264",
        "aac",
        "ac3",
        "eac3",
        "mp3",
        "dts",
        SUBTITLE_WEBVTT,
        "srt",
        "ass",
        "ssa",
        "mov_text",
    ];
    const DASH_FMP4: &[&str] = &[
        "h264",
        "hevc",
        "aac",
        "ac3",
        "eac3",
        "mp3",
        "dts",
        "flac",
        SUBTITLE_WEBVTT,
        "srt",
        "ass",
        "ssa",
        "mov_text",
    ];
    const DASH_WEBM: &[&str] = &[
        "vp8",
        "vp9",
        "av1",
        "vorbis",
        "opus",
        SUBTITLE_WEBVTT,
        "srt",
        "ass",
        "ssa",
        "mov_text",
    ];
    match (t.protocol.0, t.packager.0) {
        ("hls", "fmp4") => Some(HLS_FMP4),
        ("hls", "mpegts") => Some(HLS_MPEGTS),
        ("dash", "fmp4") => Some(DASH_FMP4),
        ("dash", "webm") => Some(DASH_WEBM),
        _ => None,
    }
}

/// Lookup by the caller's strings (Go's `table[Target{Protocol(p), Packager(k)}]`).
fn lookup(protocol: &str, packager: &str) -> Option<&'static [&'static str]> {
    TARGETS
        .iter()
        .find(|t| t.protocol.0 == protocol && t.packager.0 == packager)
        .and_then(|t| table(*t))
}

/// Targets returns the four supported protocol/packager pairs in the
/// documented order. The Vec is a copy; callers may modify it.
pub fn targets() -> Vec<Target> {
    TARGETS.to_vec()
}

/// Valid reports whether (protocol, packager) names a supported combination.
/// hls+webm and dash+mpegts have no muxer and are not supported.
pub fn valid(protocol: &str, packager: &str) -> bool {
    lookup(protocol, packager).is_some()
}

/// Check reports whether the target is a supported combination and, if so,
/// whether every named codec is in its table. An unsupported combination
/// returns (false, false); the caller maps that to ErrUnsupportedFormat.
pub fn check(protocol: &str, packager: &str, codec_names: &[&str]) -> (bool, bool) {
    let Some(allowed) = lookup(protocol, packager) else {
        return (false, false);
    };
    for name in codec_names {
        if !contains(allowed, name) {
            return (true, false);
        }
    }
    (true, true)
}

/// Serves reports whether one codec name is carried by the target. An
/// unsupported combination serves nothing.
pub fn serves(protocol: &str, packager: &str, codec_name: &str) -> bool {
    match lookup(protocol, packager) {
        Some(allowed) => contains(allowed, codec_name),
        None => false,
    }
}

/// Entry is one row of the capability matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub target: Target,
    pub codec: &'static str,
}

/// Entries returns the matrix as (target, codec) rows sorted by protocol,
/// packager and codec name. It is the serialisable form behind
/// vod.Capabilities().
pub fn entries() -> Vec<Entry> {
    let mut out = Vec::new();
    for t in TARGETS {
        let mut codecs: Vec<&'static str> = table(t).unwrap().to_vec();
        codecs.sort();
        for c in codecs {
            out.push(Entry {
                target: t,
                codec: c,
            });
        }
    }
    // Stable sort (hazard H3): Go's sort.Slice is not stable, but the keys are
    // unique here so the result is the same.
    out.sort_by(|a, b| {
        a.target
            .protocol
            .cmp(&b.target.protocol)
            .then(a.target.packager.cmp(&b.target.packager))
            .then(a.codec.cmp(b.codec))
    });
    out
}

/// ImageBasedSubtitle reports whether a subtitle codec/format name is image
/// based and therefore unservable by a remux. Text formats outside this set are
/// refused as merely unsupported (ReasonCodecUnsupportedForTarget); these are
/// refused as image based.
pub fn image_based_subtitle(name: &str) -> bool {
    matches!(
        name,
        "pgs"
            | "hdmv_pgs_subtitle"
            | "dvdsub"
            | "dvd_subtitle"
            | "vobsub"
            | "dvb"
            | "dvb_subtitle"
            | "dvbsub"
            | "xsub"
            | "dvb_teletext"
    )
}

fn contains(list: &[&str], s: &str) -> bool {
    list.contains(&s)
}
