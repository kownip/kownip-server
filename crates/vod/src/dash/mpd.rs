use crate::{codec, media, segment};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestFormat {
    SegmentList,
    SegmentTimeline,
    SegmentTemplate,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleFormat {
    WebVtt,
    SmpteTt,
}
#[derive(Clone, Debug)]
pub struct Config {
    pub profiles: String,
    pub init_prefix: String,
    pub fragment_prefix: String,
    pub subtitle_prefix: String,
    pub format: ManifestFormat,
    pub subtitle_format: SubtitleFormat,
    pub duplicate_bitrate_threshold: u32,
    pub use_base_url_tag: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            profiles: "urn:mpeg:dash:profile:isoff-main:2011".into(),
            init_prefix: "init".into(),
            fragment_prefix: "fragment".into(),
            subtitle_prefix: "sub".into(),
            format: ManifestFormat::SegmentTimeline,
            subtitle_format: SubtitleFormat::WebVtt,
            duplicate_bitrate_threshold: 4096,
            use_base_url_tag: false,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub info: media::MediaInfo,
    pub index: u32,
    pub sequence_index: u32,
    pub file_uri: String,
    pub rfc5646_lang: String,
    pub subtitle_token: String,
    pub frames: Vec<media::Frame>,
    pub total_frames_duration: u64,
}
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub media_type: media::MediaSetType,
    pub timing: media::ClipTiming,
    pub use_discontinuity: bool,
    pub initial_clip_index: u32,
    pub initial_segment_index: u32,
    pub initial_segment_clip_relative_index: u32,
    pub has_multi_sequences: bool,
    pub uri: String,
    pub clips: Vec<Vec<Track>>,
    pub now: Option<std::time::SystemTime>,
    pub audio_filtering_needed: bool,
    pub default_audio_track: i32,
    pub default_subtitle_track: i32,
}
pub const INVALID_CLIP_INDEX: u32 = segment::INVALID_CLIP_INDEX;
pub const INVALID_SEQUENCE_INDEX: u32 = u32::MAX;
#[derive(Clone, Debug)]
struct AdaptationSet {
    media_type: media::MediaType,
    tracks: Vec<usize>,
    id: u32,
}
fn compare_tracks(threshold: u32, a: &media::MediaInfo, b: &media::MediaInfo) -> bool {
    if a.bitrate == 0 || b.bitrate == 0 || a.bitrate.abs_diff(b.bitrate) >= threshold {
        return false;
    }
    if a.codec_name != b.codec_name {
        return false;
    }
    if a.media_type == media::MediaType::Video {
        let dims = |t: &media::MediaInfo| t.video.as_ref().map_or((0, 0), |v| (v.width, v.height));
        return dims(a) == dims(b);
    }
    a.tags.label.0.is_empty() || b.tags.label.0.is_empty() || a.tags.label == b.tags.label
}
fn remove_redundant_tracks(threshold: u32, clips: &[Vec<Track>]) -> Vec<Vec<Track>> {
    let mut out = clips.to_vec();
    if out.is_empty() {
        return out;
    }
    let n = out[0].len();
    for i in 1..n {
        for j in 0..i {
            let a = &out[0][i].info;
            let b = &out[0][j].info;
            if a.media_type != b.media_type
                || a.media_type.0 >= media::MediaType::Count.0
                || !compare_tracks(threshold, a, b)
            {
                continue;
            }
            let remove = if !a.tags.label.0.is_empty() && b.tags.label.0.is_empty() {
                j
            } else {
                i
            };
            for clip in &mut out {
                if let Some(t) = clip.get_mut(remove) {
                    t.info.media_type = media::MediaType::None;
                }
            }
            if remove == i {
                break;
            }
        }
    }
    out
}
fn group_adaptation_sets(tracks: &[Track]) -> Vec<AdaptationSet> {
    let labels: Vec<_> = tracks
        .iter()
        .filter(|t| t.info.media_type == media::MediaType::Audio && !t.info.tags.label.0.is_empty())
        .map(|t| &t.info.tags.label)
        .collect();
    let multi = labels
        .first()
        .is_some_and(|first| labels.iter().any(|label| label != first));
    let mut sets: Vec<AdaptationSet> = vec![];
    for (i, t) in tracks.iter().enumerate() {
        let mt = t.info.media_type;
        if mt.0 >= media::MediaType::Count.0
            || (mt == media::MediaType::Subtitle && t.info.tags.label.0.is_empty())
        {
            continue;
        }
        if let Some(group) = sets.iter_mut().find(|s| {
            if s.media_type != mt {
                return false;
            }
            let other = &tracks[s.tracks[0]].info;
            match mt {
                media::MediaType::Video => other.codec_id == t.info.codec_id,
                media::MediaType::Audio => {
                    other.codec_id == t.info.codec_id
                        && (!multi || other.tags.label == t.info.tags.label)
                }
                media::MediaType::Subtitle => other.tags.label == t.info.tags.label,
                _ => false,
            }
        }) {
            if mt != media::MediaType::Subtitle {
                group.tracks.push(i);
            }
        } else {
            sets.push(AdaptationSet {
                media_type: mt,
                tracks: vec![i],
                id: 0,
            });
        }
    }
    sets.sort_by_key(|s| s.media_type.0);
    sets
}
pub fn track_spec(multi: bool, seq: u32, index: u32, mt: media::MediaType) -> String {
    let mut s = String::new();
    if multi && seq != INVALID_SEQUENCE_INDEX {
        s.push_str(&format!("f{}-", seq.wrapping_add(1)));
    }
    if mt == media::MediaType::Video {
        s.push_str(&format!("v{}-x3", index.wrapping_add(1)));
    } else if mt == media::MediaType::Audio {
        s.push_str(&format!("a{}-x3", index.wrapping_add(1)));
    }
    s
}
pub fn clip_spec(discontinuity: bool, initial: u32, clip: i32) -> String {
    if discontinuity && initial != INVALID_CLIP_INDEX {
        format!("c{}-", initial.wrapping_add(clip as u32).wrapping_add(1))
    } else {
        String::new()
    }
}
pub fn frame_rate(duration: u32) -> String {
    if duration == 0 {
        return "0".into();
    }
    let (mut a, mut b) = (duration, media::DASH_TIMESCALE);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let n = media::DASH_TIMESCALE / a;
    let d = duration / a;
    if d == 1 {
        n.to_string()
    } else {
        format!("{n}/{d}")
    }
}
pub fn eac3_channel_config(layout: u64) -> u32 {
    use codec::*;
    let map = [
        CH_FRONT_LEFT,
        CH_FRONT_CENTER,
        CH_FRONT_RIGHT,
        CH_SIDE_LEFT,
        CH_SIDE_RIGHT,
        CH_FRONT_LEFT_OF_CENTER | CH_FRONT_RIGHT_OF_CENTER,
        CH_BACK_LEFT | CH_BACK_RIGHT,
        CH_BACK_CENTER,
        CH_TOP_CENTER,
        CH_SURROUND_DIRECT_LEFT | CH_SURROUND_DIRECT_RIGHT,
        CH_WIDE_LEFT | CH_WIDE_RIGHT,
        CH_TOP_FRONT_LEFT | CH_TOP_FRONT_RIGHT,
        CH_TOP_FRONT_CENTER,
        CH_TOP_BACK_LEFT | CH_TOP_BACK_RIGHT,
        CH_LOW_FREQUENCY_2,
        CH_LOW_FREQUENCY,
    ];
    map.iter().enumerate().fold(0, |v, (i, &m)| {
        if layout & m == m {
            v | (1 << (15 - i))
        } else {
            v
        }
    })
}
/// A client's expansion of a SegmentTemplate URL, for the tests.
#[cfg(test)]
pub fn expand_segment_template(tmpl: &str, number: u32, rep_id: &str) -> String {
    tmpl.replace("$Number$", &number.to_string())
        .replace("$RepresentationID$", rep_id)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn info(
        mt: media::MediaType,
        rate: u32,
        name: &str,
        label: &str,
        w: u16,
        h: u16,
    ) -> media::MediaInfo {
        let mut m = media::MediaInfo {
            media_type: mt,
            bitrate: rate,
            codec_name: name.into(),
            ..Default::default()
        };
        m.tags.label = media::ByteString(label.as_bytes().to_vec());
        if mt == media::MediaType::Video {
            m.video = Some(Box::new(media::VideoInfo {
                width: w,
                height: h,
                ..Default::default()
            }));
        }
        m
    }
    #[test]
    fn duplicate_track_rules() {
        let v = info(
            media::MediaType::Video,
            1000000,
            "avc1.64001f",
            "",
            640,
            360,
        );
        assert!(compare_tracks(
            4096,
            &v,
            &info(
                media::MediaType::Video,
                1004095,
                "avc1.64001f",
                "",
                640,
                360
            )
        ));
        for b in [
            info(
                media::MediaType::Video,
                1004096,
                "avc1.64001f",
                "",
                640,
                360,
            ),
            info(
                media::MediaType::Video,
                1000000,
                "hvc1.1.6.L93.B0",
                "",
                640,
                360,
            ),
            info(
                media::MediaType::Video,
                1000000,
                "avc1.64001f",
                "",
                1280,
                720,
            ),
        ] {
            assert!(!compare_tracks(4096, &v, &b));
        }
        let zero = info(media::MediaType::Video, 0, "avc1.64001f", "", 640, 360);
        assert!(!compare_tracks(4096, &zero, &zero));
        let en = info(
            media::MediaType::Audio,
            128000,
            "mp4a.40.2",
            "English",
            0,
            0,
        );
        let de = info(
            media::MediaType::Audio,
            128000,
            "mp4a.40.2",
            "Deutsch",
            0,
            0,
        );
        let plain = info(media::MediaType::Audio, 128100, "mp4a.40.2", "", 0, 0);
        assert!(!compare_tracks(4096, &en, &de));
        assert!(compare_tracks(4096, &en, &en));
        assert!(compare_tracks(4096, &en, &plain));
        assert!(!compare_tracks(4096, &v, &en));
        let labeled = Track {
            info: en,
            ..Default::default()
        };
        let unlabeled = Track {
            info: plain,
            ..Default::default()
        };
        for (a, b, removed) in [
            (labeled.clone(), unlabeled.clone(), 1),
            (unlabeled, labeled, 0),
        ] {
            let out = remove_redundant_tracks(4096, &[vec![a, b]]);
            assert_eq!(out[0][removed].info.media_type, media::MediaType::None);
            assert_ne!(out[0][1 - removed].info.media_type, media::MediaType::None);
        }
    }
}
fn move_default_first(sets: &mut Vec<AdaptationSet>, mt: media::MediaType, track: i32) {
    if track < 0 {
        return;
    }
    let first = sets.iter().position(|s| s.media_type == mt);
    let found = sets
        .iter()
        .position(|s| s.media_type == mt && s.tracks.contains(&(track as usize)));
    if let (Some(first), Some(found)) = (first, found) {
        if first != found {
            let moved = sets.remove(found);
            sets.insert(first, moved);
        }
    }
}
fn track_duration_millis(track: &Track) -> u64 {
    let declared = track.info.duration_millis as u64;
    if track.info.timescale > 0 {
        let extent = media::rescale_time(track.total_frames_duration, track.info.timescale, 1000);
        if extent > 0 && extent < declared {
            return extent;
        }
    }
    declared
}
fn type_total_duration(conf: &segment::Conf, tracks: &[Track], mt: media::MediaType) -> u64 {
    let mut result = 0;
    for t in tracks.iter().filter(|t| t.info.media_type == mt) {
        let d = track_duration_millis(t);
        if conf.manifest_duration_policy == segment::DurationPolicy::Min {
            if d > 0 && (result == 0 || d < result) {
                result = d;
            }
        } else if d > result {
            result = d;
        }
    }
    result
}
fn durations_for_type(
    conf: &segment::Conf,
    input: &Input,
    clips: &[Vec<Track>],
    mt: media::MediaType,
) -> Result<segment::SegmentDurations, crate::error::Error> {
    let present = !input.timing.durations.is_empty();
    if conf.durations_mode == segment::DurationsMode::Accurate {
        let seq = clips[0]
            .iter()
            .filter(|t| t.info.media_type.0 < media::MediaType::Count.0)
            .map(|t| segment::AccurateTrack {
                media_type: t.info.media_type,
                timescale: t.info.timescale,
                duration_millis: t.info.duration_millis,
                duration: t.total_frames_duration,
                frames: t.frames.clone(),
            })
            .collect();
        match segment::accurate_segment_durations(
            conf,
            &[seq],
            mt,
            present,
            input.audio_filtering_needed,
        ) {
            Ok(d) => return Ok(d),
            Err(e) if e.is(&segment::ERR_FALLBACK_ESTIMATE) => {}
            Err(e) => return Err(e),
        }
    }
    let single = if present {
        0
    } else {
        type_total_duration(conf, &clips[0], mt)
    };
    segment::estimate_for_set(
        conf,
        input.timing.clone(),
        input.use_discontinuity,
        input.initial_segment_index,
        Default::default(),
        single,
    )
}
#[derive(Clone, Copy, Default)]
struct CodecInfo {
    mime: &'static str,
    init_ext: &'static str,
    frag_ext: &'static str,
}
fn codec_info(id: media::CodecId) -> CodecInfo {
    use media::CodecId as C;
    match id {
        C::AVC | C::HEVC => CodecInfo {
            mime: "video/mp4",
            init_ext: "mp4",
            frag_ext: "m4s",
        },
        C::VP8 | C::VP9 | C::AV1 => CodecInfo {
            mime: "video/webm",
            init_ext: "webm",
            frag_ext: "webm",
        },
        C::AAC | C::AC3 | C::EAC3 | C::MP3 | C::DTS | C::FLAC => CodecInfo {
            mime: "audio/mp4",
            init_ext: "mp4",
            frag_ext: "m4s",
        },
        C::Vorbis | C::Opus => CodecInfo {
            mime: "audio/webm",
            init_ext: "webm",
            frag_ext: "webm",
        },
        C::WebVTT => CodecInfo {
            mime: "application/mp4",
            init_ext: "mp4",
            frag_ext: "ttml",
        },
        _ => CodecInfo::default(),
    }
}
fn clip_segment_count(d: &segment::SegmentDurations, cursor: &mut usize) -> u32 {
    let mut result = 0u32;
    let mut first = true;
    while *cursor < d.items.len() {
        let item = &d.items[*cursor];
        if item.discontinuity && !first {
            break;
        }
        first = false;
        result = result.wrapping_add(item.repeat_count);
        *cursor += 1;
    }
    result
}
fn segment_template(
    out: &mut Output,
    cfg: &Config,
    conf: &segment::Conf,
    base: &str,
    discontinuity: bool,
    mut start: u32,
    relative: u32,
    spec: &str,
    codec: CodecInfo,
) {
    use std::fmt::Write;
    let mut shift = String::new();
    if discontinuity {
        if start > relative {
            shift = format!("i{}-", start - relative);
            start = relative;
        }
    } else {
        start = 0;
    }
    write!(out,"        <SegmentTemplate\n            timescale=\"1000\"\n            media=\"{}{}-$Number$-{}$RepresentationID$.{}\"\n            initialization=\"{}{}-{}$RepresentationID$.{}\"\n            duration=\"{}\"\n            startNumber=\"{}\">\n        </SegmentTemplate>\n",base,cfg.fragment_prefix,shift,codec.frag_ext,base,cfg.init_prefix,spec,codec.init_ext,conf.segment_duration,start.wrapping_add(1)).unwrap();
}
fn segment_timeline(
    out: &mut Output,
    cfg: &Config,
    base: &str,
    start: u32,
    clip_start: u64,
    spec: &str,
    codec: CodecInfo,
    d: &segment::SegmentDurations,
    cursor: &mut usize,
) {
    use std::fmt::Write;
    let time = d.start_time.saturating_sub(clip_start);
    write!(out,"        <SegmentTemplate\n            timescale=\"1000\"\n            media=\"{}{}-$Number$-$RepresentationID$.{}\"\n            initialization=\"{}{}-{}$RepresentationID$.{}\"\n            startNumber=\"{}\">\n            <SegmentTimeline>\n",base,cfg.fragment_prefix,codec.frag_ext,base,cfg.init_prefix,spec,codec.init_ext,start.wrapping_add(1)).unwrap();
    let mut first = true;
    while *cursor < d.items.len() {
        let item = &d.items[*cursor];
        if item.discontinuity && !first {
            break;
        }
        let duration = media::rescale_time(item.duration, d.timescale, 1000) as u32;
        if item.repeat_count > 0 {
            out.push_str("                <S");
            if first && time != 0 {
                write!(out, " t=\"{time}\"").unwrap();
            }
            write!(out, " d=\"{duration}\"").unwrap();
            if item.repeat_count > 1 {
                write!(out, " r=\"{}\"", item.repeat_count - 1).unwrap();
            }
            out.push_str("/>\n");
        }
        first = false;
        *cursor += 1;
    }
    out.push_str("            </SegmentTimeline>\n        </SegmentTemplate>\n");
}
fn segment_list_base(base: &str, set_uri: &str, track: &Track, seq: u32) -> (String, u32) {
    if base.is_empty() {
        return (String::new(), seq);
    }
    if !track.file_uri.is_empty() {
        (format!("{base}{}/", track.file_uri), INVALID_SEQUENCE_INDEX)
    } else {
        (format!("{base}{set_uri}/"), seq)
    }
}
fn segment_list(
    out: &mut Output,
    cfg: &Config,
    conf: &segment::Conf,
    input: &Input,
    start: u32,
    spec: &str,
    track: &Track,
    seq: u32,
    base: &str,
    count: u32,
    clip: usize,
) {
    use std::fmt::Write;
    let rep = track_spec(
        input.has_multi_sequences,
        seq,
        track.index,
        track.info.media_type,
    );
    let ci = codec_info(track.info.codec_id);
    let header = if clip == 0 {
        input.initial_segment_clip_relative_index.wrapping_add(1)
    } else {
        1
    };
    write!(out,"        <SegmentList timescale=\"1000\" duration=\"{}\" startNumber=\"{}\">\n          <Initialization sourceURL=\"{}{}-{}{}.{}\"/>\n",conf.segment_duration,header,base,cfg.init_prefix,spec,rep,ci.init_ext).unwrap();
    for i in 0..count {
        writeln!(
            out,
            "          <SegmentURL media=\"{}{}-{}-{}.{}\"/>",
            base,
            cfg.fragment_prefix,
            start.wrapping_add(i).wrapping_add(1),
            rep,
            ci.frag_ext
        )
        .unwrap();
    }
    out.push_str("        </SegmentList>\n");
}

#[derive(Default)]
struct Output(Vec<u8>);
impl Output {
    fn push_str(&mut self, s: &str) {
        self.0.extend_from_slice(s.as_bytes());
    }
    fn push_bytes(&mut self, s: &[u8]) {
        self.0.extend_from_slice(s);
    }
}
impl std::fmt::Write for Output {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.push_str(s);
        Ok(())
    }
}
#[derive(Default)]
struct Accum {
    width: u32,
    height: u32,
    frame_duration: u32,
    sub_id: u32,
}
struct PeriodContext<'a> {
    cfg: &'a Config,
    conf: &'a segment::Conf,
    base: &'a str,
    input: &'a Input,
    clips: &'a [Vec<Track>],
    sets: &'a [AdaptationSet],
    durations: &'a [Option<segment::SegmentDurations>; 3],
    cursors: Vec<usize>,
    acc: Accum,
}
fn lang(out: &mut Output, bytes: &[u8]) {
    out.push_bytes(if bytes.is_empty() { b"und" } else { bytes });
}
fn period(
    out: &mut Output,
    c: &mut PeriodContext<'_>,
    clip: usize,
    clip_start: u64,
    segment_base: u64,
) -> Result<(), crate::error::Error> {
    use std::fmt::Write;
    let input = c.input;
    if input.use_discontinuity {
        let mut dur = input.timing.durations.get(clip).copied().unwrap_or(0) as u64;
        let id = input.initial_clip_index.wrapping_add(clip as u32);
        if input.media_type == media::MediaSetType::Live {
            let start = clip_start.wrapping_sub(segment_base);
            if clip + 1 < input.timing.durations.len()
                && clip < input.timing.times.len()
                && input.timing.times[clip].wrapping_add(input.timing.durations[clip] as u64)
                    != input.timing.times[clip + 1]
            {
                dur = dur.wrapping_add(input.timing.times[clip].wrapping_sub(clip_start));
                writeln!(
                    out,
                    "  <Period id=\"{id}\" start=\"PT{}.{:03}S\" duration=\"PT{}.{:03}S\">",
                    start / 1000,
                    start % 1000,
                    dur / 1000,
                    dur % 1000
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "  <Period id=\"{id}\" start=\"PT{}.{:03}S\">",
                    start / 1000,
                    start % 1000
                )
                .unwrap();
            }
        } else {
            writeln!(
                out,
                "  <Period id=\"{id}\" duration=\"PT{}.{:03}S\">",
                dur / 1000,
                dur % 1000
            )
            .unwrap();
        }
    } else if input.media_type == media::MediaSetType::Live {
        out.push_str("  <Period id=\"0\" start=\"PT0S\">\n");
    } else {
        out.push_str("  <Period>\n");
    }
    let spec = clip_spec(
        input.use_discontinuity,
        input.initial_clip_index,
        clip as i32,
    );
    let tracks = c.clips.get(clip).unwrap_or(&c.clips[0]);
    for (si, set) in c.sets.iter().enumerate() {
        let mt = set.media_type;
        let first = &tracks[set.tracks[0]];
        if mt == media::MediaType::Video {
            for &i in &set.tracks {
                let t = &tracks[i];
                if let Some(v) = &t.info.video {
                    c.acc.width = c.acc.width.max(v.width as u32);
                    c.acc.height = c.acc.height.max(v.height as u32);
                }
                if c.acc.frame_duration == 0 || c.acc.frame_duration > t.info.min_frame_duration {
                    c.acc.frame_duration = t.info.min_frame_duration;
                }
            }
            write!(out,"    <AdaptationSet\n        id=\"{}\"\n        segmentAlignment=\"true\"\n        maxWidth=\"{}\"\n        maxHeight=\"{}\"\n        maxFrameRate=\"{}\">\n",set.id,c.acc.width,c.acc.height,frame_rate(c.acc.frame_duration)).unwrap();
        } else if mt == media::MediaType::Audio {
            let tags = &first.info.tags;
            if !tags.lang_str.0.is_empty() || !tags.label.0.is_empty() {
                write!(
                    out,
                    "    <AdaptationSet\n        id=\"{}\"\n        lang=\"",
                    set.id
                )
                .unwrap();
                lang(out, &tags.lang_str.0);
                out.push_str("\"\n        label=\"");
                out.push_bytes(&tags.label.0);
                out.push_str("\"\n        segmentAlignment=\"true\">\n");
            } else {
                write!(
                    out,
                    "    <AdaptationSet\n        id=\"{}\"\n        segmentAlignment=\"true\">\n",
                    set.id
                )
                .unwrap();
            }
            if first.info.codec_id == media::CodecId::EAC3 {
                let layout = first.info.audio.as_ref().map_or(0, |a| a.channel_layout);
                write!(out,"      <AudioChannelConfiguration\n          schemeIdUri=\"tag:dolby.com,2014:dash:audio_channel_configuration:2011\"\n          value=\"{:x}\"/>\n",eac3_channel_config(layout)).unwrap();
            } else {
                out.push_str("      <AudioChannelConfiguration\n          schemeIdUri=\"urn:mpeg:dash:23003:3:audio_channel_configuration:2011\"\n          value=\"1\"/>\n");
            }
        } else if mt == media::MediaType::Subtitle {
            if c.cfg.subtitle_format == SubtitleFormat::SmpteTt {
                out.push_str("    <AdaptationSet\n        contentType=\"text\"\n        lang=\"");
                lang(out, &first.info.tags.lang_str.0);
                out.push_str("\"\n        label=\"");
                out.push_bytes(&first.info.tags.label.0);
                out.push_str("\">\n");
            } else {
                let rep = if first.subtitle_token.is_empty() {
                    track_spec(
                        input.has_multi_sequences,
                        first.sequence_index,
                        first.index,
                        mt,
                    )
                    .trim_end_matches('-')
                    .to_owned()
                } else {
                    first.subtitle_token.clone()
                };
                let base = if c.cfg.format == ManifestFormat::SegmentList {
                    segment_list_base(c.base, &input.uri, first, first.sequence_index).0
                } else {
                    c.base.to_string()
                };
                out.push_str("    <AdaptationSet\n        contentType=\"text\"\n        lang=\"");
                lang(out, &first.info.tags.lang_str.0);
                out.push_str("\"\n        label=\"");
                out.push_bytes(&first.info.tags.label.0);
                out.push_str("\"\n        mimeType=\"text/vtt\">\n");
                if !first.subtitle_token.is_empty() {
                    out.push_str("      <Role schemeIdUri=\"urn:mpeg:dash:role:2011\" value=\"subtitle\"/>\n");
                }
                write!(out,"      <Representation\n          id=\"textstream_{}_{}\"\n          bandwidth=\"0\">\n        <BaseURL>{}{}-{}{}.vtt</BaseURL>\n      </Representation>\n    </AdaptationSet>\n",first.rfc5646_lang,c.acc.sub_id,base,c.cfg.subtitle_prefix,spec,rep).unwrap();
                c.acc.sub_id = c.acc.sub_id.wrapping_add(1);
                continue;
            }
        }
        let reference = if mt == media::MediaType::Video {
            &tracks[*set.tracks.last().unwrap()]
        } else {
            first
        };
        let ci = codec_info(reference.info.codec_id);
        let d = c.durations[mt.0 as usize].as_ref().ok_or_else(|| {
            crate::error::Error::new(format!(
                "dash: no segment durations for media type {}",
                mt.0
            ))
        })?;
        if d.items.is_empty() {
            return Err(crate::error::Error::new(format!(
                "dash: no segment durations for media type {}",
                mt.0
            )));
        }
        let start = d.items[c.cursors[si]].segment_index;
        let relative = if clip == 0 {
            input.initial_segment_clip_relative_index
        } else {
            0
        };
        let mut count = 0;
        match c.cfg.format {
            ManifestFormat::SegmentTemplate => {
                clip_segment_count(d, &mut c.cursors[si]);
                segment_template(
                    out,
                    c.cfg,
                    c.conf,
                    c.base,
                    input.use_discontinuity,
                    start,
                    relative,
                    &spec,
                    ci,
                );
            }
            ManifestFormat::SegmentTimeline => segment_timeline(
                out,
                c.cfg,
                c.base,
                start,
                clip_start,
                &spec,
                ci,
                d,
                &mut c.cursors[si],
            ),
            ManifestFormat::SegmentList => {
                count = if input.use_discontinuity {
                    clip_segment_count(d, &mut c.cursors[si])
                } else {
                    d.segment_count
                };
            }
        }
        for &i in &set.tracks {
            let t = &tracks[i];
            let mut rep = track_spec(
                input.has_multi_sequences,
                t.sequence_index,
                t.index,
                t.info.media_type,
            );
            let ci = codec_info(t.info.codec_id);
            let name = if t.info.codec_id == media::CodecId::FLAC {
                "flac"
            } else {
                &t.info.codec_name
            };
            if mt == media::MediaType::Video {
                let (w, h) = t
                    .info
                    .video
                    .as_ref()
                    .map_or((0, 0), |v| (v.width, v.height));
                write!(out,"      <Representation\n          id=\"{rep}\"\n          mimeType=\"{}\"\n          codecs=\"{}\"\n          width=\"{w}\"\n          height=\"{h}\"\n          frameRate=\"{}\"\n          sar=\"1:1\"\n          startWithSAP=\"1\"\n          bandwidth=\"{}\">\n",ci.mime,name,frame_rate(t.info.min_frame_duration),t.info.bitrate.min(media::MAX_BITRATE)).unwrap();
            } else if mt == media::MediaType::Audio {
                let rate = t.info.audio.as_ref().map_or(0, |a| a.sample_rate);
                write!(out,"      <Representation\n          id=\"{rep}\"\n          mimeType=\"{}\"\n          codecs=\"{}\"\n          audioSamplingRate=\"{rate}\"\n          startWithSAP=\"1\"\n          bandwidth=\"{}\">\n",ci.mime,name,t.info.bitrate.min(media::MAX_BITRATE)).unwrap();
            } else {
                rep = rep.trim_end_matches('-').into();
                write!(out,"      <Representation\n          id=\"{rep}\"\n          mimeType=\"application/mp4\"\n          codecs=\"stpp\"\n          startWithSAP=\"1\"\n          bandwidth=\"0\">\n").unwrap();
            }
            if c.cfg.format == ManifestFormat::SegmentList {
                let (base, seq) = segment_list_base(c.base, &input.uri, t, t.sequence_index);
                segment_list(
                    out, c.cfg, c.conf, input, start, &spec, t, seq, &base, count, clip,
                );
            }
            out.push_str("      </Representation>\n");
        }
        out.push_str("    </AdaptationSet>\n");
    }
    out.push_str("  </Period>\n");
    Ok(())
}
fn segment_time(d: &segment::SegmentDurations, mut skip: u32) -> u64 {
    let mut i = d.items.len() - 1;
    loop {
        let item = &d.items[i];
        if item.repeat_count >= skip {
            return item
                .time
                .wrapping_add((item.repeat_count - skip) as u64 * item.duration);
        }
        if item.discontinuity || i == 0 {
            break;
        }
        skip -= item.repeat_count;
        i -= 1;
    }
    d.items[i].time
}
fn utc_timestamp(seconds: i64) -> String {
    let days = seconds.div_euclid(86400);
    let rem = seconds.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}
fn live_header(
    out: &mut Output,
    cfg: &Config,
    conf: &segment::Conf,
    d: Option<&segment::SegmentDurations>,
    input: &Input,
) {
    use std::fmt::Write;
    let now =
        crate::gotime::Time::from(input.now.unwrap_or_else(std::time::SystemTime::now)).unix();
    let base = if input.timing.segment_base_time == media::SEGMENT_BASE_TIME_RELATIVE {
        0
    } else {
        input.timing.segment_base_time
    };
    let (window, end) = d.map_or((0, 0), |d| (d.duration, d.end_time));
    let reference = d
        .filter(|d| !d.items.is_empty())
        .map_or(0, |d| segment_time(d, 3));
    let now_ms = now.wrapping_mul(1000) as u64;
    let delay = if d.is_some_and(|d| !d.items.is_empty()) && now_ms > reference {
        now_ms - reference
    } else {
        0
    };
    let update = conf.segment_duration / 2;
    let min = conf.max_segment_duration as u64;
    write!(out,"<?xml version=\"1.0\"?>\n<MPD\n    xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n    xmlns=\"urn:mpeg:dash:schema:mpd:2011\"\n    xsi:schemaLocation=\"urn:mpeg:dash:schema:mpd:2011 http://standards.iso.org/ittf/PubliclyAvailableStandards/MPEG-DASH_schema_files/DASH-MPD.xsd\"\n    type=\"dynamic\"\n    minimumUpdatePeriod=\"PT{}.{:03}S\"\n    availabilityStartTime=\"{}\"\n    publishTime=\"{}\"\n    timeShiftBufferDepth=\"PT{}.{:03}S\"\n    minBufferTime=\"PT{}.{:03}S\"\n    suggestedPresentationDelay=\"PT{}.{:03}S\"\n    profiles=\"{}\">\n  <UTCTiming\n    schemeIdUri=\"urn:mpeg:dash:utc:direct:2014\"\n    value=\"{}\"/>\n",update/1000,update%1000,utc_timestamp((base/1000) as i64),utc_timestamp((end/1000) as i64),window/1000,window%1000,min/1000,min%1000,delay/1000,delay%1000,cfg.profiles,utc_timestamp(now)).unwrap();
}
/// Render an MPD; bytes preserve Go strings containing non-UTF-8 track tags.
pub fn build_mpd(
    cfg: &Config,
    conf: &segment::Conf,
    base: &str,
    input: &Input,
) -> Result<Vec<u8>, crate::error::Error> {
    use std::fmt::Write;
    if input.clips.is_empty() {
        return Err(crate::error::Error::new("dash: no clips"));
    }
    if input.clips.iter().any(|c| c.len() != input.clips[0].len()) {
        return Err(crate::error::Error::new("dash: ragged clips"));
    }
    let clips = remove_redundant_tracks(cfg.duplicate_bitrate_threshold, &input.clips);
    let mut sets = group_adaptation_sets(&clips[0]);
    for (i, s) in sets.iter_mut().enumerate() {
        s.id = (i + 1) as u32;
    }
    move_default_first(
        &mut sets,
        media::MediaType::Audio,
        input.default_audio_track,
    );
    move_default_first(
        &mut sets,
        media::MediaType::Subtitle,
        input.default_subtitle_track,
    );
    let mut counts = [0u32; 3];
    for t in &clips[0] {
        if t.info.media_type.0 < 3 {
            counts[t.info.media_type.0 as usize] += 1;
        }
    }
    let mut durations: [Option<segment::SegmentDurations>; 3] = [None, None, None];
    for i in 0..3 {
        if counts[i] > 0 && (i != 2 || cfg.subtitle_format == SubtitleFormat::SmpteTt) {
            durations[i] = Some(durations_for_type(
                conf,
                input,
                &clips,
                media::MediaType(i as u32),
            )?);
        }
    }
    let mut out = Output::default();
    if input.media_type == media::MediaSetType::Live {
        let mt = if counts[0] > 0 { 0 } else { 1 };
        live_header(&mut out, cfg, conf, durations[mt].as_ref(), input);
    } else {
        let total = input.timing.total_duration;
        write!(out,"<?xml version=\"1.0\"?>\n<MPD\n    xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n    xmlns=\"urn:mpeg:dash:schema:mpd:2011\"\n    xsi:schemaLocation=\"urn:mpeg:dash:schema:mpd:2011 http://standards.iso.org/ittf/PubliclyAvailableStandards/MPEG-DASH_schema_files/DASH-MPD.xsd\"\n    type=\"static\"\n    mediaPresentationDuration=\"PT{}.{:03}S\"\n    minBufferTime=\"PT{}S\"\n    profiles=\"{}\">\n",total/1000,total%1000,conf.max_segment_duration/1000,cfg.profiles).unwrap();
    }
    let template_base = if cfg.use_base_url_tag && !base.is_empty() {
        writeln!(out, "  <BaseURL>{base}</BaseURL>").unwrap();
        ""
    } else {
        base
    };
    let count = if input.use_discontinuity {
        input.timing.durations.len()
    } else {
        1
    };
    let base_time = if input.timing.segment_base_time == media::SEGMENT_BASE_TIME_RELATIVE {
        0
    } else {
        input.timing.segment_base_time
    };
    let mut start = if input.use_discontinuity {
        if input.timing.original_first_time != 0 {
            input.timing.original_first_time
        } else {
            input.timing.first_time
        }
    } else {
        base_time
    };
    let mut context = PeriodContext {
        cfg,
        conf,
        base: template_base,
        input,
        clips: &clips,
        sets: &sets,
        durations: &durations,
        cursors: vec![0; sets.len()],
        acc: Accum::default(),
    };
    for clip in 0..count {
        period(&mut out, &mut context, clip, start, base_time)?;
        if clip + 1 < input.timing.durations.len() {
            start = input.timing.times[clip + 1];
        }
    }
    out.push_str("</MPD>\n");
    Ok(out.0)
}
