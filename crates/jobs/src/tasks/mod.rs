//! The persistent task queue behind moss's background work: jobs (a scan, a
//! metadata pass) made of tasks (one file to probe, one title to refresh).
//! Port of `internal/platform/tasks`.
//!
//! [`Store`] is the storage layer: every method is one transaction, so the task
//! row, the job counters and the job state change together. [`Scheduler`]
//! dispatches from the store to registered [`Kind`] handlers, keeps the lanes
//! and the in-memory index, buffers progress and logs, and shuts down cleanly
//! (a running task goes back to pending, like the Go code).

pub mod clock;
pub mod index;
pub mod lanes;
pub mod logs;
pub mod maintenance;
pub mod observe;
pub mod scheduler;
mod store;
mod types;

#[cfg(test)]
mod dispatch_tests;
#[cfg(test)]
mod tests;

pub use clock::{Clock, RealClock, Stop};
pub use lanes::{
    Governor, Hold, HoldReason, LaneSizes, StaticGovernor, Work, HEALTH_NOW_LANE_SIZE, LANE_CPU,
    LANE_DISK, LANE_HEALTH_NOW, LANE_REREAD, LANE_SEGMENTS, LANE_SEGMENTS_COMMUNITY,
    LANE_SEGMENTS_NOW, LANE_TMDB, LANE_TMDB_DETAILS, LANE_WORK, LANE_WORKERS, REREAD_LANE_SIZE,
    SEGMENTS_LANE_SIZE,
};
pub use logs::{Level, LogEvent, LogFilter, LogLine};
pub use maintenance::{PrunePolicy, PruneResult, RecoveryResult};
pub use observe::{
    FinishedTasks, LaneStat, NextTask, QueueStat, RunningTask, TaskInfo, WorkStat, FINISHED_HOURS,
    NEXT_TASKS,
};
pub use scheduler::{JobSpec, Options, Runtime, Scheduler, DEFAULT_LANE_PAUSE};
pub use store::Store;
pub use types::*;

use thiserror::Error;

/// A queue error. The five named ones are Go's sentinel errors, compared with
/// `errors.Is` there and matched by variant here.
#[derive(Debug, Error)]
pub enum Error {
    /// The row does not exist.
    #[error("tasks: not found")]
    NotFound,
    /// The task is not running.
    #[error("tasks: task is not running")]
    NotRunning,
    /// The task is not failed.
    #[error("tasks: task is not failed")]
    NotFailed,
    /// An active job with this (kind, key) exists.
    #[error("tasks: an active job with this kind and key exists")]
    JobActive,
    /// The job is not active.
    #[error("tasks: job is not active")]
    JobInactive,
    /// The database failed.
    #[error(transparent)]
    Db(#[from] moss_platform::db::Error),
    /// Anything else, with Go's message text.
    #[error("{0}")]
    Message(String),
}

impl Error {
    /// A plain error with Go's message.
    pub fn message(text: impl Into<String>) -> Error {
        Error::Message(text.into())
    }

    /// A stable name for the variant, for logs and tests.
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotFound => "not_found",
            Error::NotRunning => "not_running",
            Error::NotFailed => "not_failed",
            Error::JobActive => "job_active",
            Error::JobInactive => "job_inactive",
            Error::Db(_) => "db",
            Error::Message(_) => "message",
        }
    }
}

/// The result of a queue operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Reads `tasks.Store` operations that build their SQL at run time.
pub(crate) fn placeholders(n: usize) -> String {
    let mut out = String::with_capacity(n * 3);
    for i in 0..n {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('?');
    }
    out
}
