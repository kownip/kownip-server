//! Shared infrastructure, mirroring Go's `internal/platform`.
//!
//! Each module names the Go package it replaces. [`timestamp`] and
//! [`schedule`] are the time types and recurrence rules everything above uses.
#![deny(unsafe_code)]

pub mod api;
pub mod background;
pub mod changes;
pub mod common_words;
pub mod config;
pub mod db;
#[cfg(any(test, feature = "testing"))]
pub mod golden;
pub mod http;
pub mod identity;
pub mod languagecode;
pub mod live;
pub mod logging;
pub mod logs;
pub mod machine;
pub mod metrics;
pub mod paths;
pub mod random;
pub mod ratelimit;
pub mod registry;
pub mod schedule;
pub mod sealed;
pub mod secrets;
pub mod server_key;
pub mod server_values;
#[cfg(any(test, feature = "testing"))]
pub mod testlog;
pub mod timestamp;
pub mod title_case;

/// The `User-Agent` moss sends to indexers, download clients and outside
/// sign-in providers. Some indexers (NZBgeek) refuse a request without one.
pub const USER_AGENT: &str = concat!("kownip/", env!("CARGO_PKG_VERSION"));
