//! A mock SABnzbd: the API that moss's adapter (`crates/download/src/sabnzbd.rs`)
//! uses, at `/sabnzbd/api`, over downloads that move on a clock.
//!
//! Checked against SABnzbd 4.5's own code (`sabnzbd/api.py`, `interface.py`,
//! `postproc.py`, `newsunpack.py`) and its API page, not against the adapter
//! alone: the answers are SABnzbd's, so the adapter can be wrong about them.
//!
//! - **Calls:** `version`, `auth`, `get_config` (with `section` and
//!   `keyword`), `get_cats`, `addurl` (the mock fetches the NZB), `addfile`
//!   (multipart, field `name` or `nzbfile`), `queue` (list, and `name=delete`,
//!   `pause`, `resume`), `history` (list, and `name=delete`), `pause`,
//!   `resume`, `change_cat`, `status`/`fullstatus`. Every call but `version`
//!   and `auth` needs the API key: a missing or wrong one is SABnzbd's
//!   `403` with `API Key Required` or `API Key Incorrect` as plain text.
//!   Any other mode is `{"status": false, "error": "not implemented"}`.
//! - **Jobs:** a job is named by its NZB's `<meta type="name">`, else the
//!   `nzbname` it was added with, else the file name of its URL or upload.
//!   It waits in the queue (`Queued`), downloads (`Downloading`: `mbleft`,
//!   the speed and the time left move), is checked (`Verifying`), repaired
//!   (`Repairing`) and unpacked (`Extracting`), then is `Completed` or
//!   `Failed`. Pausing a job, or the queue, stops it while it is in the
//!   queue; post-processing does not pause, as in SABnzbd. Jobs download side
//!   by side, each at its own speed (SABnzbd downloads one at a time; the
//!   mock does not need the order).
//! - **Outcomes:** each job is ok, stalls (0 bytes per second for a while,
//!   then goes on or never does), fails at a step with SABnzbd's own message,
//!   or completes with corrupt files (see [`CorruptKind`]). Scripted outcomes
//!   ([`Sabnzbd::next_download`]) go first, in order; then the shares of the
//!   [`DownloadBehaviour`] pick, with a random source forked per job by its
//!   id from the mock's seed, so the same seed and the same calls give the
//!   same run.
//! - **Files:** a completed job writes its file into
//!   `<complete_dir>/<category folder>/<job name>/`, from the
//!   [`MediaSource`] (a hard link, a copy where links fail), and the history
//!   gives that folder as `storage`. A deleted job's files stay, as in
//!   SABnzbd.
//! - **Time:** nothing sleeps. A job's state is worked out from the
//!   [`Clock`] when it is read: a manual clock in tests (a "30 minute"
//!   download is one `advance` call, exact), tokio's clock scaled by
//!   `--speed` in the binary.

mod api;
mod behaviour;
mod clock;
mod job;
mod media;
mod nzb;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

pub use api::router;
pub(crate) use behaviour::secs;
pub use behaviour::{
    CorruptKind, DownloadBehaviour, Failure, Outcome, Shares, Stall, StallShare, Step,
};
pub use clock::Clock;
pub use job::JobState;
pub use media::{MediaFile, MediaSource};

use crate::rng::Rng;
use job::{Job, Phase, Plan};

/// The version the mock says it is.
pub const VERSION: &str = "4.5.1";

/// The path prefix the mock serves under: a moss client's URL base.
pub const URL_BASE: &str = "/sabnzbd";

/// The API key of a [`Config::new`].
pub const DEFAULT_API_KEY: &str = "0123456789abcdef0123456789abcdef";

/// A SABnzbd category: its name and its folder (relative to the complete
/// folder, or absolute; empty is the complete folder itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    pub dir: String,
}

impl Category {
    pub fn new(name: &str, dir: &str) -> Category {
        Category {
            name: name.into(),
            dir: dir.into(),
        }
    }
}

/// What a mock SABnzbd starts with.
#[derive(Debug, Clone)]
pub struct Config {
    pub api_key: String,
    /// SABnzbd's complete folder (`misc.complete_dir`).
    pub complete_dir: PathBuf,
    /// The categories; the first is the default (`*`), which a job added
    /// with an unknown category gets.
    pub categories: Vec<Category>,
    pub media: MediaSource,
    pub behaviour: DownloadBehaviour,
    /// The seed of every random choice.
    pub seed: u64,
    pub clock: Clock,
}

impl Config {
    /// [`DEFAULT_API_KEY`], the categories `*` (the complete folder),
    /// `movies`, `tv` and `kownip` (folders of their names), the default
    /// behaviour, seed 0 and tokio's clock.
    pub fn new(complete_dir: impl Into<PathBuf>, media: MediaSource) -> Config {
        Config {
            api_key: DEFAULT_API_KEY.into(),
            complete_dir: complete_dir.into(),
            categories: vec![
                Category::new("*", ""),
                Category::new("movies", "movies"),
                Category::new("tv", "tv"),
                Category::new("kownip", "kownip"),
            ],
            media,
            behaviour: DownloadBehaviour::default(),
            seed: 0,
            clock: Clock::tokio(),
        }
    }
}

/// One job, as a test or `GET /__mocks/state` sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobView {
    pub nzo_id: String,
    pub name: String,
    pub category: String,
    pub state: JobState,
    pub outcome: Outcome,
    pub size_bytes: u64,
    pub done_bytes: u64,
    pub speed_bytes_per_sec: f64,
    /// Downloading at 0 bytes per second for a stall.
    pub stalled: bool,
    /// Paused on its own.
    pub paused: bool,
    /// The folder of a completed job.
    pub storage: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub fail_message: Option<String>,
}

/// How many jobs are in each state, and how many were added and deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub queued: usize,
    pub downloading: usize,
    pub paused: usize,
    /// Of `downloading`, those stalled.
    pub stalled: usize,
    pub verifying: usize,
    pub repairing: usize,
    pub extracting: usize,
    pub completed: usize,
    pub failed: usize,
    pub added: u64,
    pub deleted: u64,
}

/// What does not change while the mock runs.
#[derive(Debug)]
struct Fixed {
    api_key: String,
    complete_dir: PathBuf,
    categories: Vec<Category>,
    media: MediaSource,
    clock: Clock,
    /// Unix seconds when the mock started.
    started_unix: f64,
    http: reqwest::Client,
}

/// What changes.
#[derive(Debug)]
struct Inner {
    behaviour: DownloadBehaviour,
    scripted: VecDeque<Outcome>,
    rng: Rng,
    /// Jobs added so far (names the next id).
    added: u64,
    deleted: u64,
    queue_paused: bool,
    jobs: Vec<Job>,
    /// Unix seconds when each finished job was first seen finished, by id.
    finished: std::collections::HashMap<String, u64>,
}

/// A mock SABnzbd: the state behind [`router`], and the handle a test
/// scripts and reads it with. Clones share it.
#[derive(Debug, Clone)]
pub struct Sabnzbd {
    fixed: Arc<Fixed>,
    inner: Arc<tokio::sync::Mutex<Inner>>,
}

impl Sabnzbd {
    pub fn new(config: Config) -> Sabnzbd {
        let started_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let mut categories = config.categories;
        if categories.first().is_none_or(|c| c.name != "*") {
            categories.insert(0, Category::new("*", ""));
        }
        Sabnzbd {
            fixed: Arc::new(Fixed {
                api_key: config.api_key,
                complete_dir: config.complete_dir,
                categories,
                media: config.media,
                clock: config.clock,
                started_unix,
                http: reqwest::Client::builder()
                    .no_proxy()
                    .build()
                    .unwrap_or_default(),
            }),
            inner: Arc::new(tokio::sync::Mutex::new(Inner {
                behaviour: config.behaviour,
                scripted: VecDeque::new(),
                rng: Rng::new(config.seed),
                added: 0,
                deleted: 0,
                queue_paused: false,
                jobs: Vec::new(),
                finished: Default::default(),
            })),
        }
    }

    pub fn api_key(&self) -> &str {
        &self.fixed.api_key
    }

    pub fn complete_dir(&self) -> &Path {
        &self.fixed.complete_dir
    }

    pub fn clock(&self) -> &Clock {
        &self.fixed.clock
    }

    /// Replaces the behaviour; jobs added from now on follow it.
    pub async fn set_behaviour(&self, behaviour: DownloadBehaviour) {
        self.inner.lock().await.behaviour = behaviour;
    }

    /// The behaviour in effect.
    pub async fn behaviour(&self) -> DownloadBehaviour {
        self.inner.lock().await.behaviour.clone()
    }

    /// Makes the next job added that is not yet scripted end as `outcome`
    /// (outcomes queue up in order), whatever the shares say.
    pub async fn next_download(&self, outcome: Outcome) {
        self.inner.lock().await.scripted.push_back(outcome);
    }

    /// The scripted outcomes not yet given to a job.
    pub async fn scripted(&self) -> Vec<Outcome> {
        self.inner.lock().await.scripted.iter().copied().collect()
    }

    /// Every job, in the order they were added.
    pub async fn jobs(&self) -> Vec<JobView> {
        let inner = self.settled().await;
        let now = self.now();
        inner
            .jobs
            .iter()
            .map(|job| JobView {
                nzo_id: job.nzo_id.clone(),
                name: job.name.clone(),
                category: job.category.clone(),
                state: job.state(now),
                outcome: job.outcome,
                size_bytes: job.plan.size,
                done_bytes: job.done_bytes(now),
                speed_bytes_per_sec: job.speed(now, inner.queue_paused),
                stalled: job.stalled(now),
                paused: job.paused,
                storage: job.storage.clone(),
                files: job.files.clone(),
                fail_message: job.fail_message_at(now),
            })
            .collect()
    }

    /// The job `nzo_id`, if the mock has it.
    pub async fn job(&self, nzo_id: &str) -> Option<JobView> {
        self.jobs().await.into_iter().find(|j| j.nzo_id == nzo_id)
    }

    /// How many jobs are in each state.
    pub async fn counts(&self) -> Counts {
        let jobs = self.jobs().await;
        let inner = self.inner.lock().await;
        let mut counts = Counts {
            added: inner.added,
            deleted: inner.deleted,
            ..Counts::default()
        };
        for job in &jobs {
            let slot = match job.state {
                JobState::Queued => &mut counts.queued,
                JobState::Downloading => &mut counts.downloading,
                JobState::Paused => &mut counts.paused,
                JobState::Verifying => &mut counts.verifying,
                JobState::Repairing => &mut counts.repairing,
                JobState::Extracting => &mut counts.extracting,
                JobState::Completed => &mut counts.completed,
                JobState::Failed => &mut counts.failed,
            };
            *slot += 1;
            if job.stalled && job.state == JobState::Downloading {
                counts.stalled += 1;
            }
        }
        counts
    }

    /// Clock time now, in seconds.
    fn now(&self) -> f64 {
        self.fixed.clock.now()
    }

    /// Unix seconds now.
    fn unix_now(&self) -> u64 {
        (self.fixed.started_unix + self.now()) as u64
    }

    /// The folder of `category`'s downloads.
    fn category_dir(&self, category: &str) -> PathBuf {
        let dir = self
            .fixed
            .categories
            .iter()
            .find(|c| c.name == category)
            .map_or("", |c| c.dir.as_str());
        if dir.is_empty() {
            self.fixed.complete_dir.clone()
        } else {
            // An absolute folder replaces the complete folder.
            self.fixed.complete_dir.join(dir)
        }
    }

    /// The category a job added with `asked` gets: a known one (any case),
    /// else the default `*`.
    fn category_of(&self, asked: Option<&str>) -> String {
        let asked = asked.map(str::trim).unwrap_or("");
        self.fixed
            .categories
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(asked))
            .map_or_else(|| "*".to_string(), |c| c.name.clone())
    }

    /// Locks the state after writing the files of every job that completed
    /// since the last look, and noting when finished jobs finished.
    async fn settled(&self) -> tokio::sync::MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock().await;
        let now = self.now();
        let unix = self.unix_now();
        for i in 0..inner.jobs.len() {
            let phase = inner.jobs[i].phase(now);
            if matches!(phase, Phase::Completed | Phase::Failed) {
                let id = inner.jobs[i].nzo_id.clone();
                inner.finished.entry(id).or_insert(unix);
            }
            let job = &inner.jobs[i];
            if phase != Phase::Completed || job.storage.is_some() || job.fail_message.is_some() {
                continue;
            }
            let dir = self.free_folder(&job.category, &job.name);
            let media = self.fixed.media.clone();
            let name = job.name.clone();
            let corrupt = match job.plan.end {
                job::End::Corrupt(kind) => Some(kind),
                _ => None,
            };
            let mut rng = job.rng.fork("files");
            let target = dir.clone();
            let written = tokio::task::spawn_blocking(move || {
                media::write(&media, &name, &target, corrupt, &mut rng)
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
            let job = &mut inner.jobs[i];
            match written {
                Ok(files) => {
                    job.storage = Some(dir);
                    job.files = files;
                }
                Err(e) => job.fail_message = Some(format!("Moving failed: {e}")),
            }
        }
        inner
    }

    /// A folder for job `name` in `category` that does not exist yet: the
    /// name, made safe, else with `.1`, `.2`, ... after it (as SABnzbd).
    fn free_folder(&self, category: &str, name: &str) -> PathBuf {
        let safe: String = name
            .chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | '\0') {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let safe = safe.trim().trim_matches('.');
        let safe = if safe.is_empty() { "unnamed" } else { safe };
        let base = self.category_dir(category);
        let mut dir = base.join(safe);
        let mut n = 1;
        while dir.exists() {
            dir = base.join(format!("{safe}.{n}"));
            n += 1;
        }
        dir
    }

    /// Adds a job; its id.
    fn add(
        &self,
        inner: &mut Inner,
        name: String,
        category: Option<&str>,
        size: Option<u64>,
        paused: bool,
    ) -> String {
        let id = next_id(inner);
        let mut rng = inner.rng.fork(&id);
        let outcome = match inner.scripted.pop_front() {
            Some(outcome) => outcome,
            None => inner.behaviour.pick(&mut rng.fork("outcome")),
        };
        let plan = Plan::new(&inner.behaviour, size, outcome, &mut rng);
        let job = Job::new(
            id.clone(),
            name,
            self.category_of(category),
            outcome,
            plan,
            self.unix_now(),
            paused,
            rng,
            self.now(),
            inner.queue_paused,
        );
        inner.jobs.push(job);
        id
    }

    /// Adds a job that failed before it started (its NZB could not be
    /// fetched or read); its id.
    fn add_failed(
        &self,
        inner: &mut Inner,
        name: String,
        category: Option<&str>,
        message: String,
    ) -> String {
        let id = next_id(inner);
        let rng = inner.rng.fork(&id);
        let job = Job::failed(
            id.clone(),
            name,
            self.category_of(category),
            self.unix_now(),
            message,
            rng,
        );
        inner.jobs.push(job);
        id
    }
}

/// The id of the next job: `SABnzbd_nzo_` and eight letters and digits,
/// from the seed and the job's number.
fn next_id(inner: &mut Inner) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = inner.rng.fork(&format!("nzo-{}", inner.added));
    inner.added += 1;
    let tail: String = (0..8)
        .map(|_| CHARS[rng.range(0, CHARS.len() as u64 - 1) as usize] as char)
        .collect();
    format!("SABnzbd_nzo_{tail}")
}

/// A mock SABnzbd serving on a free port of 127.0.0.1, for tests. It stops
/// with the test's runtime.
pub struct MockSabnzbd {
    /// `http://127.0.0.1:<port>/sabnzbd`: the API is `<base_url>/api`.
    pub base_url: String,
    pub port: u16,
    pub api_key: String,
    /// The state, to script and read.
    pub handle: Sabnzbd,
}

impl MockSabnzbd {
    /// Starts a mock with `config`.
    pub async fn start(config: Config) -> MockSabnzbd {
        let handle = Sabnzbd::new(config);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind a local port");
        let port = listener.local_addr().expect("local address").port();
        let app = router(handle.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        MockSabnzbd {
            base_url: format!("http://127.0.0.1:{port}{URL_BASE}"),
            port,
            api_key: handle.api_key().to_string(),
            handle,
        }
    }
}

#[cfg(test)]
mod tests;
