//! Request bodies assembled from cached assets and the media writers.
use super::{container::SubtitleReadError, Asset, Engine, Kind, Route};
use super::{KeptFile, LazyTimeline, LazyWindow, MkvLazy, Pictures};
use crate::{error::Result, media, mp4, mpegts};
use std::borrow::Borrow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitMode {
    Hls,
    Dash,
}

pub fn fragment_content_type(tracks: &[media::Track]) -> &'static str {
    if tracks
        .iter()
        .any(|track| track.media_info.media_type == media::MediaType::Video)
    {
        "video/mp4"
    } else {
        "audio/mp4"
    }
}
impl Engine {
    pub fn iframe_body(&self, route: &Route, asset: &Asset) -> Result<Vec<u8>> {
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        if hls_container(route, asset, &tracks) == crate::hls::ContainerFormat::Fmp4 {
            return self.fmp4_iframe_body(asset, &tracks);
        }
        if asset.mkv_lazy.is_some() {
            return Err(super::bad_request(
                "iframes playlist not supported for a file served through its cues",
            ));
        }
        // The byte ranges come from the frame sizes, with no read.
        let mut stripped = Vec::with_capacity(tracks.len());
        for track in &tracks {
            stripped.push(match &track.media_info.packing {
                media::Packing::None => 0,
                media::Packing::Strip(prefix) => prefix.len() as u32,
                media::Packing::Zlib if track.frames.is_empty() => 0,
                media::Packing::Zlib | media::Packing::Ts(_) => {
                    return Err(super::bad_request(
                        "iframes playlist not supported for a track whose frames are not stored as they are served",
                    ))
                }
            });
        }
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, &tracks);
        let seq = if let Some(keys) = asset_key_frame_grid(asset, &tracks, total) {
            crate::segment::SequenceInfo {
                key_frames: Some(keys),
                ..Default::default()
            }
        } else {
            Default::default()
        };
        let durations = crate::segment::estimate_for_set(
            &self.segment_conf,
            super::clip_timing(total)?,
            false,
            0,
            seq,
            0,
        )?;
        let sim_tracks: Vec<_> = tracks
            .iter()
            .zip(stripped)
            .map(|(t, stripped)| crate::mpegts::SimTrack {
                media_type: t.media_info.media_type,
                codec_id: t.media_info.codec_id,
                extra_data: t.media_info.extra_data.clone(),
                frames: t
                    .frames
                    .iter()
                    .map(|f| media::Frame {
                        size: f.size + stripped,
                        ..*f
                    })
                    .collect(),
                base: t.first_frame_time_offset,
                clip_from: t.clip_from_frame_offset as i64,
            })
            .collect();
        let segments: Vec<_> = durations
            .items
            .iter()
            .map(|s| crate::mpegts::SimSegment {
                index: s.segment_index,
                repeat: s.repeat_count,
                duration: s.duration,
            })
            .collect();
        let video_duration = tracks
            .iter()
            .filter(|t| t.media_info.media_type == media::MediaType::Video)
            .map(|t| media::rescale_time(t.total_frames_duration, t.media_info.timescale, 1000))
            .max()
            .unwrap_or(0) as u32;
        let points = crate::mpegts::simulate_iframes(
            &sim_tracks,
            &segments,
            durations.timescale,
            video_duration,
        )
        .map_err(|e| {
            if e.is(&crate::mpegts::ERR_SIMULATION_UNSUPPORTED) {
                super::bad_request(e.message())
            } else {
                e
            }
        })?;
        let entries: Vec<_> = points
            .iter()
            .map(|p| crate::hls::IframeEntry {
                segment_index: p.segment_index,
                duration_ms: p.duration_ms,
                offset: p.offset,
                size: p.size,
            })
            .collect();
        let converted = hls_tracks(asset, &tracks);
        let refs: Vec<_> = converted.iter().map(Some).collect();
        Ok(crate::hls::build_iframe_playlist(
            &crate::hls::IframeParams {
                conf: &crate::hls::Config::default(),
                target_duration: self.segment_conf.max_segment_duration.div_ceil(1000),
                tracks: &refs,
                multi_seq: false,
                entries: &entries,
            },
        ))
    }

    /// The I-frame playlist of an fMP4 video: the segments of its media
    /// playlist, each with the key frame it starts with. Without a key-frame
    /// grid the segments start anywhere, and there is none.
    fn fmp4_iframe_body(&self, asset: &Asset, tracks: &[media::Track]) -> Result<Vec<u8>> {
        use crate::hls;
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, tracks);
        let one_video =
            tracks.len() == 1 && tracks[0].media_info.media_type == media::MediaType::Video;
        if !one_video || asset_key_frame_grid(asset, tracks, total).is_none() {
            return Err(super::bad_request(
                "an fmp4 iframes playlist needs one video track with key frames",
            ));
        }
        let container = hls::ContainerFormat::Fmp4;
        hls::build_index_playlist(&hls::IndexParams {
            conf: &hls::Config::default(),
            base_url: "",
            segments_base_url: "",
            container,
            set: &hls::PlaylistSet {
                tracks: hls_tracks(asset, tracks).into_iter().map(Some).collect(),
                media_type_vod: true,
                presentation_end: true,
                ..Default::default()
            },
            durations: &self.playlist_durations(asset, tracks, container, total)?,
            max_segment_duration: self.segment_conf.max_segment_duration,
            encryption: hls::EncryptionMethod::None,
            iframes_only: true,
        })
        .map_err(crate::error::Error::new)
    }

    /// The raw (ASS/SSA) subtitle track `number` (the route's and
    /// Probe's Track.Number) of `asset` and its position, when the track
    /// exists and has that kind. Its blocks are not checked here.
    fn find_raw_subtitle(asset: &Asset, number: usize) -> Result<(usize, &media::Track)> {
        let id = format!("{:?}", asset.id);
        if asset.format != media::FormatId::MKV {
            return Err(super::not_found(format!("no ASS subtitle track in {id}")));
        }
        let (position, track) = asset
            .tracks
            .iter()
            .enumerate()
            .find(|(_, t)| {
                t.media_info.media_type == media::MediaType::Subtitle
                    && t.index as usize + 1 == number
            })
            .ok_or_else(|| super::not_found(format!("no subtitle track {number} in {id}")))?;
        if !matches!(
            track.media_info.codec_id,
            media::CodecId::ASS | media::CodecId::SSA
        ) {
            return Err(super::not_found(format!(
                "subtitle track {number} of {id} is not ASS or SSA"
            )));
        }
        Ok((position, track))
    }

    /// The raw subtitle track `number` of the leased asset, with its blocks,
    /// when it can be served. A Cues-loaded asset waits for its subtitle
    /// build first (`Engine::lazy_subtitles`).
    fn raw_subtitle_track<'a>(
        &self,
        lease: &'a super::AssetLease,
        number: usize,
    ) -> Result<&'a media::Track> {
        let asset = lease.asset();
        let (position, track) = Self::find_raw_subtitle(asset, number)?;
        let track = match self.lazy_subtitles(lease)? {
            Some(subs) => &subs.tracks[position],
            None => track,
        };
        if track.subtitle_truncated || track.subtitle_blocks.len() > crate::subtitles::MAX_CUES {
            return Err(super::not_found(format!(
                "subtitle track {number} is over the {}-cue cap",
                crate::subtitles::MAX_CUES
            )));
        }
        Ok(track)
    }

    pub fn raw_subtitle_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        let number = route.subtitle_index;
        let id = format!("{:?}", lease.asset().id);
        let track = self.raw_subtitle_track(lease, number)?;
        let kept = track
            .subtitle_payloads
            .as_ref()
            .filter(|p| p.len() == track.subtitle_blocks.len());
        let payloads = match kept {
            Some(payloads) => payloads.clone(),
            None => super::container::read_subtitle_blocks(
                &self.counters,
                lease.file(),
                &track.subtitle_blocks,
                &track.media_info.packing,
            )
            .map_err(|e| subtitle_read_error(e, number, &format!(" of {id}")))?,
        };
        let blocks: Vec<_> = track
            .subtitle_blocks
            .iter()
            .zip(payloads)
            .map(|(b, data)| crate::subtitles::Block {
                start_ms: b.start_ms as i64,
                duration_ms: b.duration_ms as i64,
                data,
            })
            .collect();
        Ok((
            crate::subtitles::build_ass_file(&track.media_info.extra_data, &blocks),
            "text/x-ssa",
        ))
    }

    fn subtitle_doc<'a>(
        &self,
        route: &Route,
        asset: &'a Asset,
    ) -> Result<&'a crate::subtitles::Doc> {
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        let track = tracks
            .iter()
            .find(|t| t.media_info.media_type == media::MediaType::Subtitle)
            .ok_or_else(|| super::not_found("no subtitle streams were found"))?;
        if let Some(doc) = &asset.subtitle {
            return Ok(doc);
        }
        // A Cues-loaded asset's tracks are read before the request is
        // dispatched (`dispatch_request`).
        let docs = match &asset.mkv_lazy {
            Some(lazy) => {
                &lazy
                    .subtitles
                    .get()
                    .ok_or_else(|| {
                        crate::error::Error::new("embedded subtitles were not read".to_string())
                    })?
                    .docs
            }
            None => &asset.subtitle_docs,
        };
        asset
            .tracks
            .iter()
            .enumerate()
            .find(|(_, t)| {
                t.media_info.media_type == media::MediaType::Subtitle && t.index == track.index
            })
            .and_then(|(index, _)| docs.get(&index))
            .ok_or_else(|| super::not_found("no subtitle streams were found"))
    }

    /// The window `[start, end)` of subtitle segment `index` of `route`, and
    /// the total it was cut from: a sidecar subtitle asset on the nominal
    /// grid of its own duration, a transcode rendition on the transcode
    /// grid, an embedded track on the grid of its companion audio and video
    /// (`subtitle_grid_tracks`). The grid of a Cues-loaded asset needs its
    /// timeline (`MkvLazy::timeline`).
    fn subtitle_range(&self, route: &Route, asset: &Asset, index: u32) -> Option<(u64, u64, u64)> {
        let tokens = route.tokens.as_ref()?;
        if asset.subtitle.is_some() {
            let total = asset
                .tracks
                .iter()
                .filter(|t| t.media_info.media_type == media::MediaType::Subtitle)
                .map(|t| t.media_info.duration_millis as u64)
                .max()
                .unwrap_or(0);
            return self
                .segment_range(total, index, None)
                .map(|(s, e)| (s, e, total));
        }
        if tokens.transcode.is_some() {
            let duration = self.segment_conf.segment_duration;
            let total = super::transcode_grid_total(duration, asset);
            return super::transcode_window(total, duration, index).map(|(s, e)| (s, e, total));
        }
        let tracks = subtitle_grid_tracks(route, asset);
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, &tracks);
        let total = if total == 0 {
            asset.duration_millis
        } else {
            total
        };
        let grid = if hls_segments_aligned(route, &tracks) {
            asset_key_frame_grid(asset, &tracks, total)
        } else {
            None
        };
        self.segment_range(total, index, grid)
            .map(|(s, e)| (s, e, total))
    }

    /// Whether a subtitle route of a Cues-loaded asset needs its timeline
    /// before it is served: a segment (its window is read), or a subtitle
    /// playlist on the key-frame grid.
    pub fn subtitle_needs_timeline(&self, route: &Route, asset: &Asset) -> bool {
        match route.kind {
            Kind::HlsVtt | Kind::HlsAss | Kind::HlsPgs => true,
            Kind::HlsIndex if super::subtitle_index_route(route) => {
                let tracks = subtitle_grid_tracks(route, asset);
                !tracks.is_empty()
                    && hls_container(route, asset, &tracks) == crate::hls::ContainerFormat::Fmp4
            }
            _ => false,
        }
    }

    /// The embedded subtitle track a segment route selects: the served track
    /// and its position in the asset's tracks.
    fn segment_subtitle_track(route: &Route, asset: &Asset) -> Result<(usize, media::Track)> {
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        let track = tracks
            .into_iter()
            .find(|t| t.media_info.media_type == media::MediaType::Subtitle)
            .ok_or_else(|| super::not_found("no subtitle streams were found"))?;
        let position = asset
            .tracks
            .iter()
            .position(|t| {
                t.media_info.media_type == media::MediaType::Subtitle && t.index == track.index
            })
            .ok_or_else(|| super::not_found("no subtitle streams were found"))?;
        Ok((position, track))
    }

    /// The blocks of the embedded subtitle track at `position` whose start is
    /// in segment `index`'s window, on the whole-file timeline, in file order,
    /// with that window `(start, end)` (`end` is `u64::MAX` for the last
    /// segment, which takes every later block).
    ///
    /// A whole-file asset has the blocks already (their payloads stored, or
    /// read now, only this segment's). A Cues-loaded asset takes them from
    /// its harvest ([`super::MkvLazy::harvested`]), filled from the cheapest
    /// source:
    ///
    /// 1. the harvest already covers the window (the video segment with the
    ///    same index was read), or that video segment is being read: its
    ///    read is joined;
    /// 2. else the cued subtitle blocks of the window only
    ///    ([`super::MkvLazy::read_cued_span`]): a few small reads, where a
    ///    window read costs the whole segment's video;
    /// 3. else (the Cues do not locate every subtitle block) the window of
    ///    the video segment with the same index, and when that read does not
    ///    reach the whole subtitle window (a subtitle timeline a few ms off
    ///    the video's) the neighbouring segment's window too.
    fn segment_blocks(
        &self,
        route: &Route,
        lease: &super::AssetLease,
        position: usize,
        index: u32,
    ) -> Result<(Vec<crate::subtitles::Block>, (u64, u64))> {
        let asset = lease.asset();
        let not_found =
            || super::not_found("no matching streams were found, probably invalid segment index");
        // A Cues-loaded asset's segment grid comes from its timeline.
        if let Some(lazy) = &asset.mkv_lazy {
            lazy.timeline(&self.counters, lease.file(), self.ignore_edit_list)?;
        }
        let (start, e, total) = self
            .subtitle_range(route, asset, index)
            .ok_or_else(not_found)?;
        let end = if e >= total { u64::MAX } else { e };
        let track = &asset.tracks[position];
        let Some(lazy) = &asset.mkv_lazy else {
            let picked: Vec<_> = track
                .subtitle_blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| (start..end).contains(&(b.start_ms as u64)))
                .collect();
            let stored = track
                .subtitle_payloads
                .as_ref()
                .filter(|p| p.len() == track.subtitle_blocks.len());
            let payloads = match stored {
                Some(all) => picked.iter().map(|(i, _)| all[*i].clone()).collect(),
                None => {
                    let blocks: Vec<_> = picked.iter().map(|(_, b)| **b).collect();
                    super::container::read_subtitle_blocks(
                        &self.counters,
                        lease.file(),
                        &blocks,
                        &track.media_info.packing,
                    )
                    .map_err(|e| segment_read_error(e, track))?
                }
            };
            let blocks = picked
                .into_iter()
                .zip(payloads)
                .map(|((_, b), data)| crate::subtitles::Block {
                    start_ms: b.start_ms as i64,
                    duration_ms: b.duration_ms as i64,
                    data,
                })
                .collect();
            return Ok((blocks, (start, end)));
        };
        let tl = lazy.timeline(&self.counters, lease.file(), self.ignore_edit_list)?;
        let deadline = std::time::Instant::now() + self.subtitle_wait;
        let window = |index: u32| self.segment_window_read(route, lease, lazy, tl, index, deadline);
        let to = end.min(lazy.subtitle_end(tl, track));
        let gap = || lazy.harvest_gap(tl, track, start, to);
        if gap().is_some() {
            let (s, end) = self.segment_window_key(route, asset, index)?;
            if lazy.window_running(s, end) {
                window(index)?;
            }
        }
        if gap().is_some() {
            lazy.read_cued_span(
                &self.counters,
                lease.file(),
                tl,
                &asset.tracks,
                track,
                start,
                to,
                deadline,
            )?;
        }
        if gap().is_some() {
            read_windows_over(track, index, start, |i| {
                window(i)?;
                Ok(gap())
            })?;
        }
        Ok((
            lazy.harvested(tl, track, position, start, end)?,
            (start, end),
        ))
    }

    /// The key of the window of video segment `index`: what the requests for
    /// that segment read.
    fn segment_window_key(
        &self,
        route: &Route,
        asset: &Asset,
        index: u32,
    ) -> Result<(u64, Option<u64>)> {
        let (s, e, _) = self.subtitle_range(route, asset, index).ok_or_else(|| {
            super::not_found("no matching streams were found, probably invalid segment index")
        })?;
        Ok((s, (e > s && e < asset.duration_millis).then_some(e)))
    }

    /// Read the window of video segment `index`, or share the read of it.
    fn segment_window_read(
        &self,
        route: &Route,
        lease: &super::AssetLease,
        lazy: &MkvLazy,
        tl: &LazyTimeline,
        index: u32,
        deadline: std::time::Instant,
    ) -> Result<LazyWindow> {
        let (start, end) = self.segment_window_key(route, lease.asset(), index)?;
        lazy.window(
            &self.counters,
            lease.file(),
            tl,
            &lease.asset().tracks,
            start,
            end,
            Some(deadline),
        )
    }

    /// The display sets of an embedded PGS track whose start is in segment
    /// K's window (`seg-K-tN.sup`), as [`crate::subtitles::build_pgs_file`]
    /// writes them: the segments in order, concatenated, are the whole `.sup`
    /// document. A segment is not self-contained: a set can refer to pictures
    /// of an earlier one, and the set that clears the screen is in the segment
    /// where it starts, so a client that seeks fetches the segments of the
    /// [`SUBTITLE_LOOKBACK_MS`] before the target too and starts at the last
    /// epoch start or acquisition point.
    ///
    /// A segment over `subtitles::MAX_CUE_BYTES` answers 413: that segment
    /// cannot be shown, and the others can.
    pub fn pgs_segment_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        let asset = lease.asset();
        let (position, track) = Self::segment_subtitle_track(route, asset)?;
        let number = track.index as usize + 1;
        if track.media_info.codec_id != media::CodecId::PGS {
            return Err(super::not_found(format!(
                "subtitle track {number} is not PGS"
            )));
        }
        let index = route.tokens.as_ref().map_or(0, |t| t.segment_index);
        let blocks = match &asset.mkv_lazy {
            Some(lazy) => self.picture_blocks(route, lease, lazy, position, index)?,
            None if track.subtitle_truncated => {
                return Err(crate::error::Error::new(format!(
                    "subtitle track {number} has more blocks than are read"
                )))
            }
            None => std::sync::Arc::new(self.segment_blocks(route, lease, position, index)?.0),
        };
        Ok((
            crate::subtitles::build_pgs_file(&blocks),
            "application/octet-stream",
        ))
    }

    /// The blocks of the PGS track at `position` of a Cues-loaded asset that
    /// start in segment `index`, read once for all who ask
    /// ([`super::PictureSpans`]).
    fn picture_blocks(
        &self,
        route: &Route,
        lease: &super::AssetLease,
        lazy: &MkvLazy,
        position: usize,
        index: u32,
    ) -> Result<std::sync::Arc<Vec<crate::subtitles::Block>>> {
        let asset = lease.asset();
        let tl = lazy.timeline(&self.counters, lease.file(), self.ignore_edit_list)?;
        let (start, e, total) = self.subtitle_range(route, asset, index).ok_or_else(|| {
            super::not_found("no matching streams were found, probably invalid segment index")
        })?;
        let end = if e >= total { u64::MAX } else { e };
        let track = &asset.tracks[position];
        let deadline = std::time::Instant::now() + self.subtitle_wait;
        let read = || {
            self.read_pictures(
                route,
                lease,
                (lazy, tl),
                position,
                index,
                (start, end),
                deadline,
            )
        };
        match lazy
            .pictures
            .shared((position, start, end), deadline, read)?
        {
            Pictures::Blocks(blocks) => Ok(blocks),
            Pictures::OverCap => Err(segment_read_error(SubtitleReadError::OverCap, track)),
        }
    }

    /// Read the blocks of [`Engine::picture_blocks`] from the cheapest source
    /// (`pictures.rs`).
    #[allow(clippy::too_many_arguments)]
    fn read_pictures(
        &self,
        route: &Route,
        lease: &super::AssetLease,
        (lazy, tl): (&MkvLazy, &LazyTimeline),
        position: usize,
        index: u32,
        (start, end): (u64, u64),
        deadline: std::time::Instant,
    ) -> Result<Pictures> {
        let asset = lease.asset();
        let track = &asset.tracks[position];
        let to = end.min(lazy.subtitle_end(tl, track));
        let window = |index: u32| self.segment_window_read(route, lease, lazy, tl, index, deadline);
        let gap = |held: &[LazyWindow]| MkvLazy::picture_gap(tl, track, held, start, to);
        let through = |held: &[LazyWindow]| KeptFile {
            file: lease.file(),
            kept: held.iter().filter_map(|w| w.bytes.clone()).collect(),
        };
        let mut held = lazy.recent_windows();
        if gap(&held).is_some() {
            let (s, e) = self.segment_window_key(route, asset, index)?;
            if lazy.window_running(s, e) {
                held.push(window(index)?);
            }
        }
        if gap(&held).is_some() && lazy.pictures.cued(position) {
            let found = lazy.read_cued_pictures(
                &self.counters,
                &through(&held),
                tl,
                track,
                position,
                (start, end),
            )?;
            if let Some(found) = found {
                return Ok(found);
            }
        }
        if gap(&held).is_some() {
            read_windows_over(track, index, start, |i| {
                held.push(window(i)?);
                Ok(gap(&held))
            })?;
        }
        let Some(blocks) = MkvLazy::placed_pictures(tl, track, position, &held, start, end) else {
            return Ok(Pictures::OverCap);
        };
        let read = super::container::read_subtitle_blocks(
            &self.counters,
            &through(&held),
            &blocks,
            &track.media_info.packing,
        );
        let payloads = match read {
            Ok(payloads) => payloads,
            Err(SubtitleReadError::OverCap) => return Ok(Pictures::OverCap),
            Err(e) => return Err(segment_read_error(e, track)),
        };
        Ok(Pictures::Blocks(std::sync::Arc::new(
            blocks
                .iter()
                .zip(payloads)
                .map(|(b, data)| crate::subtitles::Block {
                    start_ms: i64::from(b.start_ms),
                    duration_ms: i64::from(b.duration_ms),
                    data,
                })
                .collect(),
        )))
    }

    /// A WebVTT subtitle segment (`seg-K-tN.vtt`). A sidecar asset and a
    /// whole-file asset cut it from their converted document: the cues that
    /// overlap the window. A Cues-loaded asset converts the blocks that start
    /// in the window (`segment_blocks`) with the converter the whole-file
    /// load uses: a cue that starts in an earlier segment is in that
    /// segment only, and a cue without a duration ends at the next start in
    /// the segment (else 2 s after its start).
    pub fn subtitle_segment_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        let asset = lease.asset();
        let tokens = route.tokens.as_ref().expect("subtitle route has tokens");
        let mut body = if asset.mkv_lazy.is_some() && asset.subtitle.is_none() {
            let (position, track) = Self::segment_subtitle_track(route, asset)?;
            let convert: fn(&[crate::subtitles::Block]) -> crate::subtitles::Doc =
                match track.media_info.codec_id {
                    media::CodecId::SRT => crate::subtitles::from_srt_blocks,
                    media::CodecId::ASS | media::CodecId::SSA => crate::subtitles::from_ass_blocks,
                    media::CodecId::WebVTT => crate::subtitles::from_webvtt_blocks,
                    _ => return Err(super::not_found("no subtitle streams were found")),
                };
            let (blocks, (start, end)) =
                self.segment_blocks(route, lease, position, tokens.segment_index)?;
            crate::subtitles::segment_body(&convert(&blocks), start, end)
        } else {
            let doc = self.subtitle_doc(route, asset)?;
            let (start, end, _) = self
                .subtitle_range(route, asset, tokens.segment_index)
                .ok_or_else(|| {
                    super::not_found(
                        "no matching streams were found, probably invalid segment index",
                    )
                })?;
            crate::subtitles::segment_body(doc, start, end)
        };
        // An fMP4 transcode starts at 0, as the cues do.
        if tokens.transcode.is_some() && route.proto == super::Proto::Hls {
            body = crate::subtitles::with_mpegts_offset(&body, crate::subtitles::BASE_OFFSET_TICKS);
        }
        Ok((body, "text/vtt"))
    }

    /// The `Dialogue:` rows of an embedded ASS/SSA track whose start is in
    /// segment K's window (`seg-K-tN.ass`), built by `ass_events` as the
    /// whole document builds them: the segments in order, concatenated,
    /// are the whole document's events (in ReadOrder within a segment). With
    /// [`Engine::ass_head_body`] they are the track as a client renders it
    /// segment by segment. A cue that started earlier is in its own segment
    /// only, so a client that seeks fetches the segments of the
    /// [`SUBTITLE_LOOKBACK_MS`] before the target too.
    pub fn ass_segment_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        let asset = lease.asset();
        let (position, track) = Self::segment_subtitle_track(route, asset)?;
        if !matches!(
            track.media_info.codec_id,
            media::CodecId::ASS | media::CodecId::SSA
        ) {
            return Err(super::not_found(format!(
                "subtitle track {} is not ASS or SSA",
                track.index + 1
            )));
        }
        let index = route.tokens.as_ref().map_or(0, |t| t.segment_index);
        let (blocks, _) = self.segment_blocks(route, lease, position, index)?;
        Ok((crate::subtitles::ass_events(&blocks), "text/x-ssa"))
    }

    /// The head of an embedded ASS/SSA track (`sub-tN-head.ass`): its
    /// CodecPrivate (script info, styles, the events format line), with no
    /// read of the file.
    pub fn ass_head_body(&self, route: &Route, asset: &Asset) -> Result<(Vec<u8>, &'static str)> {
        let (_, track) = Self::find_raw_subtitle(asset, route.subtitle_index)?;
        Ok((
            crate::subtitles::ass_header(&track.media_info.extra_data),
            "text/x-ssa",
        ))
    }

    pub fn subtitle_file_body(
        &self,
        route: &Route,
        asset: &Asset,
    ) -> Result<(Vec<u8>, &'static str)> {
        let doc = self.subtitle_doc(route, asset)?;
        if asset.subtitle.is_some() {
            return Ok((asset.data.clone(), "text/vtt"));
        }
        let mut out = doc.header.clone();
        for cue in &doc.cues {
            if !cue.id.is_empty() {
                out.extend_from_slice(&cue.id);
                out.push(b'\n');
            }
            out.extend_from_slice(crate::subtitles::format_timestamp(cue.start_ms).as_bytes());
            out.extend_from_slice(b" --> ");
            out.extend_from_slice(crate::subtitles::format_timestamp(cue.end_ms).as_bytes());
            out.extend_from_slice(&cue.tail);
        }
        out.resize(out.len().max(crate::subtitles::MIN_SEGMENT_SIZE), b'\n');
        Ok((out, "text/vtt"))
    }

    pub fn init_body(
        &self,
        mode: InitMode,
        route: &Route,
        asset: &Asset,
    ) -> Result<(Vec<u8>, &'static str)> {
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        let tokens = route.tokens.as_ref().expect("routable init has tokens");
        if tokens.clip_index != u32::MAX && tokens.clip_index != 0 {
            return Err(super::bad_request("invalid clip index"));
        }
        let content_type = fragment_content_type(&tracks);
        let duration_millis = super::track_set_duration_millis(&tracks);
        let body = mp4::build_init_segment(&mp4::InitSegmentParams {
            tracks,
            version: tokens.version,
            duration_millis,
            mode: match mode {
                InitMode::Hls => mp4::InitSegmentMode::HlsFmp4,
                InitMode::Dash => mp4::InitSegmentMode::Dash,
            },
        })
        .map_err(
            |error| match error.is(&crate::verr::ERR_UNSUPPORTED_CODEC) {
                true => super::unsupported_codec_error(404, error.message()),
                false => error,
            },
        )?;
        Ok((body, content_type))
    }
}

/// How far before a seek target a client fetches segmented subtitles
/// (`seg-K-tN.ass`, and `seg-K-tN.vtt` of a Cues-loaded asset): a segment
/// holds the cues that start in it, so a cue still on screen at the target
/// started in an earlier segment. 30 s covers every cue but the rare
/// longer one.
pub const SUBTITLE_LOOKBACK_MS: u64 = 30_000;

fn subtitle_read_error(e: SubtitleReadError, number: usize, of: &str) -> crate::error::Error {
    match e {
        SubtitleReadError::OverCap => super::not_found(format!(
            "subtitle track {number} is over the {}-byte cap",
            crate::subtitles::MAX_CUE_BYTES
        )),
        SubtitleReadError::Unreadable => crate::error::Error::new(format!(
            "subtitle track {number}{of}: reading its payloads failed"
        )),
        SubtitleReadError::Source(cause) => cause,
    }
}

/// [`subtitle_read_error`] for one segment of `track`: PGS pictures over the
/// cap are 413, for a client to skip this segment and keep the track.
fn segment_read_error(e: SubtitleReadError, track: &media::Track) -> crate::error::Error {
    let number = track.index as usize + 1;
    match e {
        SubtitleReadError::OverCap if track.media_info.codec_id == media::CodecId::PGS => {
            super::segment_too_large(format!(
                "a segment of subtitle track {number} is over the {}-byte cap",
                crate::subtitles::MAX_CUE_BYTES
            ))
        }
        e => subtitle_read_error(e, number, ""),
    }
}

/// Read the window of video segment `index` with `read`, which answers the
/// first time of the subtitle segment (from `start`) that the windows read so
/// far do not reach, and close that gap. One read reaches past the window on
/// both sides by up to a cue interval, so a gap left after the first read is
/// small; one neighbour on each side closes it.
fn read_windows_over(
    track: &media::Track,
    index: u32,
    start: u64,
    mut read: impl FnMut(u32) -> Result<Option<u64>>,
) -> Result<()> {
    let mut gap = read(index)?;
    let (mut before, mut after) = (index, index);
    while let Some(at) = gap {
        let next = if at == start {
            (before == index && before > 0).then(|| before - 1)
        } else {
            (after == index).then(|| after + 1)
        };
        let Some(next) = next else {
            return Err(crate::error::Error::new(format!(
                "subtitle track {}: the windows read do not reach {at} ms",
                track.index + 1
            )));
        };
        gap = read(next)?;
        if next < index {
            before = next;
        } else {
            after = next;
        }
    }
    Ok(())
}

/// The tracks a subtitle rendition takes its segment grid from: the first
/// video and the first audio track, as the companion rendition serves them.
fn subtitle_grid_tracks(route: &Route, asset: &Asset) -> Vec<media::Track> {
    let mut media_route = route.clone();
    media_route.desc.flags = super::REQ_FLAG_SINGLE_TRACK_PER_MEDIA_TYPE;
    media_route.desc.class = super::RequestClass::Manifest;
    media_route.desc.codecs_mask = crate::hls::supported_codecs_mp4()
        | crate::hls::supported_codecs_ts()
        | media::codec_flag(media::CodecId::WebVTT);
    media_route.desc.timescale = media::HLS_TIMESCALE;
    let Some(tokens) = media_route.tokens.as_mut() else {
        return Vec::new();
    };
    let selection = &mut tokens.tracks;
    selection.masks = Default::default();
    media::track_mask_set_bit(&mut selection.masks[0], 0);
    media::track_mask_set_bit(&mut selection.masks[1], 0);
    selection.default_audio = 0;
    selection.default_subtitle = 0;
    super::serve_tracks(
        &media_route,
        asset.format,
        &asset.tracks,
        &asset.subtitle_offer(),
    )
    .unwrap_or_default()
    .into_iter()
    .filter(|t| {
        matches!(
            t.media_info.media_type,
            media::MediaType::Video | media::MediaType::Audio
        )
    })
    .collect()
}

/// The asset's key-frame grid: from its frame tables, or from the Cues for a
/// Cues-loaded Matroska asset (see `cues.rs`), for the served `tracks`, which
/// end at `total` ms ([`super::timeline_total_millis`]).
///
/// Every segment starts on a key frame, so the last one runs to the end of
/// the set: audio that goes on after the last picture is in it. As a segment
/// of its own it had no video, and a player's one buffer for both tracks did
/// not grow with it: the stream never ended. A key frame that no frame of
/// `tracks` starts at or after opens no segment (an audio rendition that ends
/// before the video's last key).
pub fn asset_key_frame_grid(
    asset: &Asset,
    tracks: &[impl std::borrow::Borrow<media::Track>],
    total: u64,
) -> Option<crate::segment::KeyFrames> {
    let mut keys = match &asset.mkv_lazy {
        Some(lazy) => lazy.key_frame_grid(&asset.tracks),
        None => asset.frame_marks.grid(&asset.tracks),
    }?;
    let durations = &mut keys.durations;
    let mut end = u64::try_from(keys.first).unwrap_or(0)
        + durations.iter().map(|&d| u64::from(d)).sum::<u64>();
    while durations.len() > 1 {
        let start = end - durations.last().map_or(0, |&d| u64::from(d));
        if super::a_frame_starts_from(start, tracks) {
            break;
        }
        durations.pop();
        end = start;
    }
    if let Some(last) = durations.last_mut() {
        let rest = u32::try_from(total.saturating_sub(end)).unwrap_or(u32::MAX);
        *last = last.saturating_add(rest);
    }
    let left = durations.len();
    keys.leads.truncate(left);
    Some(keys)
}

/// Return key-frame intervals in milliseconds, truncated to keep boundaries inclusive.
pub fn key_frame_grid(tracks: &[media::Track]) -> Option<crate::segment::KeyFrames> {
    let video = tracks
        .iter()
        .find(|t| t.media_info.media_type == media::MediaType::Video)?;
    let scale = video.media_info.timescale;
    // A leading empty edit shifts the track; the reference does not align then.
    if scale == 0 || video.frames.is_empty() || video.first_frame_time_offset != 0 {
        return None;
    }
    let mut bounds = Vec::new();
    let mut leads = Vec::new();
    let mut time = video.first_frame_time_offset;
    for (i, frame) in video.frames.iter().enumerate() {
        if frame.key_frame != 0 {
            let at = media::ticks_to_milliseconds(time, scale);
            let shown = time + key_lead(&video.frames[i..]);
            bounds.push(at);
            leads.push((media::ticks_to_milliseconds(shown, scale) - at) as u32);
        }
        time += frame.duration as u64;
    }
    if bounds.len() < 2 {
        return None;
    }
    let first = bounds[0] as i64;
    bounds.push(media::ticks_to_milliseconds(time, scale));
    let durations = bounds.windows(2).map(|b| (b[1] - b[0]) as u32).collect();
    Some(crate::segment::KeyFrames {
        first,
        durations,
        leads,
    })
}

/// How long the pictures that lead a key frame show before it, in ticks:
/// `frames` start with the key.
fn key_lead(frames: &[media::Frame]) -> u64 {
    // Presentation times from the key's decode time, moved up to stay positive.
    let mut dts = 1i64 << 40;
    let mut times = frames.iter().map(|f| {
        let pts = dts + i64::from(f.pts_delay as i32);
        dts += i64::from(f.duration);
        pts as u64
    });
    let mut walk = crate::mkv::LeadWalk::new(times.next().unwrap_or(0));
    for time in times {
        if !walk.next(time) {
            break;
        }
    }
    walk.lead()
}

/// The frames of one track in a segment, the decode time of the first (or
/// where an empty segment sits) and the index of the first in its table.
pub type SlicedFrames = (Vec<media::Frame>, u64, u32);

pub fn slice_frames(
    track: &media::Track,
    start_tick: u64,
    end_tick: u64,
) -> (Vec<media::Frame>, u64, u32) {
    let mut dts = track.first_frame_time_offset;
    let mut result = Vec::new();
    let mut first_dts = 0;
    let mut first_index = 0;
    let mut empty_dts = None;
    for (index, frame) in track.frames.iter().enumerate() {
        let start = dts;
        dts += frame.duration as u64;
        if start >= start_tick && empty_dts.is_none() {
            empty_dts = Some(start);
        }
        if start < start_tick || start >= end_tick {
            continue;
        }
        if result.is_empty() {
            first_dts = start;
            first_index = index as u32;
        }
        result.push(*frame);
    }
    if result.is_empty() {
        // As the reference: an empty slice still sits at the first frame at or
        // after its start (mp4_parser.c:923), or at the track's end.
        first_dts = empty_dts.unwrap_or(dts);
    }
    (result, first_dts, first_index)
}

pub fn hls_segments_aligned(route: &Route, tracks: &[impl Borrow<media::Track>]) -> bool {
    if route.proto == super::Proto::HlsFmp4 {
        return true;
    }
    if route.proto != super::Proto::Hls || tracks.is_empty() {
        return false;
    }
    let first = &tracks[0].borrow().media_info;
    if first.media_type == media::MediaType::Video && first.codec_id != media::CodecId::AVC {
        return true;
    }
    tracks.iter().map(Borrow::borrow).any(|t| {
        (t.media_info.media_type == media::MediaType::Video
            || t.media_info.media_type == media::MediaType::Audio)
            && (!media::codec_in_mask(t.media_info.codec_id, crate::hls::supported_codecs_ts())
                || t.media_info
                    .video
                    .as_ref()
                    .is_some_and(|v| !v.orientation.is_upright()))
    })
}

impl Engine {
    pub fn segment_range(
        &self,
        total_millis: u64,
        index: u32,
        grid: Option<crate::segment::KeyFrames>,
    ) -> Option<(u64, u64)> {
        let aligned = grid.is_some();
        let mut timing = super::clip_timing(total_millis).ok()?;
        timing.total_duration = total_millis;
        let params = crate::segment::ClipRangesParams {
            conf: &self.segment_conf,
            timing,
            segment_index: index,
            key_frames: grid,
            allow_last_segment: true,
            // The reference leaves the last segment unbounded (ngx_http_vod_module.c:1625);
            // the key-frame aligner compares it as i64, so aligned sets keep 0 (the end time).
            last_segment_end: if aligned { 0 } else { u64::MAX },
            initial_segment_index: 0,
            time: 0,
        };
        let ranges = crate::segment::start_end_ranges_no_discontinuity(&params).ok()?;
        if ranges.clip_count == 0 {
            return None;
        }
        ranges.ranges.first().map(|r| (r.start, r.end))
    }

    /// The media time a
    /// segment or fragment response covers, reported to the request hook.
    ///
    /// It is computed from the REQUEST's tracks (`request_tracks`, not the
    /// rescaled set: the total is the frame tables' own extent in ms) and from
    /// the grid the resolved container uses. A set that HLS serves as fMP4 —
    /// the hlsfmp4 location, or /hls/ for non-AVC video and for audio codecs
    /// the TS muxer cannot carry — segments on the ASSET's key-frame grid, so
    /// its windows must come from that grid; the nominal 4000 ms grid belongs
    /// to everything else.
    ///
    /// A route whose tracks cannot be selected, or an index past the end, has
    /// no window: both report `(0, 0)`.
    pub fn segment_window(&self, route: &Route, asset: &Asset) -> (u64, u64) {
        let Ok(tracks) =
            super::request_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())
        else {
            return (0, 0);
        };
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, &tracks);
        let grid = if hls_segments_aligned(route, &tracks) {
            asset_key_frame_grid(asset, &tracks, total)
        } else {
            None
        };
        let index = route
            .tokens
            .as_ref()
            .map_or(0, |tokens| tokens.segment_index);
        // The last segment is unbounded when unaligned; report where it really ends.
        self.segment_range(total, index, grid)
            .map_or((0, 0), |(start, end)| (start, end.min(total)))
    }

    /// The served tracks of segment `index` and the frames of each in it
    /// (`slice_frames`' shape), in the route's timescale. `fragment`: an fMP4
    /// or DASH fragment, which aligns to the key-frame grid as
    /// `hls_segments_aligned` says and whose last segment takes every
    /// remaining frame. `check` sees the served tracks first.
    ///
    /// A whole-file asset's tables are not copied: each track rescales just
    /// the frames of the segment (`SegmentTrack::window`, V-L3). A
    /// Cues-loaded Matroska asset reads just the clusters of the segment and
    /// serves those frames with the same selection and rescaling.
    pub fn segment_frames(
        &self,
        route: &Route,
        lease: &super::AssetLease,
        fragment: bool,
        check: impl FnOnce(&[super::SegmentTrack<'_>]) -> Result<()>,
    ) -> Result<(
        Vec<media::Track>,
        Vec<SlicedFrames>,
        Option<std::sync::Arc<super::WindowBytes>>,
    )> {
        let asset = lease.asset();
        let served = super::serve_segment_tracks(route, asset)?;
        check(&served)?;
        let index = route
            .tokens
            .as_ref()
            .expect("a segment route has tokens")
            .segment_index;
        let ends: Vec<_> = served.iter().map(|t| &t.track).collect();
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, &ends);
        let grid = if fragment && hls_segments_aligned(route, &ends) {
            asset_key_frame_grid(asset, &ends, total)
        } else {
            None
        };
        let aligned = grid.is_some();
        let (start, end) = self.segment_range(total, index, grid).ok_or_else(|| {
            super::not_found("no matching streams were found, probably invalid segment index")
        })?;
        let start_tick = media::milliseconds_to_ticks(start, route.desc.timescale);
        // The last fragment takes every remaining frame, as the reference's
        // (`last_segment_end` ULLONG_MAX, ngx_http_vod_module.c:1625):
        // `segment_range` ends an aligned set's last one at the total only for
        // the aligner.
        let end_tick = if fragment && end >= total {
            u64::MAX
        } else {
            media::milliseconds_to_ticks(end, route.desc.timescale)
        };
        if asset.mkv_lazy.is_none() {
            let sliced = served
                .iter()
                .map(|t| t.window(start_tick, end_tick))
                .collect();
            return Ok((served.into_iter().map(|t| t.track).collect(), sliced, None));
        }
        let super::LazyWindow { segment, bytes } = self.lazy_segment_tracks(lease, start, end)?;
        let tracks =
            super::serve_tracks(route, asset.format, &segment.tracks, &asset.subtitle_docs)?;
        // A Cues-loaded asset's key-frame grid bounds segments at the keys'
        // presentation times (their cues); its frames are sliced at the keys'
        // decode times, as the whole-file grid bounds them (earlier by an
        // open-GOP key's lead), so each segment holds its keys' whole GOPs.
        let (start_tick, end_tick) = if aligned {
            let at = |ms: Option<u64>, or| {
                ms.map_or(or, |ms| {
                    media::milliseconds_to_ticks(ms, route.desc.timescale)
                })
            };
            let end_tick = if end_tick == u64::MAX {
                end_tick
            } else {
                at(segment.key_end_ms, end_tick)
            };
            (at(segment.key_start_ms, start_tick), end_tick)
        } else {
            (start_tick, end_tick)
        };
        let sliced = tracks
            .iter()
            .map(|t| slice_frames(t, start_tick, end_tick))
            .collect();
        Ok((tracks, sliced, bytes))
    }

    /// The frames of one segment `[start_ms, end_ms)` of a Cues-loaded
    /// Matroska asset: it reads just the clusters of the segment.
    fn lazy_segment_tracks(
        &self,
        lease: &super::AssetLease,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<super::LazyWindow> {
        let asset = lease.asset();
        let lazy = asset.mkv_lazy.as_ref().expect("a Cues-loaded asset");
        let timeline = lazy.timeline(&self.counters, lease.file(), self.ignore_edit_list)?;
        let end = (end_ms > start_ms && end_ms < asset.duration_millis).then_some(end_ms);
        lazy.window(
            &self.counters,
            lease.file(),
            timeline,
            &asset.tracks,
            start_ms,
            end,
            None,
        )
    }

    /// Build one HLS fMP4 or DASH fragment from a leased source handle.
    pub fn fragment_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        self.fragment_of(route, lease, |_, sliced| Ok(sliced))
    }

    /// The key frame an fMP4 segment starts with, as a fragment of its own that
    /// lasts as long as the segment.
    pub fn key_frame_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        self.fragment_of(route, lease, |tracks, mut sliced| {
            let video = |t: &media::Track| t.media_info.media_type == media::MediaType::Video;
            match (tracks, &mut sliced[..]) {
                ([track], [(frames, ..)])
                    if video(track) && frames.first().is_some_and(|f| f.key_frame != 0) =>
                {
                    let whole = frames.iter().map(|f| u64::from(f.duration)).sum();
                    frames.truncate(1);
                    frames[0].duration = media::frame_ticks(whole);
                    Ok(sliced)
                }
                _ => Err(super::not_found("the segment starts with no key frame")),
            }
        })
    }

    /// The fragment of a segment with the frames that `keep` leaves of it.
    fn fragment_of(
        &self,
        route: &Route,
        lease: &super::AssetLease,
        keep: impl FnOnce(&[media::Track], Vec<SlicedFrames>) -> Result<Vec<SlicedFrames>>,
    ) -> Result<(Vec<u8>, &'static str)> {
        let tokens = route.tokens.as_ref().expect("routable fragment has tokens");
        let (tracks, sliced, kept) = self.segment_frames(route, lease, true, |_| Ok(()))?;
        let mut sliced = keep(&tracks, sliced)?;
        let (src, base) = self.segment_samples(lease, &tracks, &mut sliced, kept.as_deref())?;
        let mut fragment_tracks = Vec::with_capacity(tracks.len());
        let mut presentations = Vec::with_capacity(tracks.len());
        let mut initials = Vec::with_capacity(tracks.len());
        for (track, (frames, dts, index)) in tracks.iter().zip(sliced) {
            let initial =
                if !frames.is_empty() && track.media_info.media_type == media::MediaType::Video {
                    track
                        .media_info
                        .video
                        .as_ref()
                        .map_or(0, |v| v.initial_pts_delay)
                } else {
                    0
                };
            // A segment can start at a frame that presents before the file's
            // first one; its time is the start.
            let presentation = frames.first().map_or(0, |f| {
                (dts + f.pts_delay as u64).saturating_sub(initial as u64)
            });
            let total_size = frames.iter().map(|f| f.size as u64).sum();
            let total_duration = frames.iter().map(|f| f.duration as u64).sum();
            presentations.push(presentation);
            initials.push(initial);
            fragment_tracks.push(mp4::FragmentTrack {
                info: track.media_info.clone(),
                first_frame_index: index,
                total_frame_count: frames.len() as u32,
                total_frame_size: total_size,
                total_frames_duration: total_duration,
                earliest_presentation_time: dts,
                frames,
            });
        }
        if fragment_tracks.is_empty() {
            return Err(super::not_found(
                "no matching streams were found, probably invalid segment index",
            ));
        }
        let earliest_presentation_time = fragment_tracks
            .iter()
            .zip(presentations)
            .find_map(|(t, p)| (!t.frames.is_empty()).then_some(p))
            .unwrap_or(0);
        struct Reader<'a> {
            src: &'a [u8],
            base: u64,
        }
        impl mp4::SampleReader for Reader<'_> {
            fn read_frame(&self, frame: &media::Frame) -> Result<&[u8]> {
                super::sample_frame(self.src, self.base, frame)
            }
        }
        let params = mp4::FragmentParams {
            segment_index: tokens.segment_index,
            version: tokens.version,
            tracks: fragment_tracks,
            sample_description_index: 0,
            earliest_presentation_time,
            initial_pts_delay: initials[0],
        };
        let samples: u64 = params.tracks.iter().map(|t| t.total_frame_size).sum();
        let frames: usize = params.tracks.iter().map(|t| t.frames.len()).sum();
        let mut body =
            Vec::with_capacity(mp4::fragment_size_bound(samples, frames as u64) as usize);
        {
            let mut writer = media::SegmentWriter::with_tail(|p| {
                body.extend_from_slice(p);
                Ok(())
            });
            mp4::write_fragment(&mut writer, &params, &Reader { src: &src, base })?;
        }
        Ok((body, fragment_content_type(&tracks)))
    }
}

/// The bytes a frame has in a segment. In a transport stream the size in the
/// table is that of the frame's range in the file, with the packets of the other
/// streams, so it counts with the share the track has in its ranges.
struct FrameBytes {
    bytes: u64,
    stored: u64,
}

impl FrameBytes {
    fn new(track: &media::Track) -> Self {
        let stored = match track.media_info.packing {
            media::Packing::Ts(_) => track.frames.iter().map(|f| u64::from(f.size)).sum(),
            _ => 0,
        };
        Self {
            bytes: track.total_frames_size,
            stored,
        }
    }

    fn of(&self, size: u32) -> u64 {
        if self.stored == 0 {
            return size.into();
        }
        let bytes = u128::from(size) * u128::from(self.bytes);
        bytes.div_ceil(self.stored.into()) as u64
    }
}

/// The highest rate over `window` ms of a playlist with the first frame of each
/// of `parts` (consecutive, in ms) of `track`.
fn key_frame_rate(track: &media::Track, parts: &[u64], window: u64) -> u64 {
    let scale = FrameBytes::new(track);
    let ticks = |ms| media::milliseconds_to_ticks(ms, track.media_info.timescale);
    let mut dts = track.first_frame_time_offset;
    let mut frames = track.frames.iter().map(|f| {
        let start = dts;
        dts += u64::from(f.duration);
        (start, f.size)
    });
    let mut start = 0;
    let keys = parts.iter().map(|&part| {
        let first = frames.find(|(at, _)| *at >= ticks(start));
        start += part;
        let size = first.map_or(0, |(_, size)| scale.of(size));
        (mp4::fragment_size_bound(size, 1), part)
    });
    crate::hls::peak_rate(&keys.collect::<Vec<_>>(), window)
}

/// The bytes of `track` in each of `parts` (consecutive, in ms), with what the
/// container adds to them, at most.
fn segment_sizes(
    track: &media::Track,
    parts: &[u64],
    container: crate::hls::ContainerFormat,
) -> Vec<u64> {
    let mut ends = parts.iter().scan(0, |end, ms| {
        *end += ms;
        Some(media::milliseconds_to_ticks(
            *end,
            track.media_info.timescale,
        ))
    });
    let scale = FrameBytes::new(track);
    let mut sizes = Vec::with_capacity(parts.len());
    let (mut bytes, mut frames) = (0u64, 0u64);
    let mut end = ends.next().unwrap_or(u64::MAX);
    let video = track.media_info.media_type == media::MediaType::Video;
    let with_container = |bytes: u64, frames: u64| {
        if container == crate::hls::ContainerFormat::Fmp4 {
            mp4::fragment_size_bound(bytes, frames)
        } else {
            mpegts::segment_size(bytes, frames, video)
        }
    };
    let mut dts = track.first_frame_time_offset;
    for frame in &track.frames {
        // The last segment has every frame that is left.
        while dts >= end && sizes.len() + 1 < parts.len() {
            sizes.push(with_container(bytes, frames));
            (bytes, frames) = (0, 0);
            end = ends.next().unwrap_or(u64::MAX);
        }
        bytes += scale.of(frame.size);
        frames += 1;
        dts += u64::from(frame.duration);
    }
    sizes.push(with_container(bytes, frames));
    sizes.resize(parts.len(), 0);
    sizes
}

/// The average rate of the key frames of an MP4 track, for the I-frame playlist
/// of a TS stream. 0 when it is not known.
pub fn video_key_frame_bitrate(asset: &Asset, track: &media::Track) -> u32 {
    if track.media_info.media_type != media::MediaType::Video
        || track.media_info.video.is_none()
        || asset.format != media::FormatId::MP4
        || !asset.has_stss
        || track.media_info.full_duration == 0
    {
        return 0;
    }
    let keys = track.frames.iter().filter(|f| f.key_frame != 0);
    let info = &track.media_info;
    media::bitrate(
        keys.map(|f| u64::from(f.size)).sum(),
        info.full_duration,
        info.timescale,
    )
}

pub fn hls_tracks(asset: &Asset, tracks: &[media::Track]) -> Vec<crate::hls::Track> {
    tracks
        .iter()
        .map(|track| {
            let info = &track.media_info;
            let mut out = crate::hls::track_from_media_info(
                info,
                track.index,
                &info.codec_name,
                asset.format == media::FormatId::MKV,
            );
            out.forced = track.forced;
            out.sdh = track.is_sdh();
            out.embedded_subtitle = asset.format.has_embedded_subtitles()
                && info.media_type == media::MediaType::Subtitle;
            if let Some(video) = &info.video {
                out.is_dovi = video.needs_dovi_decoder();
                let dovi = video.dovi.filter(|_| info.codec_id == media::CodecId::HEVC);
                if let Some((dovi, brand)) =
                    dovi.and_then(|d| Some((d, d.cross_compatible_brand()?)))
                {
                    out.supplemental_codecs =
                        format!("dvh1.{:02}.{:02}/{brand}", dovi.profile, dovi.level);
                }
                out.transfer_chr = crate::codec::track_transfer(asset.format, info);
            }
            out
        })
        .collect()
}

pub fn hls_container(
    route: &Route,
    asset: &Asset,
    tracks: &[media::Track],
) -> crate::hls::ContainerFormat {
    use crate::hls::{ContainerFormat, EncryptionMethod};
    if route.proto == super::Proto::HlsFmp4 {
        return ContainerFormat::Fmp4;
    }
    crate::hls::select_container_for_tracks(
        ContainerFormat::Auto,
        &hls_tracks(asset, tracks),
        EncryptionMethod::None,
    )
}

impl Engine {
    pub fn hls_master_body(&self, route: &Route, asset: &Asset) -> Result<Vec<u8>> {
        use crate::hls::{self, ContainerFormat};
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        if !tracks.iter().any(|t| {
            t.media_info.media_type == media::MediaType::Video
                || t.media_info.media_type == media::MediaType::Audio
        }) {
            return Err(super::bad_request("no matching streams were found"));
        }
        let container = hls_container(route, asset, &tracks);
        let mut ht = hls_tracks(asset, &tracks);
        if container != ContainerFormat::Fmp4 {
            for (out, track) in ht.iter_mut().zip(&tracks) {
                if out.media_type == media::MediaType::Video && out.codec_id == media::CodecId::AVC
                {
                    out.key_frame_bitrate = video_key_frame_bitrate(asset, track);
                }
            }
        }
        let segments_ms = self.measure_segments(asset, &tracks, container, &mut ht)?;
        if container == ContainerFormat::Fmp4 {
            self.offer_iframes(asset, &tracks, &segments_ms, &mut ht);
        }
        let ht: Vec<_> = ht.into_iter().map(Some).collect();
        let tokens = route.tokens.as_ref().expect("master has tokens");
        hls::build_master_playlist(&hls::MasterParams {
            conf: &hls::Config::default(),
            base_url: "",
            media_uri: "",
            tracks: &ht,
            container,
            sample_aes_cenc: false,
            closed_captions_set: false,
            closed_captions: &[],
            media_type_vod: true,
            is_live_event: false,
            clip_count: 1,
            audio_filtering_needed: false,
            has_multi_sequences: false,
            default_audio: tokens.tracks.default_audio as i32,
            default_subtitle: tokens.tracks.default_subtitle as i32,
            segments_ms: &segments_ms,
            rate_window_ms: self.segment_conf.segment_duration / 2,
        })
        .map_err(crate::error::Error::new)
    }

    /// States the rate of the I-frame playlist of each video of an fMP4 master,
    /// which lists that playlist then: the key frames that its segments start
    /// with. A Cues-loaded asset does not know their sizes, and a key frame has
    /// less than its segment: the average rate of the video is stated.
    pub(super) fn offer_iframes(
        &self,
        asset: &Asset,
        tracks: &[media::Track],
        segments_ms: &[u64],
        served: &mut [crate::hls::Track],
    ) {
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, tracks);
        if asset_key_frame_grid(asset, tracks, total).is_none() {
            return;
        }
        for (track, out) in tracks.iter().zip(served) {
            if out.media_type != media::MediaType::Video {
                continue;
            }
            let rate = if asset.mkv_lazy.is_some() {
                let bytes: u64 = out.segment_sizes.iter().sum();
                bytes * 8000 / segments_ms.iter().sum::<u64>().max(1)
            } else {
                key_frame_rate(track, segments_ms, self.segment_conf.segment_duration / 2)
            };
            out.key_frame_bitrate = u32::try_from(rate).unwrap_or(media::MAX_BITRATE);
        }
    }

    /// The segments a media playlist of `tracks` lists.
    fn playlist_durations(
        &self,
        asset: &Asset,
        tracks: &[media::Track],
        container: crate::hls::ContainerFormat,
        total: u64,
    ) -> Result<crate::segment::SegmentDurations> {
        let grid = if container == crate::hls::ContainerFormat::Fmp4 {
            asset_key_frame_grid(asset, tracks, total)
        } else {
            None
        };
        let seq = if let Some(keys) = grid {
            crate::segment::SequenceInfo {
                key_frames: Some(keys),
                ..Default::default()
            }
        } else {
            Default::default()
        };
        crate::segment::estimate_for_set(
            &self.segment_conf,
            super::clip_timing(total)?,
            false,
            0,
            seq,
            0,
        )
    }

    /// Fills `segment_sizes` of `served` (the playlist's view of `tracks`) and
    /// returns the length of each part in ms.
    ///
    /// A whole-file asset is measured on the segments of its playlist. A
    /// Cues-loaded one has no frames: its parts are the spans between key
    /// frames. They make up the fMP4 segments; TS segments are cut anywhere, so
    /// their peak can be over the one found here.
    pub(super) fn measure_segments(
        &self,
        asset: &Asset,
        tracks: &[media::Track],
        container: crate::hls::ContainerFormat,
        served: &mut [crate::hls::Track],
    ) -> Result<Vec<u64>> {
        if let Some(lazy) = &asset.mkv_lazy {
            let (parts, sizes) = lazy.key_spans(&asset.tracks);
            let mut video = served
                .iter_mut()
                .filter(|t| t.media_type == media::MediaType::Video);
            if let Some(video) = video.next() {
                video.segment_sizes = sizes;
            }
            return Ok(parts);
        }
        let total = super::timeline_total_millis(self.segment_conf.segment_duration, tracks);
        let durations = self.playlist_durations(asset, tracks, container, total)?;
        let parts: Vec<u64> = durations
            .items
            .iter()
            .flat_map(|item| std::iter::repeat_n(item.duration, item.repeat_count as usize))
            .map(|d| media::rescale_time(d, durations.timescale, 1000))
            // Key frames further apart than a segment leave segments of 0 ms,
            // which the playlist does not list.
            .filter(|&ms| ms != 0)
            .collect();
        for (track, out) in tracks.iter().zip(served) {
            if out.media_type != media::MediaType::Subtitle && !track.frames.is_empty() {
                out.segment_sizes = segment_sizes(track, &parts, container);
            }
        }
        Ok(parts)
    }

    pub fn hls_index_body(&self, route: &Route, asset: &Asset) -> Result<Vec<u8>> {
        use crate::hls::{self, ContainerFormat, EncryptionMethod};
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        let subtitle_only = !tracks.is_empty()
            && tracks
                .iter()
                .all(|t| t.media_info.media_type == media::MediaType::Subtitle);
        let mut container = hls_container(route, asset, &tracks);
        let mut grid_tracks = &tracks;
        let subtitle_grid;
        if subtitle_only {
            subtitle_grid = subtitle_grid_tracks(route, asset);
            grid_tracks = &subtitle_grid;
            container = if grid_tracks.is_empty() {
                ContainerFormat::MpegTs
            } else {
                hls_container(route, asset, grid_tracks)
            };
        }
        let total = if subtitle_only && grid_tracks.is_empty() {
            asset.duration_millis
        } else {
            super::timeline_total_millis(self.segment_conf.segment_duration, grid_tracks)
        };
        let durations = self.playlist_durations(asset, grid_tracks, container, total)?;
        let set = hls::PlaylistSet {
            tracks: hls_tracks(asset, &tracks).into_iter().map(Some).collect(),
            media_type_vod: true,
            presentation_end: true,
            ..Default::default()
        };
        hls::build_index_playlist(&hls::IndexParams {
            conf: &hls::Config::default(),
            base_url: "",
            segments_base_url: "",
            container: if subtitle_only {
                ContainerFormat::MpegTs
            } else {
                container
            },
            set: &set,
            durations: &durations,
            max_segment_duration: self.segment_conf.max_segment_duration,
            encryption: EncryptionMethod::None,
            iframes_only: false,
        })
        .map_err(crate::error::Error::new)
    }
}

impl Engine {
    pub fn dash_manifest_body(&self, route: &Route, asset: &Asset) -> Result<Vec<u8>> {
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        let embedded = asset.format.has_embedded_subtitles();
        let selection = &route.tokens.as_ref().expect("manifest has tokens").tracks;
        let selected = |kind: media::MediaType, number: u32| -> i32 {
            if number == 0 {
                return -1;
            }
            tracks
                .iter()
                .position(|t| {
                    t.media_info.media_type == kind && u64::from(t.index) + 1 == u64::from(number)
                })
                .map_or(-1, |i| i as i32)
        };
        let mut duration =
            super::timeline_total_millis(self.segment_conf.segment_duration, &tracks);
        if duration == 0
            && tracks
                .iter()
                .all(|t| t.media_info.media_type == media::MediaType::Subtitle)
        {
            duration = asset.duration_millis;
        }
        if matches!(asset.format, media::FormatId::MKV | media::FormatId::TS)
            || (asset.format == media::FormatId::MP4 && !asset.subtitle_docs.is_empty())
        {
            let av: Vec<_> = tracks
                .iter()
                .filter(|t| {
                    t.media_info.media_type == media::MediaType::Video
                        || t.media_info.media_type == media::MediaType::Audio
                })
                .collect();
            duration = super::timeline_total_millis(self.segment_conf.segment_duration, &av);
            if duration == 0 {
                let av: Vec<_> = asset
                    .tracks
                    .iter()
                    .filter(|t| {
                        t.media_info.media_type == media::MediaType::Video
                            || t.media_info.media_type == media::MediaType::Audio
                    })
                    .collect();
                duration = super::timeline_total_millis(self.segment_conf.segment_duration, &av);
            }
            if duration == 0 {
                duration = asset.duration_millis;
            }
        }
        let default_audio_track = selected(media::MediaType::Audio, selection.default_audio);
        let default_subtitle_track =
            selected(media::MediaType::Subtitle, selection.default_subtitle);
        let dt: Vec<_> = tracks
            .into_iter()
            .map(|track| {
                let raw = String::from_utf8_lossy(&track.media_info.tags.lang_str.0);
                let mut lang = raw.to_string();
                if track.media_info.media_type == media::MediaType::Subtitle {
                    let (short, _) = super::resolve_language(&raw, "");
                    if !short.is_empty() {
                        lang = short.into();
                    }
                }
                // A track that starts late (a shifted track, an empty edit)
                // ends at its offset plus its frames, and a Cues-loaded one with
                // its measured last frame; the manifest must reach it.
                let mut info = track.media_info.clone();
                let mut total_frames_duration = track.total_frames_duration;
                let end: u32 = super::timeline_total_millis(
                    self.segment_conf.segment_duration,
                    std::slice::from_ref(&track),
                )
                .try_into()
                .unwrap_or(u32::MAX);
                if track.first_frame_time_offset != 0 || track.last_frame_duration != 0 {
                    total_frames_duration += track.first_frame_time_offset;
                    info.duration_millis = end;
                } else if end != 0 {
                    // Not past the last segment a frame starts in: the server
                    // has none after it.
                    info.duration_millis = info.duration_millis.min(end);
                }
                crate::dash::Track {
                    info,
                    index: track.index,
                    rfc5646_lang: lang,
                    subtitle_token: if embedded
                        && track.media_info.media_type == media::MediaType::Subtitle
                    {
                        format!("t{}", u64::from(track.index) + 1)
                    } else {
                        String::new()
                    },
                    frames: track.frames,
                    total_frames_duration,
                    ..Default::default()
                }
            })
            .collect();
        let input = crate::dash::Input {
            media_type: media::MediaSetType::VOD,
            timing: media::ClipTiming {
                total_duration: duration,
                ..Default::default()
            },
            clips: vec![dt],
            default_audio_track,
            default_subtitle_track,
            ..Default::default()
        };
        crate::dash::build_mpd(
            &crate::dash::Config::default(),
            &self.segment_conf,
            "",
            &input,
        )
    }
}

impl Engine {
    pub fn ts_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        let index = route
            .tokens
            .as_ref()
            .expect("segment has tokens")
            .segment_index;
        let (tracks, mut sliced, kept) = self.segment_frames(route, lease, false, |_| Ok(()))?;
        let (src, base) = self.segment_samples(lease, &tracks, &mut sliced, kept.as_deref())?;
        let read = |f: &media::Frame| -> Result<&[u8]> { super::sample_frame(&src, base, f) };
        let input: Vec<_> = tracks
            .iter()
            .zip(sliced)
            .map(|(track, (frames, dts, _))| crate::mpegts::InTrack {
                info: track.media_info.clone(),
                frames,
                base: dts,
                read: Box::new(&read),
            })
            .collect();
        if input.is_empty() {
            return Err(super::not_found(
                "no matching streams were found, probably invalid segment index",
            ));
        }
        Ok((
            crate::mpegts::build_segment(&input, index)?,
            crate::hls::CONTENT_TYPE_TS,
        ))
    }

    pub fn webm_init_body(&self, route: &Route, asset: &Asset) -> Result<(Vec<u8>, &'static str)> {
        let tracks =
            super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        if tracks.len() != 1 {
            return Err(super::bad_request(format!(
                "got {} streams while only a single stream is supported",
                tracks.len()
            )));
        }
        let tokens = route.tokens.as_ref().expect("webm init has tokens");
        if tokens.clip_index != u32::MAX && tokens.clip_index != 0 {
            return Err(super::bad_request("invalid clip index"));
        }
        let track = &tracks[0];
        let typ = if track.media_info.media_type == media::MediaType::Video {
            "video/webm"
        } else {
            "audio/webm"
        };
        let directory = match route.proto {
            super::Proto::Hls => "hls",
            super::Proto::HlsFmp4 => "hlsfmp4",
            super::Proto::Dash => "dash",
        };
        let clip = if tokens.clip_index == u32::MAX {
            String::new()
        } else {
            format!("-c{}", u64::from(tokens.clip_index) + 1)
        };
        let name = if track.media_info.media_type == media::MediaType::Video {
            format!("-v{}", u64::from(track.index) + 1)
        } else if track.media_info.media_type == media::MediaType::Audio {
            format!("-a{}", u64::from(track.index) + 1)
        } else {
            String::new()
        };
        // The TrackUID in the init segment is a hash of these bytes, and an ID
        // can be non-UTF-8.
        let mut uri = format!("/local/{directory}/content/").into_bytes();
        uri.extend_from_slice(asset.id.as_bytes());
        uri.extend_from_slice(
            format!("/init{clip}{name}-x{}.webm", u64::from(tokens.version) + 1).as_bytes(),
        );
        let body = crate::webm::build_init_segment(&crate::webm::InitParams {
            track: track.clone(),
            track_uid: crate::webm::track_uid_from_uri_bytes(&uri),
        })
        .map_err(|e| super::bad_request(e.to_string()))?;
        Ok((body, typ))
    }

    pub fn webm_fragment_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<(Vec<u8>, &'static str)> {
        let (tracks, mut sliced, kept) = self.segment_frames(route, lease, false, |tracks| {
            if tracks.len() != 1 {
                return Err(super::bad_request(format!(
                    "got {} streams while only a single stream is supported",
                    tracks.len()
                )));
            }
            Ok(())
        })?;
        let track = &tracks[0];
        let typ = if track.media_info.media_type == media::MediaType::Video {
            "video/webm"
        } else {
            "audio/webm"
        };
        let (src, base) = self.segment_samples(lease, &tracks, &mut sliced, kept.as_deref())?;
        let [(frames, dts, _)]: [SlicedFrames; 1] =
            sliced.try_into().expect("one track, checked above");
        let read = |f: &media::Frame| -> Result<Vec<u8>> {
            Ok(super::sample_frame(&src, base, f)?.to_vec())
        };
        let body = crate::webm::assemble_fragment(&crate::webm::FragmentParams {
            track,
            frames: &frames,
            first_dts: dts,
            timescale: route.desc.timescale,
            read: &read,
        })?;
        Ok((body, typ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn video_track(first_offset: u64, keys: &[u32]) -> media::Track {
        let mut track = media::Track::default();
        track.media_info.media_type = media::MediaType::Video;
        track.media_info.timescale = 1000;
        track.first_frame_time_offset = first_offset;
        track.frames = keys
            .iter()
            .map(|&k| media::Frame {
                key_frame: k,
                duration: 1000,
                size: 1,
                ..Default::default()
            })
            .collect();
        track
    }

    #[test]
    fn key_frame_grid_none_after_leading_empty_edit() {
        let keys = [1, 0, 1, 0];
        assert!(key_frame_grid(&[video_track(0, &keys)]).is_some());
        assert!(key_frame_grid(&[video_track(500, &keys)]).is_none());
    }

    /// An open-GOP key decodes before its leading pictures, so before it
    /// shows. A segment is cut there, and the goal is met when the key shows.
    #[test]
    fn an_open_gop_key_meets_the_goal_that_it_shows_at() {
        let gops = |lead: u32| {
            let mut track = video_track(0, &[]);
            for gop in 0..4u32 {
                let lead = if gop == 0 { 0 } else { lead };
                for i in 0..100u32 {
                    // The key, its leading pictures, then the rest in order.
                    let delay = match i {
                        0 => lead * 40,
                        i if i <= lead => 0u32.wrapping_sub(40),
                        _ => 0,
                    };
                    track.frames.push(media::Frame {
                        key_frame: u32::from(i == 0),
                        duration: 40,
                        size: 1,
                        pts_delay: delay,
                        ..Default::default()
                    });
                }
            }
            // The first GOP is shorter by the lead: its end decodes later.
            track.frames.drain(1..=lead as usize);
            track
        };
        let source = crate::source::DirSource::new(String::from("."));
        let engine = Engine::new(Arc::new(source), 4000).unwrap();
        for (lead, want) in [
            (0, [(0, 4000), (4000, 8000), (8000, 12000), (12000, 16000)]),
            (3, [(0, 3880), (3880, 7880), (7880, 11880), (11880, 15880)]),
        ] {
            let track = gops(lead);
            let grid = key_frame_grid(&[track]);
            let total = want[3].1;
            let got = [0, 1, 2, 3].map(|i| engine.segment_range(total, i, grid.clone()).unwrap());
            assert_eq!(got, want, "{lead} leading pictures");
        }
    }

    #[test]
    fn empty_slice_sits_at_first_frame_at_or_after_start() {
        let track = video_track(0, &[1, 0, 1, 0]);
        // Frames start at 0, 1000, 2000, 3000. The slice [1500, 1900) holds none.
        let (frames, first_dts, _) = slice_frames(&track, 1500, 1900);
        assert!(frames.is_empty());
        assert_eq!(first_dts, 2000);
        // Past the end: the track's end.
        let (frames, first_dts, _) = slice_frames(&track, 9000, 9500);
        assert!(frames.is_empty());
        assert_eq!(first_dts, 4000);
        // A non-empty slice keeps its own first frame.
        let (frames, first_dts, _) = slice_frames(&track, 1000, 3000);
        assert_eq!(frames.len(), 2);
        assert_eq!(first_dts, 1000);
    }

    #[test]
    fn last_segment_end_unbounded_only_when_unaligned() {
        let engine = Engine::new(
            Arc::new(crate::source::DirSource::new(String::from("."))),
            4000,
        )
        .unwrap();
        let (_, end) = engine.segment_range(10_000, 2, None).unwrap();
        assert_eq!(end, u64::MAX);
        let (_, end) = engine
            .segment_range(
                10_000,
                2,
                Some(crate::segment::KeyFrames {
                    durations: vec![4000, 4000, 2000],
                    ..Default::default()
                }),
            )
            .unwrap();
        assert_ne!(end, u64::MAX);
    }
}
