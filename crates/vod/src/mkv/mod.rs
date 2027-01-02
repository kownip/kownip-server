//! Matroska demuxing and codec helpers.
mod dts_derive;
mod first_frame;
mod hevc;

pub use dts_derive::derive_dts;
#[cfg(test)]
pub(crate) use dts_derive::dts_test_frame;
pub use first_frame::{derive_from_first_frame, first_frame_need, MAX_FIRST_FRAME};
pub use hevc::complete_hevc_config;

mod defs;
pub use defs::*;

mod lacing;
sentinel!(pub ERR_BAD_DATA, "mkv: bad data");
sentinel!(pub ERR_BAD_REQUEST, "mkv: bad request");
sentinel!(pub ERR_UNKNOWN_SEGMENT_SIZE, "mkv_get_file_layout: segment size is unknown");
mod reader;
pub use reader::{get_file_layout, get_file_layout_size, FileLayout, SectionPos};
mod frames;
pub use frames::parse_all;
pub(crate) use frames::LeadWalk;
/// Go's `ParseAll` returns the metadata alongside the tracks; its MKV
/// caller uses `read_offset` and the retained frame window to check that
/// every frame index stays inside the bytes that were actually read.
/// `parse_all` keeps the public shape the engine uses; this wrapper exposes
/// the two window fields without leaking the rest of `BaseMetadata`.
#[derive(Debug)]
pub struct ParsedAll {
    pub tracks: Vec<crate::media::Track>,
    /// Absolute file offset of the first byte of `frame_window`.
    pub read_offset: u64,
    /// The bytes the Cues-selected cluster walk retained.
    pub frame_window: Vec<u8>,
}
/// Parse a whole Matroska file and return the frame window as well.
pub fn parse_all_with_metadata(
    data: &[u8],
    params: &crate::media::ParseParams,
) -> Result<ParsedAll, crate::error::Error> {
    let md = frames::parse_all_impl(data, params, &reader::SourceTags::default())?;
    Ok(ParsedAll {
        tracks: md.tracks,
        read_offset: md.read_offset,
        frame_window: md.frame_window,
    })
}

mod window_stream;
pub use window_stream::WindowReader;
mod demuxer;
pub use demuxer::{CueIndex, CueWindow, Demuxer, MemoryReader, MkvBaseMetadata};
mod subtitle_reads;
pub(crate) use reader::language_id;
pub use reader::MetadataReader;
pub use subtitle_reads::SubtitleSource;
mod extras;
#[cfg(test)]
mod metadata_tests;
pub use extras::{read_extra, Attachment, Chapter, Extra, SimpleTag, Tag};
#[cfg(test)]
pub(crate) mod build;
#[cfg(test)]
mod c1_tests;
#[cfg(test)]
mod hostile_tests;
#[cfg(test)]
mod nocues_tests;
#[cfg(test)]
pub(crate) mod repack;
#[cfg(test)]
mod subtitle_tests;
