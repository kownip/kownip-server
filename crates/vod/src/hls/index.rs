use super::*;
use crate::segment::SegmentDurations;

#[derive(Clone, Debug, Default)]
pub struct PlaylistSet {
    pub tracks: Vec<Option<Track>>,
    pub use_discontinuity: bool,
    pub initial_clip_index: u32,
    pub has_initial_clip: bool,
    pub media_type_vod: bool,
    pub is_live_event: bool,
    pub presentation_end: bool,
    pub has_multi_sequences: bool,
    pub uri: String,
}
pub struct IndexParams<'a> {
    pub conf: &'a Config,
    pub base_url: &'a str,
    pub segments_base_url: &'a str,
    pub container: ContainerFormat,
    pub set: &'a PlaylistSet,
    pub durations: &'a SegmentDurations,
    pub max_segment_duration: u32,
    pub encryption: EncryptionMethod,
    /// An I-frame playlist: each entry is the key frame its segment starts with
    /// (`IFRAME_PREFIX`), and lasts as long as the segment.
    pub iframes_only: bool,
}
/// The name of the file with just the key frame of an fMP4 segment.
pub const IFRAME_PREFIX: &str = "iframe";

pub fn build_index_playlist(p: &IndexParams<'_>) -> Result<Vec<u8>, &'static str> {
    if p.encryption != EncryptionMethod::None {
        return Err("hls: encrypted playlists not implemented");
    }
    if p.durations.items.is_empty() {
        return Err("hls: no segment durations");
    }
    let has_av = p
        .set
        .tracks
        .iter()
        .flatten()
        .any(|t| matches!(t.media_type, MediaType::Video | MediaType::Audio));
    let container = if has_av {
        p.container
    } else {
        ContainerFormat::MpegTs
    };
    let pictures = |t: &super::Track| t.codec_id == crate::media::CodecId::PGS;
    let ext = if !has_av && p.set.tracks.iter().flatten().any(pictures) {
        ".sup\n"
    } else if !has_av {
        ".vtt\n"
    } else if container == ContainerFormat::MpegTs {
        ".ts\n"
    } else {
        ".m4s\n"
    };
    let tracks: Vec<_> = p.set.tracks.iter().map(Option::as_ref).collect();
    let spec = tracks_spec(&tracks, p.set.has_multi_sequences);
    let suffix = format!("{spec}{ext}");
    let scale = if p.conf.m3u8_version >= 3 { 1000 } else { 1 };
    let max = p
        .durations
        .items
        .iter()
        .map(|i| i.duration)
        .max()
        .unwrap_or(0);
    let target = media::rescale_time(
        media::rescale_time(max, p.durations.timescale, scale),
        scale,
        1,
    )
    .max((p.max_segment_duration as u64 + 500) / 1000);
    let mut out = format!("#EXTM3U\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-ALLOW-CACHE:YES\n");
    if p.set.media_type_vod {
        out.push_str("#EXT-X-PLAYLIST-TYPE:VOD\n");
    } else if p.set.is_live_event {
        out.push_str("#EXT-X-PLAYLIST-TYPE:EVENT\n");
    }
    let version = if container == ContainerFormat::Fmp4 {
        6
    } else {
        p.conf.m3u8_version
    };
    out.push_str(&format!(
        "#EXT-X-VERSION:{version}\n#EXT-X-MEDIA-SEQUENCE:{}\n",
        p.durations.items[0].segment_index.wrapping_add(1)
    ));
    if p.iframes_only {
        out.push_str("#EXT-X-I-FRAMES-ONLY\n");
    }
    let prefix = if p.iframes_only {
        IFRAME_PREFIX
    } else {
        p.conf.segment_prefix.as_str()
    };
    let map = |out: &mut String, clip: Option<u32>| {
        out.push_str("#EXT-X-MAP:URI=\"");
        out.push_str(p.base_url);
        out.push_str(&p.conf.init_prefix);
        if let Some(c) = clip {
            out.push_str(&clip_spec(c));
        }
        out.push_str(&spec);
        out.push_str(".mp4\"\n");
    };
    let mut clip = 0u32;
    if container == ContainerFormat::Fmp4 {
        let initial = if p.set.use_discontinuity && p.set.has_initial_clip {
            Some(p.set.initial_clip_index.wrapping_add(1))
        } else {
            None
        };
        map(&mut out, initial);
        clip = initial.unwrap_or(0).wrapping_add(1);
    }
    for (i, item) in p.durations.items.iter().enumerate() {
        let mut index = item.segment_index;
        let last = index.wrapping_add(item.repeat_count);
        if item.discontinuity {
            out.push_str("#EXT-X-DISCONTINUITY\n");
            if container == ContainerFormat::Fmp4 && i > 0 && p.set.has_initial_clip {
                map(&mut out, Some(clip));
                clip = clip.wrapping_add(1);
            }
        }
        if item.duration == 0 {
            continue;
        }
        let duration = media::rescale_time(item.duration, p.durations.timescale, scale) as u32;
        let extinf = format!("#EXTINF:{},\n", format_double(duration, scale));
        out.push_str(&extinf);
        out.push_str(&segment_name(p.segments_base_url, prefix, index, &suffix));
        index = index.wrapping_add(1);
        while index < last {
            out.push_str(&extinf);
            out.push_str(&segment_name(p.segments_base_url, prefix, index, &suffix));
            index = index.wrapping_add(1);
        }
    }
    if p.set.presentation_end {
        out.push_str("#EXT-X-ENDLIST\n");
    }
    Ok(out.into_bytes())
}
