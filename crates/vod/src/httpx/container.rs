//! Container metadata and frame-table loading for the HTTP engine.
use super::{
    identify_container, map_demuxer_error, read_container_metadata, FrameWindowReader, ReadCounters,
};
use crate::{
    error::Result,
    media::{self, Demuxer},
    source::{File, Id},
};

/// The container data retained for constructing an engine asset.
pub struct ContainerTracks {
    pub format: media::FormatId,
    pub doc_type: Vec<u8>,
    pub has_stss: bool,
    pub tracks: media::TrackArray,
    pub duration_millis: u64,
    pub subtitle_docs: std::collections::HashMap<usize, crate::subtitles::Doc>,
    /// Set when the file loaded through its Cues (`cues.rs`).
    pub mkv_lazy: Option<std::sync::Arc<super::MkvLazy>>,
}

/// Parsed file content before it is placed in the engine cache.
pub enum LoadedFile {
    /// Boxed: `ContainerTracks` carries the whole metadata parse, so keeping
    /// it inline would make every `LoadedFile` as large as that variant.
    Container(Box<ContainerTracks>),
    WebVtt {
        data: Vec<u8>,
        doc: crate::subtitles::Doc,
        track: Box<media::Track>,
    },
}

/// Read and parse a source file without taking ownership of its handle.
pub fn load_file(
    counters: &ReadCounters,
    logger: &crate::transcode::log::Logger,
    file: &dyn File,
    id: &Id,
    max_metadata_size: u64,
    ignore_edit_list: bool,
    mkv_cues_min_size: u64,
) -> Result<LoadedFile> {
    let head = counters.read_head(file, id)?;
    if let Some(container) = load_container_tracks(
        counters,
        logger,
        file,
        id,
        &head,
        max_metadata_size,
        ignore_edit_list,
        mkv_cues_min_size,
    )? {
        return Ok(LoadedFile::Container(Box::new(container)));
    }
    if !crate::subtitles::is_webvtt(&head) || file.size() as u64 > max_metadata_size {
        return Err(super::unsupported_format(
            "failed to identify the file format",
        ));
    }
    let mut data = vec![0; file.size() as usize];
    if !data.is_empty() {
        let (n, error) = file.read_at(&mut data, 0);
        if n != data.len() {
            if let Some(error) = &error {
                if error.is(&crate::source::ERR_CHANGED) {
                    return Err(error.clone());
                }
            }
            return Err(super::source_failed(
                format!("failed to open {:?}", id),
                error.as_ref(),
            ));
        }
    }
    let doc = crate::subtitles::parse(&data).map_err(map_demuxer_error)?;
    let track = crate::subtitles::new_track(&doc, data.len());
    Ok(LoadedFile::WebVtt {
        data,
        doc,
        track: Box::new(track),
    })
}

/// The parse flags the engine adds to every parse, as nginx-vod-module's
/// `conf->parse_flags` does: edit lists are honoured unless `vod_ignore_edit_list`.
pub fn parse_flags(ignore_edit_list: bool) -> u32 {
    if ignore_edit_list {
        0
    } else {
        media::PARSE_FLAG_EDIT_LIST
    }
}

/// Whether a presentation is started at its first video frame. It is not when
/// `ignore_edit_list` asks for the reference's output.
pub fn start_at_first_video_frame_applies(ignore_edit_list: bool) -> bool {
    !ignore_edit_list
}

struct NullCache;
impl media::ReadCacheState for NullCache {
    fn reset(&mut self) {}
}

/// Returns `None` when the identification head belongs to neither container.
/// Subtitle extraction, track enrichment, and asset caching are separate steps.
pub fn load_container_tracks(
    counters: &ReadCounters,
    logger: &crate::transcode::log::Logger,
    file: &dyn File,
    id: &Id,
    head: &[u8],
    max_metadata_size: u64,
    ignore_edit_list: bool,
    mkv_cues_min_size: u64,
) -> Result<Option<ContainerTracks>> {
    let Some((format, mut reader)) = identify_container(head, max_metadata_size)? else {
        return Ok(None);
    };
    let is_mkv = format == media::FormatId::MKV;
    let parts = read_container_metadata(counters, file, reader.as_mut(), head, is_mkv)?;
    let doc_type = reader
        .as_any()
        .downcast_ref::<crate::mkv::MetadataReader>()
        .map_or_else(Vec::new, |r| r.doc_type().to_vec());
    let mp4 = crate::mp4::Demuxer;
    let mkv = crate::mkv::Demuxer;
    let demuxer: &dyn Demuxer = if is_mkv { &mkv } else { &mp4 };
    let params = media::ParseParams {
        clip_to: media::UNBOUNDED_CLIP_TO,
        max_frame_count: media::max_frame_count(file.size().max(0) as u64),
        max_frames_size: 1 << 60,
        parse_type: parse_flags(ignore_edit_list)
            | media::PARSE_FLAG_FRAMES_ALL
            | media::PARSE_FLAG_DURATION_LIMITS
            | media::PARSE_FLAG_INITIAL_PTS_DELAY
            | media::PARSE_FLAG_EXTRA_DATA
            | media::PARSE_FLAG_SAVE_RAW_ATOMS,
        codecs_mask: u64::MAX,
        ..Default::default()
    };
    let stbl = [*b"trak", *b"mdia", *b"minf", *b"stbl"];
    let has_stss = !is_mkv
        && parts
            .get(1)
            .is_some_and(|moov| super::find_box(moov, b"stss", &stbl, 0));
    let base = demuxer
        .parse_metadata(&params, parts)
        .map_err(map_demuxer_error)?;
    if is_mkv && file.size().max(0) as u64 >= mkv_cues_min_size {
        if let Some(cues) = mkv.cue_index(base.as_ref()) {
            let meta = base.tracks();
            let mut array = media::TrackArray {
                total_track_count: meta.len() as u32,
                ..Default::default()
            };
            for t in &meta {
                array.track_count[t.media_info.media_type.0 as usize] += 1;
            }
            array.tracks = meta;
            let (tracks, lazy) =
                super::load_lazy(counters, logger, file, base, cues, array, ignore_edit_list)?;
            let duration_millis = asset_total_duration(&tracks.tracks);
            return Ok(Some(ContainerTracks {
                format,
                doc_type,
                has_stss: false,
                tracks,
                duration_millis,
                subtitle_docs: Default::default(),
                mkv_lazy: Some(std::sync::Arc::new(lazy)),
            }));
        }
    }
    let (mut tracks, req, status) = demuxer.read_frames(
        &params,
        base.as_ref(),
        &crate::segment::Conf::default(),
        &mut NullCache,
        None,
    );
    match status {
        Ok(()) => (),
        Err(err) if is_mkv && err.same(&media::ERR_AGAIN) => {
            if req.offset >= file.size() as u64 {
                return Err(map_demuxer_error(crate::mkv::ERR_BAD_DATA.clone()));
            }
            let size = req.size.min(file.size() as u64 - req.offset);
            let mut window = FrameWindowReader {
                counters,
                file,
                offset: req.offset,
                size,
                head,
                kept: None,
            };
            tracks = mkv
                .read_frames_window(base.as_ref(), &mut window, req.offset, size)
                .map_err(map_demuxer_error)?;
        }
        Err(err) => return Err(map_demuxer_error(err)),
    }
    if is_mkv {
        enrich_mkv_tracks(counters, logger, file, &mut tracks.tracks);
    }
    // `ignore_edit_list` is the reference-comparison mode: the output stays as
    // nginx-vod-module's, so audio before the first video frame is kept.
    if start_at_first_video_frame_applies(ignore_edit_list) {
        media::start_at_first_video_frame(&mut tracks.tracks);
    }
    let subtitle_docs = extract_subtitle_docs(counters, logger, file, id, &tracks.tracks);
    if is_mkv {
        for track in &mut tracks.tracks {
            track.subtitle_payloads = None;
        }
    }
    for track in &mut tracks.tracks {
        fill_bitrate(track);
    }
    let duration_millis = asset_total_duration(&tracks.tracks);
    Ok(Some(ContainerTracks {
        format,
        doc_type,
        has_stss,
        tracks,
        duration_millis,
        subtitle_docs,
        mkv_lazy: None,
    }))
}

/// Convert supported embedded subtitle tracks, coalescing nearby sample reads.
pub fn extract_subtitle_docs(
    counters: &ReadCounters,
    logger: &crate::transcode::log::Logger,
    file: &dyn File,
    id: &Id,
    tracks: &[media::Track],
) -> std::collections::HashMap<usize, crate::subtitles::Doc> {
    use crate::subtitles::{self, Block};
    use crate::transcode::log::{attr, attr_bytes, attr_int};
    let mut docs = std::collections::HashMap::new();
    for (index, track) in tracks.iter().enumerate() {
        if track.media_info.media_type != media::MediaType::Subtitle {
            continue;
        }
        let convert: fn(&[Block]) -> subtitles::Doc = match track.media_info.codec_id {
            media::CodecId::SRT => subtitles::from_srt_blocks,
            media::CodecId::ASS | media::CodecId::SSA => subtitles::from_ass_blocks,
            media::CodecId::WebVTT => subtitles::from_webvtt_blocks,
            media::CodecId::MovText => subtitles::from_mov_text_blocks,
            _ => continue,
        };
        let blocks = &track.subtitle_blocks;
        if blocks.is_empty() {
            continue;
        }
        // The track stays in the track list (the probe still lists it); it is
        // only not offered.
        let dropped = |reason: &str, limit: Option<u32>| {
            let mut attrs = format!(
                "{} {} {}",
                attr_bytes("id", id.as_bytes()),
                attr_int("track", i64::from(track.media_info.track_id)),
                attr("reason", reason)
            );
            if let Some(limit) = limit {
                attrs.push(' ');
                attrs.push_str(&attr_int("limit", i64::from(limit)));
            }
            logger.warn("vod: subtitle track dropped", &attrs);
        };
        if track.subtitle_truncated || blocks.len() > subtitles::MAX_CUES {
            dropped("over the cue cap", Some(subtitles::MAX_CUES as u32));
            continue;
        }
        let payloads = match &track.subtitle_payloads {
            Some(payloads) if payloads.len() == blocks.len() => Ok(payloads.clone()),
            _ => read_subtitle_blocks(counters, file, blocks, &track.media_info.packing),
        };
        let payloads = match payloads {
            Ok(payloads) => payloads,
            Err(SubtitleReadError::OverCap) => {
                dropped("over the byte cap", Some(subtitles::MAX_CUE_BYTES as u32));
                continue;
            }
            Err(SubtitleReadError::Unreadable | SubtitleReadError::Source(_)) => {
                dropped("cue payloads unreadable", None);
                continue;
            }
        };
        let items: Vec<_> = blocks
            .iter()
            .zip(payloads)
            .map(|(b, data)| Block {
                start_ms: b.start_ms as i64,
                duration_ms: b.duration_ms as i64,
                data,
            })
            .collect();
        docs.insert(index, convert(&items));
    }
    docs
}

#[derive(Debug)]
pub(super) enum SubtitleReadError {
    /// The payloads are over `subtitles::MAX_CUE_BYTES`, stored or unpacked.
    OverCap,
    /// The file does not hold the blocks where its elements say.
    Unreadable,
    /// The source failed, with its own status.
    Source(crate::error::Error),
}

/// The length of one coalesced read of subtitle blocks: the gaps between 20,000
/// blocks can make up most of a file.
const MAX_SUBTITLE_SPAN: u64 = 8 << 20;

/// The unpacked payloads of `blocks`.
pub(super) fn read_subtitle_blocks(
    counters: &ReadCounters,
    file: &dyn File,
    blocks: &[media::SubtitleBlock],
    packing: &media::Packing,
) -> std::result::Result<Vec<Vec<u8>>, SubtitleReadError> {
    use SubtitleReadError::{OverCap, Unreadable};
    let mut room = crate::subtitles::MAX_CUE_BYTES;
    if blocks.iter().map(|b| u64::from(b.size)).sum::<u64>() > room as u64 {
        return Err(OverCap);
    }
    let mut unpack = |stored: &[u8]| {
        let data = packing.unpack_block(stored, room).map_err(|_| OverCap)?;
        room -= data.len();
        Ok(data)
    };
    let mut payloads = vec![Vec::new(); blocks.len()];
    for (payload, _) in payloads.iter_mut().zip(blocks).filter(|(_, b)| b.size == 0) {
        *payload = unpack(&[])?;
    }
    let mut order: Vec<_> = (0..blocks.len()).filter(|&i| blocks[i].size > 0).collect();
    order.sort_by_key(|&i| blocks[i].offset);
    let mut k = 0;
    while k < order.len() {
        let start = blocks[order[k]].offset;
        let end_of = |b: &media::SubtitleBlock| {
            let end = b.offset.checked_add(b.size as u64);
            end.ok_or(Unreadable)
        };
        let mut end = end_of(&blocks[order[k]])?;
        let mut last = k;
        while last + 1 < order.len() {
            let b = &blocks[order[last + 1]];
            if b.offset > end && b.offset - end > 64 << 10 || b.offset - start > MAX_SUBTITLE_SPAN {
                break;
            }
            end = end.max(end_of(b)?);
            last += 1;
        }
        let span = counters
            .read_at(file, start, end - start, false, 0)
            .map_err(SubtitleReadError::Source)?;
        if span.len() as u64 != end - start {
            return Err(Unreadable);
        }
        for &i in &order[k..=last] {
            let b = &blocks[i];
            let rel = (b.offset - start) as usize;
            let stored = rel
                .checked_add(b.size as usize)
                .and_then(|end| span.get(rel..end))
                .ok_or(Unreadable)?;
            payloads[i] = unpack(stored)?;
        }
        k = last + 1;
    }
    Ok(payloads)
}

/// The largest first sample `enrich_mkv_tracks` uses.
const MAX_FIRST_SAMPLE: u32 = 4 << 20;

/// Recover DTS headers and missing HEVC configuration from the first sample.
pub fn enrich_mkv_tracks(
    counters: &ReadCounters,
    logger: &crate::transcode::log::Logger,
    file: &dyn File,
    tracks: &mut [media::Track],
) {
    use crate::transcode::log::{attr, attr_int};
    for track in tracks {
        let Some(first) = track.frames.first() else {
            continue;
        };
        let unpack = |stored| {
            let packing = &track.media_info.packing;
            packing.unpack(stored, MAX_FIRST_SAMPLE as usize)
        };
        if track.media_info.codec_id == media::CodecId::DTS {
            // The header is in the first 64 bytes; zlib only inflates whole.
            let size = match track.media_info.packing {
                media::Packing::Zlib => first.size.min(MAX_FIRST_SAMPLE),
                _ => first.size.min(64),
            };
            if let Ok(buf) = counters.read_at(file, first.offset, u64::from(size), false, 0) {
                if let Ok(frame) = unpack(&buf) {
                    crate::mkv::derive_dts(track, &frame);
                }
            }
        } else if track.media_info.codec_id == media::CodecId::HEVC
            && track.media_info.extra_data.len() == 23
            && track.media_info.extra_data[22] == 0
            && first.size <= MAX_FIRST_SAMPLE
        {
            if let Ok(buf) = counters.read_at(file, first.offset, first.size as u64, false, 0) {
                let completed = unpack(&buf).and_then(|frame| {
                    crate::mkv::complete_hevc_config(&track.media_info.extra_data, &frame)
                });
                match completed {
                    Ok(extra) => track.media_info.extra_data = extra,
                    // The track is served with its original (empty)
                    // configuration.
                    Err(error) => logger.warn(
                        "vod: HEVC decoder configuration recovery failed",
                        &format!(
                            "{} {}",
                            attr_int("track", i64::from(track.media_info.track_id)),
                            attr("error", error.message())
                        ),
                    ),
                }
            }
        }
    }
}

/// Estimate absent bitrates from the full frame table.
pub fn fill_bitrate(track: &mut media::Track) {
    let info = &mut track.media_info;
    if info.bitrate == 0 && info.full_duration != 0 {
        info.bitrate = media::bitrate(track.total_frames_size, info.full_duration, info.timescale);
    }
}

/// Prefer the longest audio or video track, falling back to subtitle-only tracks.
pub fn asset_total_duration(tracks: &[media::Track]) -> u64 {
    let av = tracks
        .iter()
        .filter(|t| t.media_info.media_type != media::MediaType::Subtitle)
        .map(|t| t.media_info.duration_millis as u64)
        .max()
        .unwrap_or(0);
    if av > 0 {
        av
    } else {
        tracks
            .iter()
            .map(|t| t.media_info.duration_millis as u64)
            .max()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod edit_list_flag_tests {
    use super::*;

    #[test]
    fn reference_mode_keeps_leading_audio() {
        assert!(start_at_first_video_frame_applies(false));
        assert!(!start_at_first_video_frame_applies(true));
    }
}
