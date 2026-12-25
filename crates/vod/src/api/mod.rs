//! The supported embedding entry point: `Engine`, its options, the public DTOs
//! and the capability rules.
//!
//! This module is what a caller (moss)
//! uses: `Engine::new` returns an engine whose handler serves the same URL
//! grammar that the tests check.
pub use crate::source::{File, Id, Source};

pub use crate::source::ERR_NOT_FOUND;
pub use crate::verr::{
    ERR_FORBIDDEN, ERR_UNAUTHORIZED, ERR_UNSUPPORTED_CODEC, ERR_UNSUPPORTED_FORMAT,
};

/// The request and response values `Handler::handle` takes and returns.
pub use crate::httpx::{AuthorizerRequest, Headers, Request, Response};

/// How far before a seek target a client fetches the segmented subtitles
/// (`seg-K-tN.ass`, and `seg-K-tN.vtt` of a Cues-loaded Matroska file): a
/// segment holds the cues that start in it.
pub use crate::httpx::SUBTITLE_LOOKBACK_MS;

/// A request carries a context: the embedding server puts a cancelable child in
/// [`Request::context`] and cancels it when the client disconnects. See
/// [`Handler::handle`](engine::Handler::handle).
pub use crate::context::{CancelFunc, Context};

pub mod types;
pub use types::*;

pub mod capability;
pub use capability::*;

pub mod location;
pub use location::*;

pub mod probe;
pub use probe::*;

pub mod hwaccel;
pub use hwaccel::*;

pub mod engine;
pub use engine::*;

#[cfg(test)]
mod audio_transcode_tests;

#[cfg(test)]
mod capability_tests;

#[cfg(test)]
mod codec_honesty_tests;

#[cfg(test)]
mod late_ffmpeg_tests;

#[cfg(test)]
mod location_tests;

#[cfg(test)]
mod probe_tests;

#[cfg(test)]
mod types_tests;

#[cfg(test)]
mod transcode_wiring_tests;

#[cfg(test)]
mod engine_tests;

#[cfg(test)]
mod subtitle_serve_tests;
