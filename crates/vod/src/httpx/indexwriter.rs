//! The one thread of an engine that saves parsed indexes to the store.

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use crate::indexstore::IndexStore;
use crate::media::FormatId;
use crate::source::Id;
use crate::transcode::log::{attr, attr_bytes, Logger};

/// How many saves may wait. A parse that finds the queue full waits for the
/// store; the alternative is memory that grows with every waiting blob.
const QUEUE: usize = 64;

/// The saves that were accepted and are not finished.
pub(super) type Pending = Arc<(Mutex<usize>, Condvar)>;

pub(super) struct SaveJob {
    pub store: Arc<dyn IndexStore>,
    pub id: Id,
    pub version: String,
    pub format: FormatId,
    pub blob: Vec<u8>,
    pub logger: Logger,
    /// Called once with whether the save succeeded.
    pub then: Option<Box<dyn FnOnce(bool) + Send>>,
}

impl SaveJob {
    fn run(mut self) {
        let put = catch_unwind(AssertUnwindSafe(|| {
            let format = match self.format {
                FormatId::TS => "mpegts",
                _ => "matroska",
            };
            self.store.put(&self.id, &self.version, format, &self.blob)
        }));
        let ok = match put {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                self.warn_failed(error.message());
                false
            }
            Err(payload) => {
                self.warn_failed(&format!("panic: {}", panic_text(payload.as_ref())));
                false
            }
        };
        self.finish(ok);
    }

    /// Runs `then`. Its panic ends here, so it cannot end the writer.
    fn finish(&mut self, ok: bool) {
        let Some(then) = self.then.take() else {
            return;
        };
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| then(ok))) {
            self.logger.warn(
                "video: load hook panic",
                &format!(
                    "{} {}",
                    attr_bytes("id", self.id.as_bytes()),
                    attr("err", panic_text(payload.as_ref()))
                ),
            );
        }
    }

    fn fail(mut self, reason: &str) {
        self.warn_failed(reason);
        self.finish(false);
    }

    fn warn_failed(&self, reason: &str) {
        self.logger.warn(
            "video: index write failed",
            &format!(
                "{} {}",
                attr_bytes("id", self.id.as_bytes()),
                attr("err", reason)
            ),
        );
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("unknown")
}

#[derive(Default)]
struct State {
    tx: Option<SyncSender<SaveJob>>,
    thread: Option<JoinHandle<()>>,
    stopped: bool,
}

/// Saves run in the order in which they were submitted. The thread starts with
/// the first one. Dropping the writer lets the thread finish what it accepted.
pub(super) struct IndexWriter {
    state: Mutex<State>,
    pending: Pending,
}

impl IndexWriter {
    pub(super) fn new(pending: Pending) -> Self {
        Self {
            state: Mutex::default(),
            pending,
        }
    }

    /// Queues `job`, and waits while the queue is full. A job that cannot be
    /// queued (the engine is closed, or no thread could start) is logged and
    /// reported as not saved, on this thread.
    pub(super) fn submit(&self, job: SaveJob) {
        let tx = match self.accept() {
            Ok(tx) => tx,
            Err(reason) => return job.fail(&reason),
        };
        // The state is not locked here: `stop` and other parses must not wait
        // for a full queue.
        if let Err(unsent) = tx.send(job) {
            unsent.0.fail("the index writer is gone");
            finished(&self.pending);
        }
    }

    /// Counts one save and returns the queue for it.
    fn accept(&self) -> Result<SyncSender<SaveJob>, String> {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            return Err("engine is closed".into());
        }
        let tx = match &state.tx {
            Some(tx) => tx.clone(),
            None => {
                let (tx, rx) = sync_channel::<SaveJob>(QUEUE);
                let pending = self.pending.clone();
                let thread = std::thread::Builder::new()
                    .name("vod-index-writer".into())
                    .spawn(move || {
                        for job in rx {
                            // `run` catches the store and the hook. What is
                            // left is a logger that panics, and that must not
                            // end the writer either.
                            let _ = catch_unwind(AssertUnwindSafe(|| job.run()));
                            finished(&pending);
                        }
                    })
                    .map_err(|error| format!("start the index writer: {error}"))?;
                state.thread = Some(thread);
                state.tx = Some(tx.clone());
                tx
            }
        };
        *self.pending.0.lock().unwrap() += 1;
        Ok(tx)
    }

    /// Refuses new saves. Those already accepted still run.
    pub(super) fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        state.tx = None;
    }

    /// Waits for the thread to end. Call it after [`IndexWriter::stop`], when no
    /// save is pending, so that it does not wait for the store.
    pub(super) fn join(&self) {
        let thread = self.state.lock().unwrap().thread.take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

fn finished(pending: &Pending) {
    let (lock, cv) = &**pending;
    *lock.lock().unwrap() -= 1;
    cv.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Result;

    use std::thread::ThreadId;
    use std::time::Duration;

    /// Records each save. While the gate is closed a save waits; the id
    /// `panic` panics.
    #[derive(Default)]
    struct FakeStore {
        closed: Mutex<bool>,
        open: Condvar,
        saved: Mutex<Vec<(Id, ThreadId)>>,
    }

    impl FakeStore {
        fn set_closed(&self, closed: bool) {
            *self.closed.lock().unwrap() = closed;
            self.open.notify_all();
        }
        fn saved(&self) -> usize {
            self.saved.lock().unwrap().len()
        }
    }

    impl IndexStore for FakeStore {
        fn get(&self, _: &Id, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn put(&self, id: &Id, _: &str, _: &str, _: &[u8]) -> Result<()> {
            let closed = self.closed.lock().unwrap();
            drop(self.open.wait_while(closed, |closed| *closed).unwrap());
            assert_ne!(id.as_bytes(), b"panic", "the store panics");
            let thread = std::thread::current().id();
            self.saved.lock().unwrap().push((id.clone(), thread));
            Ok(())
        }
    }

    struct Rig {
        store: Arc<FakeStore>,
        writer: Arc<IndexWriter>,
        pending: Pending,
        lines: Arc<Mutex<Vec<String>>>,
    }

    impl Rig {
        fn new() -> Rig {
            let pending = Pending::default();
            Rig {
                store: Arc::default(),
                writer: Arc::new(IndexWriter::new(pending.clone())),
                pending,
                lines: Arc::default(),
            }
        }
        fn job(&self, id: &str, then: impl FnOnce(bool) + Send + 'static) -> SaveJob {
            let lines = self.lines.clone();
            SaveJob {
                store: self.store.clone(),
                id: id.into(),
                version: "v".into(),
                format: FormatId::MKV,
                blob: vec![1],
                logger: Logger::new(Arc::new(move |_: &str, line: &str| {
                    lines.lock().unwrap().push(line.to_string());
                })),
                then: Some(Box::new(then)),
            }
        }
        fn wait_pending(&self, want: usize) {
            let (lock, cv) = &*self.pending;
            let (_guard, timeout) = cv
                .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(10), |n| {
                    *n != want
                })
                .unwrap();
            assert!(!timeout.timed_out(), "saves still pending");
        }
    }
}
