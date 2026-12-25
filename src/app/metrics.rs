//! The process metrics the app feeds: task attempts, lane gauges, transcodes,
//! media bytes and process CPU. Port of `internal/app/metrics.go`.

use std::collections::HashMap;
use std::sync::Arc;

use moss_jobs::tasks::Scheduler;
use moss_platform::metrics::Registry;
use moss_platform::timestamp::Duration;
use moss_playback::mediabytes;
use moss_vodengine::TranscodeEvent;

/// Task duration and queue wait bounds in seconds. A walk of a big library
/// runs for many minutes and a background task can wait for hours.
pub const TASK_BUCKETS: [f64; 11] = [
    0.01, 0.1, 0.5, 1.0, 5.0, 15.0, 60.0, 300.0, 900.0, 3600.0, 21600.0,
];

/// Called when a task is claimed, with how long it waited.
pub type StartHook = Arc<dyn Fn(&str, Duration) + Send + Sync>;
/// Called when an attempt ends, with its outcome.
pub type FinishHook = Arc<dyn Fn(&str, &str, Duration) + Send + Sync>;
/// Called with the cumulative process CPU after a sample.
pub type CpuSetter = Arc<dyn Fn(Duration) + Send + Sync>;
/// Called by the admission limiter for a refused start.
pub type RejectHook = Arc<dyn Fn() + Send + Sync>;

/// The task metrics fed by the scheduler's hooks. The lane gauges need the
/// scheduler itself; see [`register_lane_gauges`].
pub struct TaskHooks {
    /// The start hook.
    pub on_start: StartHook,
    /// The finish hook.
    pub on_finish: FinishHook,
}

/// Registers the task metrics: attempts by kind and outcome, how long they ran,
/// and how long each waited in the queue.
pub fn record_tasks(registry: &Arc<Registry>) -> TaskHooks {
    let total = registry.new_counter_vec(
        "kownip_tasks_total",
        "Task attempts ended, by kind and outcome.",
        &["kind", "outcome"],
    );
    let duration = registry.new_histogram_vec(
        "kownip_task_duration_seconds",
        "Task attempt duration in seconds, by kind.",
        &TASK_BUCKETS,
        &["kind"],
    );
    let wait = registry.new_histogram_vec(
        "kownip_task_queue_wait_seconds",
        "Time a task waited from eligible to started, in seconds, by kind.",
        &TASK_BUCKETS,
        &["kind"],
    );
    TaskHooks {
        on_start: Arc::new(move |kind: &str, waited: Duration| {
            wait.with_label_values(&[kind])
                .observe(waited.0 as f64 / 1e9);
        }),
        on_finish: Arc::new(move |kind: &str, outcome: &str, took: Duration| {
            total.with_label_values(&[kind, outcome]).inc();
            duration
                .with_label_values(&[kind])
                .observe(took.0 as f64 / 1e9);
        }),
    }
}

/// Registers the lanes' slots in use and their capacity, read from the
/// scheduler at each scrape.
pub fn register_lane_gauges(registry: &Arc<Registry>, scheduler: Arc<Scheduler>) {
    let used_scheduler = Arc::clone(&scheduler);
    registry.new_gauge_func(
        "kownip_task_lane_used",
        "Task slots in use, by lane.",
        "lane",
        move || {
            let mut out = HashMap::new();
            for lane in used_scheduler.lanes() {
                out.insert(lane.name.clone(), lane.used as f64);
            }
            out
        },
    );
    registry.new_gauge_func(
        "kownip_task_lane_capacity",
        "Task slots available, by lane.",
        "lane",
        move || {
            let mut out = HashMap::new();
            for lane in scheduler.lanes() {
                out.insert(lane.name.clone(), lane.capacity as f64);
            }
            out
        },
    );
}

/// The transcode metric feeders. `on_transcode` is installed on the engine,
/// wrapped with the activity recorder's and the admission limiter's hooks.
/// `rejected` counts a start that moss's own admission cap refuses.
pub struct TranscodeMetrics {
    /// The metric update for one vod event.
    pub on_transcode: Arc<dyn Fn(&TranscodeEvent) + Send + Sync>,
    /// The rejection counter, called by the admission limiter.
    pub rejected: RejectHook,
}

/// Registers the transcode metrics.
pub fn record_transcodes(registry: &Arc<Registry>) -> TranscodeMetrics {
    let active = registry.new_gauge(
        "kownip_transcodes_active",
        "Transcode runs active in the video engine.",
    );
    let rejections = registry.new_counter_vec(
        "kownip_transcode_rejections_total",
        "Transcode requests refused by an admission cap.",
        &[],
    );
    let failures = registry.new_counter_vec(
        "kownip_transcode_failures_total",
        "Transcode runs that ended with an error.",
        &[],
    );
    let runs = registry.new_counter_vec(
        "kownip_transcode_runs_total",
        "Transcode runs started, by encoder (software or a hardware backend).",
        &["encoder"],
    );
    let active = Arc::new(active);
    let rejections = Arc::new(rejections);
    let failures = Arc::new(failures);
    let runs = Arc::new(runs);
    let rejection = {
        let rejections = Arc::clone(&rejections);
        Arc::new(move || rejections.with_label_values(&[]).inc()) as RejectHook
    };
    let on_transcode = {
        let rejection = Arc::clone(&rejection);
        Arc::new(move |event: &TranscodeEvent| {
            // Every event carries the runs alive after it, so the gauge needs
            // no counting of its own.
            active.set(event.running);
            if event.kind == "start" {
                let encoder = if event.encoder.is_empty() {
                    "software"
                } else {
                    &event.encoder
                };
                runs.with_label_values(&[encoder]).inc();
            }
            if event.kind == "reject" {
                rejection();
            }
            if event.kind == "end" && event.err.is_some() {
                failures.with_label_values(&[]).inc();
            }
        }) as Arc<dyn Fn(&TranscodeEvent) + Send + Sync>
    };
    TranscodeMetrics {
        on_transcode,
        rejected: rejection,
    }
}

/// Registers `kownip_media_bytes_sent_total` and returns the counter the
/// `/video/` handler writes through.
pub fn record_media_bytes(registry: &Arc<Registry>) -> Arc<mediabytes::Counter> {
    let sent = registry.new_counter_vec(
        "kownip_media_bytes_sent_total",
        "Media bytes written to clients on /video/.",
        &[],
    );
    let adder = sent.with_label_values(&[]);
    mediabytes::Counter::new(Some(Arc::new(move |n: u64| adder.add(n))))
}

/// Registers `kownip_process_cpu_seconds_total` and returns the setter the
/// metrics history sampler feeds with the cumulative CPU of the moss process
/// tree.
pub fn record_process_cpu(registry: &Arc<Registry>) -> CpuSetter {
    let cpu_seconds = registry.new_float_counter(
        "kownip_process_cpu_seconds_total",
        "CPU seconds used by the kownip process and its live child processes.",
    );
    Arc::new(move |total: Duration| cpu_seconds.set(total.0 as f64 / 1e9))
}
