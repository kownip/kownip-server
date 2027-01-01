//! The in-house Usenet engine: provider connections, yEnc, NZB files, and seekable
//! reads over posted files and the stored members of RAR and 7z archives.
//!
//! Much of it is derived from InfiniDysk (MIT) and the
//! yEnc kernels from usenet-rs (MIT); each such file names its source, and the notices
//! are in the repository's `LICENSES/`. Other crates use only its public submodules
//! (`scripts/check-usenet-boundary.sh`).
#![deny(unsafe_code)]

pub mod archive;
pub mod layout;
pub mod nntp;
pub mod nzb;
pub mod password;
pub mod plan;
pub mod reader;
#[cfg(any(test, feature = "testing"))]
pub mod testkit;
pub mod unpack;
pub mod yenc;
