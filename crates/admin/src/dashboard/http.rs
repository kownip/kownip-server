//! `GET /api/v1/admin/dashboard`. Port of
//! `internal/admin/dashboard/http.go`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;

use crate::jobsapi::JobJson;
use moss_catalog::libraries::{to_json as library_to_json, LibraryJson};
use moss_catalog::{Library, LibraryCounts};
use moss_jobs::tasks::RawJson;
use moss_platform::api::{self, Failure, Level, Query};
use moss_platform::timestamp::Timestamp;

use super::resources::Resources;

/// The default number of jobs or activity events a request gets.
pub const DEFAULT_COUNT: usize = 10;
/// The largest number a request may ask for.
pub const MAX_COUNT: usize = 50;
/// How long the database ping may take before the dashboard calls it
/// unhealthy.
pub const PING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Section names reported in `unavailable`.
pub const SECTION_LIBRARIES: &str = "libraries";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_LIBRARY_COUNTS: &str = "library_counts";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_RESOURCES: &str = "resources";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_METADATA_PROVIDERS: &str = "metadata_providers";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_STREAMS: &str = "streams";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_JOBS: &str = "jobs";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_ACTIVITY: &str = "activity";
/// See [`SECTION_LIBRARIES`].
pub const SECTION_WATCHING: &str = "watching";

/// A future a source returns.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Reports whether the database answers.
pub type PingFn = Arc<dyn Fn() -> BoxFuture<'static, Result<(), String>> + Send + Sync>;
/// Lists every library.
pub type LibrariesFn =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Vec<Library>, String>> + Send + Sync>;
/// Item counts per library, in list order.
pub type CountsFn =
    Arc<dyn Fn() -> BoxFuture<'static, Result<Vec<LibraryCounts>, String>> + Send + Sync>;
/// Counts the jobs and renders up to `recent` of them, newest first.
pub type JobsFn =
    Arc<dyn Fn(usize) -> BoxFuture<'static, Result<JobsSummary, String>> + Send + Sync>;
/// Up to `limit` recent activity events, newest first, and how many fell out
/// of the ring. Each event is raw JSON so its field order survives (O24).
pub type ActivityFn = Arc<dyn Fn(usize) -> (Vec<RawJson>, i64) + Send + Sync>;
/// The process and storage section.
pub type ResourcesFn = Arc<dyn Fn() -> BoxFuture<'static, Result<Resources, String>> + Send + Sync>;
/// The metadata sources this build knows.
pub type ProvidersFn = Arc<dyn Fn() -> Result<Vec<MetadataProvider>, String> + Send + Sync>;
/// The streams section, the body `GET /api/v1/admin/streams` serves. Async
/// because the saved positions come from the progress store; raw JSON so the
/// body's field order survives.
pub type StreamsFn = Arc<dyn Fn() -> BoxFuture<'static, Result<RawJson, String>> + Send + Sync>;
/// The recently watched section.
pub type WatchingSource = Arc<dyn super::watching::Source>;

/// Describes the running binary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerInfo {
    /// The server name from `KOWNIP_SERVER_NAME`; empty for none.
    pub name: String,
    /// The moss build version.
    pub version: String,
    /// `info.version` of the API spec this build serves.
    pub spec_version: String,
    /// When the server was built, not the time of a request.
    pub started_at: Timestamp,
}

/// One metadata source in the dashboard. Outcomes are not tracked per
/// provider, so last success and last error are not reported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetadataProvider {
    /// The provider's name.
    pub name: String,
    /// Whether it has the credentials it needs.
    pub configured: bool,
    /// Whether the chosen metadata server uses it.
    pub in_use: bool,
}

/// Everything the dashboard reads.
pub struct Sources {
    /// Whether the database answers.
    pub ping: PingFn,
    /// Every library.
    pub libraries: LibrariesFn,
    /// Item counts per library; `None` leaves the section out.
    pub library_counts: Option<CountsFn>,
    /// The build and start time; `None` leaves the section out.
    pub server: Option<Arc<dyn Fn() -> ServerInfo + Send + Sync>>,
    /// The jobs section; `None` omits it.
    pub jobs: Option<JobsFn>,
    /// Recent activity events; always rendered.
    pub activity: ActivityFn,
    /// The resources section; `None` leaves it out.
    pub resources: Option<ResourcesFn>,
    /// The metadata sources; `None` leaves the section out.
    pub metadata_providers: Option<ProvidersFn>,
    /// The streams section; `None` leaves it out.
    pub streams: Option<StreamsFn>,
    /// The recently watched section; `None` leaves it out.
    pub watching: Option<WatchingSource>,
}

/// The dashboard's view of the scheduler's jobs. `recent` holds the jobs as
/// the jobs endpoint renders them, so both stay in step.
#[derive(Debug, Clone, Default)]
pub struct JobsSummary {
    /// Jobs running now.
    pub running: i64,
    /// Jobs paused.
    pub paused: i64,
    /// Jobs waiting.
    pub queued: i64,
    /// The newest jobs, rendered as the jobs endpoint renders them.
    pub recent: Vec<JobJson>,
}

/// Serves `GET /api/v1/admin/dashboard`.
pub struct Handler {
    sources: Sources,
    now: Box<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Handler {
    /// Builds the handler over `sources`.
    pub fn new(sources: Sources) -> Handler {
        Handler {
            sources,
            now: Box::new(Timestamp::now),
        }
    }

    /// Replaces the clock; the tests pin it.
    pub fn with_now(mut self, now: impl Fn() -> Timestamp + Send + Sync + 'static) -> Handler {
        self.now = Box::new(now);
        self
    }

    /// Registers the endpoint on `mux`.
    pub fn routes(self, mux: &mut api::Mux) {
        api::routes(mux, Arc::new(self)).add("GET /api/v1/admin/dashboard", Level::Admin, get);
    }
}

pub(super) async fn get(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let job_count = parse_count(&query, "jobs")?;
    let activity_count = parse_count(&query, "activity")?;
    let watching_count = parse_count(&query, "watching")?;

    let now = (h.now)();
    let mut response = ResponseJson {
        generated_at: now,
        unavailable: Vec::new(),
        health: HealthJson { status: "ok" },
        server: None,
        libraries: None,
        library_counts: None,
        jobs: None,
        activity: None,
        resources: None,
        metadata_providers: None,
        streams: None,
        watching: None,
    };

    let ping = tokio::time::timeout(PING_TIMEOUT, (h.sources.ping)()).await;
    match ping {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "dashboard: database ping");
            response.health.status = "unhealthy";
        }
        Err(_) => {
            tracing::warn!("dashboard: database ping timed out");
            response.health.status = "unhealthy";
        }
    }

    if let Some(server) = &h.sources.server {
        let info = server();
        let uptime = (now.0 - info.started_at.0) / 1000;
        response.server = Some(ServerJson {
            name: info.name,
            version: info.version,
            spec_version: info.spec_version,
            uptime_s: uptime.max(0),
            started_at: info.started_at,
        });
    }

    let mut counts_by_id: std::collections::HashMap<String, LibraryCounts> =
        std::collections::HashMap::new();
    if let Some(counts_fn) = &h.sources.library_counts {
        match counts_fn().await {
            Err(e) => {
                tracing::warn!(error = %e, "dashboard: library counts");
                response
                    .unavailable
                    .push(SECTION_LIBRARY_COUNTS.to_string());
            }
            Ok(counts) => {
                let mut items = Vec::with_capacity(counts.len());
                for counts in counts {
                    items.push(LibraryCountJson {
                        library_id: counts.library_id.clone(),
                        movies: counts.movies,
                        series: counts.series,
                        seasons: counts.seasons,
                        episodes: counts.episodes,
                        files: counts.files,
                        unprobed: counts.unprobed,
                        unmatched: counts.unmatched,
                        size_bytes: counts.size_bytes,
                    });
                    counts_by_id.insert(counts.library_id.clone(), counts);
                }
                response.library_counts = Some(items);
            }
        }
    }

    match (h.sources.libraries)().await {
        Err(e) => {
            tracing::warn!(error = %e, "dashboard: list libraries");
            response.unavailable.push(SECTION_LIBRARIES.to_string());
        }
        Ok(libraries) => {
            let mut items = Vec::with_capacity(libraries.len());
            for library in &libraries {
                let counts = counts_by_id.get(&library.id);
                items.push(library_to_json(library, counts));
            }
            response.libraries = Some(items);
        }
    }

    if let Some(jobs_fn) = &h.sources.jobs {
        match jobs_fn(job_count).await {
            Err(e) => {
                tracing::warn!(error = %e, "dashboard: jobs");
                response.unavailable.push(SECTION_JOBS.to_string());
            }
            Ok(summary) => {
                response.jobs = Some(JobsJson {
                    running: summary.running,
                    paused: summary.paused,
                    queued: summary.queued,
                    recent: summary.recent,
                });
            }
        }
    }

    let (events, dropped) = (h.sources.activity)(activity_count);
    response.activity = Some(ActivityJson {
        dropped,
        recent: events,
    });

    if let Some(resources_fn) = &h.sources.resources {
        match resources_fn().await {
            Err(e) => {
                tracing::warn!(error = %e, "dashboard: resources");
                response.unavailable.push(SECTION_RESOURCES.to_string());
            }
            Ok(resources) => response.resources = Some(to_resources_json(&resources)),
        }
    }

    if let Some(providers_fn) = &h.sources.metadata_providers {
        match providers_fn() {
            Err(e) => {
                tracing::warn!(error = %e, "dashboard: metadata providers");
                response
                    .unavailable
                    .push(SECTION_METADATA_PROVIDERS.to_string());
            }
            Ok(providers) => {
                response.metadata_providers = Some(
                    providers
                        .into_iter()
                        .map(|p| MetadataProviderJson {
                            name: p.name,
                            configured: p.configured,
                            in_use: p.in_use,
                        })
                        .collect(),
                );
            }
        }
    }

    if let Some(streams_fn) = &h.sources.streams {
        match streams_fn().await {
            Err(e) => {
                tracing::warn!(error = %e, "dashboard: streams");
                response.unavailable.push(SECTION_STREAMS.to_string());
            }
            Ok(streams) => response.streams = Some(streams),
        }
    }

    if let Some(source) = &h.sources.watching {
        match source.recent(watching_count).await {
            Err(e) => {
                tracing::warn!(error = %e, "dashboard: recently watched");
                response.unavailable.push(SECTION_WATCHING.to_string());
            }
            Ok(items) => response.watching = Some(WatchingJson { items }),
        }
    }

    Ok(api::write_json(StatusCode::OK, &response))
}

#[derive(Serialize)]
struct HealthJson {
    status: &'static str,
}

#[derive(Serialize)]
struct JobsJson {
    running: i64,
    paused: i64,
    queued: i64,
    recent: Vec<JobJson>,
}

#[derive(Serialize)]
struct LibraryCountJson {
    library_id: String,
    movies: i64,
    series: i64,
    seasons: i64,
    episodes: i64,
    files: i64,
    unprobed: i64,
    unmatched: i64,
    size_bytes: i64,
}

#[derive(Serialize)]
struct ServerJson {
    name: String,
    version: String,
    spec_version: String,
    uptime_s: i64,
    started_at: Timestamp,
}

#[derive(Serialize)]
struct ActivityJson {
    dropped: i64,
    recent: Vec<RawJson>,
}

#[derive(Serialize)]
struct MemoryJson {
    alloc_bytes: u64,
    sys_bytes: u64,
}

#[derive(Serialize)]
struct DataDirJson {
    free_bytes: i64,
    total_bytes: i64,
}

#[derive(Serialize)]
struct LibraryRootJson {
    library_id: String,
    readable: bool,
}

/// Omits a sub-part that could not be built; the rest stays.
#[derive(Serialize, Default)]
struct ResourcesJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<MemoryJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data_dir: Option<DataDirJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    library_roots: Option<Vec<LibraryRootJson>>,
}

/// Never carries `last_success_at` or `last_error`: moss does not track
/// outcomes per provider.
#[derive(Serialize)]
struct MetadataProviderJson {
    name: String,
    configured: bool,
    in_use: bool,
}

/// Leaves out a section that could not be built; its name is then in
/// `unavailable`.
#[derive(Serialize)]
pub(crate) struct ResponseJson {
    generated_at: Timestamp,
    unavailable: Vec<String>,
    health: HealthJson,
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<ServerJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    libraries: Option<Vec<LibraryJson>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    library_counts: Option<Vec<LibraryCountJson>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    jobs: Option<JobsJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity: Option<ActivityJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resources: Option<ResourcesJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata_providers: Option<Vec<MetadataProviderJson>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    streams: Option<RawJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    watching: Option<WatchingJson>,
}

#[derive(Serialize)]
struct WatchingJson {
    items: Vec<super::watching::Watch>,
}

fn to_resources_json(resources: &Resources) -> ResourcesJson {
    let mut out = ResourcesJson::default();
    if let Some(memory) = resources.memory {
        out.memory = Some(MemoryJson {
            alloc_bytes: memory.alloc_bytes,
            sys_bytes: memory.sys_bytes,
        });
    }
    if let Some(space) = resources.data_dir {
        out.data_dir = Some(DataDirJson {
            free_bytes: space.free_bytes,
            total_bytes: space.total_bytes,
        });
    }
    if let Some(roots) = &resources.library_roots {
        out.library_roots = Some(
            roots
                .iter()
                .map(|root| LibraryRootJson {
                    library_id: root.library_id.clone(),
                    readable: root.readable,
                })
                .collect(),
        );
    }
    out
}

/// Reads the `jobs`, `activity` or `watching` count. An absent parameter takes
/// [`DEFAULT_COUNT`]; anything outside `0..=MAX_COUNT` is a 400.
pub fn parse_count(query: &Query, name: &str) -> Result<usize, Failure> {
    let Some(raw) = query.get(name) else {
        return Ok(DEFAULT_COUNT);
    };
    if raw.is_empty() {
        return Ok(DEFAULT_COUNT);
    }
    let invalid = |got| {
        api::Invalid::new(name.to_string(), api::Expected::Integer, got)
            .range(0, MAX_COUNT)
            .error(
                api::codes::INVALID_LIMIT,
                format!("{name} must be between 0 and {MAX_COUNT}"),
            )
    };
    let n: i64 = raw.parse().map_err(|_| invalid(api::Got::NotANumber))?;
    if !(0..=MAX_COUNT as i64).contains(&n) {
        return Err(Failure::Api(invalid(api::Got::OutOfRange)));
    }
    Ok(n as usize)
}
