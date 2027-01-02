//! Request-time track preparation.
use crate::{error::Result, media};
use std::borrow::Borrow;

/// Rescale frame boundaries through a running DTS, matching the Go engine.
pub fn rescale_track(track: &mut media::Track, new_timescale: u32, pts_delay: u32) -> Result<()> {
    let cur = track.media_info.timescale;
    let mut dts = track.first_frame_time_offset;
    let mut scaled_dts = media::rescale_time(dts, cur, new_timescale);
    let clip_start = scaled_dts;
    let has_frames = !track.frames.is_empty();
    for frame in &mut track.frames {
        let pts = dts + frame.pts_delay as u64;
        let scaled_pts = media::rescale_time(pts, cur, new_timescale);
        frame.pts_delay = media::frame_ticks(scaled_pts - scaled_dts + pts_delay as u64);
        dts += frame.duration as u64;
        let next = media::rescale_time(dts, cur, new_timescale);
        frame.duration = media::frame_ticks(next - scaled_dts);
        scaled_dts = next;
    }
    rescale_summary(
        track,
        new_timescale,
        has_frames.then_some(scaled_dts - clip_start),
    )
}

/// What [`rescale_track`] does to everything but the frames, for a track
/// whose rescaled frames span `framed` ticks (`None`: it has no frames).
fn rescale_summary(
    track: &mut media::Track,
    new_timescale: u32,
    framed: Option<u64>,
) -> Result<()> {
    let cur = track.media_info.timescale;
    let clip_start = media::rescale_time(track.first_frame_time_offset, cur, new_timescale);
    let end = track.first_frame_time_offset + track.total_frames_duration;
    // A frameless skeleton (a Cues load, `cues.rs`) keeps its declared length.
    let skeleton = matches!(
        track.media_info.media_type,
        media::MediaType::Video | media::MediaType::Audio
    );
    track.first_frame_time_offset = clip_start;
    // In the old timescale, and rescaling could move it by a tick across a
    // segment boundary; the transcode grid reads the asset's own tracks.
    track.last_frame = None;
    if track.last_frame_duration != 0 {
        let start = end.saturating_sub(u64::from(track.last_frame_duration));
        track.last_frame_duration = media::frame_ticks(
            media::rescale_time(end, cur, new_timescale)
                - media::rescale_time(start, cur, new_timescale),
        );
    }
    track.total_frames_duration = match framed {
        Some(framed) => framed,
        None if skeleton => media::rescale_time(end, cur, new_timescale) - clip_start,
        None => 0,
    };
    let info = &mut track.media_info;
    info.duration = media::rescale_time(info.duration, cur, new_timescale);
    info.full_duration = media::rescale_time(info.full_duration, cur, new_timescale);
    if info.full_duration == 0 {
        return Err(super::not_found("full duration is zero following rescale"));
    }
    if info.media_type == media::MediaType::Video {
        let ticks = |t: u32| media::frame_ticks(media::rescale_time(t as u64, cur, new_timescale));
        if info.min_frame_duration != 0 {
            info.min_frame_duration = ticks(info.min_frame_duration).max(1);
        }
        if let Some(video) = info.video.as_mut() {
            video.initial_pts_delay = ticks(video.initial_pts_delay);
        }
    }
    info.timescale = new_timescale;
    info.frames_timescale = new_timescale;
    Ok(())
}

/// [`FrameMarks`] keeps the decode time of every this many frames.
const MARK_EVERY: usize = 1024;

/// For each track of an asset, the decode time (in the track's own ticks) of
/// every `MARK_EVERY`th frame, then the end of its table. A segment request
/// finds its first frame with a binary search and a walk of at most
/// `MARK_EVERY` frames, instead of a walk from the start of the table (V-L3).
/// Built on the first segment request of the asset: about 8 bytes for 1,024
/// frames.
///
/// It also keeps the key-frame grid of the asset's tables, which every
/// aligned segment and playlist request needs and which is a walk of the
/// whole video table.
#[derive(Default)]
pub struct FrameMarks {
    marks: std::sync::OnceLock<Vec<Vec<u64>>>,
    grid: std::sync::OnceLock<Option<crate::segment::KeyFrames>>,
}

impl FrameMarks {
    /// `key_frame_grid(tracks)`, computed once.
    pub fn grid(&self, tracks: &[media::Track]) -> Option<crate::segment::KeyFrames> {
        self.grid
            .get_or_init(|| super::key_frame_grid(tracks))
            .clone()
    }

    fn of(&self, tracks: &[media::Track]) -> &[Vec<u64>] {
        self.marks.get_or_init(|| {
            tracks
                .iter()
                .map(|t| {
                    let mut marks = Vec::with_capacity(t.frames.len() / MARK_EVERY + 2);
                    let mut dts = t.first_frame_time_offset;
                    for (i, frame) in t.frames.iter().enumerate() {
                        if i % MARK_EVERY == 0 {
                            marks.push(dts);
                        }
                        dts += frame.duration as u64;
                    }
                    marks.push(dts);
                    marks
                })
                .collect()
        })
    }

    pub fn mem_bytes(&self) -> usize {
        let marks = self.marks.get().map_or(0, |marks| {
            marks.iter().map(|m| std::mem::size_of_val(&m[..])).sum()
        });
        let grid = self.grid.get().map_or(0, |grid| {
            grid.as_ref()
                .map_or(0, |keys| std::mem::size_of_val(&keys.durations[..]) * 2)
        });
        marks + grid
    }
}

/// A served track of a segment request: its metadata exactly as
/// [`serve_tracks`] serves it, and its frame table borrowed from the asset,
/// not copied. [`SegmentTrack::window`] rescales only a segment's frames.
pub struct SegmentTrack<'a> {
    /// The served metadata; `frames` is empty.
    pub track: media::Track,
    frames: &'a [media::Frame],
    marks: &'a [u64],
    /// The source table's timescale.
    timescale: u32,
}

impl SegmentTrack<'_> {
    fn scaled(&self, time: u64) -> u64 {
        media::rescale_time(time, self.timescale, self.track.media_info.timescale)
    }

    /// The rescaled duration of the last frame, as `frames.last()` of the
    /// [`serve_tracks`] track has it. `None` without frames.
    fn last_frame_duration(&self) -> Option<u32> {
        let last = self.frames.last()?;
        let end = *self.marks.last()?;
        Some(media::frame_ticks(
            self.scaled(end) - self.scaled(end - last.duration as u64),
        ))
    }

    /// `slice_frames(&served, start_tick, end_tick)` of the [`serve_tracks`]
    /// track, built from the frames of the window alone: the frames whose
    /// rescaled decode time is in `[start_tick, end_tick)`, rescaled, with the
    /// decode time of the first and its index in the table.
    ///
    /// A rescaled decode time is the rescaled source time, which is what the
    /// running sum of `rescale_track` adds up to, except after a frame whose
    /// rescaled duration does not fit 32 bits (a gap of over 13 hours at
    /// 90 kHz, refused by no parser but made by none either): the window keeps
    /// the true time where the running sum lost the excess.
    pub fn window(&self, start_tick: u64, end_tick: u64) -> (Vec<media::Frame>, u64, u32) {
        let blocks = &self.marks[..self.marks.len() - 1];
        // The last block that starts before the window, by its first frame.
        let block = blocks.partition_point(|&dts| self.scaled(dts) < start_tick);
        let block = block.saturating_sub(1);
        let mut index = block * MARK_EVERY;
        let mut dts = blocks.get(block).copied().unwrap_or(self.marks[0]);
        while index < self.frames.len() && self.scaled(dts) < start_tick {
            dts += self.frames[index].duration as u64;
            index += 1;
        }
        let first_dts = self.scaled(dts);
        let first_index = index as u32;
        let mut out = Vec::new();
        while index < self.frames.len() {
            let scaled_dts = self.scaled(dts);
            if scaled_dts >= end_tick {
                break;
            }
            let frame = self.frames[index];
            let scaled_pts = self.scaled(dts + frame.pts_delay as u64);
            dts += frame.duration as u64;
            out.push(media::Frame {
                pts_delay: media::frame_ticks(scaled_pts - scaled_dts),
                duration: media::frame_ticks(self.scaled(dts) - scaled_dts),
                ..frame
            });
            index += 1;
        }
        // As `slice_frames`: an empty window is at index 0.
        let first_index = if out.is_empty() { 0 } else { first_index };
        (out, first_dts, first_index)
    }
}

/// The embedded subtitle tracks (by track index) a request may select.
pub trait SubtitleOffer {
    fn offers(&self, track: usize) -> bool;
}

/// The converted tracks of a whole-file load.
impl SubtitleOffer for std::collections::HashMap<usize, crate::subtitles::Doc> {
    fn offers(&self, track: usize) -> bool {
        self.contains_key(&track)
    }
}

/// Whether track `number` is a text subtitle. One that is not listed has nothing
/// to show, most often because it has no line. The link of a start can name it
/// as the default all the same: the probe lists it, and a Cues-loaded asset
/// learns only later which tracks these are. The answer then has no default.
pub(super) fn is_text_subtitle(tracks: &[media::Track], number: u32) -> bool {
    tracks.iter().any(|t| {
        u64::from(t.index) + 1 == u64::from(number)
            && t.media_info.media_type == media::MediaType::Subtitle
            && matches!(
                t.media_info.codec_id,
                media::CodecId::SRT
                    | media::CodecId::ASS
                    | media::CodecId::SSA
                    | media::CodecId::WebVTT
                    | media::CodecId::MovText
            )
    })
}

/// The embedded subtitle tracks of an asset: its converted tracks, or for a
/// Cues-loaded asset (`cues.rs`) the converted tracks once they are read and
/// every text track before that.
pub struct AssetSubtitles<'a>(&'a super::Asset);

impl super::Asset {
    pub fn subtitle_offer(&self) -> AssetSubtitles<'_> {
        AssetSubtitles(self)
    }
}

impl SubtitleOffer for AssetSubtitles<'_> {
    fn offers(&self, track: usize) -> bool {
        let asset = self.0;
        let Some(lazy) = &asset.mkv_lazy else {
            return asset.subtitle_docs.contains_key(&track);
        };
        if let Some(subs) = lazy.subtitles.get() {
            return subs.docs.contains_key(&track);
        }
        asset.tracks.get(track).is_some_and(|t| {
            t.media_info.media_type == media::MediaType::Subtitle
                && matches!(
                    t.media_info.codec_id,
                    media::CodecId::SRT
                        | media::CodecId::ASS
                        | media::CodecId::SSA
                        | media::CodecId::WebVTT
                )
        })
    }
}

/// Select tracks for a request before applying output timescale and codec names.
pub fn request_tracks<'a>(
    route: &super::Route,
    format: media::FormatId,
    tracks: &'a [media::Track],
    subtitle_docs: &impl SubtitleOffer,
) -> Result<Vec<&'a media::Track>> {
    let Some(tokens) = route.tokens.as_ref() else {
        return Err(super::bad_request("no matching streams were found"));
    };
    let mut out = Vec::new();
    let mut codec_matched = false;
    for (i, track) in tracks.iter().enumerate() {
        let mt = track.media_info.media_type.0 as usize;
        if mt >= media::MEDIA_TYPE_COUNT {
            continue;
        }
        let embedded = format.has_embedded_subtitles()
            && track.media_info.media_type == media::MediaType::Subtitle;
        if embedded {
            if !embedded_subtitle_route_allows(route)
                || !(subtitle_docs.offers(i) || pictures_route(route, tokens, track))
                || !media::codec_in_mask(media::CodecId::WebVTT, route.desc.codecs_mask)
                || !media::track_mask_is_bit_set(&tokens.tracks.masks[mt], track.index)
            {
                continue;
            }
            codec_matched = true;
            out.push(track);
            continue;
        }
        if !media::codec_in_mask(track.media_info.codec_id, route.desc.codecs_mask) {
            continue;
        }
        codec_matched = true;
        if track.media_info.media_type != media::MediaType::Subtitle
            && !media::track_mask_is_bit_set(&tokens.tracks.masks[mt], track.index)
        {
            continue;
        }
        out.push(track);
    }
    if out.is_empty() {
        let (code, message) = if route.desc.class == super::RequestClass::Segment {
            (
                404,
                "no matching streams were found, probably invalid segment index",
            )
        } else {
            (400, "no matching streams were found")
        };
        return Err(if !codec_matched {
            super::unsupported_codec_error(code, message)
        } else if code == 404 {
            super::not_found(message)
        } else {
            super::bad_request(message)
        });
    }
    if route.desc.flags & super::REQ_FLAG_SINGLE_TRACK != 0 && out.len() != 1 {
        return Err(super::bad_request(format!(
            "got {} streams while only a single stream is supported",
            out.len()
        )));
    }
    if route.desc.flags & super::REQ_FLAG_SINGLE_TRACK_PER_MEDIA_TYPE != 0 {
        let mut count = [0; media::MEDIA_TYPE_COUNT];
        for track in &out {
            count[track.media_info.media_type.0 as usize] += 1;
        }
        if count[0] > 1 || count[1] > 1 {
            return Err(super::bad_request(format!(
                "one stream at most per media type is allowed video={} audio={}",
                count[0], count[1]
            )));
        }
        if count[2] > 0 && out.len() != 1 {
            return Err(super::bad_request(
                "cannot mix a subtitle track with other track types",
            ));
        }
    }
    Ok(out)
}

/// An HLS index playlist of a subtitle track alone (no audio or video).
pub fn subtitle_index_route(route: &super::Route) -> bool {
    route.kind == super::Kind::HlsIndex
        && route.tokens.as_ref().is_some_and(|t| {
            t.tracks.masks[..2]
                .iter()
                .all(|mask| mask.iter().all(|&word| word == 0))
        })
}

/// Whether `route` asks for the PGS track `track` alone: its playlist or a
/// segment of it. Every other route offers the tracks a player shows as text.
fn pictures_route(route: &super::Route, tokens: &super::Tokens, track: &media::Track) -> bool {
    let mask = &tokens.tracks.masks[media::MediaType::Subtitle.0 as usize];
    track.media_info.codec_id == media::CodecId::PGS
        && (route.kind == super::Kind::HlsPgs || subtitle_index_route(route))
        && mask.iter().map(|word| word.count_ones()).sum::<u32>() == 1
}

fn embedded_subtitle_route_allows(route: &super::Route) -> bool {
    match route.kind {
        super::Kind::HlsMaster
        | super::Kind::DashManifest
        | super::Kind::HlsVtt
        | super::Kind::HlsAss
        | super::Kind::HlsPgs
        | super::Kind::DashVtt => true,
        super::Kind::HlsIndex => subtitle_index_route(route),
        _ => false,
    }
}

/// Select and prepare tracks without changing the cached source tables.
pub fn serve_tracks(
    route: &super::Route,
    format: media::FormatId,
    tracks: &[media::Track],
    subtitle_docs: &impl SubtitleOffer,
) -> Result<Vec<media::Track>> {
    let selected = select_served(route, format, tracks, subtitle_docs)?;
    let mut out: Vec<media::Track> = selected.into_iter().cloned().collect();
    for track in &mut out {
        name_track(route, track);
        rescale_track(track, route.desc.timescale, 0)?;
    }
    Ok(out)
}

/// The served tracks of a segment request on `asset`, as [`serve_tracks`]
/// serves them, without a copy of any frame table (V-L3).
pub fn serve_segment_tracks<'a>(
    route: &super::Route,
    asset: &'a super::Asset,
) -> Result<Vec<SegmentTrack<'a>>> {
    let selected = select_served(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
    let marks = asset.frame_marks.of(&asset.tracks);
    selected
        .into_iter()
        .map(|source| {
            let pos = asset
                .tracks
                .iter()
                .position(|t| std::ptr::eq(t, source))
                .expect("a selected track is one of the asset's");
            let mut served = SegmentTrack {
                track: source.clone_without_frames(),
                frames: &source.frames,
                marks: &marks[pos],
                timescale: source.media_info.timescale,
            };
            name_track(route, &mut served.track);
            let framed = (!source.frames.is_empty()).then(|| {
                let scale = |t| media::rescale_time(t, served.timescale, route.desc.timescale);
                scale(*marks[pos].last().expect("marks end with the end")) - scale(marks[pos][0])
            });
            rescale_summary(&mut served.track, route.desc.timescale, framed)?;
            if let Some(duration) = served.last_frame_duration() {
                served.track.last_frame_duration = duration;
            }
            Ok(served)
        })
        .collect()
}

/// [`request_tracks`], and every default track the request names exists. A text
/// subtitle that is not listed is no error ([`is_text_subtitle`]).
fn select_served<'a>(
    route: &super::Route,
    format: media::FormatId,
    tracks: &'a [media::Track],
    subtitle_docs: &impl SubtitleOffer,
) -> Result<Vec<&'a media::Track>> {
    let selected = request_tracks(route, format, tracks, subtitle_docs)?;
    if let Some(tokens) = &route.tokens {
        for (number, kind, name) in [
            (
                tokens.tracks.default_audio,
                media::MediaType::Audio,
                "audio",
            ),
            (
                tokens.tracks.default_subtitle,
                media::MediaType::Subtitle,
                "subtitle",
            ),
        ] {
            if number > 0
                && !selected.iter().any(|t| {
                    t.media_info.media_type == kind && u64::from(t.index) + 1 == u64::from(number)
                })
                && !(kind == media::MediaType::Subtitle && is_text_subtitle(tracks, number))
            {
                return Err(super::bad_request(format!(
                    "default {name} track {number} does not exist"
                )));
            }
        }
    }
    Ok(selected)
}

/// Serves an `hev1` track as `hvc1`, the only name Apple allows in HLS. The two
/// differ in where the parameter sets may be, so one that has them only in its
/// samples keeps its name.
fn name_hevc_entry(track: &mut media::Track) {
    const HEV1: &[u8] = b"hev1";
    const HVC1: &[u8] = b"hvc1";
    /// Of a decoder configuration: the parameter set arrays, and their count.
    const ARRAYS: usize = 22;
    let info = &mut track.media_info;
    let has_sets = info.extra_data.get(ARRAYS).is_some_and(|&n| n > 0);
    if info.format.to_le_bytes() != HEV1 || !has_sets {
        return;
    }
    info.format = u32::from_le_bytes(*b"hvc1");
    // The copied sample description: a box and its entry count, then entries.
    let mut at = 16;
    while let Some(size) = track.raw_stsd.get(at..at + 4) {
        let size = u32::from_be_bytes(size.try_into().expect("4 bytes")) as usize;
        if track.raw_stsd.get(at + 4..at + 8) == Some(HEV1) {
            track.raw_stsd[at + 4..at + 8].copy_from_slice(HVC1);
        }
        if size < 8 {
            break;
        }
        at += size;
    }
}

/// The codec name, language and label a served track carries.
fn name_track(route: &super::Route, track: &mut media::Track) {
    name_hevc_entry(track);
    let info = &mut track.media_info;
    info.codec_name = crate::codec::codec_name(info, None);
    // HLS has these in fMP4 and names the sample entry (Apple's players compare
    // the case); the names above are those of WebM, for DASH.
    if route.proto != super::Proto::Dash {
        match info.codec_id {
            media::CodecId::Opus => info.codec_name = "Opus".into(),
            media::CodecId::VP9 => {
                if let Some(name) = crate::codec::vp9_codec_name(&info.extra_data) {
                    info.codec_name = name;
                }
            }
            // The one name Apple's players take, in MPEG-TS. In fMP4 they play MP3
            // under no name.
            media::CodecId::MP3 if route.proto == super::Proto::Hls => {
                info.codec_name = "mp4a.40.34".into();
            }
            _ => {}
        }
    }
    if track.media_info.media_type != media::MediaType::Subtitle
        && !track.media_info.tags.lang_str.0.is_empty()
    {
        let raw = String::from_utf8_lossy(&track.media_info.tags.lang_str.0);
        let (language, default_label) = super::resolve_language(&raw, "");
        track.media_info.tags.lang_str = language.into();
        if track.media_info.tags.label.0.is_empty() {
            track.media_info.tags.label = default_label.into();
        }
    }
}

/// Duration of the selected frame tables, used for their manifests and init segments.
pub fn track_set_duration_millis(tracks: &[media::Track]) -> u64 {
    tracks
        .iter()
        .map(|t| media::rescale_time(t.total_frames_duration, t.media_info.timescale, 1000))
        .max()
        .unwrap_or(0)
}

/// Where the presentation starts in the source's own timeline, in ms: the
/// first video frame to present (see `media::start_at_first_video_frame`),
/// less the constant `shift_tracks` added to keep timestamps non-negative. A
/// transcode seeks its input here so it starts at the same frame as the
/// remux. A track cut by an edit list sits `ffmpeg_skew` earlier in ffmpeg's
/// timeline, so that comes off too. 0 without video.
pub fn presentation_origin_millis(tracks: &[media::Track]) -> u64 {
    first_video_pts(tracks).map_or(0, |(v, first)| {
        let first = (first + v.start_shift)
            .saturating_sub(v.timeline_late)
            .saturating_sub(v.ffmpeg_skew);
        match v.media_info.packing {
            // Its conversion drops what is before this time, to the tick.
            media::Packing::Ts(_) => media::ticks_to_milliseconds(first, v.media_info.timescale),
            _ => media::rescale_time(first, v.media_info.timescale, 1000),
        }
    })
}

/// Where the first video frame is presented in the remux, in ms: the delay
/// B-frames add before it. An fMP4 transcode starts there, so its tracks and
/// the remux's are on one clock. 0 without video.
pub fn served_start_millis(tracks: &[media::Track]) -> u64 {
    first_video_pts(tracks).map_or(0, |(v, first)| {
        media::rescale_time(first, v.media_info.timescale, 1000)
    })
}

/// The video track and the earliest presentation time of its first frames, in
/// its ticks on the served timeline.
fn first_video_pts(tracks: &[media::Track]) -> Option<(&media::Track, u64)> {
    let v = tracks.iter().find(|t| {
        t.media_info.media_type == media::MediaType::Video
            && !t.frames.is_empty()
            && t.media_info.timescale != 0
    })?;
    let mut dts = v.first_frame_time_offset;
    let mut first = u64::MAX;
    for f in v.frames.iter().take(32) {
        first = first.min(dts + f.pts_delay as u64);
        dts += f.duration as u64;
    }
    Some((v, first))
}

/// The end of the timeline of a set of tracks: the latest point any track
/// reaches, counting the time before its first frame (an empty edit, or a late
/// start). Unlike `track_set_duration_millis`, a video that starts 5 s in and
/// lasts 5 s ends at 10 s.
pub fn track_set_end_millis(tracks: &[impl Borrow<media::Track>]) -> u64 {
    tracks
        .iter()
        .map(Borrow::borrow)
        .map(|t| {
            media::rescale_time(
                t.first_frame_time_offset + t.total_frames_duration,
                t.media_info.timescale,
                1000,
            )
        })
        .max()
        .unwrap_or(0)
}

/// The duration of the last frame of `t`, in its ticks: from its frames, or
/// for a track without them `media::Track::last_frame_duration`. `None` when it is not known.
fn last_frame_duration(t: &media::Track) -> Option<u64> {
    match t.frames.last() {
        Some(f) => Some(u64::from(f.duration)),
        None => (t.last_frame_duration != 0).then_some(u64::from(t.last_frame_duration)),
    }
}

/// The total the segment grid is built from: the end of the set, but not past
/// the last nominal segment that has a frame starting in it. A track moved
/// later by less than a frame can end just after a segment boundary without
/// any frame starting there; a segment with no frame would be empty, yet
/// declared. A frame that does start in the tail keeps its segment.
pub fn timeline_total_millis(segment_ms: u64, tracks: &[impl Borrow<media::Track>]) -> u64 {
    let end = track_set_end_millis(tracks);
    if segment_ms == 0 {
        return end;
    }
    let last_start = tracks
        .iter()
        .map(Borrow::borrow)
        .filter_map(|t| {
            let last = last_frame_duration(t)?;
            // The total of a stored index is not checked against its frames.
            let start = t.first_frame_time_offset + t.total_frames_duration.saturating_sub(last);
            Some(media::rescale_time(start, t.media_info.timescale, 1000))
        })
        .max();
    match last_start {
        Some(start) => end.min((start / segment_ms + 1) * segment_ms),
        None => end,
    }
}

/// Whether a frame of `tracks` starts at or after `ms`. True when a track's
/// last frame is not known (a Cues-loaded file without a stored probe).
pub fn a_frame_starts_from(ms: u64, tracks: &[impl Borrow<media::Track>]) -> bool {
    tracks
        .iter()
        .map(Borrow::borrow)
        .filter(|t| t.total_frames_duration != 0)
        .any(|t| match last_frame_duration(t) {
            Some(last) => {
                let start =
                    t.first_frame_time_offset + t.total_frames_duration.saturating_sub(last);
                start >= media::milliseconds_to_ticks(ms, t.media_info.timescale)
            }
            None => true,
        })
}

/// The total of a transcode's fixed segment grid, in ms: where the encoder's
/// output of `tracks` ends, cut back to the end of the segment its last frame
/// starts in. `transcode_durations`, `transcode_window` and the session's
/// segment count all come from it, so it must count the segments ffmpeg
/// writes.
///
/// It is measured on ffmpeg's output timeline, not the served one. The
/// transcode seeks its input to `origin_ms` ([`presentation_origin_millis`]),
/// so output 0 is that point of the source's own timeline, and a served
/// position `p` of a track is `p + start_shift - timeline_late - ffmpeg_skew`
/// there (see `media::Track`). The encoder cuts at the first frame at or after
/// each multiple of `segment_ms` (forced key frames on the video; any packet of
/// an audio-only stream), so segment k exists when a frame starts at or after
/// `k * segment_ms` on that timeline. The comparison is exact, in the track's
/// ticks. 0 when nothing of `tracks` presents after `origin_ms`.
///
/// A track without its frame table (a Cues-loaded Matroska track) counts from
/// its `last_frame` (the stored probe's): the file's stated duration can end
/// just past a multiple of `segment_ms` that no frame reaches. Without one it
/// counts from that duration.
pub fn transcode_total_millis(
    segment_ms: u64,
    origin_ms: u64,
    tracks: &[impl Borrow<media::Track>],
) -> u64 {
    // Output times are kept as `ms * timescale` (exact for both the ticks and
    // the ms origin); `end` is in ms, rounded up so it stays past the last
    // frame's start.
    let mut end_ms: i128 = 0;
    let mut segments: i128 = 0;
    for t in tracks.iter().map(Borrow::borrow) {
        let scale = i128::from(t.media_info.timescale);
        if scale == 0 {
            continue;
        }
        let out = |source: i128| source * 1000 - i128::from(origin_ms) * scale;
        let dts_end = t.first_frame_time_offset + t.total_frames_duration;
        let mut end = out(source_ticks(t, dts_end));
        let last_start = match last_frames(t) {
            Some((start, frames_end)) => {
                end = end.max(out(frames_end));
                Some(out(start))
            }
            None => match t.last_frame {
                // The end of the last frame, or without its duration just
                // past its start, so that frame's segment counts even when
                // the stated duration ends before it.
                Some(media::LastFrame::Starts(start)) => {
                    let source = i128::from(start);
                    let start = out(source);
                    let frame_end = out(source + i128::from(t.last_frame_duration));
                    end = end.max(frame_end).max(start + 1);
                    Some(start)
                }
                Some(media::LastFrame::NoFrames) => continue,
                None => None,
            },
        };
        end_ms = end_ms.max((end.max(0) + scale - 1) / scale);
        if segment_ms == 0 {
            continue;
        }
        let n = match last_start {
            Some(s) if s >= 0 => s / (i128::from(segment_ms) * scale) + 1,
            Some(_) => 0,
            // No frames and no stored last frame (a Cues-loaded Matroska
            // track probed before the probe measured it): the track's end is
            // all that is known.
            None if end > 0 => (end - 1) / (i128::from(segment_ms) * scale) + 1,
            None => 0,
        };
        segments = segments.max(n);
    }
    let total = if segment_ms == 0 {
        end_ms
    } else {
        end_ms.min(segments * i128::from(segment_ms))
    };
    u64::try_from(total).unwrap_or(0)
}

/// A served position of `t`, in its ticks, on the source's own timeline.
fn source_ticks(t: &media::Track, served: u64) -> i128 {
    i128::from(served) + i128::from(t.start_shift)
        - i128::from(t.timeline_late)
        - i128::from(t.ffmpeg_skew)
}

/// From `t`'s frame table: where its frame that presents last starts, and
/// where its last frames end, on the source's own timeline in its ticks.
/// `None` without frames.
fn last_frames(t: &media::Track) -> Option<(i128, i128)> {
    let mut dts = t.first_frame_time_offset + t.total_frames_duration;
    let mut last: Option<(i128, i128)> = None;
    // The frame that presents last is among the last few in decode order
    // (B-frames reorder only within a short run).
    for f in t.frames.iter().rev().take(32) {
        dts = dts.saturating_sub(u64::from(f.duration));
        let pts = dts + u64::from(f.pts_delay);
        let start = source_ticks(t, pts);
        let end = source_ticks(t, pts + u64::from(f.duration));
        last = Some(match last {
            Some((s, e)) => (s.max(start), e.max(end)),
            None => (start, end),
        });
    }
    last
}

/// The last frame of `t` for a probe to store: from its frame table, else the
/// one a Cues load measured. `None` for a frameless track whose end was not
/// measured.
pub fn track_last_frame(t: &media::Track) -> Option<media::LastFrame> {
    match last_frames(t) {
        Some((start, _)) => i64::try_from(start).ok().map(media::LastFrame::Starts),
        None => t.last_frame,
    }
}

/// Synthesize the single-clip timeline used by local-file manifests. A clip has
/// 32 bits of ms (49 days).
pub fn clip_timing(duration_millis: u64) -> Result<media::ClipTiming> {
    let total =
        u32::try_from(duration_millis).map_err(|_| super::not_found("the file is too long"))?;
    Ok(media::ClipTiming {
        durations: vec![total],
        times: vec![0],
        original_times: vec![0],
        segment_base_time: 0,
        total_duration: total as u64,
        first_time: 0,
        ..Default::default()
    })
}

pub fn manifest_durations(
    conf: &crate::segment::Conf,
    duration_millis: u64,
) -> Result<crate::segment::SegmentDurations> {
    crate::segment::estimate_for_set(
        conf,
        clip_timing(duration_millis)?,
        false,
        0,
        crate::segment::SequenceInfo::default(),
        0,
    )
}

#[cfg(test)]
mod timeline_total_tests {
    use super::*;

    /// A 1 kHz audio track of `count` frames of `frame` ms, starting `offset` ms in.
    fn track(offset: u64, count: usize, frame: u32) -> media::Track {
        let mut t = media::Track::default();
        t.media_info.timescale = 1000;
        t.first_frame_time_offset = offset;
        t.frames = vec![
            media::Frame {
                duration: frame,
                ..Default::default()
            };
            count
        ];
        t.total_frames_duration = u64::from(frame) * count as u64;
        t
    }

    #[test]
    fn a_clip_has_32_bits_of_ms() {
        let last = u32::MAX as u64;
        assert_eq!(clip_timing(last).unwrap().total_duration, last);
        assert!(clip_timing(last + 1).is_err());
    }
}

#[cfg(test)]
mod origin_tests {
    use super::*;

    fn video(offset: u64, delay: u32, shift: u64, late: u64) -> media::Track {
        let mut t = media::Track::default();
        t.media_info.media_type = media::MediaType::Video;
        t.media_info.timescale = 1000;
        t.first_frame_time_offset = offset;
        t.start_shift = shift;
        t.timeline_late = late;
        t.frames = vec![
            media::Frame {
                duration: 40,
                pts_delay: delay,
                ..Default::default()
            };
            4
        ];
        t
    }

    #[test]
    fn origin_is_the_first_video_pts_in_the_source_timeline() {
        // Served at 21 ms because the set moved 21 ms later: the source's
        // first frame is at 0.
        assert_eq!(presentation_origin_millis(&[video(21, 0, 0, 21)]), 0);
        // A 5 s empty edit moved to the start: the source's frame is at 5 s.
        assert_eq!(presentation_origin_millis(&[video(0, 0, 5000, 0)]), 5000);
        // B-frame delay of 80 ms counts: it presents 80 ms after its dts.
        assert_eq!(presentation_origin_millis(&[video(0, 80, 0, 0)]), 80);
        assert_eq!(presentation_origin_millis(&[]), 0);
        // The remux presents the frame where it stands after the shifts.
        assert_eq!(served_start_millis(&[video(21, 0, 0, 21)]), 21);
        assert_eq!(served_start_millis(&[video(0, 0, 5000, 0)]), 0);
        assert_eq!(served_start_millis(&[video(0, 80, 0, 0)]), 80);
    }

    #[test]
    fn origin_follows_ffmpeg_for_a_track_cut_between_frames() {
        // Served at 500 ms, but ffmpeg starts its timeline 20 ms earlier than
        // ours, so the key frame is at 480 ms in what it reads.
        let mut t = video(420, 80, 0, 0);
        t.ffmpeg_skew = 20;
        assert_eq!(presentation_origin_millis(&[t]), 480);
    }

    #[test]
    fn hev1_is_served_as_hvc1_when_its_parameter_sets_are_in_the_entry() {
        let entry = |name: &[u8]| [&[0, 0, 0, 12][..], name, &[7; 4]].concat();
        let stsd = |name: &[u8]| [&[0; 16][..], &entry(name), &entry(name)].concat();
        for (name, sets, want) in [
            (b"hev1", 3, b"hvc1"),
            (b"hev1", 0, b"hev1"),
            (b"dvh1", 3, b"dvh1"),
        ] {
            let mut track = video(0, 0, 0, 0);
            track.media_info.format = u32::from_le_bytes(*name);
            track.media_info.extra_data = [&[1; 22][..], &[sets]].concat();
            track.raw_stsd = stsd(name);
            name_hevc_entry(&mut track);
            assert_eq!(&track.media_info.format.to_le_bytes(), want);
            assert_eq!(track.raw_stsd, stsd(want));
        }
    }

    #[test]
    fn mp3_has_its_apple_name_in_mpegts_only() {
        for (path, want) in [("hls", "mp4a.40.34"), ("hlsfmp4", "mp4a.6b")] {
            let route = crate::httpx::parse_route(&format!("/{path}/a.mkv/index-a1.m3u8")).unwrap();
            let mut track = video(0, 0, 0, 0);
            track.media_info.media_type = media::MediaType::Audio;
            track.media_info.codec_id = media::CodecId::MP3;
            track.media_info.format = u32::from_le_bytes(*b"mp4a");
            track.media_info.audio = Some(Box::new(media::AudioInfo {
                object_type_id: 0x6b,
                ..Default::default()
            }));
            name_track(&route, &mut track);
            assert_eq!(track.media_info.codec_name.to_string(), want);
        }
    }
}
