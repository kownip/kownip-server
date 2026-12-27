//! The app's timed upkeep, run as jobs (optimizations M-X1): the job history
//! prune, the stored title data sweep, the stored log purge, the daily
//! database snapshot and the daily post list reconcile. Each is a one-task job on the Schedules page with
//! "Run now"; a run that changed nothing leaves no history.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use serde_json::json;

use moss_jobs::schedules::{OneTaskJob, Registry};
use moss_jobs::tasks::{self, Kind, Level, Priority, Scheduler, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_platform::background::Background;
use moss_platform::db::{self, Db};
use moss_platform::logging;
use moss_platform::timestamp::{Duration, Timestamp, DAY, HOUR, MINUTE};

use super::{tasksettings::TaskSettings, BYTES_PER_GB};

/// The job history prune.
pub const PRUNE: OneTaskJob = OneTaskJob {
    job: "tasks.prune",
    key: "tasks.prune",
    task: "tasks.prune",
    level: Priority::Background,
};

/// The stored title data sweep.
pub const SWEEP: OneTaskJob = OneTaskJob {
    job: "metadata.sweep",
    key: "metadata.sweep",
    task: "metadata.sweep",
    level: Priority::Background,
};

/// The stored log purge.
pub const PURGE: OneTaskJob = OneTaskJob {
    job: "logs.purge",
    key: "logs.purge",
    task: "logs.purge",
    level: Priority::Background,
};

/// The daily database snapshot (SQLite files only).
pub const SNAPSHOT: OneTaskJob = OneTaskJob {
    job: "db.backup",
    key: "db.backup",
    task: "db.backup",
    level: Priority::Background,
};

/// The post list reconcile ([`moss_acquisition::layout_reconcile`]).
pub const LAYOUTS: OneTaskJob = OneTaskJob {
    job: "usenet.layouts",
    key: "usenet.layouts",
    task: "usenet.layouts",
    level: Priority::Background,
};

/// What the post list reconcile works on.
#[derive(Clone)]
pub struct Layouts {
    pub db: Db,
    pub usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    /// Scans the libraries a taken-over file was marked in.
    pub scans: Arc<moss_scan::Starter>,
}

/// What the upkeep jobs work on.
#[derive(Clone)]
pub struct Deps {
    pub db: Db,
    pub tasks: Arc<TaskSettings>,
    pub metadata: Arc<moss_metadata::Service>,
    /// The provider-data max age in nanoseconds, read at each sweep.
    pub max_age: Arc<AtomicI64>,
    /// The provider-data cache limit in GB, read at each sweep.
    pub max_size: Arc<AtomicI64>,
    pub logs: Arc<dyn logging::Handle>,
    pub issues: moss_admin::issues::Store,
    /// The database and the snapshot folder, when snapshots apply.
    pub snapshots: Option<(Db, std::path::PathBuf)>,
    /// The post list reconcile; none while acquisition is off, which is all it
    /// serves.
    pub layouts: Option<Layouts>,
}

fn upkeep(
    job: OneTaskJob,
    handler: impl Fn(tasks::Runtime) -> tasks::futures_future::BoxFuture<Result<(), TaskFailure>>
        + Send
        + Sync
        + 'static,
) -> Kind {
    Kind::new(job.task, move |_, rt| handler(rt)).upkeep()
}

/// Registers the upkeep kinds. Call it before the scheduler runs.
pub fn register(scheduler: &Arc<Scheduler>, deps: Deps) -> tasks::Result<()> {
    let store = Arc::clone(scheduler.store());
    let policy = Arc::clone(&deps.tasks);
    scheduler.register(upkeep(PRUNE, move |rt| {
        let store = Arc::clone(&store);
        let policy = policy.prune_policy();
        Box::pin(async move {
            let pruned = store
                .prune(policy)
                .await
                .map_err(|e| TaskFailure::plain(format!("tasks: prune: {e}")))?;
            rt.set_result(|_| {
                tasks::to_raw(&json!({
                    "jobs": pruned.jobs,
                    "tasks": pruned.tasks,
                    "log_lines": pruned.logs,
                }))
            })
            .await;
            if pruned.jobs + pruned.tasks + pruned.logs > 0 {
                rt.log(
                    Level::Info,
                    "pruned history",
                    vec![
                        ("jobs", json!(pruned.jobs)),
                        ("tasks", json!(pruned.tasks)),
                        ("log_lines", json!(pruned.logs)),
                    ],
                );
            }
            Ok(())
        })
    }))?;

    let d = deps.clone();
    scheduler.register(upkeep(SWEEP, move |rt| {
        let d = d.clone();
        Box::pin(async move { sweep(&d, &rt).await })
    }))?;

    let d = deps.clone();
    scheduler.register(upkeep(PURGE, move |rt| {
        let d = d.clone();
        Box::pin(async move { purge(&d, &rt).await })
    }))?;

    if let Some(layouts) = deps.layouts.clone() {
        scheduler.register(upkeep(LAYOUTS, move |rt| {
            let l = layouts.clone();
            Box::pin(async move { reconcile_layouts(&l, &rt).await })
        }))?;
    }

    if let Some((database, dir)) = deps.snapshots {
        scheduler.register(upkeep(SNAPSHOT, move |rt| {
            let (database, dir) = (database.clone(), dir.clone());
            Box::pin(async move {
                let written = db::backup::snapshot(
                    &database,
                    &dir,
                    db::backup::LABEL_DAILY,
                    Timestamp::now(),
                )
                .await;
                let removed = match db::backup::prune(&dir, db::backup::KEEP) {
                    Ok(deleted) => deleted.len(),
                    Err(e) => {
                        rt.log(
                            Level::Warn,
                            "cannot prune old snapshots",
                            vec![("error", json!(e.to_string()))],
                        );
                        0
                    }
                };
                let path = written.map_err(|e| {
                    TaskFailure::plain(format!("db: the daily snapshot failed: {e}"))
                })?;
                rt.set_result(|_| {
                    tasks::to_raw(&json!({
                        "path": path.display().to_string(),
                        "removed": removed,
                    }))
                })
                .await;
                rt.log(
                    Level::Info,
                    "wrote the daily snapshot",
                    vec![("path", json!(path.display().to_string()))],
                );
                Ok(())
            })
        }))?;
    }
    Ok(())
}

/// The title sweep: refreshes or deletes stale provider data, then keeps the
/// image cache and the stills under their limits, and refreshes the query
/// planner's statistics.
async fn sweep(d: &Deps, rt: &tasks::Runtime) -> Result<(), TaskFailure> {
    if let Err(e) = d.db.optimize().await {
        rt.log(
            Level::Warn,
            "planner statistics refresh failed",
            vec![("error", json!(e.to_string()))],
        );
    }
    let age = Duration(d.max_age.load(Ordering::Relaxed));
    let swept = d.metadata.sweep_titles(age, &rt.cancel_token()).await;
    let gigabytes = d.max_size.load(Ordering::Relaxed);
    match d
        .metadata
        .sweep_cache_size(gigabytes.saturating_mul(BYTES_PER_GB))
        .await
    {
        Ok(0) => {}
        Ok(n) => rt.log(
            Level::Info,
            "cache size cleanup",
            vec![("removed", json!(n))],
        ),
        Err(e) => rt.log(
            Level::Warn,
            "cache size cleanup failed",
            vec![("error", json!(e.to_string()))],
        ),
    }
    match d.metadata.clean_stills().await {
        Ok(stats) if stats.evicted > 0 => rt.log(
            Level::Info,
            "still cleanup",
            vec![
                ("evicted", json!(stats.evicted)),
                ("freed_bytes", json!(stats.freed_bytes)),
            ],
        ),
        Ok(_) => {}
        Err(e) => rt.log(
            Level::Warn,
            "still cleanup failed",
            vec![("error", json!(e.to_string()))],
        ),
    }
    let result = swept.map_err(|e| {
        TaskFailure::plain(format!(
            "metadata: sweep of stored provider data failed: {e}"
        ))
    })?;
    rt.set_result(|_| {
        tasks::to_raw(&json!({
            "refreshed": result.refreshed,
            "deleted": result.deleted,
            "failed": result.failed,
        }))
    })
    .await;
    if result.refreshed + result.deleted + result.failed > 0 {
        rt.log(
            Level::Info,
            "swept stored provider data",
            vec![
                ("refreshed", json!(result.refreshed)),
                ("deleted", json!(result.deleted)),
                ("failed", json!(result.failed)),
            ],
        );
    }
    Ok(())
}

/// The post list reconcile; then a scan of each library a file came back to.
async fn reconcile_layouts(l: &Layouts, rt: &tasks::Runtime) -> Result<(), TaskFailure> {
    let report = moss_acquisition::layout_reconcile::run(&l.db, &l.usenet)
        .await
        .map_err(|e| TaskFailure::plain(format!("usenet: post list reconcile: {e}")))?;
    rt.set_result(|_| {
        tasks::to_raw(&json!({
            "kept": report.kept,
            "removed": report.removed,
            "adopted": report.adopted,
            "waiting": report.waiting,
            "partials": report.partials,
            "failed": report.failed,
        }))
    })
    .await;
    if report.removed + report.adopted + report.waiting + report.partials + report.failed > 0 {
        rt.log(
            Level::Info,
            "reconciled the post lists",
            vec![
                ("kept", json!(report.kept)),
                ("removed", json!(report.removed)),
                ("adopted", json!(report.adopted)),
                ("waiting", json!(report.waiting)),
                ("partials", json!(report.partials)),
                ("failed", json!(report.failed)),
            ],
        );
    }
    for library in &report.libraries {
        if let Err(e) = l.scans.start(library, "").await {
            rt.log(
                Level::Warn,
                "cannot start a scan",
                vec![("library", json!(library)), ("error", json!(e.to_string()))],
            );
        }
    }
    Ok(())
}

/// The post list reconcile's timer: two minutes after start, then a day after
/// each run.
pub fn layouts_timer() -> Timer {
    Timer::new(LAYOUTS.job, When::Every(DAY.std())).first(First::After(2 * MINUTE.std()))
}

/// The stored log purge, and resolved issues past their age.
async fn purge(d: &Deps, rt: &tasks::Runtime) -> Result<(), TaskFailure> {
    let logs = Arc::clone(&d.logs);
    let report = tokio::task::spawn_blocking(move || logs.purge())
        .await
        .map_err(|e| TaskFailure::plain(format!("logs: purge: {e}")))?;
    if let Some(r) = report.as_ref().filter(|r| r.by_age + r.by_size > 0) {
        rt.log(
            Level::Info,
            "purged the stored log",
            vec![
                ("by_age", json!(r.by_age)),
                ("by_size", json!(r.by_size)),
                ("used_bytes", json!(r.used_bytes)),
            ],
        );
    }
    let before = Timestamp(Timestamp::now().0 - moss_admin::issues::RESOLVED_MAX_AGE_MS);
    let issues = match d.issues.purge_resolved(before).await {
        Ok(0) => 0,
        Ok(n) => {
            rt.log(
                Level::Info,
                "purged resolved issues",
                vec![("issues", json!(n))],
            );
            n
        }
        Err(e) => {
            rt.log(
                Level::Warn,
                "issues: purge failed",
                vec![("error", json!(format!("{e:?}")))],
            );
            0
        }
    };
    let (by_age, by_size) = report.as_ref().map_or((0, 0), |r| (r.by_age, r.by_size));
    rt.set_result(|_| {
        tasks::to_raw(&json!({
            "by_age": by_age,
            "by_size": by_size,
            "issues": issues,
        }))
    })
    .await;
    Ok(())
}

/// The schedules the upkeep timers follow.
pub struct Plans {
    pub prune: Arc<moss_platform::schedule::Live>,
    pub sweep: Arc<moss_platform::schedule::Live>,
    pub snapshot: Arc<moss_platform::schedule::Live>,
}

/// The prune's timer: at start, then as its schedule plans.
pub fn prune_timer(live: Arc<moss_platform::schedule::Live>) -> Timer {
    Timer::new(
        PRUNE.job,
        When::Live {
            live,
            fallback: Scheduler::PRUNE_EVERY.std(),
        },
    )
    .first(First::Now)
}

/// The sweep's timer: a minute after start (on an interval schedule), then
/// as its schedule plans.
pub fn sweep_timer(live: Arc<moss_platform::schedule::Live>) -> Timer {
    Timer::new(
        SWEEP.job,
        When::Live {
            live,
            fallback: DAY.std(),
        },
    )
    .first(First::After(MINUTE.std()))
}

/// The purge's timer: a minute after start, then an hour after each run.
pub fn purge_timer() -> Timer {
    Timer::new(PURGE.job, When::Every(HOUR.std())).first(First::After(MINUTE.std()))
}

/// The snapshot's timer: ten minutes after start (on an interval schedule),
/// then as its schedule plans.
pub fn snapshot_timer(live: Arc<moss_platform::schedule::Live>) -> Timer {
    Timer::new(
        SNAPSHOT.job,
        When::Live {
            live,
            fallback: DAY.std(),
        },
    )
    .first(First::After(10 * MINUTE.std()))
}

/// Registers the schedules and starts their timers. `snapshots` and `layouts`
/// are whether the snapshot and the post list kinds were registered.
pub fn start(
    scheduler: &Arc<Scheduler>,
    schedules: &Arc<Registry>,
    plans: Plans,
    snapshots: bool,
    layouts: bool,
    background: &Background,
) {
    schedules.register(PRUNE.job, "Job history prune", &plans.prune.get(), true);
    schedules.set_setting(PRUNE.job, "KOWNIP_JOBS_PRUNE_SCHEDULE");
    schedules.register(
        SWEEP.job,
        "Stored title data sweep",
        &plans.sweep.get(),
        true,
    );
    schedules.set_setting(SWEEP.job, "KOWNIP_METADATA_SWEEP_SCHEDULE");
    schedules.register(
        PURGE.job,
        "Stored log purge",
        &moss_platform::schedule::Schedule::Every(Duration(HOUR.0)),
        true,
    );
    let mut timers = vec![
        (PRUNE, prune_timer(plans.prune)),
        (SWEEP, sweep_timer(plans.sweep)),
        (PURGE, purge_timer()),
    ];
    if layouts {
        schedules.register(
            LAYOUTS.job,
            "Usenet post list cleanup",
            &moss_platform::schedule::Schedule::Every(Duration(DAY.0)),
            true,
        );
        timers.push((LAYOUTS, layouts_timer()));
    }
    for (job, timer) in timers {
        job.every(
            timer,
            Arc::clone(scheduler),
            Arc::clone(schedules),
            background,
        );
    }
    if snapshots {
        schedules.register(
            SNAPSHOT.job,
            "Database snapshot",
            &plans.snapshot.get(),
            true,
        );
        schedules.set_setting(SNAPSHOT.job, "KOWNIP_JOBS_SNAPSHOT_SCHEDULE");
        SNAPSHOT.every(
            snapshot_timer(plans.snapshot),
            Arc::clone(scheduler),
            Arc::clone(schedules),
            background,
        );
    }
}
