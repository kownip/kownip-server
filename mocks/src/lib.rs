//! kownip-mocks: stand-ins for the outside services moss talks to, for tests
//! and for offline development. It is never in the product: workspace packages
//! take it only as a dev-dependency, and `scripts/check-mock-boundary.sh` (run
//! by `make check`) fails on any other kind of dependency, on a feature that
//! turns it on, and on a moss dependency tree that names it. The
//! `kownip-mocks` binary (`src/main.rs`) serves the same fakes to a local moss
//! for `./dev offline`.
#![deny(unsafe_code)]
//!
//! - [`http`]: a fake HTTP server that records requests (indexers, download
//!   clients).
//! - [`indexer`]: a mock Newznab and Torznab indexer.
//! - [`oidc`]: a fake outside OpenID Connect provider (sign-in tests).
//! - [`tmdb`]: a fake TMDB and TVDB API (also served by the `kownip-mocks`
//!   binary).
//! - [`sabnzbd`]: a mock SABnzbd whose downloads move on a clock.
//! - [`scenario`]: named behaviours of the indexer and SABnzbd together
//!   (`mocks/scenarios/*.toml`).
//! - [`seed`]: the indexer's titles and the downloads' films from the seed
//!   catalogue and media cache.
//! - [`services`]: the indexer and SABnzbd on one server with the
//!   `/__mocks/` control routes (the binary's `--mocks-addr`).
//! - [`vod`]: a canned in-memory vod engine.

pub mod http;
pub mod indexer;
pub mod oidc;
pub mod rng;
pub mod sabnzbd;
pub mod scenario;
pub mod seed;
pub mod services;
pub mod tmdb;
pub mod vod;
