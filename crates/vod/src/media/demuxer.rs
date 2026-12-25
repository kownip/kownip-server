use std::any::Any;

use super::{FormatId, ParseParams, Track, TrackArray};
use crate::error::Error;

sentinel!(
    /// The Rust spelling of VOD_AGAIN (vod/common.h).
    ///
    /// The reference's whole I/O model is built on it: a parser that needs more
    /// bytes stops mid-work, the caller performs the read, and the parser is
    /// re-entered. Both the metadata reader and every frame source must honour
    /// it. Anything that "just returns an error" where the C returns VOD_AGAIN
    /// is a bug, because the pipeline has no other way to resume.
    pub ERR_AGAIN, "video: need more data"
);

sentinel!(
    /// Mirrors VOD_NOT_FOUND from a demuxer's identification step: "this file
    /// is not mine", not a failure.
    pub ERR_NOT_THIS_FORMAT, "video: not this format"
);

sentinel!(
    /// A video or audio track is encrypted. vod has no key and cannot decrypt
    /// it, so the whole file is refused instead of serving bytes that no
    /// player can decode.
    pub ERR_PROTECTED, "video: copy-protected (encrypted) tracks are not supported"
);

/// Ports media_format_read_request_t (vod/media_format.h:320-324): what the
/// caller must read before calling back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadRequest {
    pub offset: u64,
    pub size: u64,
    pub flags: u32,
}

// Media read flags (vod/media_format.h:40-41).
pub const READ_FLAG_REALLOC_BUFFER: u32 = 0x1;
pub const READ_FLAG_ALLOW_EMPTY_READ: u32 = 0x2;

/// Ports media_base_metadata_t (vod/media_format.h:340-344): what a demuxer
/// keeps from the metadata phase to serve frame requests later.
pub trait BaseMetadata: Any + Send + Sync {
    /// The parsed tracks (metadata only, no frames) in the order the demuxer
    /// will emit them. The MP4 reader sorts video first when key-frame
    /// alignment is on (mp4_parser.c:3232-3236).
    fn tracks(&self) -> Vec<Track>;
    /// The "longest track wins" summary (mp4_parser.c:2980-2985).
    fn duration_and_timescale(&self) -> (u64, u32);
    fn as_any(&self) -> &dyn Any;
}

/// Ports the read_metadata half of media_format_t (vod/media_format.h:358-362):
/// it is fed successive buffers of the file and returns the metadata parts once
/// they are all present.
pub trait MetadataReader: Any + Send {
    /// Consumes the buffer starting at offset. It returns either
    /// `(parts, ReadRequest::default(), Ok)` when metadata parsing can proceed,
    /// or `(vec![], req, Err(ERR_AGAIN))` asking the caller for another read.
    fn read_metadata(
        &mut self,
        offset: u64,
        buf: &[u8],
    ) -> (Vec<Vec<u8>>, ReadRequest, Result<(), Error>);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// Mirrors media_format_t (vod/media_format.h:335-400).
///
/// Deviation: the C carries five raw function pointers plus clipper hooks; Rust
/// splits the same work into a trait with named methods and drops the clipper
/// (progressive-download) path, which we do not port.
pub trait Demuxer: Send + Sync {
    /// The FORMAT_ID_* value.
    fn id(&self) -> FormatId;
    /// The diagnostic name ("mp4", "mkv").
    fn name(&self) -> &'static str;

    /// Format identification: it inspects the first bytes and either accepts
    /// the file or returns ERR_NOT_THIS_FORMAT so the caller can try the next
    /// demuxer in the list (ngx_http_vod_identify_format,
    /// ngx_http_vod_module.c:1844).
    fn init_metadata_reader(
        &self,
        buf: &[u8],
        max_metadata_size: u64,
    ) -> Result<Box<dyn MetadataReader>, Error>;

    /// Turns metadata parts into tracks (mp4_parser_parse_basic_metadata,
    /// mkv_metadata_parse).
    fn parse_metadata(
        &self,
        p: &ParseParams,
        parts: Vec<Vec<u8>>,
    ) -> Result<Box<dyn BaseMetadata>, Error>;

    /// Materialises the frame table for the requested range. It may return
    /// ERR_AGAIN with a ReadRequest; `frame_data` is the buffer the caller
    /// filled in response (None on the first call).
    fn read_frames(
        &self,
        p: &ParseParams,
        base: &dyn BaseMetadata,
        seg: &dyn SegmenterConf,
        cache: &mut dyn ReadCacheState,
        frame_data: Option<&[u8]>,
    ) -> (TrackArray, ReadRequest, Result<(), Error>);
}

/// The slice of the segmenter the demuxers need (the C passes the whole
/// segmenter_conf_t into read_frames for align_to_key_frames and the
/// segmenter's own parse type, media_format.h:390-398).
pub trait SegmenterConf {
    fn align_to_key_frames(&self) -> bool;
    /// The extra parse flags the segmenter requires (FRAMES_DURATION,
    /// +FRAMES_IS_KEY when aligning) — see ngx_http_vod_init_parse_params_metadata.
    fn parse_type(&self) -> u32;
}

/// The frame-I/O planner's state (vod/input/read_cache.h): a ring of buffers
/// that frame sources serve data from.
pub trait ReadCacheState {
    /// Drops every buffered range.
    fn reset(&mut self);
}

/// Mirrors a media filter's process function (media_filter_t.process,
/// vod/hls/media_filter.h): the filter chain is applied both to write bytes
/// and, with a counting writer, to compute the exact output size (CONTEXT.md §3
/// Stage 5).
pub trait FrameProcessor {
    fn process_frame(&mut self, f: &super::Frame) -> Result<(), Error>;
}
