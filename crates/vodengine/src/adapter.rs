//! [`VodAdapter`]: the [`Engine`](super::Engine) moss uses over a real
//! `vod::api::Engine`.
//!
//! The vod engine is synchronous (file reads, parsers, ffmpeg bookkeeping), so
//! every call is moved into `tokio::task::spawn_blocking`. A panic inside vod is
//! reported as an error rather than unwinding into the runtime, which is what a
//! Go panic inside a handler would not do — but moss never sees one from vod
//! except through this error.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use tokio::task::JoinError;
use tokio_util::sync::CancellationToken;

use super::{
    Capabilities, Engine, EngineTask, Error, FfmpegTest, HWSettings, MediaInfo, Result, Source,
    SyncEngine, Target, TaskOutput, Verdict, VodRequest, VodResponse,
};

/// The adapter over one running vod engine.
///
/// Cheap to clone: the vod engine is shared behind an `Arc`, as Go shared one
/// `*vod.Engine` across the handlers and the scheduler.
#[derive(Clone)]
pub struct VodAdapter {
    engine: Arc<vod::api::Engine>,
}

impl VodAdapter {
    /// Wraps an engine built by `vod::api::new`.
    pub fn new(engine: vod::api::Engine) -> VodAdapter {
        VodAdapter {
            engine: Arc::new(engine),
        }
    }

    /// Wraps an already-shared engine.
    pub fn from_arc(engine: Arc<vod::api::Engine>) -> VodAdapter {
        VodAdapter { engine }
    }

    /// The engine underneath, for the test that proves the boundary links.
    pub fn inner(&self) -> &Arc<vod::api::Engine> {
        &self.engine
    }
}

/// Builds a vod engine over a moss [`Source`], for a test that needs the real
/// engine.
#[cfg(any(test, feature = "testing"))]
pub fn engine_over_source(source: Arc<dyn Source>) -> Result<vod::api::Engine> {
    vod::api::new(vod::api::Options {
        source: Some(source),
        ..vod::api::Options::default()
    })
}

/// The moss-side pieces a real engine is built from: Go's `newVodEngine`.
pub struct EngineOptions {
    /// Opens media items by id; `storage::local` implements it.
    pub source: Arc<dyn Source>,
    /// Target segment length; zero means vod's 4000 ms.
    pub segment_duration_ms: u64,
    /// Matroska files with Cues at or above this size load through their Cues;
    /// zero means vod's 256 MiB.
    pub mkv_cues_min_size: u64,
    /// The byte cap of vod's parsed-media cache (KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES).
    /// The least recently used files go first; the newest one stays even when
    /// it alone is over the cap. Zero or less means no byte cap.
    pub media_cache_bytes: i64,
    /// The O5 index connection, from [`super::indexdb`].
    pub index_db: Option<Arc<vod::database::Database>>,
    /// The database flavour the index uses; required with `index_db`.
    pub index_dialect: vod::api::IndexDialect,
    /// The hooks that report what vod serves.
    pub hooks: super::Hooks,
    /// On-demand transcoding; the zero value disables it.
    pub transcode: super::TranscodeOptions,
    /// The per-request authorizer. `None` allows every request: `/video/`'s
    /// authority is the signed link, as Go's `newVodEngine` left it.
    pub authorizer: Option<super::Authorizer>,
    /// Where vod reads back the probes the scan stored
    /// (`storage::local::DbLocator`): a large Matroska file counts its
    /// transcode segments from its stored last frames. `None` counts them
    /// from the file's stated duration.
    pub probe_store: Option<Arc<dyn vod::api::ProbeStore>>,
}

impl Default for EngineOptions {
    fn default() -> EngineOptions {
        EngineOptions {
            // A caller must set a source; an empty one makes `open_engine`
            // fail the way vod fails a missing source.
            source: Arc::new(MissingSource),
            segment_duration_ms: 0,
            mkv_cues_min_size: 0,
            media_cache_bytes: moss_platform::config::DEFAULT_MEDIA_CACHE_BYTES,
            index_db: None,
            index_dialect: vod::api::IndexDialect::Sqlite,
            hooks: super::Hooks::default(),
            transcode: super::TranscodeOptions::default(),
            authorizer: None,
            probe_store: None,
        }
    }
}

struct MissingSource;

impl Source for MissingSource {
    fn open(
        &self,
        _ctx: &vod::context::Context,
        _id: &vod::source::Id,
    ) -> Result<Box<dyn vod::source::File>> {
        Err((*vod::source::ERR_NOT_FOUND).clone())
    }
}

/// Builds and wraps a real engine, as Go's `newVodEngine` did: the source, the
/// segment length, the media cache cap, the O5 index connection, vod's own hooks and the transcode
/// options, with the signed link as `/video/`'s only authority.
pub fn open_engine(options: EngineOptions) -> Result<VodAdapter> {
    let engine = vod::api::new(vod::api::Options {
        source: Some(options.source),
        segment_duration_ms: options.segment_duration_ms,
        mkv_cues_min_size: options.mkv_cues_min_size,
        cache_bytes: options.media_cache_bytes,
        index_db: options.index_db,
        index_dialect: options.index_dialect,
        hooks: options.hooks,
        authorizer: options.authorizer,
        transcode: options.transcode,
        probe_store: options.probe_store,
        ..vod::api::Options::default()
    })?;
    Ok(VodAdapter::new(engine))
}

impl std::fmt::Debug for VodAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VodAdapter").finish_non_exhaustive()
    }
}

/// A call into vod that could not be completed (the blocking task panicked or
/// was aborted). Never produced by vod itself.
fn task_error(what: &str, error: JoinError) -> Error {
    Error::new(format!("vodengine: {what} task: {error}"))
}

/// The synchronous view of a real engine, valid only on the blocking thread
/// [`VodAdapter::with_engine`] runs its task on.
struct SyncVod<'a> {
    engine: &'a vod::api::Engine,
}

impl SyncEngine for SyncVod<'_> {
    fn capabilities(&self) -> Capabilities {
        self.engine.capabilities()
    }

    fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict> {
        self.engine.can_serve(info, target)
    }

    fn wait_tested(&self, part: FfmpegTest, until: Instant) -> bool {
        self.engine.wait_tested(part, until)
    }

    fn location(&self, id: &str, target: &Target) -> Result<String> {
        self.engine.location(id.as_bytes(), target)
    }
}

#[async_trait]
impl Engine for VodAdapter {
    async fn serve(&self, mut request: VodRequest) -> VodResponse {
        let engine = Arc::clone(&self.engine);
        // vod builds the whole answer before the first byte goes out. When
        // the client gives up (hls.js aborts a slow segment and asks again),
        // axum drops this future; the guard then fires the token, which
        // cancels the request's vod context. vod makes that context the read
        // context of the request's reads, so an on-demand file stops reading
        // for it instead of downloading on a blocking thread (a load other
        // requests share runs under its own context), and vod watches it
        // while it waits on a transcode.
        let token = CancellationToken::new();
        let _stop_on_drop = token.clone().drop_guard();
        let (context, stop) = request.context.with_cancel();
        request.context = context;
        let watched = token.clone();
        let watcher = tokio::spawn(async move {
            watched.cancelled().await;
            stop.cancel();
        });
        let joined = tokio::task::spawn_blocking(move || engine.handler().handle(&request)).await;
        // The answer is built; this only ends the watcher.
        token.cancel();
        let _ = watcher.await;
        match joined {
            Ok(response) => response,
            Err(e) => {
                let status = 500;
                let mut response = VodResponse {
                    status,
                    ..VodResponse::default()
                };
                response.headers.insert(
                    "content-type".to_string(),
                    "text/plain; charset=utf-8".to_string(),
                );
                response.body = task_error("serve", e).message().as_bytes().to_vec();
                response.body.push(b'\n');
                response
            }
        }
    }

    async fn probe(&self, id: &str, cancel: &CancellationToken) -> Result<MediaInfo> {
        let engine = Arc::clone(&self.engine);
        let id = id.to_string();
        // A child token, cancelled when this future ends or is dropped, so a
        // caller that gives up (a timeout drops the future) stops the probe
        // instead of leaving it to read the whole file on a blocking thread.
        let token = cancel.child_token();
        let _stop_on_drop = token.clone().drop_guard();
        // vod takes its own Context; the token is the bridge. The watcher ends
        // the probe the way the Go code's ctx cancellation does: vod checks it
        // between reads, and it is the read context of the probe's reads, so
        // an on-demand file stops a read that is under way.
        let (context, stop) = vod::context::Context::background().with_cancel();
        let watched = token.clone();
        let watcher = tokio::spawn(async move {
            watched.cancelled().await;
            stop.cancel();
        });
        let probe_context = context.clone();
        let joined =
            tokio::task::spawn_blocking(move || engine.probe(&probe_context, id.as_bytes())).await;
        // Cancelling here ends the watcher at once; the probe is over.
        token.cancel();
        let _ = watcher.await;
        joined.map_err(|e| task_error("probe", e))?
    }

    async fn capabilities(&self) -> Capabilities {
        let engine = Arc::clone(&self.engine);
        match tokio::task::spawn_blocking(move || engine.capabilities()).await {
            Ok(capabilities) => capabilities,
            Err(e) => {
                tracing::error!(error = %e, "vodengine: capabilities task failed");
                Capabilities::default()
            }
        }
    }

    async fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict> {
        let engine = Arc::clone(&self.engine);
        let info = info.clone();
        let target = target.clone();
        let joined = tokio::task::spawn_blocking(move || engine.can_serve(&info, &target)).await;
        joined.map_err(|e| task_error("can_serve", e))?
    }

    async fn location(&self, id: &str, target: &Target) -> Result<String> {
        let engine = Arc::clone(&self.engine);
        let id = id.to_string();
        let target = target.clone();
        let joined =
            tokio::task::spawn_blocking(move || engine.location(id.as_bytes(), &target)).await;
        joined.map_err(|e| task_error("location", e))?
    }

    async fn with_engine(&self, task: EngineTask) -> Result<TaskOutput> {
        let engine = Arc::clone(&self.engine);
        let joined = tokio::task::spawn_blocking(move || {
            let sync = SyncVod { engine: &engine };
            task(&sync)
        })
        .await;
        joined.map_err(|e| task_error("with_engine", e))
    }

    async fn invalidate(&self, id: &str) {
        let engine = Arc::clone(&self.engine);
        let id = id.to_string();
        if let Err(e) = tokio::task::spawn_blocking(move || engine.invalidate(id.as_bytes())).await
        {
            tracing::error!(error = %e, "vodengine: invalidate task failed");
        }
    }

    async fn release(&self, viewer: &str) {
        let engine = Arc::clone(&self.engine);
        let viewer = viewer.to_string();
        if let Err(e) = tokio::task::spawn_blocking(move || engine.release(&viewer)).await {
            tracing::error!(error = %e, "vodengine: release task failed");
        }
    }

    async fn set_hardware(&self, settings: &HWSettings) -> Result<()> {
        let engine = Arc::clone(&self.engine);
        let settings = settings.clone();
        let joined = tokio::task::spawn_blocking(move || engine.set_hardware(&settings)).await;
        joined.map_err(|e| task_error("set_hardware", e))?
    }

    async fn close(&self) -> Result<()> {
        let engine = Arc::clone(&self.engine);
        let joined = tokio::task::spawn_blocking(move || engine.close()).await;
        joined.map_err(|e| task_error("close", e))?
    }
}
