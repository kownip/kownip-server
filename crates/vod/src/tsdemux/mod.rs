//! Reader for MPEG transport streams as files: `.ts` (188-byte packets),
//! Blu-ray and AVCHD `.m2ts`/`.mts` (192), and 204-byte packets.
//!
//! # Design
//!
//! A transport stream has no index: nothing in it says where its pictures are,
//! how long it is or when it starts. So the file is read once from start to end
//! ([`Scanner`]), which makes the same frame tables the other containers have.
//! The engine keeps them in its index store under the file's version, as it does
//! for a whole-file Matroska parse, so a file is read in full once, when it is
//! probed, and not again when it plays. That read takes as long as the disk
//! needs for it (a 40 GB film from a gigabit share: 6 minutes); one that is
//! interrupted goes on where it was ([`Shelf`]).
//!
//! An on-demand file ([`File::on_demand`]) is refused ([`ERR_ON_DEMAND`]) before
//! that read, which would download all of it while a person waits. It needs a
//! reader that takes only parts of the file.
//!
//! Two other designs were set aside. A copy remuxed by ffmpeg takes the space of
//! the file again and needs ffmpeg for a file that every client can play. ffmpeg
//! as the only reader converts every play, and gives no exact seeking.
//!
//! - **Frames stay in the file.** A frame's bytes are spread over packets, with
//!   the packets of other streams between them. [`media::Frame`] holds the range
//!   from its first to its last byte, and [`media::Packing::Ts`] says how to take
//!   the frame out of that range. The writers get the same frames as from an MP4.
//! - **One clock.** Time stamps have 33 bits and start again after 26.5 hours, at
//!   a splice, or anywhere in a damaged recording. [`Clock`] puts all of them on
//!   one line. What it found is kept in the layout, so that ffmpeg, which reads
//!   the file itself for a conversion, gets the same line ([`TsInput`]).
//! - **One program.** The first program with a picture is the film; the streams
//!   of the others do not appear, not in ffmpeg's input either.
//! - **The content is hostile.** Every table has a limit, every loop takes bytes
//!   of the file, and what does not parse is skipped.
//!
//! [`File::on_demand`]: crate::source::File::on_demand
//! [`media::Frame`]: crate::media::Frame
//! [`media::Packing::Ts`]: crate::media::Packing::Ts

mod audio;
mod clock;
mod input;
mod packet;
mod psi;
mod scan;
mod shelf;
mod unpack;
mod video;

pub use clock::*;
pub use input::TsInput;
pub use packet::{identify, Part};
pub use scan::{start_at_first_video_frame, Scanned, Scanner, ERR_NO_STREAMS, ERR_ON_DEMAND};
pub use shelf::Shelf;
pub use unpack::*;

/// The clock of every time in a transport stream, in Hz.
pub const TIMESCALE: u32 = 90_000;
