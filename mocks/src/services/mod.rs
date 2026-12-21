//! The indexer and the download client on one server, with the routes that
//! control them: what the `kownip-mocks` binary serves on `--mocks-addr`,
//! and what a test starts with [`Mocks::start`].
//!
//! - `/newznab/...` and `/torznab/...`: the mock indexer ([`crate::indexer`]).
//!   Its NZB links point back at the address the client used, so the mock
//!   SABnzbd's `addurl` fetches them from this same server.
//! - `/sabnzbd/api`: the mock SABnzbd ([`crate::sabnzbd`]).
//! - `GET /__mocks/state`: the scenario, the seed, the indexer's behaviour
//!   and counters, and the downloads' behaviour, counts, scripted outcomes
//!   and jobs (paths relative to the complete folder), as JSON.
//! - `PUT /__mocks/scenario`: switches both mocks to another scenario. The
//!   body is a built-in name (`rate-limited`) or the TOML text of a scenario.
//!   The indexer's next answer follows it (its rate-limit windows start
//!   again); downloads added from then on follow it, those already added keep
//!   their plan. Answers the new state; a bad scenario is a 400 that says
//!   what is wrong, and nothing changes.
//! - `POST /__mocks/downloads/next`: the next download added ends as the JSON
//!   body says, whatever the scenario's shares: `{"outcome": "ok"}`,
//!   `{"outcome": "stall", "at": 0.5, "lasts_secs": 600}` (no `lasts_secs`:
//!   it never resumes), `{"outcome": "fail", "failure": "not_on_server" |
//!   "verify_failed" | "repair_failed" | "unpack_failed" | "password"}` or
//!   `{"outcome": "corrupt", "kind": "truncated" | "wrong_extension" |
//!   "sample_only" | "different_title" | "garbage"}`. Outcomes queue up in
//!   order. Answers the outcomes still queued.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::rejection::JsonRejection;
use axum::extract::State as AxumState;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::indexer::{self, Counters, IndexerBehaviour, IndexerTitle, MockIndexer};
use crate::sabnzbd::{
    self, Clock, CorruptKind, Counts, DownloadBehaviour, Failure, JobView, MediaSource, Outcome,
    Sabnzbd, Stall,
};
use crate::scenario::Scenario;

/// The seed when none is given: runs repeat by default.
pub const DEFAULT_SEED: u64 = 1;

/// The API key of the indexer and the download client when none is given.
/// Not a secret: it only opens the mocks.
pub const DEFAULT_API_KEY: &str = sabnzbd::DEFAULT_API_KEY;

/// What the mocks start with.
#[derive(Debug, Clone)]
pub struct Setup {
    /// The key of the indexer and of SABnzbd.
    pub api_key: String,
    /// What the indexer lists releases for.
    pub titles: Vec<IndexerTitle>,
    /// The seed of every random choice.
    pub seed: u64,
    /// The newest release's date, Unix seconds; `None` is now (whole
    /// minutes). Fixed in tests, so every answer repeats.
    pub anchor: Option<i64>,
    /// SABnzbd's complete folder, where finished downloads are written.
    pub complete_dir: PathBuf,
    /// The films a finished download gets.
    pub media: MediaSource,
    /// The downloads' clock.
    pub clock: Clock,
    pub scenario: Scenario,
}

impl Setup {
    /// [`DEFAULT_API_KEY`], no titles, [`DEFAULT_SEED`], dates up to now,
    /// tokio's clock, the `happy` scenario.
    pub fn new(complete_dir: impl Into<PathBuf>, media: MediaSource) -> Setup {
        Setup {
            api_key: DEFAULT_API_KEY.into(),
            titles: Vec::new(),
            seed: DEFAULT_SEED,
            anchor: None,
            complete_dir: complete_dir.into(),
            media,
            clock: Clock::tokio(),
            scenario: Scenario::happy(),
        }
    }
}

/// The mocks: the indexer, the download client and the scenario they
/// follow. Clones share them.
#[derive(Debug, Clone)]
pub struct Mocks {
    indexer: MockIndexer,
    sabnzbd: Sabnzbd,
    scenario: Arc<Mutex<Scenario>>,
    seed: u64,
}

/// The scenario, as the state shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScenarioState {
    pub name: String,
    pub description: String,
}

/// The indexer, as the state shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IndexerState {
    pub behaviour: IndexerBehaviour,
    pub counters: Counters,
    /// How many releases it lists.
    pub releases: usize,
}

/// The download client, as the state shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DownloadsState {
    pub behaviour: DownloadBehaviour,
    pub counts: Counts,
    /// Outcomes queued by `POST /__mocks/downloads/next`, not yet given.
    pub scripted: Vec<Outcome>,
    /// Every job in the order added; `storage` and `files` relative to the
    /// complete folder.
    pub jobs: Vec<JobView>,
}

/// `GET /__mocks/state`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State {
    pub scenario: ScenarioState,
    pub seed: u64,
    pub indexer: IndexerState,
    pub downloads: DownloadsState,
}

impl Mocks {
    pub fn new(setup: Setup) -> Mocks {
        let indexer = match setup.anchor {
            Some(anchor) => MockIndexer::new_at(&setup.api_key, setup.titles, setup.seed, anchor),
            None => MockIndexer::new(&setup.api_key, setup.titles, setup.seed),
        };
        indexer.set_behaviour(setup.scenario.indexer.clone());
        let mut config = sabnzbd::Config::new(setup.complete_dir, setup.media);
        config.api_key = setup.api_key;
        config.behaviour = setup.scenario.downloads.clone();
        config.seed = setup.seed;
        config.clock = setup.clock;
        Mocks {
            indexer,
            sabnzbd: Sabnzbd::new(config),
            scenario: Arc::new(Mutex::new(setup.scenario)),
            seed: setup.seed,
        }
    }

    pub fn indexer(&self) -> &MockIndexer {
        &self.indexer
    }

    pub fn sabnzbd(&self) -> &Sabnzbd {
        &self.sabnzbd
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The scenario in effect.
    pub fn scenario(&self) -> Scenario {
        self.scenario
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Switches both mocks to `scenario`: the indexer from its next answer,
    /// the download client for the jobs added from now on.
    pub async fn set_scenario(&self, scenario: Scenario) {
        self.indexer.set_behaviour(scenario.indexer.clone());
        self.sabnzbd.set_behaviour(scenario.downloads.clone()).await;
        *self
            .scenario
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = scenario;
    }

    /// The next download added that is not yet scripted ends as `outcome`.
    pub async fn next_download(&self, outcome: Outcome) {
        self.sabnzbd.next_download(outcome).await;
    }

    /// What `GET /__mocks/state` answers.
    pub async fn state(&self) -> State {
        let scenario = self.scenario();
        let complete = self.sabnzbd.complete_dir().to_path_buf();
        let relative = |p: PathBuf| {
            p.strip_prefix(&complete)
                .map_or(p.clone(), Path::to_path_buf)
        };
        let jobs = self
            .sabnzbd
            .jobs()
            .await
            .into_iter()
            .map(|mut job| {
                job.storage = job.storage.map(relative);
                job.files = job.files.into_iter().map(relative).collect();
                job
            })
            .collect();
        State {
            scenario: ScenarioState {
                name: scenario.name,
                description: scenario.description,
            },
            seed: self.seed,
            indexer: IndexerState {
                behaviour: self.indexer.behaviour(),
                counters: self.indexer.counters(),
                releases: self.indexer.releases().len(),
            },
            downloads: DownloadsState {
                behaviour: self.sabnzbd.behaviour().await,
                counts: self.sabnzbd.counts().await,
                scripted: self.sabnzbd.scripted().await,
                jobs,
            },
        }
    }

    /// Every route: the indexer, SABnzbd and the control routes.
    pub fn router(&self) -> Router {
        let control = Router::new()
            .route("/__mocks/state", get(get_state))
            .route("/__mocks/scenario", put(put_scenario))
            .route("/__mocks/downloads/next", post(post_next))
            .with_state(self.clone());
        Router::new()
            .merge(indexer::router(self.indexer.clone()))
            .merge(sabnzbd::router(self.sabnzbd.clone()))
            .merge(control)
    }

    /// Serves the mocks on a free port of 127.0.0.1 until the handle is
    /// dropped (tests).
    pub async fn start(self) -> RunningMocks {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind a local port for the mocks");
        let port = listener.local_addr().expect("local address").port();
        let app = self.router();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        RunningMocks {
            mocks: self,
            url: format!("http://127.0.0.1:{port}"),
            task,
        }
    }
}

/// The mocks served on a loopback port. Dropping it stops the server.
#[derive(Debug)]
pub struct RunningMocks {
    mocks: Mocks,
    url: String,
    task: tokio::task::JoinHandle<()>,
}

impl RunningMocks {
    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// moss's base URL for the Newznab feed (API path `/api`).
    pub fn newznab_url(&self) -> String {
        format!("{}/newznab", self.url)
    }

    /// moss's base URL for the Torznab feed (API path `/api`).
    pub fn torznab_url(&self) -> String {
        format!("{}/torznab", self.url)
    }

    /// moss's URL for the SABnzbd client (the API is `<url>/api`).
    pub fn sabnzbd_url(&self) -> String {
        format!("{}{}", self.url, sabnzbd::URL_BASE)
    }
}

impl std::ops::Deref for RunningMocks {
    type Target = Mocks;

    fn deref(&self) -> &Mocks {
        &self.mocks
    }
}

impl Drop for RunningMocks {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The body of `POST /__mocks/downloads/next`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum NextDownload {
    Ok,
    Stall {
        /// The part done when it stalls, 0 to 1.
        #[serde(default = "half")]
        at: f64,
        /// How long it stays at 0 bytes per second; none: for good.
        #[serde(default)]
        lasts_secs: Option<f64>,
    },
    Fail {
        failure: Failure,
    },
    Corrupt {
        kind: CorruptKind,
    },
}

fn half() -> f64 {
    0.5
}

impl NextDownload {
    /// The outcome it scripts.
    pub fn outcome(&self) -> Outcome {
        match *self {
            NextDownload::Ok => Outcome::Ok,
            NextDownload::Stall { at, lasts_secs } => Outcome::Stall(Stall {
                at: if at.is_finite() {
                    at.clamp(0.0, 1.0)
                } else {
                    0.5
                },
                lasts: lasts_secs.map(sabnzbd::secs),
            }),
            NextDownload::Fail { failure } => Outcome::Fail(failure),
            NextDownload::Corrupt { kind } => Outcome::Corrupt(kind),
        }
    }
}

fn bad_request(message: String) -> Response {
    (
        StatusCode::BAD_REQUEST,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message + "\n",
    )
        .into_response()
}

async fn get_state(AxumState(mocks): AxumState<Mocks>) -> Json<State> {
    Json(mocks.state().await)
}

async fn put_scenario(AxumState(mocks): AxumState<Mocks>, body: String) -> Response {
    match Scenario::from_body(&body) {
        Ok(scenario) => {
            mocks.set_scenario(scenario).await;
            Json(mocks.state().await).into_response()
        }
        Err(e) => bad_request(e.to_string()),
    }
}

async fn post_next(
    AxumState(mocks): AxumState<Mocks>,
    body: Result<Json<NextDownload>, JsonRejection>,
) -> Response {
    match body {
        Ok(Json(next)) => {
            mocks.next_download(next.outcome()).await;
            Json(serde_json::json!({"scripted": mocks.sabnzbd.scripted().await})).into_response()
        }
        Err(e) => bad_request(e.body_text()),
    }
}

#[cfg(test)]
mod tests;
