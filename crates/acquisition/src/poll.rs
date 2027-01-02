//! Polling: follow open grabs in their clients, import what finished,
//! blocklist what failed.
//!
//! One pass reads each client with open grabs once. Passes run every
//! [`POLL_EVERY`], and also soon after a [`PollWaker`] wakes the poller (a
//! new grab, or a built-in Usenet job that completed or failed). A grab
//! moves:
//! - queued, paused, downloading, checking or warning in the client →
//!   `downloading`;
//! - failed → `failed`, on the blocklist, removed from the client when the
//!   client says so;
//! - completed → `importing` while the files are imported, then `imported`
//!   (removed from the client when set and no longer seeding) or, when the
//!   import fails, `import_failed` or `failed` as the client says. A failed
//!   import is not tried again by later passes: `import_failed` waits for an
//!   administrator (`POST /admin/grabs/{id}/import`). Only a download whose
//!   client gives no output path stays `completed` for the next pass. A grab
//!   left `importing` by a stop goes back to `completed` at the next start;
//! - not in the client for [`LOST_AFTER`] passes, or its client deleted →
//!   `lost`.
//!
//! Each move is made from the state the pass read: a grab that another
//! writer changed meanwhile (an administrator's remove, retry or mark, or a
//! pass beside this one) keeps that writer's state, and the pass leaves it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use super::blocklist::Blocklist;
use super::grab::{state, GrabRecord, GrabStore, TitleCheck};
use super::import::{ImportError, Importer, Target};
use crate::clients::model::ClientSettings;
use crate::clients::store::{Error as StoreError, Store as ClientStore};
use moss_download::{map_path, DownloadItem, ItemStatus, OnImportFailure};
use moss_jobs::schedules::{OneTaskJob, Registry};
use moss_jobs::tasks::{self, Kind, Level, Priority, Scheduler, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_platform::timestamp::Timestamp;

/// Passes without the grab in its client before it is lost.
pub const LOST_AFTER: i64 = 3;

/// How often the timer polls.
pub const POLL_EVERY: Duration = Duration::from_secs(60);

/// The refresh as a job: one pass per run. It needs no worker slot, so it
/// starts on time while a library scan holds them all.
pub const REFRESH: OneTaskJob = OneTaskJob {
    job: "downloads.refresh",
    key: "downloads.refresh",
    task: "downloads.refresh",
    level: Priority::Background,
};

/// How long a wake waits before its pass, so that wakes close together
/// (several grabs at once) run one pass. Short: a Usenet job that settles
/// is playable only after this pass imports it, so every millisecond here is
/// time to the first frame.
pub const WAKE_DEBOUNCE: Duration = Duration::from_millis(10);

/// Asks the poller for a pass soon, without waiting for its timer. A wake
/// that comes during a pass gives one more pass after it.
#[derive(Debug, Clone, Default)]
pub struct PollWaker(Arc<Notify>);

impl PollWaker {
    /// Asks for a pass.
    pub fn wake(&self) {
        // One stored permit: wakes before the poller waits again add up to
        // one pass.
        self.0.notify_one();
    }
}

/// What one pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollReport {
    /// Open grabs looked at.
    pub checked: usize,
    /// Grabs imported.
    pub imported: usize,
    /// Grabs that failed.
    pub failed: usize,
    /// Grabs lost.
    pub lost: usize,
    /// Clients that could not be read, with the reason.
    pub client_errors: Vec<String>,
}

/// The result of a [`REFRESH`] job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct RefreshResult {
    /// Open downloads looked at.
    pub checked: usize,
    /// Downloads imported into a library.
    pub imported: usize,
    /// Downloads that failed.
    pub failed: usize,
    /// Downloads their client no longer has.
    pub lost: usize,
}

/// What follows an administrator's remove of a grab (Sonarr's "Blocklist
/// Release" choice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    /// The release is not blocked; the request that held the grab is
    /// cancelled.
    Cancel,
    /// The release is blocked and the next one is searched for at once.
    BlockAndSearch,
    /// The release is blocked; the request waits for the sweep's next search.
    BlockOnly,
}

impl Removed {
    /// Whether the release went on the blocklist.
    pub fn blocked(self) -> bool {
        self != Removed::Cancel
    }
}

/// Told when a grab ends, so whatever asked for it can move on.
#[async_trait::async_trait]
pub trait GrabEvents: Send + Sync {
    /// The grab was imported.
    async fn imported(&self, grab_id: &str);
    /// The grab failed. `research` is whether to search again (the client's
    /// `redownload_failed`). `transient` when the failure was not the
    /// release's fault (the Usenet providers stayed unavailable through
    /// every retry): the release is not blocklisted, and a search now would
    /// hit the same outage. Otherwise the release is blocklisted by now.
    async fn failed(&self, grab_id: &str, reason: &str, research: bool, transient: bool);
    /// An administrator removed the grab; `how` says whether the release
    /// went on the blocklist and whether the next one is searched for now.
    async fn removed(&self, grab_id: &str, how: Removed) {
        let _ = (grab_id, how);
    }
    /// The import of the finished download failed and waits for an
    /// administrator.
    async fn import_failed(&self, grab_id: &str, reason: &str) {
        let _ = (grab_id, reason);
    }
}

/// The refresh timer: at once, then [`POLL_EVERY`] after each run ends,
/// and [`WAKE_DEBOUNCE`] after a wake on `waker`.
pub fn refresh_timer(waker: &PollWaker) -> Timer {
    Timer::new(REFRESH.job, When::Every(POLL_EVERY))
        .first(First::Now)
        .wake(Arc::clone(&waker.0))
        .debounce(WAKE_DEBOUNCE, WAKE_DEBOUNCE)
}

/// Tells every listener in order.
pub struct Fanout(pub Vec<Arc<dyn GrabEvents>>);

#[async_trait::async_trait]
impl GrabEvents for Fanout {
    async fn imported(&self, grab_id: &str) {
        for e in &self.0 {
            e.imported(grab_id).await;
        }
    }
    async fn failed(&self, grab_id: &str, reason: &str, research: bool, transient: bool) {
        for e in &self.0 {
            e.failed(grab_id, reason, research, transient).await;
        }
    }
    async fn removed(&self, grab_id: &str, how: Removed) {
        for e in &self.0 {
            e.removed(grab_id, how).await;
        }
    }
    async fn import_failed(&self, grab_id: &str, reason: &str) {
        for e in &self.0 {
            e.import_failed(grab_id, reason).await;
        }
    }
}

/// Follows open grabs.
pub struct Poller {
    grabs: GrabStore,
    clients: ClientStore,
    blocklist: Blocklist,
    importer: Importer,
    events: Option<Arc<dyn GrabEvents>>,
    http: reqwest::Client,
    waker: PollWaker,
    usenet: Option<Arc<moss_download::engine_usenet::UsenetRuntimes>>,
}

impl Poller {
    /// A poller over the stores, importing with `importer`.
    pub fn new(
        grabs: GrabStore,
        clients: ClientStore,
        blocklist: Blocklist,
        importer: Importer,
        waker: PollWaker,
    ) -> Poller {
        Poller {
            grabs,
            clients,
            blocklist,
            importer,
            events: None,
            http: moss_download::http_client(),
            waker,
            usenet: None,
        }
    }

    /// Uses `usenet` for built-in Usenet clients.
    pub fn with_usenet(
        mut self,
        usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    ) -> Poller {
        self.usenet = Some(usenet);
        self
    }

    /// Tells `events` when a grab is imported or fails.
    pub fn with_events(mut self, events: Arc<dyn GrabEvents>) -> Poller {
        self.events = Some(events);
        self
    }

    /// The handle that asks this poller for a pass.
    pub fn waker(&self) -> PollWaker {
        self.waker.clone()
    }

    /// Registers the [`REFRESH`] kind. Call it before the scheduler runs.
    pub fn register(self: &Arc<Self>, scheduler: &Scheduler) -> tasks::Result<()> {
        let poller = Arc::clone(self);
        scheduler.register(
            Kind::new(REFRESH.task, move |_, rt| {
                let poller = Arc::clone(&poller);
                Box::pin(async move { poller.refresh(&rt).await })
            })
            .upkeep(),
        )
    }

    /// One pass as a task: logged when it moved a grab on, failed while a
    /// client could not be read.
    async fn refresh(&self, rt: &tasks::Runtime) -> Result<(), TaskFailure> {
        let r = self.poll_once().await;
        let result = RefreshResult {
            checked: r.checked,
            imported: r.imported,
            failed: r.failed,
            lost: r.lost,
        };
        rt.set_result(|_| tasks::to_raw(&result)).await;
        if r.imported + r.failed + r.lost > 0 {
            rt.log(
                Level::Info,
                "refreshed the download queue",
                vec![
                    ("checked", r.checked.into()),
                    ("imported", r.imported.into()),
                    ("failed", r.failed.into()),
                    ("lost", r.lost.into()),
                ],
            );
        }
        if r.client_errors.is_empty() {
            Ok(())
        } else {
            Err(TaskFailure::plain(r.client_errors.join("; ")))
        }
    }

    /// Puts grabs left `importing` by an earlier stop back to `completed`,
    /// then starts the [`REFRESH`] job every [`POLL_EVERY`] after the last
    /// one ended, and [`WAKE_DEBOUNCE`] after a wake, on `background` until
    /// it is cancelled.
    pub fn start(
        self: Arc<Self>,
        scheduler: Arc<Scheduler>,
        schedules: Arc<Registry>,
        background: &moss_platform::background::Background,
    ) -> tokio::task::JoinHandle<()> {
        schedules.register(
            REFRESH.job,
            "Download Queue Refresh",
            &moss_platform::schedule::Schedule::Every(
                moss_platform::timestamp::Duration::from_std(POLL_EVERY),
            ),
            true,
        );
        schedules.set_runner(REFRESH.job, REFRESH.runner(Arc::clone(&scheduler)));
        let cancel = background.token();
        background.spawn(REFRESH.job, async move {
            match self.grabs.reset_importing(Timestamp::now()).await {
                Ok(0) => {}
                Ok(n) => {
                    tracing::info!(grabs = n, "downloads: unfinished imports will run again")
                }
                Err(e) => {
                    tracing::error!(error = %e, "downloads: cannot reset unfinished imports")
                }
            }
            refresh_timer(&self.waker)
                .run(Some(schedules), cancel.clone(), move |_| {
                    let (scheduler, cancel) = (Arc::clone(&scheduler), cancel.clone());
                    async move { REFRESH.run_timed(&scheduler, &cancel).await }
                })
                .await;
        })
    }

    /// Moves the grab from `from` (the state this pass knows it in) to
    /// `new_state`; whether it moved. When another writer changed the grab
    /// since (an administrator removed it, retried its import or marked it
    /// failed, or a pass beside this one moved it on), its state stands and
    /// this pass leaves the grab alone: what would follow the move (events,
    /// the blocklist, removal from the client, the import) does not happen.
    async fn set(
        &self,
        grab: &GrabRecord,
        from: &str,
        new_state: &str,
        message: Option<&str>,
    ) -> bool {
        match self
            .grabs
            .transition(&grab.id, &[from], new_state, message, Timestamp::now())
            .await
        {
            Ok(true) => true,
            Ok(false) => {
                tracing::debug!(
                    grab = %grab.id,
                    from,
                    to = new_state,
                    "downloads: the grab changed during the pass; left as it is"
                );
                false
            }
            Err(e) => {
                tracing::error!(grab = %grab.id, error = %e, "downloads: cannot save the grab");
                false
            }
        }
    }

    /// One pass over every open grab.
    pub async fn poll_once(&self) -> PollReport {
        let mut report = PollReport::default();
        self.remove_owed(&mut report).await;
        let open = match self.grabs.open().await {
            Ok(open) => open,
            Err(e) => {
                report.client_errors.push(e.to_string());
                return report;
            }
        };
        report.checked = open.len();
        let mut by_client: BTreeMap<Option<String>, Vec<GrabRecord>> = BTreeMap::new();
        for grab in open {
            by_client
                .entry(grab.client_id.clone())
                .or_default()
                .push(grab);
        }
        for (client_id, grabs) in by_client {
            let stored = match client_id {
                None => Err(StoreError::NotFound),
                Some(id) => self.clients.get_client(&id).await,
            };
            let stored = match stored {
                Ok(s) => s,
                Err(StoreError::NotFound) => {
                    for grab in &grabs {
                        let lost = self
                            .set(
                                grab,
                                &grab.state,
                                state::LOST,
                                Some("the download client was deleted"),
                            )
                            .await;
                        if lost {
                            report.lost += 1;
                        }
                    }
                    continue;
                }
                Err(e) => {
                    report.client_errors.push(e.to_string());
                    continue;
                }
            };
            // Each grab is in the category it was sent with: one ask per
            // category, so a change of the client's category loses nothing.
            let mut by_category: BTreeMap<String, Vec<&GrabRecord>> = BTreeMap::new();
            for grab in &grabs {
                by_category
                    .entry(grab.connection(&stored).category().to_string())
                    .or_default()
                    .push(grab);
            }
            for grabs in by_category.into_values() {
                let adapter = moss_download::build_with(
                    stored.settings.client_kind(),
                    grabs[0].connection(&stored),
                    self.http.clone(),
                    self.usenet.as_ref(),
                );
                let items = match adapter.items().await {
                    Ok(items) => items,
                    Err(e) => {
                        report
                            .client_errors
                            .push(format!("{}: {e}", stored.settings.name));
                        continue;
                    }
                };
                for grab in grabs {
                    // A pass that runs beside another (an administrator's) leaves
                    // an import in progress alone.
                    if grab.state == state::IMPORTING {
                        continue;
                    }
                    let item = items
                        .iter()
                        .find(|i| i.id.eq_ignore_ascii_case(&grab.client_item_id));
                    let Some(item) = item else {
                        match self.grabs.mark_missing(&grab.id, Timestamp::now()).await {
                            Ok(n) if n >= LOST_AFTER => {
                                let lost = self
                                    .set(
                                        grab,
                                        &grab.state,
                                        state::LOST,
                                        Some("the download client no longer has it"),
                                    )
                                    .await;
                                if lost {
                                    report.lost += 1;
                                }
                            }
                            Ok(_) => {}
                            Err(e) => report.client_errors.push(e.to_string()),
                        }
                        continue;
                    };
                    match item.status {
                        ItemStatus::Queued
                        | ItemStatus::Paused
                        | ItemStatus::Downloading
                        | ItemStatus::Checking
                        | ItemStatus::Warning => {
                            self.set(
                                grab,
                                &grab.state,
                                state::DOWNLOADING,
                                item.message.as_deref(),
                            )
                            .await;
                        }
                        ItemStatus::Failed => {
                            let reason = item.message.as_deref().unwrap_or("the download failed");
                            // A transient failure (the providers stayed down) is
                            // not the release's fault: it stays grabbable.
                            let failed = self
                                .fail(
                                    grab,
                                    &grab.state,
                                    reason,
                                    item.retryable,
                                    adapter.as_ref(),
                                    &stored.settings,
                                )
                                .await;
                            if failed {
                                report.failed += 1;
                            }
                        }
                        ItemStatus::Completed => {
                            let done = self
                                .complete(grab, item, adapter.as_ref(), &stored.settings)
                                .await;
                            if done {
                                report.imported += 1;
                            }
                        }
                    }
                }
            }
        }
        report
    }

    /// Asks the clients again for the removals they could not do before.
    async fn remove_owed(&self, report: &mut PollReport) {
        let owed = match self.grabs.removals_owed().await {
            Ok(owed) => owed,
            Err(e) => return report.client_errors.push(e.to_string()),
        };
        for grab in owed {
            let stored = match &grab.client_id {
                None => Err(StoreError::NotFound),
                Some(id) => self.clients.get_client(id).await,
            };
            let stored = match stored {
                Ok(stored) => stored,
                // A deleted client has nothing left to remove.
                Err(StoreError::NotFound) => {
                    self.grabs.set_removal_owed(&grab.id, false).await;
                    continue;
                }
                Err(e) => {
                    report.client_errors.push(e.to_string());
                    continue;
                }
            };
            let adapter = moss_download::build_with(
                stored.settings.client_kind(),
                grab.connection(&stored),
                self.http.clone(),
                self.usenet.as_ref(),
            );
            if let Err(e) = self.grabs.remove_from_client(&grab, adapter.as_ref()).await {
                report
                    .client_errors
                    .push(format!("{}: {e}", stored.settings.name));
            }
        }
    }

    /// Puts the grab's release on the blocklist; a failure is logged.
    async fn blocklist_release(&self, grab: &GrabRecord, reason: &str) {
        if let Err(e) = self
            .blocklist
            .add(
                &grab.release_title,
                grab.info_hash.as_deref(),
                grab.protocol,
                grab.indexer_id.as_deref(),
                grab.info_url.as_deref(),
                Some(&grab.id),
                reason,
                Timestamp::now(),
            )
            .await
        {
            tracing::error!(grab = %grab.id, error = %e, "downloads: cannot blocklist the release");
        }
    }

    /// Marks a download that failed, in the client or because its files are
    /// broken, `failed`; whether it did (the grab was still `from`).
    /// `transient`: another try of the same release can work.
    async fn fail(
        &self,
        grab: &GrabRecord,
        from: &str,
        reason: &str,
        transient: bool,
        adapter: &dyn moss_download::DownloadClient,
        settings: &ClientSettings,
    ) -> bool {
        let remove = settings.remove_failed;
        // A lost move (an administrator removed the grab or marked it failed
        // first) skips the client removal below too: the writer that won
        // owns it (see `delete_grab` and `mark_failed`).
        if !self.set(grab, from, state::FAILED, Some(reason)).await {
            return false;
        }
        if !transient {
            self.blocklist_release(grab, reason).await;
        }
        crate::grab_history::download_failed(self.grabs.db(), grab, reason, false).await;
        if remove {
            let _ = self.grabs.remove_from_client(grab, adapter).await;
        }
        if let Some(events) = &self.events {
            events
                .failed(
                    &grab.id,
                    reason,
                    settings.redownload_failed.unwrap_or(true),
                    transient,
                )
                .await;
        }
        true
    }

    /// Stores the PAR2 set and posted date of a built-in Usenet job, before
    /// the job (and its NZB) is removed. A failure is logged.
    async fn keep_usenet_release(&self, grab: &GrabRecord) {
        let id = &grab.client_item_id;
        let Some(usenet) = &self.usenet else {
            return;
        };
        let Some(engine) = usenet.with_job(id).await else {
            return;
        };
        let Some(release) = engine.release(id) else {
            return;
        };
        let store = super::usenet_release::UsenetReleases::new(self.grabs.db().clone());
        if let Err(e) = store
            .save(
                id,
                Some(&grab.id),
                &grab.release_title,
                &release,
                Timestamp::now(),
            )
            .await
        {
            tracing::warn!(grab = %grab.id, error = %e, "downloads: cannot store the PAR2 set");
            return;
        }
        // A `full` import counts as the first health check.
        if let Some(verify) = engine.verify(id) {
            if let Err(e) = store.set_verify(id, verify.key()).await {
                tracing::warn!(grab = %grab.id, error = %e, "downloads: cannot store the import check");
            }
        }
    }

    /// Imports a completed download; whether it was imported.
    async fn complete(
        &self,
        grab: &GrabRecord,
        item: &DownloadItem,
        adapter: &dyn moss_download::DownloadClient,
        settings: &ClientSettings,
    ) -> bool {
        let remove = settings.remove_completed;
        let remove_failed = settings.remove_failed;
        let on_import_failure = settings.on_import_failure.unwrap_or_default();
        let Some(remote) = item.output_path.as_deref() else {
            self.set(
                grab,
                &grab.state,
                state::COMPLETED,
                Some("the client gave no output path"),
            )
            .await;
            return false;
        };
        let local = map_path(&settings.path_mappings, remote);
        let target: Option<Target> = grab
            .target
            .clone()
            .and_then(|t| serde_json::from_value(t).ok());
        // Claims the import: of two passes (or a pass and an administrator)
        // that read the grab, only one moves it on.
        if !self.set(grab, &grab.state, state::IMPORTING, None).await {
            return false;
        }
        let started = Instant::now();
        // From when the built-in engine finished the job (other clients do
        // not say).
        let waited_ms = item
            .finished_at
            .map(|at| started.saturating_duration_since(at).as_millis() as u64);
        let result = self
            .importer
            .import_grab(
                target.as_ref(),
                &local,
                &grab.release_title,
                grab.protocol,
                Some(&grab.id),
                grab.title_check == Some(TitleCheck::Trusted),
            )
            .await;
        let import_ms = started.elapsed().as_millis() as u64;
        tracing::info!(
            grab = %grab.id,
            release = %grab.release_title,
            waited_ms,
            import_ms,
            files = result.as_ref().map_or(0, |i| i.files.len()),
            outcome = if result.is_ok() { "imported" } else { "failed" },
            "downloads: import finished"
        );
        match result {
            Ok(imported) => {
                let message = import_message(&imported);
                self.keep_usenet_release(grab).await;
                if !self
                    .set(grab, state::IMPORTING, state::IMPORTED, Some(&message))
                    .await
                {
                    return false;
                }
                if let Some(events) = &self.events {
                    events.imported(&grab.id).await;
                }
                if remove && !item.seeding {
                    let _ = self.grabs.remove_from_client(grab, adapter).await;
                }
                true
            }
            // The client did not see it, but the download failed.
            Err(e @ ImportError::Broken(_)) => {
                let reason = e.to_string();
                self.fail(grab, state::IMPORTING, &reason, false, adapter, settings)
                    .await;
                false
            }
            Err(e) => {
                let reason = e.to_string();
                tracing::warn!(grab = %grab.id, error = %reason, "downloads: the import failed");
                // Written before the move below, which may lose: the attempt
                // did fail, whoever moves the grab on.
                crate::grab_history::import_failed(self.grabs.db(), grab, &reason).await;
                let check =
                    matches!(e, ImportError::OtherTitle(_)).then_some(TitleCheck::OtherTitle);
                if let Err(e) = self.grabs.set_title_check(&grab.id, check).await {
                    tracing::error!(grab = %grab.id, error = %e, "downloads: cannot save the title check");
                }
                match on_import_failure {
                    OnImportFailure::Wait => {
                        if !self
                            .set(grab, state::IMPORTING, state::IMPORT_FAILED, Some(&reason))
                            .await
                        {
                            return false;
                        }
                        if let Some(events) = &self.events {
                            events.import_failed(&grab.id, &reason).await;
                        }
                    }
                    OnImportFailure::Research => {
                        let reason = format!("the import failed: {reason}");
                        if !self
                            .set(grab, state::IMPORTING, state::FAILED, Some(&reason))
                            .await
                        {
                            return false;
                        }
                        self.blocklist_release(grab, &reason).await;
                        if remove_failed {
                            let _ = self.grabs.remove_from_client(grab, adapter).await;
                        }
                        if let Some(events) = &self.events {
                            events.failed(&grab.id, &reason, true, false).await;
                        }
                    }
                }
                false
            }
        }
    }
}

/// The grab's note after an import: how many files were written, and how
/// many were left out because a better file is already there. It is shown beside
/// the result ("Imported"), so it does not repeat that word.
pub(super) fn import_message(imported: &super::import::Imported) -> String {
    let files = match imported.files.len() {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    match (imported.files.len(), imported.kept.len()) {
        (0, k) if k > 0 => "a better file is already there".to_string(),
        (_, 0) => files,
        (_, k) => format!("{files}; {k} left out: a better file is already there"),
    }
}
