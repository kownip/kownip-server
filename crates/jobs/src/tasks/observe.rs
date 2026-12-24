//! What the queue looks like from outside: the admin queue view, a stored
//! task with the scheduler's additions, the lane table, the running tasks and
//! the history pruner. Port of `internal/platform/tasks/observe.go`.

use std::collections::BTreeMap;

use moss_platform::timestamp::{Duration, Timestamp, HOUR};

use super::index::{Entry, Loc};
use super::scheduler::Inner;
use super::{
    Error, Hold, HoldReason, LaneSizes, Priority, Result, Scheduler, Store, Task, Work,
    DEFAULT_MAX_ATTEMPTS, LANE_CPU, LANE_DISK, LANE_REREAD, LANE_TMDB, LANE_WORKERS,
};

/// How many of the next tasks the queue view names.
pub const NEXT_TASKS: usize = 5;
/// How many clock hours of finished work the queue view holds.
pub const FINISHED_HOURS: usize = 24;
/// A finished job is looked for among the jobs created this long before the
/// hours asked for: the read goes over the `jobs_created` index, and a job
/// that ran for longer is not counted.
const FINISHED_CREATED_WITHIN: Duration = Duration(30 * 24 * HOUR.0);
const HOUR_MS: i64 = HOUR.0 / 1_000_000;

/// One lane's use. `capacity` is what the governor allows now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaneStat {
    /// The lane's name.
    pub name: String,
    /// Slots in use.
    pub used: i64,
    /// Slots the governor allows now.
    pub capacity: i64,
    /// Waiting tasks that need the lane.
    pub waiting: i64,
    /// Why the lane starts nothing now; `None` while it is open.
    pub hold: Option<Hold>,
}

/// One kind of work: what runs, what waits and what stops it.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkStat {
    /// The kind of work.
    pub work: Work,
    /// Its tasks that run now.
    pub running: i64,
    /// The most of them at once: the configured sizes of its lanes together.
    /// `None` when none of its lanes has a size.
    pub limit: Option<i64>,
    /// Its tasks that wait, the held ones included.
    pub waiting: i64,
    /// Its waiting tasks that need a closed lane.
    pub held: i64,
    /// What most of the held tasks wait for.
    pub hold: Option<Hold>,
}

/// A task that starts soon.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NextTask {
    /// The task id.
    pub id: String,
    /// Its job; empty for a standalone task.
    pub job_id: String,
    /// Its kind.
    pub kind: String,
    /// Its dedup key.
    pub key: String,
    /// The priority it is ordered by now.
    pub priority: Priority,
    /// The lanes it needs.
    pub lanes: Vec<String>,
}

/// The finished tasks of one job kind in one hour, from the job history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FinishedTasks {
    /// The start of the hour.
    pub hour: Timestamp,
    /// The job kind.
    pub job_kind: String,
    /// Tasks that succeeded.
    pub done: i64,
    /// Tasks that failed.
    pub failed: i64,
}

/// The dispatcher's view for the admin queue page.
#[derive(Debug, Clone, Default)]
pub struct QueueStat {
    /// Every sized lane, by name.
    pub lanes: Vec<LaneStat>,
    /// Every kind of work, in the order of [`Work::ALL`].
    pub work: Vec<WorkStat>,
    /// The tasks that start next, at most [`NEXT_TASKS`]: none that waits for
    /// a closed lane, its retry time or its paused job.
    pub next: Vec<NextTask>,
    /// Tasks waiting to run, by their effective priority; a paused job's tasks
    /// are not counted.
    pub pending: BTreeMap<Priority, i64>,
    /// Tasks running now.
    pub running: i64,
}

/// A stored task with what the scheduler adds: the kind's attempt budget and
/// whether aging raised it.
#[derive(Debug, Clone, Default)]
pub struct TaskInfo {
    /// The stored task.
    pub task: Task,
    /// The kind's attempt budget.
    pub max_attempts: i64,
    /// Whether aging raised it to normal.
    pub aged: bool,
}

impl Scheduler {
    /// The lanes, the kinds of work, how many tasks wait at each priority, how
    /// many run and which start next.
    pub fn queue(&self) -> QueueStat {
        let now = self.clock().now();
        let Ok(inner) = self.inner.lock() else {
            return QueueStat::default();
        };
        let holds = self.holds(&inner, now);
        let hold_of = |entry: &Entry| entry.lanes.iter().find_map(|lane| holds.get(lane).copied());
        let waiting: Vec<&Entry> = inner
            .ix
            .entries()
            .filter(|e| e.loc != Loc::Held && !inner.ix.is_paused(&e.pending.job_id))
            .collect();

        let mut pending = BTreeMap::new();
        for entry in &waiting {
            *pending
                .entry(inner.ix.effective_at(entry, now))
                .or_insert(0) += 1;
        }

        // Tasks of a kind that lets another one go first start after it, so
        // they follow in the list too.
        let after = Self::held(&inner, now);
        let follows = |e: &Entry| {
            after
                .get(&e.pending.kind)
                .is_some_and(|until| inner.ix.effective_at(e, now) <= *until)
        };
        let mut ready: Vec<&Entry> = waiting
            .iter()
            .copied()
            .filter(|e| e.loc == Loc::Ready && hold_of(e).is_none())
            .collect();
        ready.sort_by(|a, b| {
            follows(a)
                .cmp(&follows(b))
                .then_with(|| inner.ix.order(a, b, now))
        });

        QueueStat {
            lanes: self.lane_stats(&inner, now, &waiting),
            work: self.work_stats(&inner, &waiting, hold_of),
            next: ready
                .into_iter()
                .take(NEXT_TASKS)
                .map(|e| NextTask {
                    id: e.pending.id.clone(),
                    job_id: e.pending.job_id.clone(),
                    kind: e.pending.kind.clone(),
                    key: e.pending.key.clone(),
                    priority: inner.ix.effective_at(e, now),
                    lanes: e.lanes.clone(),
                })
                .collect(),
            pending,
            running: inner.running.len() as i64,
        }
    }

    /// The closed lanes. What the governor says goes first: its hold ends
    /// with the clock or with playback, and a pause after a failure is short.
    fn holds(&self, inner: &Inner, now: Timestamp) -> BTreeMap<String, Hold> {
        let mut holds: BTreeMap<String, Hold> = inner
            .lane_until
            .iter()
            .filter(|(_, until)| until.0 > now.0)
            .map(|(lane, until)| {
                let hold = Hold {
                    reason: HoldReason::Unavailable,
                    until: Some(*until),
                };
                (lane.clone(), hold)
            })
            .collect();
        for lane in self.lane_sizes().into_keys() {
            if let Some(hold) = self.governor_hold(&lane) {
                holds.insert(lane, hold);
            }
        }
        holds
    }

    fn lane_stats(&self, inner: &Inner, now: Timestamp, waiting: &[&Entry]) -> Vec<LaneStat> {
        let holds = self.holds(inner, now);
        // `capacities` is sorted by name.
        self.capacities()
            .into_iter()
            .map(|(lane, capacity)| LaneStat {
                used: inner.used.get(&lane).copied().unwrap_or(0),
                capacity,
                waiting: waiting.iter().filter(|e| e.lanes.contains(&lane)).count() as i64,
                hold: holds.get(&lane).copied(),
                name: lane,
            })
            .collect()
    }

    fn work_stats(
        &self,
        inner: &Inner,
        waiting: &[&Entry],
        hold_of: impl Fn(&Entry) -> Option<Hold>,
    ) -> Vec<WorkStat> {
        let sizes = self.lane_sizes();
        Work::ALL
            .into_iter()
            .map(|work| {
                // A task in the reread lane holds a slot of the disk lane too,
                // so that lane adds nothing.
                let limits: Vec<i64> = sizes
                    .iter()
                    .filter(|(lane, _)| *lane != LANE_REREAD)
                    .filter(|(lane, _)| Work::of_lane(lane) == Some(work))
                    .map(|(_, size)| *size)
                    .collect();
                let tasks = waiting
                    .iter()
                    .filter(|e| Work::of_lanes(&e.lanes) == work)
                    .collect::<Vec<_>>();
                // What each hold stops: a kind of work can have two lanes
                // that are closed for two reasons.
                let mut held: Vec<(Hold, i64)> = Vec::new();
                for hold in tasks.iter().filter_map(|e| hold_of(e)) {
                    match held.iter_mut().find(|(known, _)| *known == hold) {
                        Some((_, n)) => *n += 1,
                        None => held.push((hold, 1)),
                    }
                }
                WorkStat {
                    work,
                    running: inner
                        .running
                        .values()
                        .filter(|run| Work::of_lanes(&run.lanes) == work)
                        .count() as i64,
                    limit: (!limits.is_empty()).then(|| limits.iter().sum()),
                    waiting: tasks.len() as i64,
                    held: held.iter().map(|(_, n)| n).sum(),
                    hold: held
                        .into_iter()
                        .max_by_key(|(_, n)| *n)
                        .map(|(hold, _)| hold),
                }
            })
            .collect()
    }

    /// Reads a task, with the kind's attempt budget and whether aging raised
    /// it. A finished task is gone: a succeeded task's row is deleted.
    pub async fn describe(&self, id: &str) -> Result<TaskInfo> {
        let task = self.store().get_task(id).await?;
        let mut info = TaskInfo {
            task: task.clone(),
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            aged: false,
        };
        let now = self.clock().now();
        let Ok(inner) = self.inner.lock() else {
            return Ok(info);
        };
        if let Some(kind) = inner.kinds.get(&task.kind) {
            info.max_attempts = kind.max_attempts();
        }
        if let Some(entry) = inner.ix.get(id) {
            info.aged = entry.pending.priority == Priority::Background
                && inner.ix.effective_at(entry, now) == Priority::Normal;
        }
        Ok(info)
    }

    /// The sized lanes, for metrics.
    pub fn lanes(&self) -> Vec<LaneStat> {
        let now = self.clock().now();
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let waiting: Vec<&Entry> = inner.ix.entries().filter(|e| e.loc != Loc::Held).collect();
        self.lane_stats(&inner, now, &waiting)
    }
}

impl Store {
    /// The tasks of the jobs that ended in the last `hours` clock hours, by
    /// hour and job kind, oldest first; the current hour is the last one. A
    /// succeeded task leaves no row, so this reads the counters of the job
    /// history, and all tasks of a job count in the hour it ended.
    pub async fn finished_tasks(&self, hours: usize) -> Result<Vec<FinishedTasks>> {
        let since = first_hour(self.now(), hours);
        let rows = self
            .db()
            .query(
                "SELECT (finished_at - ?) / ? AS hour, kind, SUM(tasks_done), SUM(tasks_failed) \
                 FROM jobs WHERE created_at >= ? AND finished_at >= ? GROUP BY 1, 2 ORDER BY 1, 2",
            )
            .bind(since.0)
            .bind(HOUR_MS)
            .bind(since.sub(FINISHED_CREATED_WITHIN).0)
            .bind(since.0)
            .fetch_all(self.db())
            .await
            .map_err(|e| Error::Message(format!("tasks: finished tasks: {e}")))?;
        rows.iter()
            .map(|row| {
                Ok(FinishedTasks {
                    hour: Timestamp(since.0 + row.get_index::<i64>(0)? * HOUR_MS),
                    job_kind: row.get_index(1)?,
                    done: row.get_index(2)?,
                    failed: row.get_index(3)?,
                })
            })
            .collect()
    }
}

/// The start of the first of the `hours` clock hours that end with the hour
/// of `now`.
pub fn first_hour(now: Timestamp, hours: usize) -> Timestamp {
    let current = now.0 - now.0.rem_euclid(HOUR_MS);
    Timestamp(current - (hours.max(1) as i64 - 1) * HOUR_MS)
}

/// A task a worker holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunningTask {
    /// The task id.
    pub id: String,
    /// Its job; empty for a standalone task.
    pub job_id: String,
    /// Its kind.
    pub kind: String,
    /// Its dedup key.
    pub key: String,
    /// Its job's level now.
    pub priority: Priority,
    /// When it was claimed.
    pub started_at: Timestamp,
    /// The lanes it holds.
    pub lanes: Vec<String>,
}

impl Scheduler {
    /// The running tasks, oldest first.
    pub fn running_tasks(&self) -> Vec<RunningTask> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let mut out: Vec<RunningTask> = inner
            .running
            .values()
            .map(|run| RunningTask {
                id: run.task.id.clone(),
                job_id: run.task.job_id.clone(),
                kind: run.task.kind.clone(),
                key: run.task.key.clone(),
                priority: run.level(),
                started_at: run.started,
                lanes: run.lanes.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            if a.started_at != b.started_at {
                return a.started_at.0.cmp(&b.started_at.0);
            }
            a.id.cmp(&b.id)
        });
        out
    }

    /// How often the history prune runs when its schedule plans no time.
    pub const PRUNE_EVERY: Duration = Duration(HOUR.0);

    /// The configured lane sizes this scheduler resolves.
    pub fn lane_sizes(&self) -> std::collections::BTreeMap<String, i64> {
        let _ = LaneSizes::default();
        (self.sizes)().resolve(self.procs)
    }
}

/// The four lane names, for a caller that renders the table in a fixed order.
pub const LANES: [&str; 4] = [LANE_WORKERS, LANE_DISK, LANE_CPU, LANE_TMDB];

/// A stored task or a not-found error, as the admin routes report it.
pub fn not_found() -> Error {
    Error::NotFound
}
