//! Acquisition: finding, grabbing and importing releases. This module holds
//! the parts with I/O (indexers, clients, the database); the rules that judge
//! a release are pure and live in [`moss_release`]. Design:
//! `docs/downloaders.md`.
//!
//! - [`activity`]: what the clients say about open grabs now.
//! - [`rulefile`]: custom formats, quality profiles and quality definitions
//!   as files, also those of Sonarr and Radarr; and in
//!   [`rulefile::presets`]: ready-made quality profiles of a public guide.
//! - [`search`]: ask every enabled indexer, decide and rank what they list.
//! - [`delays`]: the delay profile: allowed protocols and how long a found
//!   release waits.
//! - [`holds`]: the releases that wait, and the job that takes them.
//! - [`live_rules`]: the age and size limits of every release.
//! - [`health`]: indexer back-off, limits and the search result cache.
//! - [`grab`]: send a release to a download client and record it.
//! - [`poll`]: follow open grabs, [`import`] what finished, put what failed on
//!   the [`blocklist`].
//! - [`requests`]: someone asks for a title; search, grab and follow it
//!   (routes in [`http`]).
//! - [`tags`]: tag checks and the rule that limits a title's indexers and
//!   clients.
//! - [`titles`]: search a film or episode of the library and grab the best
//!   release (title page searches and the `title-search` job).
//! - [`wanted`]: the timed `wanted-missing`, `wanted-cutoff` and `rss-sync`
//!   jobs.
#![deny(unsafe_code)]

pub mod activity;
pub mod blocklist;
mod built_formats;
pub mod client_redownload;
pub mod clients;
pub mod codes;
pub mod database_id;
pub mod delays;
pub mod downloaders;
pub mod grab;
pub mod grab_history;
mod grab_regroup;
pub mod health;
pub mod holds;
pub mod http;
pub mod import;
mod intact;
pub mod layout_reconcile;
pub mod live_rules;
pub mod naming;
pub mod outside_jobs;
pub mod poll;
pub mod quality;
pub mod redownload;
pub mod requests;
pub mod rulefile;
pub mod search;
pub mod stream_sources;
pub mod streams;
pub mod tags;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod titles;
pub mod usenet_check;
pub mod usenet_health;
pub mod usenet_release;
pub mod usenet_repair;
pub mod wanted;

#[cfg(test)]
mod client_dependents_tests;
#[cfg(test)]
mod deleted_title_tests;
#[cfg(test)]
mod health_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod mock_indexer_tests;
#[cfg(test)]
mod mock_sab_tests;
#[cfg(test)]
mod od_cold_start_tests;
#[cfg(test)]
mod rename_props;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod usenet_check_tests;
#[cfg(test)]
mod usenet_health_tests;
#[cfg(test)]
mod usenet_verify_tests;
#[cfg(test)]
mod wanted_tests;
