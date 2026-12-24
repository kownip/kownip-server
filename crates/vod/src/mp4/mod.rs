#[macro_use]
mod atoms;
mod reader;

pub use atoms::*;
pub use reader::*;

mod stsd;
mod tracks;

mod frames;

pub use frames::{parse_file, ParseOptions, DEFAULT_PARSE_TYPE};

#[cfg(test)]
mod reader_tests;

mod chapters;
pub use chapters::read_chapters;

mod init_segment;
mod stsd_synth;

mod writer;
pub use init_segment::build_init_segment;
pub use writer::*;

mod fragment;
pub use fragment::{build_fragment_header, fragment_size_bound, write_fragment};

#[cfg(test)]
mod limits_tests;

#[cfg(test)]
mod protected_tests;

#[cfg(test)]
pub(crate) mod build;

#[cfg(test)]
mod hostile_tests;
