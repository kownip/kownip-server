//! A mock Newznab and Torznab indexer: the API moss's indexer client
//! (`crates/download/src/indexer/`) sends to and reads, checked against that
//! client and the two specifications
//! (<https://newznab.readthedocs.io/en/latest/misc/api.html>,
//! <https://torznab.github.io/spec-1.3-draft/>), not against memory of a
//! particular indexer.
//!
//! One [`MockIndexer`] serves both protocols from one catalogue: Newznab
//! (Usenet) under `/newznab/` and Torznab (torrents) under `/torznab/`. Each
//! has `api` (`t=caps`, `search`, `movie`, `tvsearch`; `search` without `q` is
//! the RSS list of the newest releases) and a file link: `getnzb/<guid>.nzb`
//! and `download/<guid>.torrent`. moss's base URL for it is
//! `<url>/newznab` or `<url>/torznab` with the API path `/api`.
//!
//! The releases come from the [`IndexerTitle`]s it is given: several
//! realistic names per film, episode and season, and the edge cases a real
//! indexer lists ([`Edge`]). They are fixed by the seed, so a run repeats.
//! The answers can be made slow, failing or limited at run time with
//! [`IndexerBehaviour`] ([`MockIndexer::set_behaviour`]); [`Counters`] say what
//! was asked and what was refused.
//!
//! Time is tokio time: under `#[tokio::test(start_paused = true)]` a held
//! answer or a rate-limit window costs no real time.

mod catalogue;
mod feed;
mod serve;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::rng::Rng;
use catalogue::Catalogue;

pub(crate) use catalogue::{is_word_char, scene_name};
pub use catalogue::{Edge, MockRelease};
pub use serve::{router, RunningIndexer};

/// How long an answer the timeout knob holds back waits: just past the 60
/// seconds moss's indexer client waits for one call
/// (`moss_download::indexer::client::REQUEST_TIMEOUT`; a moss test checks
/// that this stays longer).
pub const TIMEOUT_HOLD: Duration = Duration::from_secs(61);

/// The page size when the behaviour sets none: what most Newznab servers
/// allow (`<limits max="100" default="100"/>`).
pub const DEFAULT_PAGE: u32 = 100;

/// Which feed protocol a request came in on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// Usenet: `.nzb` files, `newznab:attr`.
    Newznab,
    /// Torrents: `.torrent` files and magnet links, `torznab:attr`.
    Torznab,
}

impl Protocol {
    /// The path the protocol is served under, without slashes.
    pub fn path(self) -> &'static str {
        match self {
            Protocol::Newznab => "newznab",
            Protocol::Torznab => "torznab",
        }
    }
}

/// A film or a show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleKind {
    /// A film: releases of the whole film.
    Movie,
    /// A show: releases of single episodes and of whole seasons.
    Show,
}

/// One title the indexer lists releases for. Plain data: the seed catalogue
/// or a test makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexerTitle {
    /// Film or show.
    pub kind: TitleKind,
    /// The title as TMDB gives it (`Spider-Man: Far From Home`); release names
    /// are made from it as scene groups write them.
    pub title: String,
    /// The year of release or first air; 0 when unknown (a film's
    /// release names then carry no year).
    pub year: u32,
    /// The TMDB id (`tmdbid`).
    pub tmdb_id: Option<u32>,
    /// The TVDB id of a show (`tvdbid`).
    pub tvdb_id: Option<u32>,
    /// The IMDb id, `tt` and digits (`imdbid`).
    pub imdb_id: Option<String>,
    /// The runtime of the film or of one episode, in minutes; 0 for the
    /// usual one (110 for a film, 45 for an episode). Sizes follow it.
    pub runtime_minutes: u32,
    /// A show's seasons: `(season number, episode count)`.
    pub seasons: Vec<(u32, u32)>,
}

impl IndexerTitle {
    /// A film.
    pub fn movie(title: impl Into<String>, year: u32, tmdb_id: u32) -> IndexerTitle {
        IndexerTitle {
            kind: TitleKind::Movie,
            title: title.into(),
            year,
            tmdb_id: Some(tmdb_id),
            tvdb_id: None,
            imdb_id: None,
            runtime_minutes: 0,
            seasons: Vec::new(),
        }
    }

    /// A show with `seasons` as `(season number, episode count)`.
    pub fn show(
        title: impl Into<String>,
        year: u32,
        tvdb_id: u32,
        seasons: &[(u32, u32)],
    ) -> IndexerTitle {
        IndexerTitle {
            kind: TitleKind::Show,
            title: title.into(),
            year,
            tmdb_id: None,
            tvdb_id: Some(tvdb_id),
            imdb_id: None,
            runtime_minutes: 0,
            seasons: seasons.to_vec(),
        }
    }

    /// With an IMDb id (`tt0096895`).
    pub fn with_imdb(mut self, imdb_id: impl Into<String>) -> IndexerTitle {
        self.imdb_id = Some(imdb_id.into());
        self
    }

    /// With a TMDB id (for a show).
    pub fn with_tmdb(mut self, tmdb_id: u32) -> IndexerTitle {
        self.tmdb_id = Some(tmdb_id);
        self
    }

    /// With a runtime in minutes (of one episode, for a show).
    pub fn with_runtime(mut self, minutes: u32) -> IndexerTitle {
        self.runtime_minutes = minutes;
        self
    }

    fn runtime(&self) -> u32 {
        match (self.runtime_minutes, self.kind) {
            (0, TitleKind::Movie) => 110,
            (0, TitleKind::Show) => 45,
            (m, _) => m,
        }
    }
}

/// A limit of `calls` API requests per `window_secs` seconds, in fixed
/// windows that start at the first request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CallLimit {
    /// The requests a window allows.
    pub calls: u32,
    /// The window, in seconds.
    pub window_secs: u64,
}

/// How the indexer answers. [`Default`] is the happy path: every knob off.
/// Shares are chances from 0 to 1, rolled per request with the seeded random
/// source.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct IndexerBehaviour {
    /// Added to every answer, in milliseconds.
    pub latency_ms: u64,
    /// Up to this much more, chosen per request, in milliseconds.
    pub jitter_ms: u64,
    /// The share of requests not answered within the client's timeout: the
    /// answer waits [`TIMEOUT_HOLD`].
    pub timeout_share: f64,
    /// The share of requests answered with an HTTP 5xx.
    pub server_error_share: f64,
    /// HTTP 429 with `Retry-After` (the seconds left in the window) once
    /// API requests pass this limit.
    pub rate_limit: Option<CallLimit>,
    /// Newznab error 500 "Request limit reached" (HTTP 200) once API
    /// requests pass this limit.
    pub request_limit: Option<CallLimit>,
    /// Every search lists nothing.
    pub empty: bool,
    /// The share of XML answers (caps and searches) that are not valid XML or
    /// not the document asked for.
    pub malformed_share: f64,
    /// Results per page: caps say `<limits max=.. default=..>` with it and a
    /// search lists at most this many from `offset`. `None`: [`DEFAULT_PAGE`].
    pub page_size: Option<u32>,
}

impl IndexerBehaviour {
    fn page(&self) -> u32 {
        self.page_size.unwrap_or(DEFAULT_PAGE).max(1)
    }
}

/// What the indexer was asked and what it refused, since it started.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Counters {
    /// API requests by `t=` (`caps`, `search`, `movie`, `tvsearch`; `""`
    /// when there was none), counted before any knob or check.
    pub requests: BTreeMap<String, u64>,
    /// `.nzb` and `.torrent` requests.
    pub downloads: u64,
    /// HTTP 429 answers.
    pub rate_limited: u64,
    /// Newznab error 500 ("Request limit reached") answers.
    pub request_limited: u64,
    /// HTTP 5xx answers.
    pub server_errors: u64,
    /// Answers held for [`TIMEOUT_HOLD`].
    pub timeouts: u64,
    /// Malformed answers.
    pub malformed: u64,
    /// Refused API keys (missing or wrong).
    pub auth_errors: u64,
}

impl Counters {
    /// Every API request.
    pub fn api_calls(&self) -> u64 {
        self.requests.values().sum()
    }

    /// API requests with `t=<function>`.
    pub fn requests_for(&self, function: &str) -> u64 {
        self.requests.get(function).copied().unwrap_or(0)
    }
}

/// A fixed window of a [`CallLimit`].
#[derive(Debug, Default)]
struct Window {
    start: Option<tokio::time::Instant>,
    calls: u32,
}

impl Window {
    /// Counts one call at `now`; the time left in the window when the call
    /// passes the limit.
    fn hit(&mut self, limit: CallLimit, now: tokio::time::Instant) -> Option<Duration> {
        let length = Duration::from_secs(limit.window_secs);
        let start = match self.start {
            Some(start) if now.duration_since(start) < length => start,
            _ => {
                self.calls = 0;
                self.start = Some(now);
                now
            }
        };
        self.calls = self.calls.saturating_add(1);
        (self.calls > limit.calls).then(|| length.saturating_sub(now.duration_since(start)))
    }
}

#[derive(Debug)]
struct State {
    behaviour: IndexerBehaviour,
    rng: Rng,
    counters: Counters,
    rate_window: Window,
    request_window: Window,
}

#[derive(Debug)]
struct Inner {
    api_key: String,
    catalogue: Catalogue,
    state: Mutex<State>,
}

/// The mock indexer's state: its catalogue, behaviour, key and counters.
/// Cheap to clone; clones share everything.
#[derive(Debug, Clone)]
pub struct MockIndexer {
    inner: Arc<Inner>,
}

impl MockIndexer {
    /// An indexer for `titles` that takes `api_key`, its releases and
    /// choices fixed by `seed`, posted up to now.
    pub fn new(api_key: impl Into<String>, titles: Vec<IndexerTitle>, seed: u64) -> MockIndexer {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        // Whole minutes, so two indexers made in the same minute list the
        // same dates.
        MockIndexer::new_at(api_key, titles, seed, now - now.rem_euclid(60))
    }

    /// As [`MockIndexer::new`], with the newest post dated at most
    /// `anchor` (Unix seconds): every answer is then fixed.
    pub fn new_at(
        api_key: impl Into<String>,
        titles: Vec<IndexerTitle>,
        seed: u64,
        anchor: i64,
    ) -> MockIndexer {
        let root = Rng::new(seed);
        MockIndexer {
            inner: Arc::new(Inner {
                api_key: api_key.into(),
                catalogue: Catalogue::build(titles, &root.fork("releases"), anchor),
                state: Mutex::new(State {
                    behaviour: IndexerBehaviour::default(),
                    rng: root.fork("behaviour"),
                    counters: Counters::default(),
                    rate_window: Window::default(),
                    request_window: Window::default(),
                }),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        // A panicking test thread leaves the counters as they were.
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The API key it takes.
    pub fn api_key(&self) -> &str {
        &self.inner.api_key
    }

    /// How it answers now.
    pub fn behaviour(&self) -> IndexerBehaviour {
        self.state().behaviour.clone()
    }

    /// Answers with `behaviour` from the next request on. The rate-limit
    /// windows start again.
    pub fn set_behaviour(&self, behaviour: IndexerBehaviour) {
        let mut state = self.state();
        state.behaviour = behaviour;
        state.rate_window = Window::default();
        state.request_window = Window::default();
    }

    /// What it was asked and refused so far.
    pub fn counters(&self) -> Counters {
        self.state().counters.clone()
    }

    /// Every release, newest first.
    pub fn releases(&self) -> &[MockRelease] {
        self.inner.catalogue.releases()
    }

    /// The release with `guid`.
    pub fn release(&self, guid: &str) -> Option<&MockRelease> {
        self.inner.catalogue.release(guid)
    }

    /// The titles it lists releases for.
    pub fn titles(&self) -> &[IndexerTitle] {
        self.inner.catalogue.titles()
    }

    /// Serves it on a free port of 127.0.0.1 until the handle is dropped.
    pub async fn start(self) -> RunningIndexer {
        serve::start(self).await
    }
}
