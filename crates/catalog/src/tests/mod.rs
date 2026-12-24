//! The Go tests of `internal/catalog` and of `catalog/{browse, collections,
//! libraries}`, ported. One module per Go package:
//!
//! - [`store`][]: `internal/catalog` (the store's SQL and the title lists)
//! - [`browse`][]: `internal/catalog/browse` (the read endpoints and images)
//! - [`collections`][]: `internal/catalog/collections`
//! - [`libraries`][]: `internal/catalog/libraries`
//!
//! Everything they share lives here: fixtures that build a library, a title and
//! a file, raw SQL for rows a later step writes, and an in-process HTTP harness
//! that drives the axum router the way `httptest` drove Go's mux.

mod badges;
mod browse;
mod calendar;
mod collections;
mod guess_kind;
mod import;
mod libraries;
mod metadata_store;
mod probe_writers;
mod reads;
mod regroup;
mod step5_store;
mod store;
mod title_merge;

use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use super::*;
use moss_platform::db::{self, dbtest};
use moss_platform::timestamp::Timestamp;

use crate::testing::*;
