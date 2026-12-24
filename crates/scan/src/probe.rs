//! The probe handler and the immediate probe. Port of
//! `internal/catalog/scan/probe.go`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::Scanner;
use moss_catalog::VideoFile;
use moss_jobs::tasks::{NewTask, Task, TaskFailure};
use moss_vodengine::storage::stream::Unavailable;

/// A probe task's payload. `path` is for the admin's failed list; the handler
/// works from the file id and version.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ProbePayload {
    pub file_id: String,
    pub version: String,
    pub path: String,
}

/// The task that probes `file` at its current version. Its key is
/// `<file id>@<version>`, so a changed file gets a new task and the old one
/// finds itself superseded.
pub(crate) fn probe_task(file: &VideoFile) -> NewTask {
    let payload = ProbePayload {
        file_id: file.id.clone(),
        version: file.version.clone(),
        path: file.rel_path.clone(),
    };
    let json = serde_json::to_value(&payload).unwrap_or(serde_json::Value::Null);
    NewTask {
        kind: super::KIND_PROBE.to_string(),
        key: format!("{}@{}", file.id, file.version),
        payload: Some(json),
        skip_if_failed: true,
        ..NewTask::default()
    }
}

/// The probe handler. It first checks its work is still needed and returns
/// `Ok(())` when it is not. `cancel` is the attempt's token, as Go's handler
/// received the task's context.
pub(crate) async fn probe(
    scanner: &Scanner,
    task: Task,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(), TaskFailure> {
    let payload: ProbePayload = match task.payload.as_ref() {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| TaskFailure::permanent(format!("probe: bad payload: {e}")))?,
        None => {
            return Err(TaskFailure::permanent(
                "probe: bad payload: EOF".to_string(),
            ))
        }
    };
    let file = match scanner.store.get_video_file(&payload.file_id).await {
        Ok(file) => file,
        Err(moss_catalog::Error::NotFound) => return Ok(()),
        Err(e) => return Err(TaskFailure::plain(format!("probe: {e}"))),
    };
    if file.removed() || file.version != payload.version || moss_catalog::probe::current(&file) {
        return Ok(());
    }
    match join_probe(scanner, file, cancel, false).await {
        Ok(_) => Ok(()),
        Err(ProbeError::UnsupportedFormat(message)) => Err(TaskFailure::permanent(message)),
        Err(ProbeError::BadMediaInfo(message)) => Err(TaskFailure::permanent(message)),
        Err(ProbeError::Other(message)) | Err(ProbeError::Unavailable(_, message)) => {
            Err(TaskFailure::plain(message))
        }
    }
}

/// Why a probe failed, in the shape the handler steers on.
#[derive(Debug, Clone)]
pub(crate) enum ProbeError {
    UnsupportedFormat(String),
    BadMediaInfo(String),
    Other(String),
    /// The file's source could not be read (see [`Unavailable`]). It says
    /// nothing about the file, so it is never remembered.
    Unavailable(Unavailable, String),
}

impl ProbeError {
    pub(crate) fn message(&self) -> &str {
        match self {
            ProbeError::UnsupportedFormat(m)
            | ProbeError::BadMediaInfo(m)
            | ProbeError::Other(m)
            | ProbeError::Unavailable(_, m) => m,
        }
    }
}

/// Keeps the probe of `file_id` going in the background for at most `max`
/// after the caller stops waiting. The caller still waits while this runs, so
/// a probe it joined never loses its last waiter in between. When no probe of
/// the file's current version runs (the caller gave up before its own probe
/// joined one) this starts it, so a start that answers `preparing` always
/// leaves a probe running. Does nothing for a file that is gone, whose
/// probe is current, or whose probe failed lately.
pub async fn probe_in_background(scanner: &Scanner, file_id: &str, max: std::time::Duration) {
    let Ok(file) = scanner.store.get_video_file(file_id).await else {
        return;
    };
    if file.removed() || moss_catalog::probe::current(&file) {
        return;
    }
    let key = format!("{}@{}", file.id, file.version);
    if scanner.flights.failure(&key).is_some() {
        return;
    }
    let parts = Parts::of(scanner);
    scanner.flights.hold(key, max, move |token| async move {
        probe_and_save(&parts, file, token).await
    });
}

/// How long a failed probe is remembered for the playback start.
const FAILURE_MEMORY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Probes one file right away and returns the saved row. It skips the queue,
/// for a person who asked to play a file the scan has not reached yet, or one
/// whose stored probe is out of date.
pub async fn probe_now(scanner: &Scanner, file_id: &str) -> moss_catalog::Result<VideoFile> {
    let file = scanner
        .store
        .get_video_file(file_id)
        .await
        .map_err(|e| match e {
            moss_catalog::Error::NotFound => moss_catalog::Error::NotFound,
            other => moss_catalog::Error::Message(format!("probe: {other}")),
        })?;
    if file.removed() {
        return Err(moss_catalog::Error::Message(
            "probe: catalog: not found".to_string(),
        ));
    }
    if moss_catalog::probe::current(&file) {
        return Ok(file);
    }
    // A probe of this version that failed lately answers again without a
    // new attempt.
    let key = format!("{}@{}", file.id, file.version);
    if let Some(failure) = scanner.flights.failure(&key) {
        return Err(moss_catalog::Error::Message(failure.message().to_string()));
    }
    // The playback start gives up by dropping this future; the flight's
    // guard then cancels the probe if nobody else waits for it.
    join_probe(scanner, file, &CancellationToken::new(), true)
        .await
        .map_err(|e| match e {
            ProbeError::Unavailable(u, _) => moss_catalog::Error::SourceUnavailable(u),
            other => moss_catalog::Error::Message(other.message().to_string()),
        })
}

/// The result every caller of one flight gets.
type Outcome = Result<VideoFile, ProbeError>;

/// The probes running now, keyed by `<file id>@<version>`. A caller joins the
/// running probe of its file version instead of starting another one. The
/// probe runs in its own task, so no caller owns it: it ends when it finishes
/// or when the last caller stops waiting (a timeout, a dropped request, a
/// cancelled task), and then its token stops the engine's reads.
///
/// A probe a playback start waited for that fails (not one that was
/// cancelled) is remembered under its key for [`FAILURE_MEMORY`], so the start
/// answers at once instead of probing a broken file on every play. A failure
/// to reach the file's source ([`ProbeError::Unavailable`]) is not: the file
/// plays as soon as the source is back. A failure
/// of the scan's own probe task is not: the task has its own back-off.
pub(crate) struct Flights {
    running: Mutex<HashMap<String, Flight>>,
    next: AtomicU64,
    failed: Mutex<HashMap<String, (tokio::time::Instant, ProbeError)>>,
    background: moss_platform::background::Background,
    /// Fires whenever a caller joins or leaves a flight or a flight ends, so
    /// a test can wait for that instead of polling.
    #[cfg(any(test, feature = "testing"))]
    changed: tokio::sync::Notify,
}

struct Flight {
    /// Tells this flight from a later one under the same key.
    seq: u64,
    cancel: CancellationToken,
    outcome: tokio::sync::watch::Receiver<Option<Outcome>>,
    waiters: usize,
    /// Set once a playback start joins: a failure is then remembered.
    remember: Arc<AtomicBool>,
}

impl Flights {
    pub(crate) fn new(background: moss_platform::background::Background) -> Flights {
        Flights {
            running: Mutex::default(),
            next: AtomicU64::default(),
            failed: Mutex::default(),
            background,
            #[cfg(any(test, feature = "testing"))]
            changed: tokio::sync::Notify::new(),
        }
    }

    /// Tells a waiting test that the flights changed.
    fn note_change(&self) {
        #[cfg(any(test, feature = "testing"))]
        self.changed.notify_waiters();
    }

    /// Waits for the probe under `key`, starting it with `start` if none
    /// runs. Returns early with an error when `cancel` fires or the returned
    /// future is dropped; the probe is cancelled when no caller is left.
    /// `remember` keeps the probe's failure (see [`Flights`]).
    pub(crate) async fn join<F>(
        self: &Arc<Self>,
        key: String,
        cancel: &CancellationToken,
        remember: bool,
        start: impl FnOnce(CancellationToken) -> F,
    ) -> Outcome
    where
        F: std::future::Future<Output = Outcome> + Send + 'static,
    {
        let (seq, mut outcome) = self.enter(&key, remember, start);
        let _leave = Leave {
            flights: self,
            key: &key,
            seq,
        };
        tokio::select! {
            got = outcome.wait_for(Option::is_some) => match got {
                Ok(got) => got.clone().unwrap_or_else(|| Err(cancelled())),
                Err(_) => Err(ProbeError::Other("probe: the probe task ended".to_string())),
            },
            _ = cancel.cancelled() => Err(cancelled()),
        }
    }

    /// Counts one more waiter of the probe under `key`, starting it with
    /// `start` if none runs, and returns the flight's sequence number and
    /// outcome. `remember` keeps the probe's failure (see [`Flights`]).
    fn enter<F>(
        self: &Arc<Self>,
        key: &str,
        remember: bool,
        start: impl FnOnce(CancellationToken) -> F,
    ) -> (u64, tokio::sync::watch::Receiver<Option<Outcome>>)
    where
        F: std::future::Future<Output = Outcome> + Send + 'static,
    {
        let entered = {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(flight) = running.get_mut(key) {
                flight.waiters += 1;
                if remember {
                    flight.remember.store(true, Ordering::Relaxed);
                }
                (flight.seq, flight.outcome.clone())
            } else {
                let seq = self.next.fetch_add(1, Ordering::Relaxed);
                let token = CancellationToken::new();
                let (tx, rx) = tokio::sync::watch::channel(None);
                let work = start(token.clone());
                let flights = Arc::clone(self);
                let stop = token.clone();
                let finished = key.to_string();
                let keep = Arc::new(AtomicBool::new(remember));
                let keep_failure = Arc::clone(&keep);
                self.background.spawn("probe", async move {
                    let result = tokio::select! {
                        result = work => result,
                        _ = stop.cancelled() => Err(cancelled()),
                    };
                    if !stop.is_cancelled() && keep_failure.load(Ordering::Relaxed) {
                        flights.remember(&finished, &result);
                    }
                    flights.forget(&finished, seq);
                    let _ = tx.send(Some(result));
                });
                running.insert(
                    key.to_string(),
                    Flight {
                        seq,
                        cancel: token,
                        outcome: rx.clone(),
                        waiters: 1,
                        remember: keep,
                    },
                );
                (seq, rx)
            }
        };
        self.note_change();
        entered
    }

    /// Waits for the probe under `key` from a spawned task for at most `max`,
    /// so the probe outlives the callers waiting now; starts it with `start`
    /// if none runs. The waiter is counted before this returns. A failure of
    /// the probe is remembered, as for a playback start.
    pub(crate) fn hold<F>(
        self: &Arc<Self>,
        key: String,
        max: std::time::Duration,
        start: impl FnOnce(CancellationToken) -> F,
    ) where
        F: std::future::Future<Output = Outcome> + Send + 'static,
    {
        let (seq, mut outcome) = self.enter(&key, true, start);
        let flights = Arc::clone(self);
        self.background.spawn("probe.wait", async move {
            let _leave = Leave {
                flights: &flights,
                key: &key,
                seq,
            };
            let _ = tokio::time::timeout(max, outcome.wait_for(Option::is_some)).await;
        });
    }

    /// Remembers a failed outcome under `key`, or forgets an earlier failure
    /// when the probe succeeded.
    fn remember(&self, key: &str, outcome: &Outcome) {
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        match outcome {
            Ok(_) => {
                failed.remove(key);
            }
            Err(ProbeError::Unavailable(..)) => {}
            Err(e) => {
                failed.insert(key.to_string(), (tokio::time::Instant::now(), e.clone()));
            }
        }
    }

    /// The failure of a probe under `key` within the last [`FAILURE_MEMORY`].
    /// Older entries are dropped on the way.
    pub(crate) fn failure(&self, key: &str) -> Option<ProbeError> {
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        failed.retain(|_, (at, _)| at.elapsed() < FAILURE_MEMORY);
        failed.get(key).map(|(_, e)| e.clone())
    }

    /// Forgets every remembered failure, as if their time ran out. The app
    /// calls it when a download client is added or changed: a file that
    /// failed to open may read now.
    pub(crate) fn forget_failures(&self) {
        self.failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Drops a finished flight, unless a later one took its key.
    fn forget(&self, key: &str, seq: u64) {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if running.get(key).is_some_and(|f| f.seq == seq) {
            running.remove(key);
        }
        drop(running);
        self.note_change();
    }

    /// How many probes run now (for tests).
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn len(&self) -> usize {
        self.running.lock().map(|r| r.len()).unwrap_or(0)
    }

    /// How many callers wait for the probe under `key` (0 when none runs).
    #[cfg(test)]
    pub(crate) fn waiters(&self, key: &str) -> usize {
        self.running
            .lock()
            .map(|r| r.get(key).map_or(0, |f| f.waiters))
            .unwrap_or(0)
    }

    /// Returns once `holds` is true of the flights, checking again each time
    /// they change (for tests).
    #[cfg(any(test, feature = "testing"))]
    pub(crate) async fn until(&self, holds: impl Fn(&Flights) -> bool) {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if holds(self) {
                return;
            }
            changed.await;
        }
    }
}

/// One caller's place in a flight. Dropping the last one cancels the probe.
struct Leave<'a> {
    flights: &'a Flights,
    key: &'a str,
    seq: u64,
}

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        let mut running = self
            .flights
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(flight) = running.get_mut(self.key) else {
            return;
        };
        if flight.seq != self.seq {
            return;
        }
        flight.waiters -= 1;
        if flight.waiters == 0 {
            flight.cancel.cancel();
            running.remove(self.key);
        }
        drop(running);
        self.flights.note_change();
    }
}

fn cancelled() -> ProbeError {
    ProbeError::Other("probe: cancelled".to_string())
}

/// What a flight needs from the scanner, owned so the probe can run in its
/// own task.
struct Parts {
    store: Arc<moss_catalog::Store>,
    engine: Arc<dyn moss_vodengine::Engine>,
    now: Arc<dyn Fn() -> moss_platform::timestamp::Timestamp + Send + Sync>,
}

impl Parts {
    fn of(scanner: &Scanner) -> Parts {
        Parts {
            store: Arc::clone(&scanner.store),
            engine: Arc::clone(&scanner.engine),
            now: Arc::clone(&scanner.now),
        }
    }
}

/// Probes `file`, joining a probe of the same file version that already runs.
/// `remember` marks the probe as one a playback start waits for, so its
/// failure is remembered.
pub(crate) async fn join_probe(
    scanner: &Scanner,
    file: VideoFile,
    cancel: &CancellationToken,
    remember: bool,
) -> Outcome {
    let key = format!("{}@{}", file.id, file.version);
    let parts = Parts::of(scanner);
    scanner
        .flights
        .join(key, cancel, remember, move |token| async move {
            probe_and_save(&parts, file, token).await
        })
        .await
}

/// Asks the engine about `file` and saves the media info and tracks. The file
/// may have changed while the engine worked; the row is saved over only if it
/// is still the version `file` had.
async fn probe_and_save(
    scanner: &Parts,
    file: VideoFile,
    cancel: CancellationToken,
) -> Result<VideoFile, ProbeError> {
    let info = scanner.engine.probe(&file.id, &cancel).await.map_err(|e| {
        if let Some(u) = e.downcast_ref::<Unavailable>() {
            ProbeError::Unavailable(*u, e.message().to_string())
        } else if e.is(&moss_vodengine::ERR_UNSUPPORTED_FORMAT) {
            ProbeError::UnsupportedFormat(e.message().to_string())
        } else {
            ProbeError::Other(e.message().to_string())
        }
    })?;
    let raw = moss_catalog::probe::stored_media_info(&info)
        .map_err(|e| ProbeError::BadMediaInfo(format!("probe: media info does not encode: {e}")))?;
    let current = match scanner.store.get_video_file(&file.id).await {
        Ok(current) => current,
        Err(moss_catalog::Error::NotFound) => return Ok(VideoFile::default()),
        Err(e) => return Err(ProbeError::Other(format!("probe: {e}"))),
    };
    if current.version != file.version {
        return Ok(current);
    }
    let mut current = current;
    current.container = info.container.clone();
    current.duration_ms = info.duration_ms as i64;
    current.media_info = raw;
    current.probed_at = (scanner.now)();
    let mut tracks = super::tracks_from(&info);
    scanner
        .store
        .save_video_file(&mut current, &mut tracks)
        .await
        .map_err(|e| ProbeError::Other(format!("probe: {e}")))?;
    Ok(current)
}
