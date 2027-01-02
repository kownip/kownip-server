//! The scan test harness, for the tests of this crate and of the crates
//! above (moss-playback's tests of the playback start's probe hand-off).
//! Built for tests and with the `testing` feature, which only
//! `[dev-dependencies]` turn on.
//!
//! [`Fixture`] mirrors Go's `fixture`: a real scheduler over the test
//! database, a fake clock that moves only on `advance`, a fake engine over the
//! catalog ([`FakeEngine`]), and an after-directory hook ([`WalkHook`]) that
//! holds a walk so a pause or a restart can be driven from the test. Calling
//! `run_scheduler` again after `shutdown` is a restart.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use moss_catalog::Store;
use moss_jobs::tasks::clock::FakeClock;
use moss_jobs::tasks::{self, Clock, JobState, Priority, Scheduler, TaskState};
use moss_platform::db::dbtest;
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND, MINUTE};
use moss_vodengine::MediaInfo;

use crate::{job_result, register, AfterDir, Result, Scanner, Starter, KIND_PROBE, KIND_WALK};

/// Stops a test that hangs. Every wait below ends on the event it waits for
/// (a probe, a walked directory, a flight change, a job going idle), so this
/// is never a time the work is expected to take: on a loaded machine it can
/// take seconds.
pub const HANG_GUARD: StdDuration = StdDuration::from_secs(120);

/// The instant the fake scheduler clock starts at.
pub fn t0() -> Timestamp {
    Timestamp(1_700_000_000_000)
}

/// Awaits `work`, failing the test if it hangs.
pub async fn guard<T>(what: &str, work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(HANG_GUARD, work)
        .await
        .unwrap_or_else(|_| panic!("hung waiting for {what}"))
}

/// Returns once `cond` holds, checking it again each time `event` fires.
pub async fn until<F, Fut>(what: &str, event: &tokio::sync::Notify, mut cond: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    guard(what, async {
        loop {
            let fired = event.notified();
            tokio::pin!(fired);
            fired.as_mut().enable();
            if cond().await {
                return;
            }
            fired.await;
        }
    })
    .await;
}

/// An engine that answers from the catalog, like vod: it can only probe an id
/// the file table resolves. Paths can be made to fail, to panic, or to block
/// on a gate.
pub struct FakeEngine {
    store: Arc<Store>,
    probes: AtomicUsize,
    invalidated: Mutex<Vec<String>>,
    fail_paths: Mutex<Vec<String>>,
    /// Paths whose probe fails because the file's source is unreachable.
    unavailable_paths: Mutex<Vec<String>>,
    panic_paths: Mutex<Vec<String>>,
    gate: Mutex<Option<CancellationToken>>,
    /// Fires when a probe is counted.
    probed: tokio::sync::Notify,
}

impl FakeEngine {
    pub fn new(store: Arc<Store>) -> FakeEngine {
        FakeEngine {
            store,
            probes: AtomicUsize::new(0),
            invalidated: Mutex::new(Vec::new()),
            fail_paths: Mutex::new(Vec::new()),
            unavailable_paths: Mutex::new(Vec::new()),
            panic_paths: Mutex::new(Vec::new()),
            gate: Mutex::new(None),
            probed: tokio::sync::Notify::new(),
        }
    }

    /// Makes the probe of `rel` fail as an unreachable source (`None` ends it).
    pub fn unavailable(&self, rel: &str, on: bool) {
        if let Ok(mut paths) = self.unavailable_paths.lock() {
            paths.retain(|path| path != rel);
            if on {
                paths.push(rel.to_string());
            }
        }
    }

    pub fn fail(&self, rel: &str) {
        if let Ok(mut paths) = self.fail_paths.lock() {
            paths.push(rel.to_string());
        }
    }

    pub fn unfail(&self, rel: &str) {
        if let Ok(mut paths) = self.fail_paths.lock() {
            paths.retain(|path| path != rel);
        }
    }

    pub fn panic_on(&self, rel: &str) {
        if let Ok(mut paths) = self.panic_paths.lock() {
            paths.push(rel.to_string());
        }
    }

    /// Makes every probe block until the returned token is cancelled or the
    /// attempt is cancelled.
    pub fn gate_probes(&self) -> CancellationToken {
        let token = CancellationToken::new();
        if let Ok(mut gate) = self.gate.lock() {
            *gate = Some(token.clone());
        }
        token
    }

    pub fn probes(&self) -> usize {
        self.probes.load(Ordering::SeqCst)
    }

    pub fn invalidations(&self) -> usize {
        self.invalidated.lock().map(|v| v.len()).unwrap_or(0)
    }

    pub fn invalidated_since(&self, n: usize) -> Vec<String> {
        self.invalidated
            .lock()
            .map(|v| v.iter().skip(n).cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_invalidated(&self) {
        if let Ok(mut invalidated) = self.invalidated.lock() {
            invalidated.clear();
        }
    }
}

#[async_trait]
impl moss_vodengine::Engine for FakeEngine {
    async fn serve(&self, _request: moss_vodengine::VodRequest) -> moss_vodengine::VodResponse {
        moss_vodengine::VodResponse::default()
    }

    async fn probe(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> moss_vodengine::Result<MediaInfo> {
        self.store
            .locate(id)
            .await
            .map_err(|_| moss_vodengine::ERR_NOT_FOUND.clone())?;
        let file = self
            .store
            .get_video_file(id)
            .await
            .map_err(|e| moss_vodengine::Error::new(e.to_string()))?;
        self.probes.fetch_add(1, Ordering::SeqCst);
        self.probed.notify_waiters();
        let panics = self
            .panic_paths
            .lock()
            .map(|paths| paths.contains(&file.rel_path))
            .unwrap_or(false);
        if panics {
            panic!("parser bug");
        }
        let failing = self
            .fail_paths
            .lock()
            .map(|paths| paths.contains(&file.rel_path))
            .unwrap_or(false);
        if failing {
            return Err(moss_vodengine::ERR_UNSUPPORTED_FORMAT.clone());
        }
        let unavailable = self
            .unavailable_paths
            .lock()
            .map(|paths| paths.contains(&file.rel_path))
            .unwrap_or(false);
        if unavailable {
            let why = moss_vodengine::storage::stream::Unavailable::ProviderUnreachable;
            return Err(moss_vodengine::Error::value(why.message(), why));
        }
        let gate = self.gate.lock().ok().and_then(|gate| gate.clone());
        if let Some(gate) = gate {
            tokio::select! {
                _ = gate.cancelled() => {}
                _ = cancel.cancelled() => {
                    return Err(moss_vodengine::Error::new("context canceled"));
                }
            }
        }
        Ok(MediaInfo {
            id: id.into(),
            container: "matroska".to_string(),
            duration_ms: 7_200_000,
            tracks: vec![
                moss_vodengine::Track {
                    number: 1,
                    track_type: moss_vodengine::TRACK_VIDEO.to_string(),
                    codec_name: "h264".to_string(),
                    default: true,
                    video: Some(moss_vodengine::VideoInfo {
                        width: 1920,
                        height: 1080,
                        ..moss_vodengine::VideoInfo::default()
                    }),
                    ..moss_vodengine::Track::default()
                },
                moss_vodengine::Track {
                    number: 1,
                    track_type: moss_vodengine::TRACK_AUDIO.to_string(),
                    codec_name: "aac".to_string(),
                    language: "eng".to_string(),
                    default: true,
                    audio: Some(moss_vodengine::AudioInfo {
                        channels: 6,
                        ..moss_vodengine::AudioInfo::default()
                    }),
                    ..moss_vodengine::Track::default()
                },
                moss_vodengine::Track {
                    number: 2,
                    track_type: moss_vodengine::TRACK_AUDIO.to_string(),
                    codec_name: "aac".to_string(),
                    language: "fra".to_string(),
                    audio: Some(moss_vodengine::AudioInfo {
                        channels: 2,
                        ..moss_vodengine::AudioInfo::default()
                    }),
                    ..moss_vodengine::Track::default()
                },
            ],
            ..MediaInfo::default()
        })
    }

    async fn capabilities(&self) -> moss_vodengine::Capabilities {
        moss_vodengine::SyncEngine::capabilities(self)
    }

    async fn can_serve(
        &self,
        info: &MediaInfo,
        target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<moss_vodengine::Verdict> {
        moss_vodengine::SyncEngine::can_serve(self, info, target)
    }

    async fn location(
        &self,
        id: &str,
        target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<String> {
        moss_vodengine::SyncEngine::location(self, id, target)
    }

    async fn with_engine(
        &self,
        task: moss_vodengine::EngineTask,
    ) -> moss_vodengine::Result<moss_vodengine::TaskOutput> {
        // The fake's answers are plain data, so its one hop is the calling
        // thread's.
        Ok(task(self))
    }

    async fn release(&self, _viewer: &str) {}

    async fn invalidate(&self, id: &str) {
        if let Ok(mut invalidated) = self.invalidated.lock() {
            invalidated.push(id.to_string());
        }
    }

    async fn set_hardware(
        &self,
        _settings: &moss_vodengine::HWSettings,
    ) -> moss_vodengine::Result<()> {
        Ok(())
    }

    async fn close(&self) -> moss_vodengine::Result<()> {
        Ok(())
    }
}

impl moss_vodengine::SyncEngine for FakeEngine {
    fn capabilities(&self) -> moss_vodengine::Capabilities {
        moss_vodengine::Capabilities::default()
    }

    fn can_serve(
        &self,
        _info: &MediaInfo,
        _target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<moss_vodengine::Verdict> {
        Ok(moss_vodengine::Verdict::default())
    }

    fn location(
        &self,
        _id: &str,
        _target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<String> {
        Ok(String::new())
    }
}

/// The after-directory hook: records every finished directory and can hold the
/// walk at one of them until the walk is cancelled (a pause or a shutdown).
#[derive(Default)]
pub struct WalkHook {
    visited: Mutex<Vec<String>>,
    hold: Mutex<Option<String>>,
    /// Fires after each finished directory is recorded.
    walked: tokio::sync::Notify,
}

impl WalkHook {
    pub fn hold_at(&self, dir: &str) {
        // A previous scan's visits must not satisfy a wait for this one.
        if let Ok(mut visited) = self.visited.lock() {
            visited.clear();
        }
        if let Ok(mut hold) = self.hold.lock() {
            *hold = Some(dir.to_string());
        }
    }

    pub fn visited(&self) -> Vec<String> {
        self.visited.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl AfterDir for WalkHook {
    async fn after_dir(&self, rel: &str, cancel: &CancellationToken) {
        let hold = {
            let mut visited = match self.visited.lock() {
                Ok(visited) => visited,
                Err(_) => return,
            };
            visited.push(rel.to_string());
            let mut hold = match self.hold.lock() {
                Ok(hold) => hold,
                Err(_) => return,
            };
            if hold.as_deref() == Some(rel) {
                *hold = None;
                true
            } else {
                false
            }
        };
        self.walked.notify_waiters();
        if hold {
            cancel.cancelled().await;
        }
    }
}

pub struct Fixture {
    pub db: dbtest::TestDb,
    pub store: Arc<Store>,
    pub engine: Arc<FakeEngine>,
    pub scanner: Arc<Scanner>,
    pub scheduler: Arc<Scheduler>,
    pub starter: Starter,
    /// The scheduler's clock: moves only in `advance`.
    pub tclock: Arc<FakeClock>,
    /// The scanner's clock (removal and probe times).
    pub clock: Arc<Mutex<Timestamp>>,
    pub hook: Arc<WalkHook>,
    /// A title move task ends when it gets a permit of this.
    pub title_moves: Arc<tokio::sync::Semaphore>,
    pub lib: moss_catalog::Library,
    pub root: std::path::PathBuf,
    pub runs: Mutex<Vec<(CancellationToken, tokio::task::JoinHandle<()>)>>,
    pub schedulers: Mutex<Vec<Arc<Scheduler>>>,
}

impl Fixture {
    pub async fn new(kind: &str, name: &str) -> Fixture {
        Fixture::with_grace(kind, name, None).await
    }

    pub async fn with_grace(kind: &str, name: &str, grace: Option<Duration>) -> Fixture {
        let db = dbtest::open_test_db().await;
        let store = Arc::new(Store::new(db.db().clone()));
        let root = tempfile::tempdir().expect("temp dir").keep();
        let mut lib = moss_catalog::Library {
            name: name.to_string(),
            kind: kind.to_string(),
            storage_type: "local".to_string(),
            root_path: root.to_string_lossy().into_owned(),
            ..moss_catalog::Library::default()
        };
        store.create_library(&mut lib).await.expect("library");
        let engine = Arc::new(FakeEngine::new(Arc::clone(&store)));
        let clock = Arc::new(Mutex::new(t0()));
        let clock_read = Arc::clone(&clock);
        let hook = Arc::new(WalkHook::default());
        let mut scanner = Scanner::new(
            Arc::clone(&store),
            Arc::clone(&engine) as Arc<dyn moss_vodengine::Engine>,
            moss_platform::background::Background::new(),
        );
        scanner.set_clock(Some(Arc::new(move || {
            clock_read.lock().map(|c| *c).unwrap_or_default()
        })));
        if let Some(grace) = grace {
            scanner.purge_grace = grace;
        }
        scanner.set_after_dir(Some(Arc::clone(&hook) as Arc<dyn AfterDir>));
        let scanner = Arc::new(scanner);
        let tclock = Arc::new(FakeClock::at_time(t0()));
        let scheduler = Arc::new(Scheduler::new(
            Arc::new(tasks::Store::new(db.db().clone())),
            tasks::Options {
                clock: Some(tclock.clone()),
                flush_interval: Duration(5 * MILLISECOND.0),
                ..tasks::Options::default()
            },
        ));
        register(&scheduler, &scanner).expect("register");
        let starter = Starter::new(Arc::clone(&scheduler), Arc::clone(&store));
        let mut fixture = Fixture {
            db,
            store,
            engine,
            scanner,
            scheduler,
            starter,
            tclock,
            clock,
            hook,
            title_moves: Arc::new(tokio::sync::Semaphore::new(0)),
            lib,
            root,
            runs: Mutex::new(Vec::new()),
            schedulers: Mutex::new(Vec::new()),
        };
        fixture.run_scheduler();
        fixture
    }

    pub async fn movies() -> Fixture {
        Fixture::new(moss_catalog::KIND_MOVIES, "Films").await
    }

    pub async fn shows() -> Fixture {
        Fixture::new(moss_catalog::KIND_SHOWS, "Shows").await
    }

    /// (Re)starts the scheduler over the fixture's database. Calling it after
    /// `shutdown` is a restart.
    pub fn run_scheduler(&mut self) {
        let scheduler = Arc::new(Scheduler::new(
            Arc::new(tasks::Store::new(self.db.db().clone())),
            tasks::Options {
                clock: Some(self.tclock.clone()),
                flush_interval: Duration(5 * MILLISECOND.0),
                ..tasks::Options::default()
            },
        ));
        register(&scheduler, &self.scanner).expect("register");
        let moves = Arc::clone(&self.title_moves);
        scheduler
            .register(tasks::Kind::new(crate::KIND_TITLE_MOVE, move |_, _| {
                let moves = Arc::clone(&moves);
                Box::pin(async move {
                    let _ = moves.acquire().await;
                    Ok(())
                })
            }))
            .expect("register");
        self.starter = Starter::new(Arc::clone(&scheduler), Arc::clone(&self.store));
        let cancel = CancellationToken::new();
        let running = Arc::clone(&scheduler);
        let token = cancel.clone();
        let handle = tokio::spawn(async move {
            let _ = running.run(token).await;
        });
        self.scheduler = Arc::clone(&scheduler);
        if let Ok(mut runs) = self.runs.lock() {
            runs.push((cancel, handle));
        }
        if let Ok(mut schedulers) = self.schedulers.lock() {
            schedulers.push(scheduler);
        }
    }

    /// Closes every scheduler this fixture started, as Go's cleanup does.
    pub async fn shutdown(&self) {
        let schedulers: Vec<Arc<Scheduler>> = self
            .schedulers
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default();
        for scheduler in schedulers {
            scheduler.close().await;
        }
        let runs: Vec<(CancellationToken, tokio::task::JoinHandle<()>)> = self
            .runs
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default();
        for (cancel, handle) in runs {
            cancel.cancel();
            handle.abort();
        }
    }

    pub async fn stop(&self) {
        self.shutdown().await;
    }

    pub fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(path, content).expect("write");
    }

    /// Leaves the import mark of on-demand file `stream` at `rel`, as an
    /// import does (nothing is written to disk). Returns the id the scan adds
    /// it under.
    pub async fn mark_stream(
        &self,
        rel: &str,
        stream: &moss_vodengine::storage::stream::OnDemand,
    ) -> String {
        let id = moss_catalog::new_id();
        let json = serde_json::to_string(stream).expect("stream json");
        moss_catalog::file_quality::put_stream_mark(
            self.store.db(),
            &self.lib.id,
            rel,
            "",
            None,
            None,
            moss_catalog::file_quality::StreamMark {
                stream: &json,
                file_id: &id,
            },
        )
        .await
        .expect("stream mark");
        id
    }

    pub fn advance(&self, d: Duration) {
        self.tclock.advance(d);
    }

    pub fn add_clock(&self, d: Duration) {
        if let Ok(mut clock) = self.clock.lock() {
            *clock = Timestamp(clock.0 + d.0 / 1_000_000);
        }
    }

    pub fn now(&self) -> Timestamp {
        self.tclock.now()
    }

    pub async fn scan(&self) -> (Result, tasks::Job) {
        let (result, job) = self.scan_job(&self.lib.id).await;
        assert_eq!(
            job.state,
            JobState::Completed,
            "scan job {}: {:?} ({})",
            job.id,
            job.state,
            job.error
        );
        (result, job)
    }

    pub async fn scan_job(&self, library_id: &str) -> (Result, tasks::Job) {
        let (job, _) = self
            .starter
            .start(library_id, "")
            .await
            .expect("start scan");
        let finished = self.finish(&job.id).await;
        let result = job_result(self.scheduler.store(), &finished)
            .await
            .expect("job result");
        (result, finished)
    }

    /// Whether the job has pending tasks and every one waits for a future
    /// `run_after`: nothing is running or due.
    pub async fn backing_off(&self, job_id: &str) -> bool {
        let store = self.scheduler.store();
        let running = store
            .job_tasks(job_id, TaskState::Running, 1)
            .await
            .unwrap_or_default();
        if !running.is_empty() {
            return false;
        }
        let pending = store
            .job_tasks(job_id, TaskState::Pending, 0)
            .await
            .unwrap_or_default();
        let now = self.now();
        pending.iter().all(|task| task.run_after.0 > now.0) && !pending.is_empty()
    }

    /// Waits for the job to leave the active states, moving the scheduler's
    /// clock past a retry backoff when nothing is running.
    ///
    /// The deadline is generous on purpose: this job walks a library and
    /// retries probes, and on Postgres it takes 16-18 s on this machine while a
    /// full suite runs, which is no sign of a hang.
    pub async fn finish(&self, job_id: &str) -> tasks::Job {
        let deadline = Instant::now() + StdDuration::from_secs(90);
        loop {
            let job = self
                .scheduler
                .store()
                .get_job(job_id)
                .await
                .expect("get job");
            if !job.state.active() {
                return job;
            }
            assert!(
                Instant::now() < deadline,
                "job {job_id} still {:?}",
                job.state
            );
            if self.backing_off(job_id).await {
                self.advance(Duration(10 * MINUTE.0));
            }
            tokio::time::sleep(StdDuration::from_millis(2)).await;
        }
    }

    pub async fn file(&self, rel: &str) -> moss_catalog::VideoFile {
        let files = self
            .store
            .list_video_files(&self.lib.id)
            .await
            .expect("files");
        files
            .into_iter()
            .find(|file| file.rel_path == rel)
            .unwrap_or_else(|| panic!("no video file {rel:?} in the catalog"))
    }

    pub async fn episode_files(&self) -> Vec<moss_catalog::VideoFile> {
        self.store
            .list_video_files(&self.lib.id)
            .await
            .expect("files")
    }

    pub fn hold_walk_at(&self, dir: &str) {
        self.hook.hold_at(dir);
    }

    /// Returns once the engine has counted `n` probes.
    pub async fn until_probes(&self, n: usize) {
        until(
            &format!("probe {n} to start"),
            &self.engine.probed,
            || async { self.engine.probes() == n },
        )
        .await;
    }

    /// Returns once `cond` holds, checking it after each walked directory.
    pub async fn until_walked<F, Fut>(&self, what: &str, cond: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        until(what, &self.hook.walked, cond).await;
    }

    /// Returns once the walk has finished `dir`.
    pub async fn until_walked_to(&self, dir: &str) {
        self.until_walked(&format!("the walk to reach {dir:?}"), || async {
            self.visited().iter().any(|d| d == dir)
        })
        .await;
    }

    /// How many probes run now (one per file version).
    pub fn running_probes(&self) -> usize {
        self.scanner.flights.len()
    }

    /// Runs `task` through the scan's probe task handler, as the scheduler
    /// does.
    pub async fn run_probe_task(
        &self,
        task: tasks::Task,
    ) -> std::result::Result<(), tasks::TaskFailure> {
        crate::probe::probe(&self.scanner, task, &CancellationToken::new()).await
    }

    /// Returns once no probe runs: every flight has ended and saved its row.
    pub async fn until_no_probe_runs(&self) {
        guard(
            "the running probes to end",
            self.scanner.flights.until(|flights| flights.len() == 0),
        )
        .await;
    }

    /// Returns once no task of the job runs and their outcomes are stored.
    pub async fn until_job_idle(&self, job_id: &str) {
        guard(
            "the job's running tasks to end",
            self.scheduler.until_job_idle(job_id),
        )
        .await;
    }

    pub fn visited(&self) -> Vec<String> {
        self.hook.visited()
    }

    pub async fn pending_walk_tasks(&self, job_id: &str) -> Vec<tasks::Task> {
        self.scheduler
            .store()
            .job_tasks(job_id, TaskState::Pending, 0)
            .await
            .expect("pending tasks")
            .into_iter()
            .filter(|task| task.kind == KIND_WALK)
            .collect()
    }

    pub async fn checkpoint_of(&self, job_id: &str) -> serde_json::Value {
        for task in self.pending_walk_tasks(job_id).await {
            if let Some(checkpoint) = task.checkpoint {
                return checkpoint;
            }
        }
        panic!("no pending walk task");
    }

    pub async fn last_job_id(&self) -> String {
        let jobs = self.scheduler.store().list_jobs(&[]).await.expect("jobs");
        jobs.last().expect("a job").id.clone()
    }

    pub async fn probe_task_of(&self, rel: &str) -> tasks::Task {
        let file = self.file(rel).await;
        tasks::Task {
            kind: KIND_PROBE.to_string(),
            key: format!("{}@{}", file.id, file.version),
            payload: Some(serde_json::json!({
                "file_id": file.id,
                "version": file.version,
                "path": file.rel_path,
            })),
            priority: Priority::Normal,
            ..tasks::Task::default()
        }
    }

    pub fn walk_tree(&self) {
        self.write("A/Alpha (2001).mkv", "1");
        self.write("B/Bravo (2002).mkv", "2");
        self.write("B/Bravo (2002) - 4K.mkv", "22");
        self.write("C/Charlie (2003).mkv", "3");
        self.write("D/Delta (2004).mkv", "4");
    }
}
