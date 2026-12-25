//! Container compression of a track's frames (Matroska ContentCompression).
use crate::error::Error;
use std::{borrow::Cow, io::Read};

sentinel!(
    /// A video or audio track uses a compression that vod cannot undo, so the
    /// whole file is refused instead of serving bytes that no player can
    /// decode.
    pub ERR_UNSUPPORTED_COMPRESSION, "video: this container compression is not supported"
);
sentinel!(pub ERR_UNPACK, "video: damaged compressed data");
sentinel!(pub ERR_UNPACK_LIMIT, "video: compressed data is over the size limit");

/// The largest unpacked frame.
pub const MAX_UNPACKED_FRAME: usize = 32 << 20;
/// The most unpacked bytes of one segment, over all its tracks.
pub const MAX_UNPACKED_SEGMENT: usize = 256 << 20;

/// How the stored bytes of each frame differ from the frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Packing {
    #[default]
    None,
    /// Every frame starts with these bytes, which are not stored.
    Strip(Vec<u8>),
    Zlib,
}

impl Packing {
    /// The frame whose stored bytes are `stored`. `ERR_UNPACK_LIMIT` when it
    /// is longer than `limit`, `ERR_UNPACK` when it does not inflate.
    pub fn unpack<'a>(&self, stored: &'a [u8], limit: usize) -> Result<Cow<'a, [u8]>, Error> {
        let frame = match self {
            Packing::None => Cow::Borrowed(stored),
            Packing::Strip(prefix) if prefix.len() + stored.len() <= limit => {
                Cow::Owned([prefix, stored].concat())
            }
            Packing::Strip(_) => return Err(ERR_UNPACK_LIMIT.clone()),
            Packing::Zlib => {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(stored)
                    .take(limit as u64 + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| Error::wrap(format!("{}: {e}", *ERR_UNPACK), &ERR_UNPACK))?;
                Cow::Owned(out)
            }
        };
        if frame.len() > limit {
            return Err(ERR_UNPACK_LIMIT.clone());
        }
        Ok(frame)
    }

    /// [`Packing::unpack`] for a subtitle block: a damaged one is empty, so it
    /// costs one cue and not the track. The only error is the limit.
    pub fn unpack_block(&self, stored: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
        match self.unpack(stored, limit) {
            Err(e) if e.is(&ERR_UNPACK) => Ok(Vec::new()),
            block => block.map(Cow::into_owned),
        }
    }
}
