use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use moss_usenet::nntp::{Body, Client, ClientOptions, Received, RepairLookup, Workload};
use moss_usenet::plan::SourceReader;
use moss_usenet::reader::{Budget, Cache, Filler, ReaderOpts, Report};
use moss_vodengine::storage::stream::Stream;

use super::client::{to_provider, DownloaderConfig, Server, UsenetClient, IDLE_TIMEOUT};
use super::control::{Gate, Limiter, Pause};
use super::layouts::{LayoutHeader, LayoutStore, StoredLayout};
use super::observe::Collector;
use super::open_streams::OpenStreams;
use super::snapshot::{free_bytes, FreeSpace};
use super::{err, safe, UsenetEngine};
use crate::Error;

/// Memory readers may hold for articles fetched ahead.
pub(super) const BUDGET_BYTES: usize = 256 * 1024 * 1024;

/// Memory for decoded articles shared by every reader on a runtime.
const SEGMENT_CACHE_BYTES: u64 = 256 * 1024 * 1024;

/// The name of a job's patch list in its patch folder.
pub const PATCH_LIST: &str = "patches.json";

/// One rebuilt article, written by the PAR2 repair
/// (`acquisition::usenet_repair`). A read of `message_id` gets these bytes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Patch {
    /// The message id, without angle brackets.
    pub message_id: String,
    /// The file with the decoded bytes, relative to the runtime's patches folder.
    pub path: String,
    /// Where the article starts in its posted file.
    pub offset: u64,
    /// The decoded length.
    pub length: u64,
    /// The size of the posted file.
    pub file_size: u64,
}

/// Called when a job completes or fails (see [`UsenetRuntime::on_settled`]).
pub(super) type Settled = Arc<dyn Fn() + Send + Sync>;

/// What the readers and downloads of a runtime tell background work
/// on Usenet (health checks, repairs), which gives way to them.
#[derive(Default)]
pub(super) struct Signals {
    /// Readers open for playback, plus downloads running.
    open: AtomicUsize,
    /// Of `open`, the downloads running.
    downloads: AtomicUsize,
    /// Layout keys ([`super::layouts::layout_key`]) of files a
    /// reader zero-filled an article for, since the health check last took
    /// them.
    misses: Mutex<HashSet<String>>,
}

impl Signals {
    pub(super) fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst) > 0
    }

    /// Downloads running now.
    pub(super) fn downloads(&self) -> usize {
        self.downloads.load(Ordering::SeqCst)
    }

    /// Notes that a read zero-filled an article of the file with layout key
    /// `key`.
    pub(super) fn note_miss(&self, key: &str) {
        let mut misses = self.misses.lock().expect("misses");
        if !misses.contains(key) {
            misses.insert(key.to_string());
        }
    }
}

/// Counts one open stream or running download while it lives.
pub struct Activity(Arc<Signals>, bool);

impl Activity {
    pub(super) fn start(signals: &Arc<Signals>) -> Activity {
        signals.open.fetch_add(1, Ordering::SeqCst);
        Activity(Arc::clone(signals), false)
    }

    /// A running download, which [`Signals::downloads`] counts too.
    pub(super) fn download(signals: &Arc<Signals>) -> Activity {
        signals.downloads.fetch_add(1, Ordering::SeqCst);
        signals.open.fetch_add(1, Ordering::SeqCst);
        Activity(Arc::clone(signals), true)
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        if self.1 {
            self.0.downloads.fetch_sub(1, Ordering::SeqCst);
        }
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A stream that counts as [`Activity`] while open.
struct Counted {
    inner: Pin<Box<dyn Stream>>,
    _activity: Activity,
}

impl tokio::io::AsyncRead for Counted {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        self.inner.as_mut().poll_read(cx, buf)
    }
}

impl tokio::io::AsyncSeek for Counted {
    fn start_seek(mut self: Pin<&mut Self>, position: std::io::SeekFrom) -> std::io::Result<()> {
        self.inner.as_mut().start_seek(position)
    }

    fn poll_complete(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        self.inner.as_mut().poll_complete(cx)
    }
}

impl Stream for Counted {
    fn set_end(mut self: Pin<&mut Self>, end: u64) {
        self.inner.as_mut().set_end(end);
    }

    fn stop_ahead(mut self: Pin<&mut Self>) {
        self.inner.as_mut().stop_ahead();
    }
}

/// A [`moss_usenet::plan::SourceReader`] adapted to [`Stream`].
pub(super) struct ReadAhead(pub(super) SourceReader);

impl tokio::io::AsyncRead for ReadAhead {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncSeek for ReadAhead {
    fn start_seek(mut self: Pin<&mut Self>, position: std::io::SeekFrom) -> std::io::Result<()> {
        Pin::new(&mut self.0).start_seek(position)
    }

    fn poll_complete(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        Pin::new(&mut self.0).poll_complete(cx)
    }
}

impl Stream for ReadAhead {
    fn set_end(self: Pin<&mut Self>, end: u64) {
        self.get_mut().0.set_end(end);
    }

    fn stop_ahead(self: Pin<&mut Self>) {
        self.get_mut().0.stop_ahead();
    }
}

type PatchMap = Arc<Mutex<HashMap<String, (String, Patch)>>>;

fn repair_lookup(patches: PatchMap, dir: PathBuf) -> RepairLookup {
    Box::new(move |id| {
        let (_, patch) = patches.lock().expect("patches").get(id)?.clone();
        let dir = dir.clone();
        Some(Box::pin(async move {
            match tokio::fs::read(dir.join(&patch.path)).await {
                Ok(data) if data.len() as u64 == patch.length => Ok(Some(Body {
                    data: data.into(),
                    offset: patch.offset,
                    file_size: patch.file_size,
                    part: None,
                    total: None,
                    name: None,
                })),
                _ => {
                    tracing::warn!("usenet engine: a patch file cannot be read");
                    Ok(None)
                }
            }
        }))
    })
}

/// What paces and measures one downloader, shared with its engine: the pause and the
/// speed limit of its downloads, and the counts, rate and warnings of its NNTP client.
pub(super) struct Flow {
    pub(super) gate: Gate,
    pub(super) limiter: Limiter,
    pub(super) collector: Arc<Collector>,
}

/// What every downloader shares: the folder, the segment cache (keyed by message id:
/// an article is the same bytes whoever fetched it), the reader budget, the repair
/// patches and the post lists of on-demand files.
pub(super) struct Shared {
    pub(super) folder: PathBuf,
    pub(super) cache: Arc<Cache>,
    pub(super) budget: Budget,
    idle_timeout: Duration,
    patches: PatchMap,
    patched_jobs: Mutex<HashSet<String>>,
    on_settled: Arc<RwLock<Option<Settled>>>,
    layouts: LayoutStore,
    pub(super) free_space: Arc<FreeSpace>,
}

impl Shared {
    fn patches_dir(&self) -> PathBuf {
        self.folder.join("patches")
    }

    fn add_patches(&self, job: &str, patches: Vec<Patch>) {
        let mut map = self.patches.lock().expect("patches");
        for p in patches {
            map.insert(p.message_id.clone(), (job.to_string(), p));
        }
        self.patched_jobs
            .lock()
            .expect("patched jobs")
            .insert(job.to_string());
    }

    fn patched(&self, message_id: &str) -> bool {
        self.patches
            .lock()
            .expect("patches")
            .contains_key(message_id)
    }

    fn load_patches(&self, job: &str) {
        if self
            .patched_jobs
            .lock()
            .expect("patched jobs")
            .contains(job)
        {
            return;
        }
        let list = self.patches_dir().join(safe(job)).join(PATCH_LIST);
        let patches = match std::fs::read(&list) {
            Ok(raw) => match serde_json::from_slice::<Vec<Patch>>(&raw) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(job, error = %e, "usenet engine: a patch list is not valid");
                    return;
                }
            },
            Err(_) => return,
        };
        self.add_patches(job, patches);
    }

    fn load_all_patches(&self) {
        let Ok(entries) = std::fs::read_dir(self.patches_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            if let Some(job) = entry.file_name().to_str() {
                self.load_patches(job);
            }
        }
    }

    async fn load_layout(&self, file_id: &str, key: &str) -> Result<StoredLayout, Error> {
        let cache = super::layouts::shared_cache();
        if let Some(source) = cache.get(key) {
            return Ok(StoredLayout::cached(key.to_string(), source));
        }
        let (store, id, want) = (self.layouts.clone(), file_id.to_string(), key.to_string());
        let source = tokio::task::spawn_blocking(move || {
            cache.get_or_load(&want, || {
                let (header, source) = store.read(&id).map_err(err)?;
                if header.layout_key != want {
                    return Err(err(format!(
                        "the post list of {id} is {}, not {want}",
                        header.layout_key
                    )));
                }
                Ok(source)
            })
        })
        .await
        .map_err(err)??;
        Ok(StoredLayout::cached(key.to_string(), source))
    }
}

/// Every built-in Usenet downloader, by download client id, and what they share.
///
/// Each downloader is a [`UsenetRuntime`] of its own: its own NNTP client over its
/// enabled accounts, so it opens exactly the connections set on them whatever other
/// downloaders use the same account; its own pause, speed limit, rate and warnings;
/// and its own jobs (`<folder>/.jobs/<client id>/`).
///
/// What runs is what the client sync last decided ([`ensure`](Self::ensure),
/// [`stop`](Self::stop), [`remove`](Self::remove)); a caller acting on settings
/// it read earlier can only [`start`](Self::start) what that decision allows.
pub struct UsenetRuntimes {
    pub(super) shared: Arc<Shared>,
    runtimes: tokio::sync::Mutex<HashMap<String, Arc<UsenetRuntime>>>,
    /// The last decision for each client: run on this config, or not run
    /// (`None`: switched off or deleted). Held by whatever starts or stops a
    /// downloader until it has done so, a stop until the old jobs' tasks ended.
    decided: tokio::sync::Mutex<HashMap<String, Option<DownloaderConfig>>>,
    /// Held by the client sync from its read of the clients to its last change.
    syncing: tokio::sync::Mutex<()>,
}

impl UsenetRuntimes {
    /// The downloaders rooted at `folder` (`.jobs`, `patches`, `layouts`),
    /// none running yet.
    pub fn new(folder: PathBuf) -> Self {
        Self::with_idle_timeout(folder, IDLE_TIMEOUT)
    }

    /// [`new`](Self::new) with idle connections closing after `idle_timeout` (for tests).
    pub fn with_idle_timeout(folder: PathBuf, idle_timeout: Duration) -> Self {
        let free_space = FreeSpace::new(folder.clone(), Box::new(free_bytes));
        let shared = Shared {
            layouts: LayoutStore::new(folder.join("layouts")),
            folder,
            cache: Arc::new(Cache::new(SEGMENT_CACHE_BYTES)),
            budget: Budget::new(BUDGET_BYTES),
            idle_timeout,
            patches: Arc::new(Mutex::new(HashMap::new())),
            patched_jobs: Mutex::new(HashSet::new()),
            on_settled: Arc::new(RwLock::new(None)),
            free_space,
        };
        shared.load_all_patches();
        Self {
            shared: Arc::new(shared),
            runtimes: tokio::sync::Mutex::new(HashMap::new()),
            decided: tokio::sync::Mutex::new(HashMap::new()),
            syncing: tokio::sync::Mutex::new(()),
        }
    }

    /// Keeps post lists in `dir` (`KOWNIP_SERVER_USENET_LAYOUTS_DIR`). Call it before
    /// any downloader starts.
    #[must_use]
    pub fn with_layouts_dir(mut self, dir: PathBuf) -> Self {
        Arc::get_mut(&mut self.shared)
            .expect("the layouts folder is set before any downloader starts")
            .layouts = LayoutStore::new(dir);
        self
    }

    /// Also keeps up to `bytes` of the articles that players read in `folder`, which is
    /// the cache's own, so that a second viewer does not download them again; 0 keeps none ([`set_disk_cache_limit`](Self::set_disk_cache_limit) changes it). Call
    /// it before any downloader starts.
    #[must_use]
    pub fn with_disk_cache(mut self, folder: PathBuf, bytes: u64) -> Self {
        let shared = Arc::get_mut(&mut self.shared)
            .expect("the disk cache is set up before any downloader starts");
        shared.cache = Arc::new(Cache::new(SEGMENT_CACHE_BYTES).with_disk(folder, bytes));
        self
    }

    /// Changes the bytes of articles kept on the disk; takes effect at once.
    pub fn set_disk_cache_limit(&self, bytes: u64) {
        self.shared.cache.set_disk_limit(bytes);
    }

    /// Bounds the memory of decoded articles every downloader shares to `bytes`, so a
    /// test plays a small film well past it.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_segment_cache_capacity(&self, bytes: u64) {
        self.shared.cache.set_capacity(bytes);
    }

    /// Root folder for jobs and patches.
    pub fn folder(&self) -> &Path {
        &self.shared.folder
    }

    /// Where PAR2 repair writes patches: `<folder>/patches`.
    pub fn patches_dir(&self) -> PathBuf {
        self.shared.patches_dir()
    }

    /// Calls `f` each time a job of any downloader completes or fails.
    pub fn on_settled(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.shared.on_settled.write().expect("settled hook") = Some(Arc::new(f));
    }

    /// Serves `patches` of `job` from now on, to every downloader.
    pub fn add_patches(&self, job: &str, patches: Vec<Patch>) {
        self.shared.add_patches(job, patches);
    }

    /// Stops serving the patches of `job`.
    pub fn forget_patches(&self, job: &str) {
        self.shared
            .patches
            .lock()
            .expect("patches")
            .retain(|_, (j, _)| j != job);
        self.shared
            .patched_jobs
            .lock()
            .expect("patched jobs")
            .remove(job);
    }

    /// Whether a patch serves `message_id`.
    pub fn patched(&self, message_id: &str) -> bool {
        self.shared.patched(message_id)
    }

    /// Reads the patch list of `job` from disk, once. A job without one is a no-op.
    pub fn load_patches(&self, job: &str) {
        self.shared.load_patches(job);
    }

    /// The store of on-demand files' post lists (`<folder>/layouts` unless set with
    /// [`with_layouts_dir`](Self::with_layouts_dir)).
    pub fn layout_store(&self) -> &LayoutStore {
        &self.shared.layouts
    }

    /// The post list of on-demand file `file_id`, whose `stream_sources` row names it
    /// by `key`. Read from its blob once per process ([`super::layouts::shared_cache`]);
    /// every reader of the file shares it. A blob whose key differs (replaced since the
    /// row was read) is refused.
    pub async fn load_layout(&self, file_id: &str, key: &str) -> Result<StoredLayout, Error> {
        self.shared.load_layout(file_id, key).await
    }

    /// Writes the post list of on-demand file `header.file_id` (blocking: call it from
    /// a blocking thread). Returns the header as stored, with its key and size.
    pub fn store_layout(
        &self,
        header: &LayoutHeader,
        layout: &StoredLayout,
    ) -> Result<LayoutHeader, Error> {
        self.shared
            .layouts
            .write(header, layout.source())
            .map_err(err)
    }

    /// Held while the stored clients are read and the downloaders brought in step
    /// with them, so that the sync that read last is the one that decides last.
    pub async fn syncing(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.syncing.lock().await
    }

    /// Decides that the downloader of `config.id` runs on `config`, and starts it
    /// when it does not run. A running one takes `config`'s accounts and active jobs; its
    /// pause and speed limit change only through [`UsenetRuntime::apply_controls`]. The client sync calls it.
    pub async fn ensure(&self, config: &DownloaderConfig) -> Result<Arc<UsenetRuntime>, Error> {
        let mut decided = self.decided.lock().await;
        decided.insert(config.id.clone(), Some(config.clone()));
        let mut runtimes = self.runtimes.lock().await;
        if let Some(runtime) = runtimes.get(&config.id) {
            runtime.apply(config)?;
            return Ok(Arc::clone(runtime));
        }
        let runtime = UsenetRuntime::start(Arc::clone(&self.shared), config).await?;
        runtimes.insert(config.id.clone(), Arc::clone(&runtime));
        Ok(runtime)
    }

    /// The downloader of `config.id` for a caller that read `config` some time
    /// ago: the running one as it is, else one started on what the last decision
    /// set (or on `config` when none was made yet). `None` when the client was
    /// switched off or deleted since: it does not start again.
    pub async fn start(
        &self,
        config: &DownloaderConfig,
    ) -> Result<Option<Arc<UsenetRuntime>>, Error> {
        let decided = self.decided.lock().await;
        let config = match decided.get(&config.id) {
            Some(None) => return Ok(None),
            Some(Some(decided)) => decided,
            None => config,
        };
        let mut runtimes = self.runtimes.lock().await;
        if let Some(runtime) = runtimes.get(&config.id) {
            return Ok(Some(Arc::clone(runtime)));
        }
        let runtime = UsenetRuntime::start(Arc::clone(&self.shared), config).await?;
        runtimes.insert(config.id.clone(), Arc::clone(&runtime));
        Ok(Some(runtime))
    }

    /// The downloader of client `id`, when it runs.
    pub async fn get(&self, id: &str) -> Option<Arc<UsenetRuntime>> {
        self.runtimes.lock().await.get(id).cloned()
    }

    /// Every downloader that runs.
    pub async fn all(&self) -> Vec<Arc<UsenetRuntime>> {
        self.runtimes.lock().await.values().cloned().collect()
    }

    /// The ids of the downloaders that run.
    pub async fn ids(&self) -> Vec<String> {
        self.runtimes.lock().await.keys().cloned().collect()
    }

    /// Decides that the downloader of client `id` does not run (switched off) and
    /// stops it: its connections close and its jobs stop; they stay on disk and go
    /// on when it starts again. Returns once its job tasks have ended, so a
    /// downloader started after never runs a job beside them.
    pub async fn stop(&self, id: &str) {
        let mut decided = self.decided.lock().await;
        decided.insert(id.to_string(), None);
        let runtime = self.runtimes.lock().await.remove(id);
        if let Some(runtime) = runtime {
            runtime.shut_down();
            runtime.engine.halt_and_wait().await;
            tracing::info!("usenet engine: a downloader stopped");
        }
    }

    /// Stops every downloader at the end of the process: as [`Self::stop`], but nothing
    /// is decided, so each starts again at the next start. Their downloads keep what
    /// they wrote and go on from there. Returns once every job task has ended and the
    /// articles on the disk are deleted.
    pub async fn close(&self) {
        let _decided = self.decided.lock().await;
        let runtimes: Vec<_> = self.runtimes.lock().await.drain().map(|(_, r)| r).collect();
        for runtime in runtimes {
            runtime.shut_down();
            runtime.engine.halt_and_wait().await;
        }
        let cache = Arc::clone(&self.shared.cache);
        if let Err(error) = tokio::task::spawn_blocking(move || cache.close()).await {
            tracing::warn!(%error, "usenet engine: the article cache did not close");
        }
    }

    /// Removes the downloader of client `id` (deleted): it stops, and its jobs are
    /// deleted.
    pub async fn remove(&self, id: &str) {
        let mut decided = self.decided.lock().await;
        decided.insert(id.to_string(), None);
        let runtime = self.runtimes.lock().await.remove(id);
        match runtime {
            Some(runtime) => {
                runtime.shut_down();
                runtime.engine.halt_and_wait().await;
                runtime.engine.retire();
            }
            None => {
                let jobs = self.shared.folder.join(".jobs").join(safe(id));
                let _ = tokio::fs::remove_dir_all(jobs).await;
            }
        }
    }

    /// The engine that holds job `id`, whichever downloader runs it.
    pub async fn with_job(&self, id: &str) -> Option<Arc<UsenetEngine>> {
        self.runtimes
            .lock()
            .await
            .values()
            .find(|r| r.engine.jobs.lock().expect("jobs").contains_key(id))
            .map(|r| Arc::clone(&r.engine))
    }

    /// Takes the layout keys of files whose playback read zero-filled an article
    /// since the last call, on any downloader.
    pub async fn take_misses(&self) -> Vec<String> {
        let mut keys = HashSet::new();
        for runtime in self.all().await {
            keys.extend(runtime.take_misses());
        }
        keys.into_iter().collect()
    }
}

/// One built-in Usenet downloader: its NNTP client over its enabled accounts, its
/// jobs, its pause, speed limit and rate.
pub struct UsenetRuntime {
    id: String,
    pub(super) shared: Arc<Shared>,
    pub(super) client: Arc<Client>,
    /// The accounts installed in `client`.
    pub(super) installed: Mutex<Vec<Server>>,
    pub(super) engine: Arc<UsenetEngine>,
    pub(super) signals: Arc<Signals>,
    pub(super) flow: Arc<Flow>,
    /// The playback streams open on it, for its page.
    pub(super) open_streams: Arc<OpenStreams>,
    /// Held while the stored pause and limit are read and applied, so that the last
    /// to apply is the last to have read.
    controls: tokio::sync::Mutex<()>,
    rewarm: Arc<tokio::sync::Notify>,
    stopped: CancellationToken,
}

impl Drop for UsenetRuntime {
    fn drop(&mut self) {
        self.shut_down();
    }
}

impl UsenetRuntime {
    async fn start(shared: Arc<Shared>, config: &DownloaderConfig) -> Result<Arc<Self>, Error> {
        let options = ClientOptions {
            pipeline_depth: 4,
            timeout: Duration::from_secs(30),
            idle_timeout: shared.idle_timeout,
        };
        let flow = Arc::new(Flow {
            gate: Gate::default(),
            limiter: Limiter::default(),
            collector: Arc::new(Collector::new()),
        });
        // Before the engine loads its jobs from disk: a stored pause holds them
        // from their first article.
        flow.gate.set(config.pause);
        flow.limiter.set(config.speed_limit);
        let client = Arc::new(
            Client::new(
                config.servers.iter().map(to_provider),
                options,
                Arc::clone(&flow.collector) as Arc<dyn moss_usenet::nntp::Metrics>,
            )
            .map_err(err)?,
        );
        let sink_cache = Arc::clone(&shared.cache);
        client.set_sink(Box::new(move |id, workload, body, drained| {
            if drained && workload == Workload::Stream {
                sink_cache.insert(id, body.data.clone());
            }
        }));
        client.set_repairs(repair_lookup(
            Arc::clone(&shared.patches),
            shared.patches_dir(),
        ));
        let signals: Arc<Signals> = Arc::default();
        let engine = UsenetEngine::start_on(
            config,
            shared.folder.clone(),
            Arc::clone(&client),
            shared.budget.clone(),
            Arc::clone(&signals),
            Arc::clone(&flow),
            Arc::clone(&shared.on_settled),
        );
        let runtime = Arc::new(Self {
            id: config.id.clone(),
            shared,
            client,
            installed: Mutex::new(config.servers.clone()),
            engine,
            signals,
            flow,
            open_streams: Arc::default(),
            controls: tokio::sync::Mutex::new(()),
            rewarm: Arc::new(tokio::sync::Notify::new()),
            stopped: CancellationToken::new(),
        });
        runtime.spawn_warm();
        Ok(runtime)
    }

    /// Takes `config`'s accounts and how many of its jobs are active at once.
    fn apply(&self, config: &DownloaderConfig) -> Result<(), Error> {
        {
            let mut installed = self.installed.lock().expect("installed");
            if *installed != config.servers {
                self.client
                    .replace(config.servers.iter().map(to_provider))
                    .map_err(err)?;
                installed.clone_from(&config.servers);
                self.rewarm.notify_one();
            }
        }
        self.engine.set_active_jobs(config.active_jobs);
        Ok(())
    }

    /// Stops the jobs and closes the connections.
    fn shut_down(&self) {
        self.stopped.cancel();
        self.engine.halt();
        let _ = self.client.replace(std::iter::empty());
    }

    fn spawn_warm(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let client = Arc::clone(&self.client);
        let rewarm = Arc::clone(&self.rewarm);
        let period = (self.shared.idle_timeout / 2).max(Duration::from_millis(10));
        let stopped = self.stopped.clone();
        handle.spawn(async move {
            stopped
                .run_until_cancelled(async move {
                    let mut ticks = tokio::time::interval(period);
                    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    loop {
                        tokio::select! {
                            _ = ticks.tick() => {}
                            () = rewarm.notified() => {}
                        }
                        client.warm().await;
                    }
                })
                .await;
        });
    }

    /// The download client's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The engine that runs this downloader's jobs.
    pub fn engine(&self) -> &Arc<UsenetEngine> {
        &self.engine
    }

    /// Root folder for jobs and patches.
    pub fn folder(&self) -> &Path {
        &self.shared.folder
    }

    /// This downloader's NNTP client.
    pub fn client(&self) -> UsenetClient {
        UsenetClient(Arc::clone(&self.client))
    }

    /// Whether any account is installed.
    pub fn has_providers(&self) -> bool {
        !self.client.providers().is_empty()
    }

    /// Reads the patch list of `job` from disk, once (see [`UsenetRuntimes::load_patches`]).
    pub fn load_patches(&self, job: &str) {
        self.shared.load_patches(job);
    }

    /// Whether a patch serves `message_id`.
    pub fn patched(&self, message_id: &str) -> bool {
        self.shared.patched(message_id)
    }

    /// Counts one more open stream or running download on this downloader while held.
    pub fn activity(&self) -> Activity {
        Activity::start(&self.signals)
    }

    /// Whether any stream is open or any download runs on this downloader. A
    /// file vod keeps open holds no stream once its readers are idle (see
    /// [`IDLE_CLOSE`](moss_vodengine::storage::stream::IDLE_CLOSE)).
    pub fn busy(&self) -> bool {
        self.signals.open.load(Ordering::SeqCst) > 0
    }

    /// Holds the downloads of this downloader: a download takes no new article and a
    /// check does not start until the pause ends. `None` lets them go on. Playback,
    /// probes, health checks and other downloaders are never held.
    pub fn set_pause(&self, pause: Option<Pause>) {
        self.flow.gate.set(pause);
    }

    /// The pause in force now: a timed one is gone once its time has come.
    pub fn pause(&self) -> Option<Pause> {
        self.flow.gate.current(std::time::SystemTime::now())
    }

    /// Limits every download of this downloader together to `bytes_per_second`;
    /// `None` is no limit. Applies at once, to downloads under way too. Playback,
    /// probes, health checks and other downloaders are never limited.
    pub fn set_speed_limit(&self, bytes_per_second: Option<u64>) {
        self.flow.limiter.set(bytes_per_second);
    }

    /// Returns once `n` downloads or checks wait for a pause to end (tests).
    #[cfg(any(test, feature = "testing"))]
    pub async fn wait_parked(&self, n: usize) {
        self.flow.gate.wait_parked(n).await;
    }

    /// Applies the pause and the speed limit that `read` finds where they are kept.
    ///
    /// Callers that apply what is stored race: one reads, another stores and applies,
    /// and the first then applies what it read, which is old. `read` therefore runs
    /// inside a lock that is held until both are applied, so whoever applies last has
    /// read last. An error from `read` changes nothing.
    pub async fn apply_controls<E>(
        &self,
        read: impl std::future::Future<Output = Result<(Option<Pause>, Option<u64>), E>>,
    ) -> Result<(), E> {
        let _one_at_a_time = self.controls.lock().await;
        let (pause, speed_limit) = read.await?;
        self.set_pause(pause);
        self.set_speed_limit(speed_limit);
        Ok(())
    }

    /// The speed limit in force, in bytes per second.
    pub fn speed_limit(&self) -> Option<u64> {
        self.flow.limiter.rate()
    }

    /// Takes the layout keys of files whose playback read zero-filled an article
    /// since the last call.
    pub fn take_misses(&self) -> Vec<String> {
        std::mem::take(&mut *self.signals.misses.lock().expect("misses"))
            .into_iter()
            .collect()
    }

    /// Opens an on-demand playback stream for file `file_id` (its post list `key`),
    /// loading `job`'s PAR2 repair patches first if provided. The downloader's page
    /// lists it while it is open.
    pub async fn open_stream(
        &self,
        file_id: &str,
        key: &str,
        name: &str,
        job: Option<&str>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        self.open_with(ReaderOpts::playback(), file_id, key, name, job)
            .await
    }

    /// [`open_stream`](Self::open_stream) for a title that a device saves: behind
    /// playback, on at most [`SAVE_CONNECTIONS`](moss_usenet::reader::SAVE_CONNECTIONS)
    /// connections for all saves.
    pub async fn open_for_save(
        &self,
        file_id: &str,
        key: &str,
        name: &str,
        job: Option<&str>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        self.open_with(ReaderOpts::save(), file_id, key, name, job)
            .await
    }

    async fn open_with(
        &self,
        opts: ReaderOpts,
        file_id: &str,
        key: &str,
        name: &str,
        job: Option<&str>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        let layout = self.shared.load_layout(file_id, key).await?;
        self.open_streams.track(file_id, name, |received| {
            self.open_counted(&layout, opts, name, job, Some(received))
        })
    }

    /// Opens an on-demand playback stream over `layout` on this downloader's NNTP
    /// client, with the shared cache and budget and this downloader's miss and
    /// activity tracking, loading `job`'s PAR2 repair patches first if provided.
    pub fn open_stored(
        &self,
        layout: &StoredLayout,
        name: &str,
        job: Option<&str>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        self.open_counted(layout, ReaderOpts::playback(), name, job, None)
    }

    /// [`open_stored`](Self::open_stored), telling `received` what the accounts deliver.
    pub(super) fn open_counted(
        &self,
        layout: &StoredLayout,
        opts: ReaderOpts,
        name: &str,
        job: Option<&str>,
        received: Option<Received>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        if let Some(job) = job {
            self.shared.load_patches(job);
        }
        open_source_reader(
            &self.client,
            &self.shared.cache,
            &self.shared.budget,
            &self.signals,
            layout,
            opts,
            name,
            None,
            None,
            received,
        )
    }

    /// Default `(initial_ahead, max_ahead)` segment window for the playback preset.
    pub fn playback_window_defaults() -> (usize, usize) {
        let opts = ReaderOpts::playback();
        (opts.initial_ahead, opts.max_ahead)
    }

    /// Opens a playback stream over `layout` on this downloader, with optional
    /// read-ahead window overrides (defaulting to [`ReaderOpts::playback`]).
    pub fn open_playback_with_window(
        &self,
        layout: &StoredLayout,
        name: &str,
        initial_ahead: Option<usize>,
        max_ahead: Option<usize>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        open_source_reader(
            &self.client,
            &self.shared.cache,
            &self.shared.budget,
            &self.signals,
            layout,
            ReaderOpts::playback(),
            name,
            initial_ahead,
            max_ahead,
            None,
        )
    }

    /// Opens a playback stream over `layout` with a fresh, cold segment cache, on
    /// this downloader's NNTP client and the shared budget.
    pub fn open_cold_playback_with_window(
        &self,
        layout: &StoredLayout,
        name: &str,
        initial_ahead: Option<usize>,
        max_ahead: Option<usize>,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        let cold_cache = Arc::new(Cache::new(SEGMENT_CACHE_BYTES));
        open_source_reader(
            &self.client,
            &cold_cache,
            &self.shared.budget,
            &self.signals,
            layout,
            ReaderOpts::playback(),
            name,
            initial_ahead,
            max_ahead,
            None,
        )
    }
}

/// Opens a playback reader over `layout`, with optional read-ahead window overrides
/// (defaulting to those of `opts`). A zero-filled article notes a miss of
/// the file in `signals`; the reader counts as activity while it is open.
#[allow(clippy::too_many_arguments)]
fn open_source_reader(
    client: &Arc<Client>,
    cache: &Arc<Cache>,
    budget: &Budget,
    signals: &Arc<Signals>,
    layout: &StoredLayout,
    opts: ReaderOpts,
    name: &str,
    initial_ahead: Option<usize>,
    max_ahead: Option<usize>,
    received: Option<Received>,
) -> Result<Pin<Box<dyn Stream>>, Error> {
    let (key, source) = (layout.key().to_string(), layout.source());
    let miss_signals = Arc::clone(signals);
    let report: Report = Arc::new(move |_, _| miss_signals.note_miss(&key));
    let filler = Filler::for_name(name);
    let mut opts = opts.with_filler(filler);
    if let Some(max) = max_ahead {
        opts.max_ahead = max.max(1);
    }
    if let Some(initial) = initial_ahead {
        opts.initial_ahead = initial.max(1);
    }
    opts.initial_ahead = opts.initial_ahead.min(opts.max_ahead);
    let mut reader = source
        .open(Arc::clone(client), opts, budget.clone())
        .map_err(err)?
        .with_cache(Arc::clone(cache))
        .with_report(report);
    if let Some(received) = received {
        reader = reader.with_received(received);
    }
    Ok(Box::pin(Counted {
        inner: Box::pin(ReadAhead(reader)),
        _activity: Activity::start(signals),
    }))
}

/// Moves the jobs saved before each downloader had its own folder: every
/// `<folder>/.jobs/<dir>/<job>.json` whose `<dir>` is not in `current` (the folder
/// names of the downloaders that exist, [`safe`] of their ids) goes to
/// `.jobs/<owner>/`, where `owner(dir, job)` names its downloader. A job without an
/// owner stays where it is. A job its owner already holds is not moved again, so a
/// move that stopped half way goes on where it stopped. Returns how many moved.
pub fn move_legacy_jobs(
    folder: &Path,
    current: &HashSet<String>,
    owner: impl Fn(&str, &str) -> Option<String>,
) -> std::io::Result<usize> {
    let jobs = folder.join(".jobs");
    let dirs = match std::fs::read_dir(&jobs) {
        Ok(dirs) => dirs,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut moved = 0;
    for dir in dirs {
        let dir = dir?;
        let Some(name) = dir.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if current.contains(&name) || !dir.file_type()?.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(dir.path())? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(job) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(to) = owner(&name, job) else {
                tracing::warn!(
                    job,
                    "usenet engine: a saved job belongs to no downloader; it stays"
                );
                continue;
            };
            let to = jobs.join(safe(&to));
            std::fs::create_dir_all(&to)?;
            let target = to.join(format!("{job}.json"));
            if target.exists() {
                std::fs::remove_file(&path)?;
            } else {
                std::fs::rename(&path, &target)?;
                moved += 1;
            }
        }
        // Empty once every job moved (a `.json.tmp` of a write that never
        // finished goes with it); a job without an owner keeps it.
        let leftovers = std::fs::read_dir(dir.path())?
            .flatten()
            .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"));
        if !leftovers {
            let _ = std::fs::remove_dir_all(dir.path());
        }
    }
    Ok(moved)
}
