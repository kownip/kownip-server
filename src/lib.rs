//! moss: the media server and API for libraries, metadata, accounts, playback
//! and watch state.
//!
//! The server began as a port of a Go implementation. Comments that cite
//! `internal/...`, `cmd/...` or `parity/...` paths point into that Go tree,
//! which was removed and is kept at the git tag `go-final` (read it with
//! `git show go-final:<path>`). Everything that every feature shares lives
//! in the `moss-platform` crate ([`moss_platform`]).
//!
//! Test and offline-development stand-ins live in the `kownip-mocks` crate
//! (`mocks/`, a dev-dependency only, which also builds the `kownip-mocks`
//! binary for `./dev offline`); product code must not use them.
#![deny(unsafe_code)]

pub mod app;
pub mod codes;
pub mod server;
pub mod tls;
