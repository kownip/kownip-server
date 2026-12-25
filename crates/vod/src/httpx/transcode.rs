//! Transcode routes (B6, plan §7.7 and §8; B6c for fMP4): the HLS master, the
//! media playlist, the init segment and the media segment of a -q URL.
use super::{Engine, Kind, Route};
use crate::codec;
use crate::error::{Error, Result};
use crate::media::{self, MediaType};
use crate::segment;
use crate::transcode::spec::{self, Spec};
use crate::transcode::{initcache, loopback, proc, session, store};
use std::sync::Arc;

const CONTENT_TYPE_TS: &str = "video/mp2t";
const CONTENT_TYPE_FMP4: &str = "video/mp4";
const AUDIO_BITRATE: u64 = 160_000;

/// Options for on-the-fly transcoding, from the CLI or an embedding caller.
#[derive(Clone, Debug, Default)]
pub struct TranscodeOptions {
    pub ffmpeg: String,
    pub storage: String,
    pub work_dir: String,
    pub cache_bytes: i64,
    pub max_concurrent: i64,
    pub hwaccel: String,
    pub hw_device: String,
    pub hw_decode: String,
    pub hw_max: i64,
    pub hw_prefer: String,
    pub logger: Option<session::Logger>,
}

pub struct TranscodeRuntime {
    pub manager: Arc<session::Manager>,
    pub loopback: Arc<loopback::Server>,
    pub cache: Arc<store::Cache>,
}

impl TranscodeRuntime {
    /// Closes the session manager first, so every ffmpeg run stops and its
    /// source lease is released, then the loopback listener, then the segment
    /// cache. Returns the manager's error.
    pub fn close(&self, ctx: &crate::context::Context) -> Option<Error> {
        let err = self.manager.close(ctx).err();
        let _ = self.loopback.close();
        let _ = self.cache.close();
        err
    }
}

impl Engine {
    /// enable_transcode wires the session manager, loopback listener and
    /// segment/init caches. Called once at startup, when -ffmpeg is set.
    pub fn enable_transcode(&mut self, o: &TranscodeOptions) -> Result<()> {
        let mut cfg = store::Config {
            ..Default::default()
        };
        match o.storage.as_str() {
            "" | "disk" => cfg.storage = "disk".into(),
            "memory" => cfg.storage = "memory".into(),
            other => {
                return Err(Error::new(format!(
                    "transcode storage {:?}: want disk or memory",
                    other
                )))
            }
        }
        if !o.work_dir.is_empty() {
            cfg.work_dir = std::path::PathBuf::from(&o.work_dir);
        }
        if o.cache_bytes > 0 {
            cfg.cache_bytes = o.cache_bytes;
        }
        let cache = Arc::new(store::Cache::new(cfg)?);
        let loopback = Arc::new(loopback::Server::new()?);
        let ffmpeg_version = detect_version(&o.ffmpeg);
        let scfg = session::Config {
            ffmpeg: o.ffmpeg.clone(),
            cache: Some(cache.clone()),
            inits: Some(Arc::new(initcache::Memory::default())),
            ffmpeg_version,
            max_concurrent: o.max_concurrent,
            preset: "veryfast".into(),
            starter: Some(proc::exec_starter()),
            loopback: Some(loopback.clone()),
            logger: o.logger.clone(),
            ..Default::default()
        };
        let manager = session::Manager::new(scfg)?;
        self.transcode = Some(TranscodeRuntime {
            manager,
            loopback,
            cache,
        });
        Ok(())
    }

    fn transcode_container(route: &Route) -> crate::hls::ContainerFormat {
        if route.proto == super::Proto::HlsFmp4 {
            crate::hls::ContainerFormat::Fmp4
        } else {
            crate::hls::ContainerFormat::MpegTs
        }
    }

    /// Where the first video frame is in the remux (`served_start_millis`), for
    /// any asset. A Cues-loaded one reads its first frames for it, once.
    fn served_start_ms(&self, lease: &super::AssetLease) -> Result<u64> {
        let asset = lease.asset();
        match &asset.mkv_lazy {
            Some(lazy) => Ok(lazy
                .timeline(&self.counters, lease.file(), self.ignore_edit_list)?
                .served_start_ms),
            None => Ok(super::served_start_millis(&asset.tracks)),
        }
    }

    fn transcode_plan(&self, route: &Route, lease: &super::AssetLease) -> Result<TranscodePlan> {
        let asset = lease.asset();
        let sp = match &route.tokens {
            Some(t) => match &t.transcode {
                Some(s) => s.clone(),
                None => return Err(super::not_found("no transcode spec in this request")),
            },
            None => return Err(super::not_found("no transcode spec in this request")),
        };
        let container = Self::transcode_container(route);
        if spec::fmp4_only(&sp.video_codec) && container != crate::hls::ContainerFormat::Fmp4 {
            return Err(super::not_found(format!(
                "{} is offered in fMP4 segments only",
                sp.video_codec
            )));
        }
        let masks = &route.tokens.as_ref().unwrap().tracks.masks;
        let (video, audio, subs) = transcode_selection(asset, masks);
        let Some(video) = video else {
            return Err(super::not_found(
                "no video stream was selected for transcoding",
            ));
        };
        if !video
            .media_info
            .video
            .as_ref()
            .is_some_and(|v| v.height != 0)
        {
            return Err(super::not_found(
                "no video stream was selected for transcoding",
            ));
        }
        if mask_any(&masks[MediaType::Audio.0 as usize]) && audio.is_none() {
            return Err(super::not_found("the selected audio stream does not exist"));
        }
        // A bare t asks for every subtitle track, which may be none; only a
        // numbered t must name a track that exists.
        let subtitle_mask = &masks[MediaType::Subtitle.0 as usize];
        if mask_any(subtitle_mask)
            && media::track_mask_get_set_bits(subtitle_mask) != media::MAX_TRACK_COUNT as u32
            && !mask_matches(asset, subtitle_mask, MediaType::Subtitle)
        {
            return Err(super::not_found(
                "the selected subtitle stream does not exist",
            ));
        }
        // An output that keeps the HDR format needs no tone mapping, but it
        // cannot carry a picture that is right only with its Dolby Vision RPU.
        let dovi = transcode_dovi(&video);
        let keeps_hdr = spec::keeps_hdr(&sp.video_codec);
        if keeps_hdr && dovi {
            return Err(super::not_found(
                "the Dolby Vision picture has no HDR10 layer to keep",
            ));
        }
        let hdr = !keeps_hdr && transcode_hdr(asset, &video);
        let mut hdr_ok = false;
        if let (true, Some(runtime)) = (hdr, &self.transcode) {
            let manager = &runtime.manager;
            manager
                .wait_tested(true)
                .map_err(|e| transcode_http_error(&e))?;
            hdr_ok = manager.hdr_ok(dovi);
        }
        if hdr_refused(hdr, hdr_ok) {
            return Err(super::not_found(
                "the video stream is HDR and no tone-mapping chain passed the probe",
            ));
        }
        let burn = transcode_burn_track(asset, sp.burn_subtitle)?;
        let audio_pos = audio.as_ref().map_or(-1, |t| t.container_index);
        let burn_pos = burn.as_ref().map_or(-1, |t| t.container_index);
        // The video drives the segments (the encoder cuts on its key frames, and
        // audio that runs on past its last frame stays in the last segment), so
        // the playlist ends where the video does in the encoder's output. Audio
        // that extends past it must not declare a segment the encoder never
        // writes.
        let source_start_ms = super::asset_presentation_origin_millis(asset);
        let total_ms = super::transcode_total_millis(
            self.segment_conf.segment_duration,
            source_start_ms,
            std::slice::from_ref(&video),
        );
        if total_ms == 0 {
            return Err(super::not_found(
                "the selected video stream has no duration",
            ));
        }
        let seg_ms = self.segment_conf.segment_duration;
        let key = session::StreamKey {
            id: crate::source::Id::new(route.id.as_slice()),
            version: asset_version(asset),
            spec: sp.clone(),
            video_pos: video.container_index,
            audio_pos,
            burn_pos,
            src_width: video.media_info.video.as_ref().unwrap().width as i64,
            src_height: video.media_info.video.as_ref().unwrap().height as i64,
            src_codec: codec::track_name(video.media_info.codec_id).into(),
            fps: frame_rate(&video),
            segment_ms: seg_ms,
            duration_ms: total_ms,
            source_start_ms,
            served_start_ms: if container == crate::hls::ContainerFormat::Fmp4 {
                self.served_start_ms(lease)?
            } else {
                0
            },
            source_cut: asset.tracks.iter().any(|t| t.edit_cut),
            fmp4: container == crate::hls::ContainerFormat::Fmp4,
            hdr,
            dovi,
            ..Default::default()
        };
        Ok(TranscodePlan {
            token: sp.token(),
            spec: sp,
            total_ms,
            seg_ms,
            video,
            audio,
            subs,
            key,
            container,
        })
    }

    /// stream_plan is the plan of whichever stream the route names: the audio
    /// rendition of a -qa URL, or the video transcode of a -q one.
    fn stream_plan(&self, route: &Route, lease: &super::AssetLease) -> Result<StreamPlan> {
        if route
            .tokens
            .as_ref()
            .is_some_and(|t| t.audio_transcode.is_some())
        {
            let plan = self.audio_transcode_plan(route, lease)?;
            return Ok(StreamPlan {
                key: plan.key,
                total_ms: plan.total_ms,
                seg_ms: plan.seg_ms,
                fmp4: true,
            });
        }
        let plan = self.transcode_plan(route, lease)?;
        let fmp4 = plan.container == crate::hls::ContainerFormat::Fmp4;
        Ok(StreamPlan {
            key: plan.key,
            total_ms: plan.total_ms,
            seg_ms: plan.seg_ms,
            fmp4,
        })
    }

    /// audio_transcode_plan resolves the one selected audio track and builds
    /// the session key. Only total_ms, seg_ms, token and key of the plan are
    /// meaningful: there is no video, burn-in or subtitle in an audio stream.
    fn audio_transcode_plan(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<AudioTranscodePlan> {
        let asset = lease.asset();
        let sp = match &route.tokens {
            Some(t) => match &t.audio_transcode {
                Some(s) => s.clone(),
                None => return Err(super::not_found("no audio transcode spec in this request")),
            },
            None => return Err(super::not_found("no audio transcode spec in this request")),
        };
        let masks = &route.tokens.as_ref().unwrap().tracks.masks;
        let (_, audio, _) = transcode_selection(asset, masks);
        let Some(audio) = audio else {
            return Err(super::not_found("the selected audio stream does not exist"));
        };
        let source_start_ms = super::asset_presentation_origin_millis(asset);
        let total_ms = super::transcode_total_millis(
            self.segment_conf.segment_duration,
            source_start_ms,
            std::slice::from_ref(&audio),
        );
        if total_ms == 0 {
            return Err(super::not_found(
                "the selected audio stream has no duration",
            ));
        }
        let seg_ms = self.segment_conf.segment_duration;
        let key = session::StreamKey {
            id: crate::source::Id::new(route.id.as_slice()),
            version: asset_version(asset),
            audio: sp,
            video_pos: -1,
            audio_pos: audio.container_index,
            burn_pos: -1,
            segment_ms: seg_ms,
            duration_ms: total_ms,
            source_start_ms,
            served_start_ms: self.served_start_ms(lease)?,
            source_cut: asset.tracks.iter().any(|t| t.edit_cut),
            fmp4: true,
            ..Default::default()
        };
        Ok(AudioTranscodePlan {
            token: route
                .tokens
                .as_ref()
                .unwrap()
                .audio_transcode
                .as_ref()
                .unwrap()
                .audio_token(),
            key,
            total_ms,
            seg_ms,
            audio,
        })
    }

    /// audio_master_body builds the master: the remux video variant and
    /// subtitle renditions as the request's other tokens select them, plus the
    /// converted audio as the AUDIO rendition.
    pub fn audio_master_body(&self, route: &Route, lease: &super::AssetLease) -> Result<Vec<u8>> {
        let asset = lease.asset();
        use crate::hls;
        let plan = self.audio_transcode_plan(route, lease)?;
        // The remux tracks come from the same request with the audio mask
        // cleared: the source audio (DTS, TrueHD) is replaced by the converted
        // rendition, and serve_tracks would otherwise refuse or list it.
        let mut rest = route.clone();
        rest.tokens.as_mut().unwrap().tracks.masks[MediaType::Audio.0 as usize] =
            Default::default();
        let tracks =
            super::serve_tracks(&rest, asset.format, &asset.tracks, &asset.subtitle_offer())?;
        if !tracks
            .iter()
            .any(|t| t.media_info.media_type == MediaType::Video)
        {
            return Err(super::not_found("no video stream was selected"));
        }
        let container = hls::ContainerFormat::Fmp4;
        let mut served = super::hls_tracks(asset, &tracks);
        let segments_ms = self.measure_segments(asset, &tracks, container, &mut served)?;
        self.offer_iframes(asset, &tracks, &segments_ms, &mut served);
        let mut ht: Vec<Option<hls::Track>> = served.into_iter().map(Some).collect();
        ht.push(Some(audio_rendition_track(asset, &plan, route)));
        // The converted audio is its own playlist, so the master must not mux
        // it into the video variant: force the video-only variant plus AUDIO
        // group.
        let conf = hls::Config {
            force_unmuxed: true,
            ..Default::default()
        };
        let tokens = route.tokens.as_ref().unwrap();
        hls::build_master_playlist(&hls::MasterParams {
            conf: &conf,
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
            default_audio: 0,
            default_subtitle: tokens.tracks.default_subtitle as i32,
            segments_ms: &segments_ms,
            rate_window_ms: self.segment_conf.segment_duration / 2,
        })
        .map_err(Error::new)
    }

    /// audio_index_body builds the audio rendition's media playlist on the
    /// fixed encoder grid.
    pub fn audio_index_body(&self, route: &Route, lease: &super::AssetLease) -> Result<Vec<u8>> {
        let asset = lease.asset();
        use crate::hls;
        let plan = self.audio_transcode_plan(route, lease)?;
        let audio = audio_rendition_track(asset, &plan, route);
        let durations = transcode_durations(plan.total_ms, plan.seg_ms);
        let body = hls::build_index_playlist(&hls::IndexParams {
            conf: &hls::Config::default(),
            base_url: "",
            segments_base_url: "",
            container: hls::ContainerFormat::Fmp4,
            set: &hls::PlaylistSet {
                tracks: vec![Some(hls::Track {
                    media_type: MediaType::Audio,
                    index: audio.index,
                    codec_id: audio.codec_id,
                    codec_name: audio.codec_name,
                    transcode_token: plan.token.clone(),
                    ..Default::default()
                })],
                media_type_vod: true,
                presentation_end: true,
                ..Default::default()
            },
            durations: &durations,
            max_segment_duration: self.segment_conf.max_segment_duration,
            encryption: hls::EncryptionMethod::None,
            iframes_only: false,
        })
        .map_err(Error::new)?;
        // Reading the playlist is watching: keep the stream's runs alive.
        if let Some(rt) = &self.transcode {
            rt.manager.touch(plan.key.clone());
        }
        Ok(body)
    }

    /// The audio rendition beside a converted video, for a master that names
    /// both specs: the remux's own playlist of the track (a copy), or the
    /// converted one's.
    fn transcode_audio_rendition(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<Option<crate::hls::Track>> {
        let asset = lease.asset();
        let tokens = route.tokens.as_ref().expect("a transcode has tokens");
        let Some(audio) = &tokens.audio_transcode else {
            return Ok(None);
        };
        if !audio.is_copy() {
            let plan = self.audio_transcode_plan(route, lease)?;
            return Ok(Some(audio_rendition_track(asset, &plan, route)));
        }
        let mut remux = route.clone();
        let tokens = remux.tokens.as_mut().expect("a transcode has tokens");
        (tokens.transcode, tokens.audio_transcode) = (None, None);
        for typ in [MediaType::Video, MediaType::Subtitle] {
            tokens.tracks.masks[typ.0 as usize] = Default::default();
        }
        tokens.tracks.default_subtitle = 0;
        let offer = asset.subtitle_offer();
        let tracks = super::serve_tracks(&remux, asset.format, &asset.tracks, &offer)?;
        super::hls_tracks(asset, &tracks)
            .into_iter()
            .next()
            .map(Some)
            .ok_or_else(|| super::not_found("the selected audio stream does not exist"))
    }

    pub fn transcode_master_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<Vec<u8>> {
        let asset = lease.asset();
        use crate::hls;
        // Audio with its own playlist is not in the video's.
        let mut video_route = route.clone();
        if let Some(tokens) = video_route
            .tokens
            .as_mut()
            .filter(|t| t.audio_transcode.is_some())
        {
            tokens.tracks.masks[MediaType::Audio.0 as usize] = Default::default();
        }
        let plan = self.transcode_plan(&video_route, lease)?;
        let src_w = plan.video.media_info.video.as_ref().unwrap().width as i64;
        let src_h = plan.video.media_info.video.as_ref().unwrap().height as i64;
        let (out_w, out_h) = spec::output_size(src_w, src_h, plan.spec.max_height);
        let mut bandwidth = plan.spec.max_bitrate_bps;
        if bandwidth == 0 {
            bandwidth = spec::default_bitrate(out_h);
        }
        if plan.audio.is_some() {
            bandwidth += AUDIO_BITRATE;
        }
        bandwidth = (bandwidth * 11).div_ceil(10);

        let mut codecs = spec::codecs_attr(&plan.spec.video_codec, out_h, plan.audio.is_some());
        let rendition = self.transcode_audio_rendition(route, lease)?;
        if let Some(audio) = &rendition {
            bandwidth += u64::from(audio.bitrate) * 11 / 10;
            codecs.push(',');
            codecs.push_str(&audio.codec_name);
        }
        let mut video =
            hls::track_from_media_info(&plan.video.media_info, plan.video.index, &codecs, false);
        video.width = out_w as u16;
        video.height = out_h as u16;
        video.bitrate = bandwidth as u32;
        video.avg_bitrate = 0;
        video.key_frame_bitrate = 0;
        video.bandwidth_override = bandwidth;
        video.codecs_override = codecs;
        if !spec::keeps_hdr(&plan.spec.video_codec) {
            video.transfer_chr = 1;
        }
        video.is_dovi = false;
        video.transcode_token = plan.token.clone();
        let mut tracks = vec![Some(video)];

        if let Some(audio) = &plan.audio {
            let mut at =
                hls::track_from_media_info(&audio.media_info, audio.index, "mp4a.40.2", false);
            at.bitrate = 0;
            at.avg_bitrate = 0;
            at.transcode_token = plan.token.clone();
            tracks.push(Some(at));
        }
        let force_unmuxed = rendition.is_some();
        tracks.extend(rendition.map(Some));
        // dt<N> marks a listed subtitle rendition the default, as on the
        // remux master.
        let default_subtitle = route.tokens.as_ref().unwrap().tracks.default_subtitle;
        if default_subtitle > 0
            && !plan
                .subs
                .iter()
                .any(|t| u64::from(t.index) + 1 == u64::from(default_subtitle))
        {
            return Err(super::bad_request(format!(
                "default subtitle track {default_subtitle} does not exist"
            )));
        }
        for sub in &plan.subs {
            let mut st = hls::track_from_media_info(
                &sub.media_info,
                sub.index,
                &sub.media_info.codec_name,
                asset.format == media::FormatId::MKV,
            );
            st.forced = sub.forced;
            st.sdh = sub.is_sdh();
            st.embedded_subtitle = embedded_subtitle_asset(asset);
            st.transcode_token = plan.token.clone();
            tracks.push(Some(st));
        }
        hls::build_master_playlist(&hls::MasterParams {
            conf: &hls::Config {
                force_unmuxed,
                ..Default::default()
            },
            base_url: "",
            media_uri: "",
            tracks: &tracks,
            container: plan.container,
            sample_aes_cenc: false,
            closed_captions_set: false,
            closed_captions: &[],
            media_type_vod: true,
            is_live_event: false,
            clip_count: 1,
            audio_filtering_needed: false,
            has_multi_sequences: false,
            default_audio: 0,
            default_subtitle: default_subtitle as i32,
            segments_ms: &[],
            rate_window_ms: 0,
        })
        .map_err(Error::new)
    }

    pub fn transcode_index_body(
        &self,
        route: &Route,
        lease: &super::AssetLease,
    ) -> Result<Vec<u8>> {
        let asset = lease.asset();
        use crate::hls;
        let (sel_video, sel_audio, _subs) =
            transcode_selection(asset, &route.tokens.as_ref().unwrap().tracks.masks);
        if sel_video.is_none() && sel_audio.is_none() {
            // A subtitle rendition of a transcoded stream: the cues are the
            // remux's, the grid is the encoder's (plan D4).
            let tracks =
                super::serve_tracks(route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
            if tracks.is_empty()
                || !tracks
                    .iter()
                    .all(|t| t.media_info.media_type == MediaType::Subtitle)
            {
                return Err(super::not_found(
                    "no video stream was selected for transcoding",
                ));
            }
            let total = transcode_grid_total(self.segment_conf.segment_duration, asset);
            if total == 0 {
                return Err(super::not_found(
                    "no video stream was found for the transcode grid",
                ));
            }
            let mut ht = super::hls_tracks(asset, &tracks)
                .into_iter()
                .map(Some)
                .collect::<Vec<_>>();
            for t in ht.iter_mut().flatten() {
                t.transcode_token = route
                    .tokens
                    .as_ref()
                    .and_then(|t| t.transcode.as_ref())
                    .map(|s| s.token())
                    .unwrap_or_default();
            }
            let durations = transcode_durations(total, self.segment_conf.segment_duration);
            let body = hls::build_index_playlist(&hls::IndexParams {
                conf: &hls::Config::default(),
                base_url: "",
                segments_base_url: "",
                container: hls::ContainerFormat::MpegTs,
                set: &hls::PlaylistSet {
                    tracks: ht,
                    media_type_vod: true,
                    presentation_end: true,
                    ..Default::default()
                },
                durations: &durations,
                max_segment_duration: self.segment_conf.max_segment_duration,
                encryption: hls::EncryptionMethod::None,
                iframes_only: false,
            })
            .map_err(Error::new)?;
            return Ok(body);
        }
        let plan = self.transcode_plan(route, lease)?;
        let mut tracks = vec![Some(hls::Track {
            media_type: MediaType::Video,
            index: plan.video.index,
            codec_id: media::CodecId::AVC,
            codec_name: "avc1".into(),
            transcode_token: plan.token.clone(),
            ..Default::default()
        })];
        if let Some(audio) = &plan.audio {
            tracks.push(Some(hls::Track {
                media_type: MediaType::Audio,
                index: audio.index,
                codec_id: media::CodecId::AAC,
                codec_name: "mp4a.40.2".into(),
                transcode_token: plan.token.clone(),
                ..Default::default()
            }));
        }
        let durations = transcode_durations(plan.total_ms, plan.seg_ms);
        let body = hls::build_index_playlist(&hls::IndexParams {
            conf: &hls::Config::default(),
            base_url: "",
            segments_base_url: "",
            container: plan.container,
            set: &hls::PlaylistSet {
                tracks,
                media_type_vod: true,
                presentation_end: true,
                ..Default::default()
            },
            durations: &durations,
            max_segment_duration: self.segment_conf.max_segment_duration,
            encryption: hls::EncryptionMethod::None,
            iframes_only: false,
        })
        .map_err(Error::new)?;
        if let Some(rt) = &self.transcode {
            rt.manager.touch(plan.key.clone());
        }
        Ok(body)
    }

    /// Produces segment N-1 and returns its bytes. The third element is the
    /// media window the segment covers; the init segment has none.
    ///
    /// The wait resolves with the error of the request's context when a
    /// client goes away, while the run it started keeps going for the reaper.
    /// The opener deliberately detaches: the run's lease outlives the request
    /// that started it.
    pub fn transcode_segment_body(
        self: &Arc<Self>,
        request: &super::Request,
        route: &Route,
        lease: &super::AssetLease,
        init: bool,
    ) -> Result<(Vec<u8>, &'static str, (u64, u64))> {
        let ctx = request.context();
        let rt = match &self.transcode {
            Some(rt) => rt,
            None => return Err(super::not_found("transcoding is not enabled")),
        };
        let route_file = route.tokens.as_ref().map(|t| t.segment_index).unwrap_or(0);
        let mut plan = self.stream_plan(route, lease)?;
        let opener = {
            let engine = self.clone();
            let id = plan.key.id.clone();
            Arc::new(move |open_ctx: &crate::context::Context| {
                let lease = engine.load_asset_id(&open_ctx.without_cancel(), &id)?;
                let file = lease.file_arc();
                let mod_time = lease.asset().mod_time;
                Ok((
                    file,
                    mod_time,
                    Box::new(move || drop(lease)) as Box<dyn FnOnce() + Send>,
                ))
            }) as session::Opener
        };
        if init {
            if !plan.fmp4 {
                return Err(super::not_found(
                    "transcode: an MPEG-TS stream has no init segment",
                ));
            }
            let filler = Filler::new(request, CONTENT_TYPE_FMP4, true);
            let mut bytes = rt
                .manager
                .init(
                    ctx,
                    &request.viewer,
                    request.start_ms,
                    plan.key.clone(),
                    opener,
                    &|| filler.send(),
                )
                .map_err(|e| transcode_http_error(&e))?;
            if filler.sent() {
                bytes.drain(..ftyp_len(&bytes));
            }
            return Ok((bytes, CONTENT_TYPE_FMP4, (0, 0)));
        }
        let wanted_fmp4 = route.kind == Kind::HlsFmp4;
        if wanted_fmp4 != plan.fmp4 {
            return Err(super::not_found(
                "transcode: this is not this stream's segment kind",
            ));
        }
        let ct = if wanted_fmp4 {
            CONTENT_TYPE_FMP4
        } else {
            CONTENT_TYPE_TS
        };
        let filler = Filler::new(request, ct, false);
        let mut seg = rt
            .manager
            .segment(
                ctx,
                &request.viewer,
                plan.key.clone(),
                opener,
                route_file as i64,
                &|| filler.send(),
            )
            .map_err(|e| transcode_http_error(&e))?;
        let mut body = Vec::with_capacity(seg.size().max(0) as usize);
        use std::io::Read;
        seg.read_to_end(&mut body)
            .map_err(|e| Error::new(e.to_string()))?;
        plan.key.intent.clear();
        // The window is the fixed encoder grid the playlist declares, never the
        // source track's own segmentation: segment k covers [k*D, (k+1)*D)
        // clamped to the stream's total.
        let window = transcode_window(plan.total_ms, plan.seg_ms, route_file).unwrap_or((0, 0));
        Ok((body, ct, window))
    }
}

/// What a slow conversion sends before its segment ([`super::OnWait`]): bytes
/// that every player skips.
struct Filler<'a> {
    request: &'a super::Request,
    content_type: &'static str,
    init: bool,
    sent: std::cell::Cell<bool>,
}

impl<'a> Filler<'a> {
    /// An empty `free` box.
    const FREE: &'static [u8] = b"\0\0\0\x08free";
    /// AVPlayer refuses an init segment that does not begin with this box.
    const FTYP: &'static [u8] = b"\0\0\0\x18ftypiso6\0\0\x02\0iso6mp41";

    fn new(request: &'a super::Request, content_type: &'static str, init: bool) -> Self {
        Filler {
            request,
            content_type,
            init,
            sent: false.into(),
        }
    }
    fn sent(&self) -> bool {
        self.sent.get()
    }
    fn send(&self) {
        let Some(on_wait) = &self.request.on_wait else {
            return;
        };
        let piece = if self.content_type == CONTENT_TYPE_TS {
            // A null packet.
            let mut packet = vec![0xff; 188];
            packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
            packet
        } else if self.init && !self.sent() {
            Self::FTYP.to_vec()
        } else {
            Self::FREE.to_vec()
        };
        self.sent.set(true);
        on_wait(super::waiting_response(self.content_type, piece));
    }
}

/// The length of the `ftyp` box that `init` begins with.
fn ftyp_len(init: &[u8]) -> usize {
    match init {
        [a, b, c, d, b'f', b't', b'y', b'p', ..] => {
            (u32::from_be_bytes([*a, *b, *c, *d]) as usize).min(init.len())
        }
        _ => 0,
    }
}

fn detect_version(ffmpeg: &str) -> String {
    let out = std::process::Command::new(ffmpeg)
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
        Err(_) => String::new(),
    }
}

pub struct TranscodePlan {
    spec: Spec,
    token: String,
    key: session::StreamKey,
    total_ms: u64,
    seg_ms: u64,
    video: media::Track,
    audio: Option<media::Track>,
    subs: Vec<media::Track>,
    container: crate::hls::ContainerFormat,
}

/// The mean frame rate, or the nominal one when the frame table is not loaded.
fn frame_rate(video: &media::Track) -> f64 {
    let info = &video.media_info;
    if !video.frames.is_empty() && video.total_frames_duration > 0 {
        return video.frames.len() as f64 * f64::from(info.timescale)
            / video.total_frames_duration as f64;
    }
    let (scale, frame) = (info.timescale, info.min_frame_duration);
    media::frame_rate_milli(scale, frame, info.frame_duration_ns) as f64 / 1000.0
}

/// AudioTranscodePlan is everything one -qa audio rendition request needs:
/// the one selected audio track, the fixed segment grid and the session key
/// every runner shares. The video of the master is the ordinary remux.
pub struct AudioTranscodePlan {
    token: String,
    key: session::StreamKey,
    total_ms: u64,
    seg_ms: u64,
    audio: media::Track,
}

/// StreamPlan is the part of a plan the segment and init routes need,
/// whichever stream the route names: the audio rendition of a -qa URL, or the
/// video transcode of a -q one.
struct StreamPlan {
    key: session::StreamKey,
    total_ms: u64,
    seg_ms: u64,
    fmp4: bool,
}

/// audioRenditionTrack is the master's view of the converted track: the output
/// codec and channels, not the source's, and the -qa token in its URLs.
fn audio_rendition_track(
    asset: &super::Asset,
    plan: &AudioTranscodePlan,
    route: &Route,
) -> crate::hls::Track {
    let sp = route
        .tokens
        .as_ref()
        .unwrap()
        .audio_transcode
        .as_ref()
        .unwrap();
    let mut t = crate::hls::track_from_media_info(
        &plan.audio.media_info,
        plan.audio.index,
        "mp4a.40.2",
        asset.format == media::FormatId::MKV,
    );
    t.codec_id = media::CodecId::AAC;
    t.codec_name = "mp4a.40.2".into();
    if sp.codec == "eac3" {
        t.codec_id = media::CodecId::EAC3;
        t.codec_name = "ec-3".into();
    }
    t.channels = sp.channels as u16;
    t.bitrate = sp.bitrate_bps as u32;
    t.avg_bitrate = 0;
    t.transcode_token = plan.token.clone();
    t
}

fn transcode_selection(
    asset: &super::Asset,
    masks: &[media::TrackMask; media::MEDIA_TYPE_COUNT],
) -> (
    Option<media::Track>,
    Option<media::Track>,
    Vec<media::Track>,
) {
    let (mut video, mut audio) = (None, None);
    let mut subs = Vec::new();
    for (i, t) in asset.tracks.iter().enumerate() {
        let mt = t.media_info.media_type;
        if !media::track_mask_is_bit_set(&masks[mt.0 as usize], t.index) {
            continue;
        }
        match mt {
            MediaType::Video if video.is_none() => video = Some(t.clone()),
            MediaType::Audio if audio.is_none() => audio = Some(t.clone()),
            MediaType::Subtitle if text_subtitle(asset, i) => subs.push(t.clone()),
            _ => {}
        }
    }
    (video, audio, subs)
}

fn text_subtitle(asset: &super::Asset, i: usize) -> bool {
    if asset.tracks[i].media_info.media_type != MediaType::Subtitle {
        return false;
    }
    if asset.subtitle.is_some() {
        return asset.tracks[i].media_info.codec_id == media::CodecId::WebVTT;
    }
    super::SubtitleOffer::offers(&asset.subtitle_offer(), i)
}

fn embedded_subtitle_asset(asset: &super::Asset) -> bool {
    asset.format == media::FormatId::MKV || asset.format == media::FormatId::MP4
}

fn mask_any(m: &media::TrackMask) -> bool {
    m.iter().any(|w| *w != 0)
}

fn mask_matches(asset: &super::Asset, m: &media::TrackMask, mt: MediaType) -> bool {
    asset
        .tracks
        .iter()
        .any(|t| t.media_info.media_type == mt && media::track_mask_is_bit_set(m, t.index))
}

fn transcode_burn_track(asset: &super::Asset, number: i64) -> Result<Option<media::Track>> {
    if number == 0 {
        return Ok(None);
    }
    for t in &asset.tracks {
        if t.media_info.media_type != MediaType::Subtitle || t.index as i64 + 1 != number {
            continue;
        }
        match t.media_info.codec_id {
            media::CodecId::PGS | media::CodecId::VobSub => return Ok(Some(t.clone())),
            _ => {
                return Err(super::not_found(format!(
                    "subtitle {} cannot be burned in; only pgs and vobsub are supported",
                    number
                )))
            }
        }
    }
    Err(super::not_found(format!(
        "the burn-in subtitle {} does not exist",
        number
    )))
}

/// An HDR source is refused only when no tone-mapping chain passed the probe
/// (`hdr_ok` false). With a passing chain it goes on to the session, which
/// picks the chain per stream.
fn hdr_refused(hdr: bool, hdr_ok: bool) -> bool {
    hdr && !hdr_ok
}

fn transcode_hdr(asset: &super::Asset, t: &media::Track) -> bool {
    let Some(v) = &t.media_info.video else {
        return false;
    };
    if v.needs_dovi_decoder() {
        return true;
    }
    let chr = crate::codec::track_transfer(asset.format, &t.media_info);
    chr == 16 || chr == 18
}

/// Whether the source's picture is right only with its Dolby Vision RPU
/// applied.
fn transcode_dovi(t: &media::Track) -> bool {
    t.media_info
        .video
        .as_ref()
        .is_some_and(|v| v.needs_dovi_decoder())
}

pub(super) fn asset_version(asset: &super::Asset) -> String {
    // `size-mtime_nanos-inode` on unix. It is part of every StreamKey, so of
    // the transcode stream hash and the init-cache key.
    asset.version.clone()
}

/// The total of the fixed transcode grid of `asset`'s video, for the subtitle
/// renditions of a transcoded stream: the same grid as the video's
/// ([`Engine::transcode_plan`]), so both list the same segments.
pub(super) fn transcode_grid_total(segment_ms: u64, asset: &super::Asset) -> u64 {
    asset
        .tracks
        .iter()
        .find(|t| t.media_info.media_type == MediaType::Video)
        .map(|t| {
            super::transcode_total_millis(
                segment_ms,
                super::asset_presentation_origin_millis(asset),
                std::slice::from_ref(t),
            )
        })
        .unwrap_or(0)
}

/// The media time segment k covers on the fixed transcode grid, `[k*D,
/// (k+1)*D)` clamped to `total_ms`. `None` means k is not a segment of the
/// stream.
pub fn transcode_window(total_ms: u64, segment_ms: u64, k: u32) -> Option<(u64, u64)> {
    if segment_ms == 0 || u64::from(k) >= total_ms.div_ceil(segment_ms) {
        return None;
    }
    let start = u64::from(k) * segment_ms;
    let end = (start + segment_ms).min(total_ms);
    Some((start, end))
}

pub(crate) fn transcode_durations(total_ms: u64, seg_ms: u64) -> segment::SegmentDurations {
    let n = ((total_ms - 1) / seg_ms + 1) as u32;
    let mut d = segment::SegmentDurations {
        timescale: 1000,
        segment_count: n,
        duration: total_ms,
        ..Default::default()
    };
    if n > 1 {
        d.items.push(segment::SegmentDurationItem {
            segment_index: 0,
            repeat_count: n - 1,
            duration: seg_ms,
            ..Default::default()
        });
    }
    d.items.push(segment::SegmentDurationItem {
        segment_index: n - 1,
        repeat_count: 1,
        duration: total_ms - (n as u64 - 1) * seg_ms,
        ..Default::default()
    });
    d
}

/// transcodeHTTPError maps the session Manager's sentinels onto plan §8.
fn transcode_http_error(err: &Error) -> Error {
    if err.is(&session::ERR_BUSY) {
        return super::retryable(503, 5, "transcode: concurrency cap reached");
    }
    if err.is(&session::ERR_TIMEOUT) {
        return super::retryable(503, 2, "transcode: segment not ready in time");
    }
    if session::untested_part(err).is_some() {
        return super::retryable(503, 2, "transcode: ffmpeg is still being tested");
    }
    if err.is(&session::ERR_ENCODER) {
        return super::bad_gateway(format!("transcode: encoder failed: {}", err.message()));
    }
    if err.is(&session::ERR_PAST_END) {
        return super::not_found("transcode: segment is past the end of the output");
    }
    if err.is(&session::ERR_HDR_UNAVAILABLE) {
        return super::not_found("transcode: no tone-mapping chain for the HDR source");
    }
    if err.is(&session::ERR_CODEC_UNAVAILABLE) {
        return super::not_found("transcode: this server has no hardware encoder for the codec");
    }
    if err.is(&session::ERR_CLOSED) {
        return super::unavailable("transcode: manager is closed");
    }
    err.clone()
}

#[cfg(test)]
mod hdr_rule_tests {
    use super::hdr_refused;

    /// An HDR source is refused only without a passing tone-map chain; an SDR
    /// source is never refused here. This is the rule the port had dropped,
    /// which refused every HDR source whatever the probe found.
    #[test]
    fn hdr_is_refused_only_without_a_passing_chain() {
        assert!(
            hdr_refused(true, false),
            "HDR with no chain must be refused"
        );
        assert!(
            !hdr_refused(true, true),
            "HDR with a passing chain must go on to the session"
        );
        assert!(!hdr_refused(false, false), "SDR is never refused here");
        assert!(!hdr_refused(false, true), "SDR is never refused here");
    }
}
