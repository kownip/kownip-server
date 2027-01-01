//! The composition root: it builds the services from a [`Config`] and hands
//! them to whatever serves them. Nothing else constructs another package's
//! dependencies. Port of `internal/app`.

pub mod acquisition;
mod live_settings;
pub mod metrics;
pub mod starters;
pub mod tasksettings;
pub mod upkeep;

#[cfg(test)]
mod acquisition_tests;
#[cfg(test)]
mod contract_tests;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use moss_accounts::{access, auth, devicesignin, logincodes, preferences, users};
use moss_admin::metricshistory::{self, Ring, Sampler};
use moss_admin::settings::{self, service::Applier, service::Service as Settings};
use moss_catalog::Store;
use moss_config::Config;
use moss_jobs::tasks::{self, Scheduler};
use moss_metadata::tmdb;
use moss_platform::background::Background;
use moss_platform::changes;
use moss_platform::config::{self, discovery, SettingValue};
use moss_platform::db::{self, Db};
use moss_platform::http::client_addr::{self, TrustedProxies};
use moss_platform::logging::{self, Level};
use moss_platform::metrics::scrape::ScrapeAccess;
use moss_platform::metrics::Registry;
use moss_platform::secrets::Secret;

use moss_platform::live::Live;
use moss_platform::timestamp::{Duration, Timestamp};
use moss_playback::{
    activity, admission, history, mediabytes, progress, selection, sessions, signedlink,
};
use moss_search::online::OnlinePolicy;
use moss_vodengine::storage::local;
use tokio_util::sync::CancellationToken;

/// How long shutdown waits for open connections and for the background work
/// before it force-closes the connections and closes the database. Go's
/// `serve` used 15 seconds.
pub const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(15);

/// A GB in a setting. Every size a person types counts in 1024, as kow shows it.
const BYTES_PER_GB: i64 = 1 << 30;

/// Why [`App::new`] failed. The messages carry Go's wrapping texts
/// (`app: data dir: ...`).
pub type Error = Box<dyn std::error::Error + Send + Sync>;
/// The composition's result.
pub type Result<T> = std::result::Result<T, Error>;

/// A process log line. The app logs through this so a test can read what it
/// wrote without a global subscriber; production writes through `tracing`.
pub trait Log: Send + Sync {
    /// An informational line.
    fn info(&self, message: &str, fields: &[(&str, String)]);
    /// A warning.
    fn warn(&self, message: &str, fields: &[(&str, String)]);
    /// An error.
    fn error(&self, message: &str, fields: &[(&str, String)]);
    /// Whether a line at `level` would be recorded. Callers that build a
    /// message or its fields skip that work when it would not (profile P6).
    fn enabled(&self, level: tracing::Level) -> bool {
        let _ = level;
        true
    }
}

/// Writes through `tracing`, which is where moss's process log goes.
pub struct TracingLog;

fn line(message: &str, fields: &[(&str, String)]) -> String {
    let mut out = String::from(message);
    for (key, value) in fields {
        out.push(' ');
        out.push_str(key);
        out.push('=');
        out.push_str(value);
    }
    out
}

impl Log for TracingLog {
    fn info(&self, message: &str, fields: &[(&str, String)]) {
        tracing::info!("{}", line(message, fields));
    }
    fn warn(&self, message: &str, fields: &[(&str, String)]) {
        tracing::warn!("{}", line(message, fields));
    }
    fn error(&self, message: &str, fields: &[(&str, String)]) {
        tracing::error!("{}", line(message, fields));
    }
    fn enabled(&self, level: tracing::Level) -> bool {
        // `enabled!` needs a literal level, so the match names each one.
        match level {
            tracing::Level::ERROR => tracing::enabled!(target: "moss::app", tracing::Level::ERROR),
            tracing::Level::WARN => tracing::enabled!(target: "moss::app", tracing::Level::WARN),
            tracing::Level::INFO => tracing::enabled!(target: "moss::app", tracing::Level::INFO),
            tracing::Level::DEBUG => tracing::enabled!(target: "moss::app", tracing::Level::DEBUG),
            tracing::Level::TRACE => tracing::enabled!(target: "moss::app", tracing::Level::TRACE),
        }
    }
}

/// Drops vod's cache for a deleted file. The engine's own invalidate is async,
/// and the delete route awaits it before answering (O27).
pub(crate) struct EngineInvalidator {
    pub(crate) engine: Arc<dyn moss_vodengine::Engine>,
}

impl moss_catalog::libraries::Invalidator for EngineInvalidator {
    fn invalidate<'a>(
        &'a self,
        id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move { self.engine.invalidate(id).await })
    }
}

/// The things [`App::new`] cannot build from configuration alone.
#[derive(Clone, Default)]
pub struct Deps {
    /// The vod engine. `None` means the real one, built over the catalog; an
    /// injected engine belongs to the caller, which closes it.
    pub engine: Option<Arc<dyn moss_vodengine::Engine>>,
    /// Where the app's log lines go; `None` means `tracing`.
    pub log: Option<Arc<dyn Log>>,
    /// The process log level handle; `None` keeps an in-memory one, so a
    /// settings change has no effect outside the binary.
    pub log_handle: Option<Arc<dyn logging::Handle>>,
    /// The TMDB address; empty means the real service. Tests only.
    pub tmdb_base_url: String,
    /// The dashboard's process memory figures; `None` reports none.
    pub memory: Option<Arc<dyn moss_admin::dashboard::MemoryStats>>,
    /// Restarts the whole process. `None` means the process cannot: the
    /// settings answer says `can_restart: false` and the restart route is
    /// not served.
    pub restart: Option<moss_admin::settings::http::Restart>,
}

/// One metadata source, for the dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataProviderInfo {
    /// The provider's name.
    pub name: String,
    /// Whether it has the credentials it needs.
    pub configured: bool,
    /// Whether the chosen metadata server uses it.
    pub in_use: bool,
}

/// The running services. [`close`](App::close) releases them.
pub struct App {
    /// The configuration in effect (stored values applied).
    pub config: Config,
    /// Where the app logs.
    pub log: Arc<dyn Log>,
    /// The database.
    pub db: Db,
    /// The catalog.
    pub store: Arc<Store>,
    /// The `.strm` export.
    pub export_strm: Arc<moss_files::jobs::strm::Export>,
    /// Whether `/dav/` is on (`KOWNIP_EXPORT_WEBDAV_ENABLED`, live).
    pub webdav: Arc<moss_files::serve::dav::Switch>,
    /// Whether `/sabnzbd/api` is on (`KOWNIP_EXPORT_SABNZBD_ENABLED`, live).
    pub sabnzbd: Arc<moss_files::serve::dav::Switch>,
    /// The NFS export (`KOWNIP_EXPORT_NFS_*`, live).
    pub nfs: Arc<moss_files::serve::nfs::Nfs>,
    /// The listener for Jellyfin apps (`KOWNIP_EXPORT_JELLYFIN_*`, live).
    pub jellyfin: Arc<moss_jellyfin::listener::Listener>,
    /// The id the server keeps for its whole life.
    pub server_id: String,
    /// The key with which it proves that it is this server.
    /// `None` when the database could not give it.
    pub server_key: Option<Arc<moss_platform::server_key::ServerKey>>,
    /// Answers apps that search for a server (`KOWNIP_LOCAL_DISCOVERY*`,
    /// live). It opens nothing before the web server listens.
    pub discovery: Arc<moss_discovery::Discovery>,
    /// Opens on-demand files through the download engines, on this app's
    /// runtime.
    pub opener: Arc<dyn moss_vodengine::storage::stream::Opener>,
    /// Accounts.
    pub users: Arc<users::Service>,
    /// The live sign-in settings: public URL, passkeys, OpenID Connect provider.
    pub signin: Arc<moss_accounts::signin::SignIn>,
    /// Sign-in sessions and the counts of failed sign-ins. One for the app,
    /// so every listener shares the counts.
    pub auth: Arc<auth::Service>,
    /// One-time login codes.
    pub login_codes: Arc<logincodes::Service>,
    /// Device sign-in: a device with no keyboard signs in as a user who
    /// approves its code. One for the app, so every listener shares its
    /// rate limits.
    pub device_signin: Arc<devicesignin::Service>,
    /// Library grants.
    pub access: Arc<access::Service>,
    /// Probes and packages media.
    pub engine: Arc<dyn moss_vodengine::Engine>,
    /// The search index over the catalog.
    pub search: Arc<moss_search::Index>,
    /// Online search through the metadata providers.
    pub online: Arc<moss_search::online::Online>,
    /// The Discover pages.
    pub discover: Arc<moss_search::Discover>,
    /// The task scheduler.
    pub tasks: Arc<Scheduler>,
    /// Starts scan jobs.
    pub scans: Arc<moss_scan::Starter>,
    /// Probes one file on demand.
    pub scanner: Arc<moss_scan::Scanner>,
    /// Watch Party.
    pub watch_party: Arc<moss_playback::watch_party::registry::Registry>,
    /// Intro and credits detection; `None` when it is switched off or there
    /// is no ffmpeg.
    pub segments: Option<Arc<moss_metadata::segments::tasks::Tasks>>,
    /// Data licence lines the server info shows (community sources that are on).
    pub attributions: Vec<String>,
    /// Starts metadata work.
    pub metadata: Arc<moss_metadata::Tasks>,
    /// Downloads missing episode stills.
    pub still_fetcher: Arc<moss_metadata::StillDownloads>,
    /// Rebuilds the search index as a job.
    pub reindex: Arc<moss_search::tasks::Starter>,
    /// When the server timers last ran and run next.
    pub schedules: Arc<moss_jobs::schedules::Registry>,
    /// The state of the NFS export, the library mount and the Jellyfin listener.
    pub services: Arc<moss_jobs::services::Services>,
    /// Issues and checks the `/video/` links.
    pub signer: Arc<signedlink::Signer>,
    /// The watch-progress store.
    pub progress: Arc<progress::Store>,
    /// The resume thresholds, changed live.
    pub thresholds: Arc<progress::Thresholds>,
    /// Issues and checks the links of saved titles.
    pub save_signer: Arc<signedlink::Signer>,
    /// What people may save, changed live.
    pub save_switches: Arc<moss_files::saves::Switches>,
    /// Whose turn it is to read for a save.
    pub save_turns: Arc<moss_files::saves::turns::Turns>,
    /// The playback track defaults, changed live.
    pub playback_defaults: Arc<selection::DefaultsHolder>,
    /// Per-user preferences.
    pub preferences: Arc<preferences::Store>,
    /// What the engine served and loaded.
    pub activity: Arc<activity::Recorder>,
    /// The `/metrics` counters.
    pub metrics: Arc<Registry>,
    /// The media bytes `/video/` wrote.
    pub media_bytes: Arc<mediabytes::Counter>,
    /// The metrics history samples.
    pub history: Arc<Ring>,
    /// The open playback sessions.
    pub sessions: Arc<sessions::Registry>,
    /// The playback history recorder.
    pub playback_history: Arc<history::Recorder>,
    /// The transcode admission limiter.
    pub transcode_limit: Arc<admission::Limiter>,
    /// The live settings.
    pub settings: Arc<Settings>,
    /// The metadata sources this build knows, read each time so a key saved
    /// in the settings shows at once.
    pub metadata_providers: Arc<dyn Fn() -> Vec<MetadataProviderInfo> + Send + Sync>,
    /// When this app was built.
    pub started_at: Timestamp,
    /// The scheduler settings changed live.
    pub task_live: Arc<tasksettings::TaskSettings>,
    /// The log level the settings service changes.
    pub log_handle: Arc<dyn logging::Handle>,
    /// Whether this app built the engine, and so closes it.
    pub owns_engine: bool,
    /// The live server name (`KOWNIP_SERVER_NAME`).
    server_name: Arc<Live<String>>,
    /// The live trusted proxy list (`KOWNIP_SERVER_TRUSTED_PROXIES`).
    pub trusted_proxies: Arc<TrustedProxies>,
    /// HTTPS; off until [`App::start_tls`].
    pub tls: Arc<crate::tls::Tls>,
    /// Who may read `/metrics`, with the live `KOWNIP_METRICS_TOKEN`.
    pub scrape_access: Arc<ScrapeAccess>,
    /// The live new-library scan schedule: an interval, cron text or `manual`.
    library_scan_schedule: Arc<Live<String>>,
    /// How long a link issued now stays valid, in nanoseconds.
    playback_ttl: Arc<AtomicI64>,
    /// The live online search policy; shared with the settings applier.
    search_policy: Arc<Live<OnlinePolicy>>,
    /// The live provider-data max age, in nanoseconds; shared with the
    /// settings applier and the title sweep.
    metadata_max_age: Arc<AtomicI64>,
    /// The dashboard's process memory figures.
    pub memory: Arc<dyn moss_admin::dashboard::MemoryStats>,
    /// Restarts the whole process; see [`Deps::restart`].
    pub restart: Option<moss_admin::settings::http::Restart>,
    /// Finding and downloading new media; `None` when it is off.
    pub acquisition: Option<acquisition::Acquisition>,
    /// The built-in Usenet downloaders, one per client (each with its own NNTP pool and jobs; the segment cache is shared).
    /// On-demand files read through it even while acquisition is off.
    pub usenet_runtime: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    /// The timers, loops and one-off tasks the services run in the
    /// background; [`App::close`] stops them and waits for them.
    background: Background,
    closed: Mutex<bool>,
}

/// The version clients show. Release builds set `KOWNIP_BUILD_VERSION`; without
/// it the answer is `dev`.
pub fn build_version() -> String {
    match option_env!("KOWNIP_BUILD_VERSION") {
        Some(version) if !version.is_empty() => version.to_string(),
        _ => "dev".to_string(),
    }
}

impl App {
    /// Creates the data directory, opens the database, applies migrations and
    /// wires every service. It validates `cfg`, so callers need not.
    pub async fn new(mut cfg: Config, deps: Deps) -> Result<Arc<App>> {
        // 1. validate the configuration.
        cfg.validate()?;
        cfg.default_settings_file();
        // 2. the data directory.
        std::fs::create_dir_all(&cfg.data_dir).map_err(|e| format!("app: data dir: {e}"))?;

        // 3. the database and its migrations.
        let database = db::open(&cfg.db_driver, &cfg.db_dsn).await?;
        if let Err(e) = migrate_with_snapshot(&cfg, &database, db::MIGRATIONS).await {
            database.close().await;
            return Err(e.into());
        }
        // The key that seals indexer and download-client secrets, from
        // `<data dir>/secret.key`; plain secrets left by an older moss are
        // sealed now.
        if let Err(e) =
            moss_platform::sealed::install(&database, std::path::Path::new(&cfg.data_dir)).await
        {
            database.close().await;
            return Err(format!("app: {e}").into());
        }
        // 4. the background work, accounts, access and the catalog.
        let background = Background::new();
        let user_service = Arc::new(users::Service::new(users::Store::new(database.clone())));
        user_service.on_sessions_revoked(Arc::new(moss_accounts::oidc::refresh::Refresh::new(
            database.clone(),
            Arc::new(Timestamp::now),
        )));
        let access_service = Arc::new(access::Service::new(
            access::Store::new(database.clone()),
            Arc::clone(&user_service),
        ));
        let mut catalog = Store::new(database.clone());

        // 5. stored settings beat the environment; keep the environment layer
        // for the settings service to report and fall back to.
        let setting_list: Arc<dyn config::Settings> =
            Arc::new(moss_config::Registry::new(cfg.clone()));
        let settings_file =
            match settings::file::FileStore::open(&cfg.settings_file, Arc::clone(&setting_list)) {
                Ok(file) => Arc::new(file),
                Err(e) => {
                    database.close().await;
                    return Err(e.message().to_string().into());
                }
            };
        let settings_db = settings::store::Store::new(database.clone());
        let settings_store = Arc::new(settings::file::Split::new(
            settings_file,
            Arc::new(settings_db),
        ));
        let stored_rows = match settings::service::Stored::all(&*settings_store).await {
            Ok(stored) => stored,
            Err(e) => {
                database.close().await;
                return Err(e.message().to_string().into());
            }
        };
        let mut stored: HashMap<String, String> = stored_rows.into_iter().collect();
        let log = deps
            .log
            .clone()
            .unwrap_or_else(|| Arc::new(TracingLog) as Arc<dyn Log>);
        let ignored_work_dir = match ignore_unusable_work_dir(&log, &catalog, &mut stored).await {
            Ok(ignored) => ignored,
            Err(e) => {
                database.close().await;
                return Err(e);
            }
        };
        let mut cfg = match moss_config::apply_stored(&cfg, &stored) {
            Ok(cfg) => cfg,
            Err(e) => {
                database.close().await;
                return Err(e.to_string().into());
            }
        };
        if let Err(e) = cfg.validate() {
            database.close().await;
            return Err(e.into());
        }
        if let Err(e) =
            acquisition::keep_after_upgrade(&mut cfg, &database, &*settings_store, &*log).await
        {
            database.close().await;
            return Err(format!("app: {e}").into());
        }

        // 6. the log level, live.
        let log_handle = deps
            .log_handle
            .clone()
            .unwrap_or_else(|| Arc::new(logging::Memory::new()) as Arc<dyn logging::Handle>);
        log_handle.set_level(Level::parse(&cfg.log_level));
        for s in moss_config::settings() {
            if s.key.starts_with("KOWNIP_LOGS_") {
                log_handle.set_logs_setting(&s.key, &moss_config::config_value(&cfg, &s.key));
            }
        }

        // 7. the search index, derived from the catalog.
        let search_index = Arc::new(moss_search::Index::new(database.clone()));
        let rebuilt = match search_index.ensure_schema().await {
            Ok(rebuilt) => rebuilt,
            Err(e) => {
                database.close().await;
                return Err(e.into());
            }
        };
        if rebuilt {
            log.info("search: index built from the catalog", &[]);
        }
        search_index.set_alias_filter(
            &split_list(&cfg.search_alias_languages),
            &split_list(&cfg.search_alias_countries),
        );
        catalog.set_indexer(Some(
            Arc::clone(&search_index) as Arc<dyn moss_catalog::Indexer>
        ));
        // A request for what an administrator deletes is cancelled in the
        // delete's transaction.
        catalog.set_delete_hook(Some(Arc::new(
            moss_acquisition::requests::RequestStore::new(database.clone()),
        )));
        let store = Arc::new(catalog);

        // 8. the transcode settings every playback answer is decided by.
        let machine = moss_platform::machine::Machine::here();
        let automatic_conversions = admission::automatic(machine);
        log.info(
            "transcode settings",
            &[
                ("enabled", (!cfg.ffmpeg_path.is_empty()).to_string()),
                ("ffmpeg_path", cfg.ffmpeg_path.clone()),
                ("work_dir", cfg.transcode_work_dir.clone()),
                ("cache_bytes", cfg.transcode_cache_bytes.to_string()),
                ("max_conversions", cfg.transcode_max_conversions.to_string()),
                ("cores", machine.cores.to_string()),
                (
                    "memory_bytes",
                    machine.memory.map_or("unknown".into(), |n| n.to_string()),
                ),
                ("automatic_conversions", automatic_conversions.to_string()),
            ],
        );

        // 9. the link lifetime.
        let ttl = if cfg.playback_link_ttl.nanos() == 0 {
            moss_config::DEFAULT_PLAYBACK_LINK_TTL
        } else {
            cfg.playback_link_ttl
        };

        // 10. the metrics, the transcode hook and the byte counter.
        let registry = Arc::new(Registry::new());
        let transcode = metrics::record_transcodes(&registry);
        let media_bytes = metrics::record_media_bytes(&registry);

        // 11. the session registry.
        let session_idle = if cfg.session_idle.nanos() == 0 {
            moss_config::DEFAULT_SESSION_IDLE
        } else {
            cfg.session_idle
        };
        let session_drop = if cfg.session_drop.nanos() == 0 {
            moss_config::DEFAULT_SESSION_DROP
        } else {
            cfg.session_drop
        };
        let session_reg = Arc::new(
            sessions::Registry::new(session_idle, session_drop)
                .with_changes(database.changes().clone()),
        );

        // 12. the metrics history and its sampler.
        let history = Arc::new(Ring::new());
        let mut sampler = Sampler::new(
            Arc::clone(&history),
            Arc::new(metricshistory::new_cpu()),
            Arc::clone(&media_bytes) as Arc<dyn moss_platform::metrics::ByteCounter>,
        );
        let cpu_setter = metrics::record_process_cpu(&registry);
        sampler.on_sample = Some(Box::new(move |total: Duration| cpu_setter(total)));
        let sampled_sessions = Arc::clone(&session_reg);
        sampler.streams = Some(Box::new(move || {
            let (active, transcodes) = sampled_sessions.counts(Timestamp::now());
            (active as i64, transcodes as i64)
        }));
        // The daily record folds every sample and keeps the day's peaks and
        // bytes in the database.
        let daily = Arc::new(metricshistory::Daily::new(database.clone()));
        let daily_sink = Arc::clone(&daily);
        sampler.on_recorded = Some(Box::new(move |sample| daily_sink.record(sample)));
        let sampler = Arc::new(sampler);

        // 13. the limit on video conversions. The end of the last one wakes
        // the scheduler: the segments lane governor opens.
        let dispatch_wake = Arc::new(tokio::sync::Notify::new());
        let limit = Arc::new(
            admission::Limiter::new(
                admission::limit_of(cfg.transcode_max_conversions, automatic_conversions),
                Arc::clone(&session_reg),
            )
            .with_on_reject(Arc::clone(&transcode.rejected))
            .with_on_idle({
                let wake = Arc::clone(&dispatch_wake);
                Arc::new(move || wake.notify_one())
            }),
        );

        // 14. the activity recorder, with the transcode chain: activity, then
        // the limiter, then the metric.
        let recorder = activity::new(None, activity::Options::default());
        let activity_hooks = recorder.hooks();
        let activity_transcode = activity_hooks.on_transcode.clone();
        let mut hooks = activity_hooks;
        {
            let metric = Arc::clone(&transcode.on_transcode);
            let limit = Arc::clone(&limit);
            hooks.on_transcode = Some(Arc::new(move |event: &moss_vodengine::TranscodeEvent| {
                if let Some(activity) = &activity_transcode {
                    activity(event);
                }
                limit.observe(event);
                metric(event);
            }));
        }

        // 15. the vod engine, unless the caller injected one. It reads an
        // on-demand file through `opener`, as every other reader does.
        let usenet_runtime = Arc::new(
            moss_download::engine_usenet::UsenetRuntimes::new(
                std::path::Path::new(&cfg.data_dir).join("usenet"),
            )
            // Not in the downloads' folder: that one may be a link to a share on the network.
            .with_disk_cache(
                std::path::Path::new(&cfg.data_dir)
                    .join(moss_catalog::image_sizes::CACHE_DIR)
                    .join("usenet-articles"),
                usenet_cache_bytes(cfg.acquisition_usenet_cache_bytes),
            ),
        );
        start_downloaders(&database, &usenet_runtime).await;
        let opener: Arc<dyn moss_vodengine::storage::stream::Opener> = Arc::new(
            moss_acquisition::streams::EngineOpener::new(
                tokio::runtime::Handle::current(),
                Arc::clone(&usenet_runtime),
            )
            .with_clients(moss_acquisition::clients::store::Store::new(
                database.clone(),
            )),
        );
        //
        // Building it is blocking work: it opens the index connection and runs
        // vod's own setup queries, and the postgres client's methods drive a
        // runtime of its own, which panics on a thread that is inside tokio. It
        // therefore runs where every other vod call runs, on a blocking thread.
        let (engine, owns_engine): (Arc<dyn moss_vodengine::Engine>, bool) = match deps
            .engine
            .clone()
        {
            Some(engine) => (engine, false),
            None => {
                let engine_cfg = cfg.clone();
                let opener = Arc::clone(&opener);
                let built =
                    tokio::task::spawn_blocking(move || new_vod_engine(&engine_cfg, hooks, opener))
                        .await;
                match built {
                    Ok(Ok((engine, transcode_off))) => {
                        if let Some(reason) = transcode_off {
                            log.warn(
                                "transcoding disabled: the ffmpeg on PATH cannot run kownip's transcoding",
                                &[
                                    ("ffmpeg_path", cfg.ffmpeg_path.clone()),
                                    ("reason", reason),
                                ],
                            );
                        }
                        (engine, true)
                    }
                    Ok(Err(e)) => {
                        let _ = recorder.close().await;
                        database.close().await;
                        return Err(e);
                    }
                    Err(e) => {
                        let _ = recorder.close().await;
                        database.close().await;
                        return Err(format!("app: video engine: {e}").into());
                    }
                }
            }
        };

        // 16. the scanner.
        let scanner = Arc::new(moss_scan::Scanner::new(
            Arc::clone(&store),
            Arc::clone(&engine),
            background.clone(),
        ));

        // 17. the scheduler settings.
        let task_live = tasksettings::TaskSettings::new(&cfg);

        // 18. the TMDB provider.
        let tmdb_base = if deps.tmdb_base_url.is_empty() {
            cfg.tmdb_base_url.clone()
        } else {
            deps.tmdb_base_url.clone()
        };
        let provider = match tmdb::Client::new(tmdb::Config {
            api_key: cfg.tmdb_api_key.clone(),
            base_url: tmdb_base,
            language: cfg.metadata_language.clone(),
            region: cfg.metadata_country.clone(),
            limiter: Some(Arc::clone(&task_live.limiter)),
            ..tmdb::Config::default()
        }) {
            Ok(provider) => Arc::new(provider),
            Err(e) => {
                return Err(fail_engine(
                    e.to_string(),
                    &engine,
                    owns_engine,
                    &recorder,
                    &database,
                    &background,
                )
                .await)
            }
        };
        // The TVDB client always exists; it answers "not configured" until a
        // key is set, so a key saved in the admin settings applies live.
        let tvdb_client = match moss_metadata::tvdb::Client::new(moss_metadata::tvdb::Config {
            api_key: cfg.tvdb_api_key.clone(),
            base_url: cfg.tvdb_base_url.clone(),
            language: cfg.metadata_language.clone(),
            region: cfg.metadata_country.clone(),
        }) {
            Ok(client) => Arc::new(client),
            Err(e) => {
                return Err(fail_engine(
                    e.to_string(),
                    &engine,
                    owns_engine,
                    &recorder,
                    &database,
                    &background,
                )
                .await)
            }
        };
        // Both providers are always registered; the routing decides which
        // answers for movies and for series, and follows the setting live.
        let providers: Vec<Arc<dyn moss_metadata::Provider>> = vec![
            Arc::clone(&provider) as Arc<dyn moss_metadata::Provider>,
            Arc::clone(&tvdb_client) as Arc<dyn moss_metadata::Provider>,
        ];
        let routing = moss_metadata::Routing::new(
            moss_metadata::Choice::parse(&cfg.metadata_provider).unwrap_or_default(),
        );
        let provider_infos: Arc<dyn Fn() -> Vec<MetadataProviderInfo> + Send + Sync> = {
            let tmdb = Arc::clone(&provider);
            let tvdb = Arc::clone(&tvdb_client);
            let routing = Arc::clone(&routing);
            Arc::new(move || {
                vec![
                    MetadataProviderInfo {
                        name: tmdb.name().to_string(),
                        configured: tmdb.is_configured(),
                        in_use: routing.uses(tmdb.name()),
                    },
                    MetadataProviderInfo {
                        name: "tvdb".to_string(),
                        configured: tvdb.is_configured(),
                        in_use: routing.uses("tvdb"),
                    },
                ]
            })
        };

        // 19. the metadata service.
        let still_policy = Arc::new(Live::new(moss_metadata::StillPolicy {
            off: cfg.metadata_stills == "off",
            max_bytes: cfg.metadata_stills_max_size.saturating_mul(BYTES_PER_GB),
            max_age: cfg.metadata_stills_max_age,
        }));
        let keep_missing = Arc::new(Live::new(cfg.metadata_episodes_without_files != "off"));
        let service = match moss_metadata::Service::new(
            Arc::clone(&store) as Arc<dyn moss_metadata::Store>,
            providers,
            moss_metadata::ServiceConfig {
                data_dir: cfg.data_dir.clone(),
                ..moss_metadata::ServiceConfig::default()
            },
        ) {
            Ok(service) => Arc::new(
                service
                    .with_still_policy(Arc::clone(&still_policy))
                    .with_keep_missing(Arc::clone(&keep_missing))
                    .with_routing(Arc::clone(&routing))
                    .with_guide_provider(
                        Arc::clone(&tvdb_client) as Arc<dyn moss_metadata::GuideProvider>
                    )
                    // Open season requests follow the episode rows a
                    // refresh moves (an episode order change).
                    .with_regroup_hook(Arc::new(moss_acquisition::requests::RequestStore::new(
                        database.clone(),
                    ))),
            ),
            Err(e) => {
                return Err(fail_engine(
                    e.to_string(),
                    &engine,
                    owns_engine,
                    &recorder,
                    &database,
                    &background,
                )
                .await)
            }
        };

        // 20. the scheduler with its metrics and lanes.
        let task_hooks = metrics::record_tasks(&registry);
        let sizes = {
            let live = Arc::clone(&task_live);
            Arc::new(move || live.sizes()) as Arc<dyn Fn() -> tasks::LaneSizes + Send + Sync>
        };
        let age_after = {
            let live = Arc::clone(&task_live);
            Arc::new(move || live.age_after()) as Arc<dyn Fn() -> Duration + Send + Sync>
        };
        let server_zone = Arc::new(moss_platform::schedule::ServerZone::new(cfg.server_zone()));
        // Detection reads files only in its quiet hours and while nobody is
        // watching (docs/media-segments.md).
        let segments_governor = Arc::new(moss_metadata::segments::governor::Governor::new(
            moss_platform::schedule::QuietHours::parse(&cfg.segments_quiet_hours).unwrap_or(None),
            Arc::clone(&server_zone),
            {
                let limit = Arc::clone(&limit);
                Arc::new(move || limit.busy_until())
            },
        ));
        let scheduler = Arc::new(Scheduler::new(
            Arc::new(tasks::Store::new(database.clone())),
            tasks::Options {
                governor: Some(Arc::clone(&segments_governor) as Arc<dyn tasks::Governor>),
                sizes: Some(sizes),
                age_after: Some(age_after),
                on_start: Some(task_hooks.on_start),
                on_finish: Some(task_hooks.on_finish),
                wake: Some(Arc::clone(&dispatch_wake)),
                ..tasks::Options::default()
            },
        ));
        task_live.set_scheduler(Arc::clone(&scheduler));
        metrics::register_lane_gauges(&registry, Arc::clone(&scheduler));
        if let Err(e) = moss_scan::register(&scheduler, &scanner) {
            return Err(fail_engine(
                e.to_string(),
                &engine,
                owns_engine,
                &recorder,
                &database,
                &background,
            )
            .await);
        }
        let metadata_tasks = moss_metadata::register(
            &scheduler,
            Arc::clone(&service),
            moss_metadata::Deps {
                feeds: vec![Arc::clone(&provider) as Arc<dyn moss_metadata::ChangesProvider>],
                clock: None,
                zone: Some(Arc::clone(&server_zone)),
            },
        );
        if let Err(e) = moss_search::tasks::register(&scheduler, &search_index) {
            return Err(fail_engine(
                e.to_string(),
                &engine,
                owns_engine,
                &recorder,
                &database,
                &background,
            )
            .await);
        }
        let segments_tasks = if cfg.segments_detect_off || cfg.ffmpeg_path.is_empty() {
            None
        } else {
            let detect = moss_metadata::segments::tasks::Config {
                ffmpeg: std::path::PathBuf::from(&cfg.ffmpeg_path),
                decode: moss_metadata::segments::tasks::decode_for(
                    &cfg.hw_accel,
                    &cfg.hw_accel_device,
                    &cfg.hw_accel_decode,
                ),
                cache: moss_metadata::segments::cache::FeatureCache::in_data_dir(
                    std::path::Path::new(&cfg.data_dir),
                ),
                params: moss_metadata::segments::detect::Params::default(),
                scorer: credits_model(&cfg.segments_credits_model),
                new_anytime: !cfg.segments_new_off,
                trust_community: cfg.segments_trust_community,
                zone: Arc::clone(&server_zone),
            };
            match moss_metadata::segments::tasks::register(&scheduler, database.clone(), detect) {
                Ok(t) => Some(t),
                Err(e) => {
                    return Err(fail_engine(
                        e.to_string(),
                        &engine,
                        owns_engine,
                        &recorder,
                        &database,
                        &background,
                    )
                    .await)
                }
            }
        };
        // Community intro and credits sources. The IntroDB export is on by
        // default (one download a day, nothing about the library is sent); the
        // lookups that send ids are off by default. With all off nothing is
        // registered and no request leaves the server.
        let sources = community_sources(&cfg);
        let attributions = sources.attributions();
        let community = if sources.any() {
            match moss_metadata::segments::community::register(
                &scheduler,
                database.clone(),
                sources,
                moss_metadata::segments::community::Endpoints::default(),
            ) {
                Ok(c) => Some(c),
                Err(e) => {
                    return Err(fail_engine(
                        e.to_string(),
                        &engine,
                        owns_engine,
                        &recorder,
                        &database,
                        &background,
                    )
                    .await)
                }
            }
        } else {
            None
        };
        // The resume thresholds and the watch progress.
        let resume_max = if cfg.resume_max_percent == 0 {
            progress::DEFAULT_RESUME_MAX_PERCENT
        } else {
            cfg.resume_max_percent
        };
        let thresholds = progress::Thresholds::new(cfg.resume_min_percent, resume_max);
        let progress_store = Arc::new(
            progress::Store::new(database.clone(), None).with_sessions(Arc::clone(&session_reg)),
        );
        // The playback history: the rows a crash left open close first, then
        // the recorder follows the session registry.
        let playback_history = Arc::new(
            history::Recorder::new(
                history::Store::new(database.clone()),
                Arc::clone(&session_reg),
                Arc::clone(&progress_store),
            )
            .with_refusals(history::refusals::Store::new(database.clone())),
        );
        if let Err(error) = playback_history.close_left_open().await {
            tracing::warn!(%error, "playback history: closing the rows left open failed");
        }
        playback_history.start(&background);
        // The .strm export; a catalog tree change, a scan or an access
        // change wakes it.
        let export_strm = Arc::new(
            moss_files::jobs::strm::Export::new(
                database.clone(),
                Arc::new(LibraryRootsSource {
                    store: Arc::clone(&store),
                }),
                cfg.data_dir.clone(),
                strm_settings(&cfg),
            )
            .with_access(Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>),
        );
        // The export syncs after a tree change, a change of which libraries
        // a user may see (what the export key's user sees), a scan, and a
        // revoked key (its `.strm` files must stop pointing at it).
        changes::listen(
            database.changes(),
            &[
                changes::Kind::Tree,
                changes::Kind::Access,
                changes::Kind::Scanned,
                changes::Kind::KeyRevoked,
            ],
            &background,
            "export.strm.changes",
            export_strm.waker(),
        );
        let webdav = Arc::new(moss_files::serve::dav::Switch::new(
            cfg.export_webdav_enabled,
        ));
        let sabnzbd = Arc::new(moss_files::serve::dav::Switch::new(
            cfg.export_sabnzbd_enabled,
        ));
        // The NFS export; a tree or access change makes it read the catalog
        // again. It starts listening once the timers' registry exists.
        let nfs = Arc::new(
            moss_files::serve::nfs::Nfs::new(
                Arc::clone(&store),
                Some(Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>),
                Arc::clone(&media_bytes),
                Some(Arc::clone(&opener)),
                nfs_settings(&cfg),
                background.clone(),
            )
            .with_folders(
                Arc::new(LibraryRootsSource {
                    store: Arc::clone(&store),
                }),
                &cfg.data_dir,
            ),
        );
        changes::listen(
            database.changes(),
            &[
                changes::Kind::Tree,
                changes::Kind::Access,
                changes::Kind::KeyRevoked,
            ],
            &background,
            "export.nfs.changes",
            nfs.change_hook(),
        );
        if let Err(e) = moss_files::jobs::strm::register(&scheduler, &export_strm) {
            return Err(fail_engine(
                e.to_string(),
                &engine,
                owns_engine,
                &recorder,
                &database,
                &background,
            )
            .await);
        }
        if let Err(e) = moss_admin::titles::moving::register(
            &scheduler,
            Arc::new(moss_admin::titles::moving::Mover::new(
                Arc::clone(&store),
                Some(Arc::new(EngineInvalidator {
                    engine: Arc::clone(&engine),
                })),
            )),
        ) {
            return Err(fail_engine(
                e.to_string(),
                &engine,
                owns_engine,
                &recorder,
                &database,
                &background,
            )
            .await);
        }

        // 22. the timers: the timed metadata refresh and the prune.
        //
        // The refresh's first pass runs here, not in the spawned loop: Go's
        // goroutine runs it while `app.New` is still constructing the server,
        // so the job exists before the first request (the parity recording's
        // metrics scrape already holds its metrics).
        let schedules =
            Arc::new(moss_jobs::schedules::Registry::new().with_zone(Arc::clone(&server_zone)));
        let services = Arc::new(moss_jobs::services::Services::new());
        schedules.register(
            "metadata.changes",
            "Metadata changes feed",
            &cfg.changes_schedule(),
            true,
        );
        schedules.set_setting("metadata.changes", "KOWNIP_METADATA_CHANGES_SCHEDULE");
        metadata_tasks.set_changes_schedule(cfg.changes_schedule());
        {
            let metadata = Arc::clone(&metadata_tasks);
            schedules.set_runner(
                "metadata.changes",
                Arc::new(move |_| {
                    let metadata = Arc::clone(&metadata);
                    Box::pin(async move {
                        metadata
                            .start_changes_all(tasks::Priority::Requested)
                            .await
                            .map_err(moss_jobs::schedules::RunError::failed)
                    })
                }),
            );
        }
        let sweep_live =
            moss_platform::schedule::Live::new(cfg.sweep_schedule(), Arc::clone(&server_zone));
        let prune_live_schedule =
            moss_platform::schedule::Live::new(cfg.prune_schedule(), Arc::clone(&server_zone));
        let snapshot_live =
            moss_platform::schedule::Live::new(cfg.snapshot_schedule(), Arc::clone(&server_zone));
        let segments_live =
            moss_platform::schedule::Live::new(cfg.segments_schedule(), Arc::clone(&server_zone));
        {
            let schedules = Arc::clone(&schedules);
            metadata_tasks.set_pass_hook(Arc::new(move || schedules.ran("metadata.changes")));
        }
        {
            let schedules = Arc::clone(&schedules);
            metadata_tasks.set_plan_hook(Arc::new(move |at| {
                schedules.planned("metadata.changes", at)
            }));
        }
        let timed = Arc::clone(&metadata_tasks);
        timed.start_changes_now().await;
        {
            let token = background.token();
            background.spawn(
                "metadata.changes",
                async move { timed.run_timed(token).await },
            );
        }
        if let Some(t) = segments_tasks.clone() {
            schedules.register(
                "segments.detect",
                "Intro and credits detection",
                &segments_live.get(),
                true,
            );
            schedules.set_setting("segments.detect", "KOWNIP_SEGMENTS_SCHEDULE");
            let scanned = Arc::new(tokio::sync::Notify::new());
            {
                let scanned = Arc::clone(&scanned);
                changes::listen(
                    database.changes(),
                    &[changes::Kind::Scanned],
                    &background,
                    "segments.scanned",
                    Arc::new(move || scanned.notify_one()),
                );
            }
            t.start_timed(
                Arc::clone(&segments_live),
                scanned,
                Arc::clone(&schedules),
                &background,
            );
        }
        if let Some(c) = community {
            c.start_timer(Arc::clone(&schedules), &background);
        }

        // 23. the scan starter and timer.
        let scans = Arc::new(moss_scan::Starter::new(
            Arc::clone(&scheduler),
            Arc::clone(&store),
        ));
        {
            use moss_jobs::schedules::RunError;
            let scans = Arc::clone(&scans);
            schedules.set_scan_runner(Arc::new(move |library, user| {
                let scans = Arc::clone(&scans);
                Box::pin(async move {
                    match scans.start(&library, &user).await {
                        Ok(started) => Ok(vec![started]),
                        Err(moss_catalog::Error::NotFound) => Err(RunError::Unknown),
                        Err(e) => Err(RunError::failed(e)),
                    }
                })
            }));
        }
        let mut scan_timer = moss_scan::Timer::new(
            Arc::clone(&store) as Arc<dyn moss_scan::LibraryLister>,
            Arc::clone(&scans) as Arc<dyn moss_scan::TimedStarter>,
        );
        scan_timer.zone = Arc::clone(&server_zone);
        Arc::new(scan_timer).start(&background);

        // 23. the files that hold more than one episode, among those scanned
        // before this was stored. Done before anyone can play one.
        match moss_scan::read_double_episodes(&store).await {
            Ok(0) => {}
            Ok(files) => tracing::info!(files, "files with more than one episode were found"),
            Err(e) => {
                tracing::warn!(error = %e, "cannot look for files with more than one episode; the next start tries again")
            }
        }

        // 23a. the files an older version read, once after an update that
        // reads more from them.
        {
            let scheduler = Arc::clone(&scheduler);
            let store = Arc::clone(&store);
            background.spawn("files.reread", async move {
                match moss_scan::start_reread(&scheduler, &store).await {
                    Ok(Some(job)) => tracing::info!(
                        job = %job.id,
                        subject = job.subject.as_deref().unwrap_or_default(),
                        "files of an older version are read again"
                    ),
                    Ok(None) => {}
                    Err(e) => tracing::warn!(error = %e, "cannot start to read old files again"),
                }
            });
        }

        // 23b. acquisition, when it is on.
        let acquisition = if cfg.acquisition_enabled == Some(true) {
            let started = acquisition::start(acquisition::Parts {
                cfg: &cfg,
                db: &database,
                store: &store,
                access: &access_service,
                engine: &engine,
                metadata: &service,
                metadata_tasks: &metadata_tasks,
                scheduler: &scheduler,
                schedules: &schedules,
                scans: &scans,
                background: &background,
                usenet: &usenet_runtime,
            })
            .await;
            match started {
                Ok(acquisition) => Some(acquisition),
                Err(e) => {
                    return Err(fail_engine(
                        e.to_string(),
                        &engine,
                        owns_engine,
                        &recorder,
                        &database,
                        &background,
                    )
                    .await)
                }
            }
        } else {
            None
        };
        moss_files::jobs::strm::start_timer(
            Arc::clone(&export_strm),
            Arc::clone(&scheduler),
            Arc::clone(&schedules),
            &background,
        );
        nfs.set_services(Arc::clone(&services));
        nfs.apply().await;

        // 24. the signers.
        let save_switches = Arc::new(moss_files::saves::Switches::new(
            cfg.save_titles,
            // Until reads for a save have a limit of their own.
            false,
        ));
        let save_turns = Arc::new(moss_files::saves::turns::Turns::default());
        let signers = async {
            let new = |key: &Secret| signedlink::Signer::new(key).map_err(|e| e.to_string());
            let saves = moss_files::saves::signing_key(&database).await;
            let saves = saves.map_err(|e| format!("the key of saved titles: {e}"))?;
            Ok::<_, String>((new(&generate_signing_key())?, new(&saves)?))
        };
        let (signer, save_signer) = match signers.await {
            Ok((signer, saves)) => (Arc::new(signer), Arc::new(saves)),
            Err(e) => {
                return Err(fail_engine(
                    format!("app: {e}"),
                    &engine,
                    owns_engine,
                    &recorder,
                    &database,
                    &background,
                )
                .await)
            }
        };

        // 25. search policy and online search.
        let search_policy = Arc::new(Live::new(OnlinePolicy {
            users_allowed: !cfg.search_online_users_denied,
            per_minute: cfg.search_online_per_minute,
        }));
        let online = {
            let policy = Arc::clone(&search_policy);
            let adapters: Vec<Arc<dyn moss_search::online::OnlineProvider>> = vec![
                Arc::new(moss_search::provider::OnlineProviderAdapter {
                    provider: Arc::clone(&provider) as Arc<dyn moss_metadata::Provider>,
                    routing: Arc::clone(&routing),
                    tmdb: Some(Arc::clone(&provider)),
                }),
                Arc::new(moss_search::provider::OnlineProviderAdapter {
                    provider: Arc::clone(&tvdb_client) as Arc<dyn moss_metadata::Provider>,
                    routing: Arc::clone(&routing),
                    tmdb: None,
                }),
            ];
            Arc::new(
                moss_search::online::Online::new(
                    Arc::clone(&search_index),
                    Arc::clone(&store) as Arc<dyn moss_search::online::OnlineStore>,
                    adapters,
                    Some(Box::new(move || policy.load().as_ref().clone())),
                )
                .with_details(Arc::clone(&service) as Arc<dyn moss_search::DetailsProvider>),
            )
        };

        let discover = Arc::new(moss_search::Discover::new(
            database.clone(),
            Arc::clone(&store) as Arc<dyn moss_search::online::OnlineStore>,
            Arc::clone(&provider),
            Arc::clone(&scheduler),
        ));
        if let Err(e) = discover.register() {
            return Err(fail_engine(
                e.to_string(),
                &engine,
                owns_engine,
                &recorder,
                &database,
                &background,
            )
            .await);
        }

        // 26. start the sampler and the daily record.
        sampler.start(&background);
        daily.start(&background);

        // 27. the metadata max age and the title sweep.
        let metadata_max_age = Arc::new(AtomicI64::new(cfg.title_metadata_max_age.nanos()));
        let metadata_max_size = Arc::new(AtomicI64::new(cfg.title_metadata_max_size));
        // Images stored before sizes were recorded: record them once, then
        // apply the still limits.
        {
            let service = Arc::clone(&service);
            background.spawn("metadata.clean_stills", async move {
                if let Err(error) = service.clean_stills().await {
                    tracing::warn!(%error, "metadata: still clean-up at start failed");
                }
            });
        }

        // 28. the selection defaults, the server name and the scan interval
        // (the resume thresholds are made with the watch progress).
        let playback_defaults = Arc::new(selection::DefaultsHolder::new(selection_defaults(&cfg)));
        let server_name = Arc::new(Live::new(cfg.server_name.clone()));
        let trusted_proxies = Arc::new(TrustedProxies::from_text(&cfg.trusted_proxies));
        let scrape_access = Arc::new(ScrapeAccess::new(cfg.metrics_token.clone()));
        let signin = Arc::new(
            moss_accounts::signin::SignIn::open(
                database.clone(),
                &user_service,
                std::path::Path::new(&cfg.data_dir),
                cfg.public_url(),
                cfg.signin_methods,
                Arc::new(Timestamp::now),
            )
            .await,
        );
        signin.set_artwork(cfg.signin_artwork);
        background.spawn(
            "oidc.cleanup",
            Arc::clone(&signin).run_cleanup(background.token()),
        );
        let library_scan_schedule = Arc::new(Live::new(cfg.library_scan_schedule.clone()));
        let playback_ttl = Arc::new(AtomicI64::new(ttl.nanos()));
        let preferences_store = Arc::new(preferences::Store::new(database.clone(), None));

        let auth = Arc::new(auth::Service::new(
            Arc::clone(&user_service),
            auth::Config::new(
                cfg.auth_session_ttl,
                cfg.auth_session_max_age,
                cfg.cookie_secure,
            ),
        ));
        let device_signin = Arc::new(devicesignin::Service::new(
            database.clone(),
            Arc::clone(&user_service),
            Arc::clone(&auth),
            Arc::new(Timestamp::now),
        ));
        // 28b. the listener for Jellyfin apps, on the sign-in services of
        // every listener; it starts when the settings turn it on.
        let jellyfin_media = Arc::new(moss_jellyfin::Media {
            reads: moss_catalog::reads::Reads::new(
                Arc::clone(&store),
                Some(Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>),
            ),
            progress: progress::Service::new(
                Arc::clone(&progress_store),
                Arc::new(progress::items::CatalogItems::new(Arc::clone(&store))),
            )
            .with_thresholds(Some(Arc::clone(&thresholds)))
            .with_access(
                Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>,
                Arc::clone(&store) as Arc<dyn progress::http::OwnerLibraries>,
            ),
            db: database.clone(),
            data_dir: std::path::PathBuf::from(&cfg.data_dir),
        });
        let jellyfin_playback = Arc::new(moss_jellyfin::Playback {
            start: crate::server::playback::start_service(crate::server::playback::StartParts {
                store: Arc::clone(&store),
                engine: Arc::clone(&engine),
                signer: Arc::clone(&signer),
                ttl: link_ttl(&playback_ttl),
                progress: Arc::clone(&progress_store),
                thresholds: Arc::clone(&thresholds),
                defaults: Arc::clone(&playback_defaults),
                preferences: Arc::clone(&preferences_store),
                db: database.clone(),
                access: Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>,
                prober: Arc::clone(&scanner) as Arc<dyn moss_catalog::probe::Prober>,
                opener: Arc::clone(&opener),
                admission: Arc::clone(&limit),
                sessions: Arc::clone(&session_reg),
                history: Arc::clone(&playback_history),
            }),
            downloads: moss_files::download::Downloads::new(
                Arc::clone(&store),
                Arc::clone(&signer),
                link_ttl(&playback_ttl),
            )
            .with_access(Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>)
            .with_opener(Arc::clone(&opener))
            .with_turns(Arc::clone(&save_turns)),
            sessions: Arc::clone(&session_reg),
            stopper: sessions::Stopper::new(Arc::clone(&session_reg), Arc::clone(&engine)),
            engine: Arc::clone(&engine),
            counter: Arc::clone(&media_bytes),
        });
        let server_id = match moss_platform::server_values::server_id(&database).await {
            Ok(id) => id,
            Err(e) => {
                return Err(fail_engine(
                    format!("app: server id: {e}"),
                    &engine,
                    owns_engine,
                    &recorder,
                    &database,
                    &background,
                )
                .await);
            }
        };
        // Without it the apps stay with the address they have. A key for this
        // run only would be worse: they would keep it and trust nothing else.
        let server_key = moss_platform::server_key::ServerKey::load(&database)
            .await
            .inspect_err(|e| {
                tracing::warn!(
                    "app: no key to prove this server with: {e}; apps get no other address of it"
                );
            })
            .ok()
            .map(Arc::new);
        let jellyfin = jellyfin_listener(
            &cfg,
            &server_id,
            &auth,
            &user_service,
            &device_signin,
            &server_name,
            &signin,
            &trusted_proxies,
            jellyfin_media,
            jellyfin_playback,
            &background,
        );
        jellyfin.set_services(Arc::clone(&services));
        jellyfin.apply().await;
        let discovery = Arc::new(moss_discovery::Discovery::new(
            server_id.clone(),
            server_name.load().as_ref().clone(),
            moss_discovery::Settings {
                on: cfg.local_discovery,
                port: cfg.local_discovery_port,
            },
        ));

        // 29. the settings service with the applier: every setter from
        // `app.go` and `tasksettings.go`.
        let debug_window = Arc::new(tokio::sync::Notify::new());
        let applier: Arc<dyn Applier> = Arc::new(live_settings::LiveSettings(SettingsApplier {
            debug_window: Arc::clone(&debug_window),
            limit: Arc::clone(&limit),
            automatic_conversions,
            level: Arc::clone(&log_handle),
            ttl: Arc::clone(&playback_ttl),
            search: Arc::clone(&search_index),
            policy: Arc::clone(&search_policy),
            still_policy: Arc::clone(&still_policy),
            keep_missing: Arc::clone(&keep_missing),
            max_age: Arc::clone(&metadata_max_age),
            max_size: Arc::clone(&metadata_max_size),
            tasks: Arc::clone(&task_live),
            thresholds: Arc::clone(&thresholds),
            saves: Arc::clone(&save_switches),
            defaults: Arc::clone(&playback_defaults),
            server_name: Arc::clone(&server_name),
            trusted_proxies: Arc::clone(&trusted_proxies),
            scrape_access: Arc::clone(&scrape_access),
            signin: Arc::clone(&signin),
            library_scan_schedule: Arc::clone(&library_scan_schedule),
            zone: Arc::clone(&server_zone),
            dispatch_wake: Arc::clone(&dispatch_wake),
            changes: Arc::clone(&metadata_tasks),
            metadata_service: Arc::clone(&service),
            sweep: Arc::clone(&sweep_live),
            prune: Arc::clone(&prune_live_schedule),
            snapshot: Arc::clone(&snapshot_live),
            segments: Arc::clone(&segments_live),
            schedules: Arc::clone(&schedules),
            engine: Arc::clone(&engine),
            tmdb: Arc::clone(&provider),
            tvdb: Arc::clone(&tvdb_client),
            routing: Arc::clone(&routing),
            requests: acquisition.as_ref().map(|a| Arc::clone(&a.requests)),
            releases: acquisition.as_ref().map(|a| Arc::clone(&a.releases)),
            export_strm: Arc::clone(&export_strm),
            webdav: Arc::clone(&webdav),
            sabnzbd: Arc::clone(&sabnzbd),
            usenet_jobs: acquisition.as_ref().map(|a| Arc::clone(&a.usenet_jobs)),
            usenet: Arc::clone(&usenet_runtime),
            nfs: Arc::clone(&nfs),
            jellyfin: Arc::clone(&jellyfin),
            discovery: Arc::clone(&discovery),
            background: background.clone(),
        }));
        let tls = Arc::<crate::tls::Tls>::default();
        let settings_service = Arc::new(Settings::new(
            setting_list,
            settings_store,
            Some(applier),
            settings::service::Options {
                running_work_dir: cfg.transcode_work_dir.clone(),
                running: moss_config::settings()
                    .into_iter()
                    .filter(|s| s.startup)
                    .map(|s| {
                        let text = s.format(&moss_config::config_value(&cfg, &s.key));
                        (s.key, text)
                    })
                    .collect(),
                ignored_work_dir: ignored_work_dir.unwrap_or_default(),
                libraries: Some(Arc::new(LibraryRootsSource {
                    store: Arc::clone(&store),
                })),
                checks: vec![
                    Arc::clone(&export_strm) as _,
                    Arc::clone(&nfs) as _,
                    Arc::clone(&tls) as _,
                ],
                sign_in: Some(settings::service::SignInRule {
                    ways: user_service.ways(),
                    db: database.clone(),
                }),
            },
        ));

        // 30. the timed upkeep jobs (history prune, title sweep, log purge,
        // daily snapshot of a SQLite file) and the end of the debug window.
        let snapshots =
            snapshots_apply(&cfg).then(|| (database.clone(), db::backup::dir(&cfg.data_dir)));
        let has_snapshots = snapshots.is_some();
        let acquires = cfg.acquisition_enabled == Some(true);
        if let Err(e) = upkeep::register(
            &scheduler,
            upkeep::Deps {
                tasks: Arc::clone(&task_live),
                metadata: Arc::clone(&service),
                max_age: Arc::clone(&metadata_max_age),
                max_size: Arc::clone(&metadata_max_size),
                logs: Arc::clone(&log_handle),
                issues: moss_admin::issues::Store::new(database.clone()),
                snapshots,
                db: database.clone(),
                layouts: acquires.then(|| upkeep::Layouts {
                    db: database.clone(),
                    usenet: Arc::clone(&usenet_runtime),
                    scans: Arc::clone(&scans),
                }),
            },
        ) {
            return Err(fail_engine(
                e.to_string(),
                &engine,
                owns_engine,
                &recorder,
                &database,
                &background,
            )
            .await);
        }
        upkeep::start(
            &scheduler,
            &schedules,
            upkeep::Plans {
                prune: Arc::clone(&prune_live_schedule),
                sweep: Arc::clone(&sweep_live),
                snapshot: Arc::clone(&snapshot_live),
            },
            has_snapshots,
            acquires,
            &background,
        );
        let token = background.token();
        background.spawn(
            "logs.debug_window",
            clear_debug_window(
                Arc::clone(&log_handle),
                Arc::clone(&settings_service),
                debug_window,
                token,
            ),
        );

        let reindex = Arc::new(moss_search::tasks::Starter::new(Arc::clone(&scheduler)));
        let watch_party_deps =
            Arc::new(moss_playback::watch_party::catalog_deps::CatalogDeps::new(
                Arc::clone(&store),
                Arc::clone(&access_service),
                Arc::clone(&scanner) as Arc<dyn moss_catalog::probe::Prober>,
                // Without `with_access`: a room's suggestion checks the host's
                // access itself.
                Arc::new(
                    progress::Service::new(
                        Arc::clone(&progress_store),
                        Arc::new(progress::items::CatalogItems::new(Arc::clone(&store))),
                    )
                    .with_thresholds(Some(Arc::clone(&thresholds))),
                ),
            ));
        let watch_party = match moss_playback::watch_party::registry::Registry::boot(
            Arc::new(moss_playback::watch_party::store::Store::new(
                database.clone(),
            )),
            watch_party_deps,
            Arc::new(Timestamp::now),
            background.token(),
            database.changes().clone(),
        )
        .await
        {
            Ok(watch_party) => {
                watch_party.metrics().register(&registry);
                scanner.set_watch_party(Arc::new(watch_party.clone()));
                Arc::new(watch_party)
            }
            Err(e) => {
                return Err(fail_engine(
                    format!("app: Watch Party: {e}"),
                    &engine,
                    owns_engine,
                    &recorder,
                    &database,
                    &background,
                )
                .await);
            }
        };
        // 32. start the scheduler, last: every task kind is registered and
        // every service a handler uses exists, so a task resumed from the
        // database finds them.
        {
            let token = background.token();
            let scheduler = Arc::clone(&scheduler);
            background.spawn("tasks.scheduler", async move {
                if let Err(e) = scheduler.run(token).await {
                    tracing::error!(error = %e, "tasks: scheduler stopped");
                }
            });
        }
        let login_codes = Arc::new(logincodes::Service::new(
            database.clone(),
            Arc::clone(&user_service),
            Arc::new(Timestamp::now),
        ));
        let app = Arc::new(App {
            config: cfg,
            log,
            db: database,
            store,
            users: user_service,
            signin,
            auth,
            login_codes,
            device_signin,
            access: access_service,
            engine,
            search: search_index,
            online,
            discover,
            scans,
            scanner,
            watch_party,
            segments: segments_tasks,
            attributions,
            metadata: metadata_tasks,
            still_fetcher: Arc::new(moss_metadata::StillDownloads::new(
                Arc::clone(&service),
                background.clone(),
            )),
            reindex,
            schedules,
            services,
            tasks: scheduler,
            signer,
            progress: progress_store,
            thresholds,
            save_signer,
            save_switches,
            save_turns,
            playback_defaults,
            preferences: preferences_store,
            activity: recorder,
            metrics: registry,
            media_bytes,
            opener,
            history,
            sessions: session_reg,
            playback_history,
            transcode_limit: limit,
            settings: settings_service,
            metadata_providers: provider_infos,
            started_at: Timestamp::now(),
            task_live,
            log_handle,
            owns_engine,
            server_name,
            trusted_proxies,
            tls,
            scrape_access,
            library_scan_schedule,
            playback_ttl,
            search_policy,
            metadata_max_age,
            memory: deps
                .memory
                .clone()
                .unwrap_or_else(|| Arc::new(moss_admin::dashboard::NoMemory)),
            restart: deps.restart.clone(),
            acquisition,
            usenet_runtime,
            export_strm,
            webdav,
            sabnzbd,
            nfs,
            jellyfin,
            server_id,
            server_key,
            discovery,
            background,
            closed: Mutex::new(false),
        });
        Ok(app)
    }

    /// Opens the HTTPS port when the settings turn it on. The background work
    /// keeps its certificate up to date.
    pub async fn start_tls(
        &self,
    ) -> std::result::Result<
        Option<(tokio::net::TcpListener, Arc<crate::tls::Certificate>)>,
        crate::tls::Problem,
    > {
        let settings = crate::tls::Settings::of_config(&self.config);
        self.tls.start(&settings, &self.background).await
    }

    /// The name the admin dashboard shows; empty for none.
    pub fn server_name(&self) -> String {
        self.server_name.load().as_ref().clone()
    }

    /// The scan schedule (an interval, cron text or `manual`) a new library
    /// gets when its create request names none.
    pub fn library_scan_schedule_default(&self) -> String {
        self.library_scan_schedule.load().as_ref().clone()
    }

    /// The online search policy in effect.
    pub fn online_policy(&self) -> OnlinePolicy {
        self.search_policy.load().as_ref().clone()
    }

    /// The provider-data max age in effect, applied at the next sweep.
    pub fn title_metadata_max_age(&self) -> Duration {
        Duration(self.metadata_max_age.load(Ordering::Relaxed))
    }

    /// How long a link issued now stays valid. Read for every new link.
    pub fn playback_link_ttl(&self) -> Duration {
        Duration(self.playback_ttl.load(Ordering::Relaxed))
    }

    /// What the playback start of `/api/v1` is built from.
    pub(crate) fn start_parts(&self) -> crate::server::playback::StartParts {
        crate::server::playback::StartParts {
            store: Arc::clone(&self.store),
            engine: Arc::clone(&self.engine),
            signer: Arc::clone(&self.signer),
            ttl: link_ttl(&self.playback_ttl),
            progress: Arc::clone(&self.progress),
            thresholds: Arc::clone(&self.thresholds),
            defaults: Arc::clone(&self.playback_defaults),
            preferences: Arc::clone(&self.preferences),
            db: self.db.clone(),
            access: Arc::clone(&self.access) as Arc<dyn moss_platform::identity::Access>,
            prober: Arc::clone(&self.scanner) as Arc<dyn moss_catalog::probe::Prober>,
            opener: Arc::clone(&self.opener),
            admission: Arc::clone(&self.transcode_limit),
            sessions: Arc::clone(&self.sessions),
            history: Arc::clone(&self.playback_history),
        }
    }

    /// Whether a scan, metadata job or title move is queued, running or
    /// paused for the library. A store failure counts as busy.
    pub async fn busy(&self, library_id: &str) -> bool {
        for kind in [moss_scan::JOB_KIND, moss_metadata::JOB_KIND] {
            match self.tasks.store().active_job(kind, library_id).await {
                Ok(job) => {
                    if job.is_some() {
                        return true;
                    }
                }
                Err(_) => return true,
            }
        }
        moss_admin::titles::moving::library_moving(self.tasks.store(), library_id).await
    }

    /// The app's tracked background work, for the routes that start some.
    pub(crate) fn background(&self) -> &Background {
        &self.background
    }

    /// Stops the background work and releases the database: every loop is
    /// cancelled, Watch Party, the NFS export and the scheduler stop,
    /// and the remaining background tasks get up to [`SHUTDOWN_GRACE`] to
    /// end. Then the engine (if this app built it), the activity recorder
    /// and the database close.
    pub async fn close(&self) -> std::result::Result<(), String> {
        {
            let mut closed = self.closed.lock().expect("app: closed lock");
            if *closed {
                return Ok(());
            }
            *closed = true;
        }
        let mut errors: Vec<String> = Vec::new();
        self.background.cancel();
        self.watch_party.shutdown().await;
        self.nfs.close().await;
        self.jellyfin.close().await;
        self.discovery.close().await;
        self.tasks.close().await;
        let left = self.background.close(SHUTDOWN_GRACE).await;
        if !left.is_empty() {
            self.log.warn(
                "shutdown: background tasks still running; closing the database under them",
                &[("tasks", left.join(", "))],
            );
        }
        // The built-in Usenet downloads stop with a checkpoint, to go on at the next start.
        self.usenet_runtime.close().await;
        if self.owns_engine {
            if let Err(e) = self.engine.close().await {
                errors.push(e.to_string());
            }
        }
        self.activity.close().await;
        self.db.close().await;
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }
}

impl moss_catalog::libraries::Busy for App {
    fn busy<'a>(
        &'a self,
        library_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(App::busy(self, library_id))
    }
}

/// The library roots the work dir must stay out of, read from the catalog on
/// every check (handoff O23).
struct LibraryRootsSource {
    store: Arc<Store>,
}

impl moss_platform::paths::LibraryRoots for LibraryRootsSource {
    fn root_paths(
        &self,
    ) -> moss_platform::paths::BoxFuture<'_, std::result::Result<Vec<String>, String>> {
        let store = Arc::clone(&self.store);
        Box::pin(async move {
            let libraries = store.list_libraries().await.map_err(|e| e.to_string())?;
            Ok(libraries
                .into_iter()
                .map(|library| library.root_path)
                .collect())
        })
    }
}

/// Every live component, for [`live_settings`].
struct SettingsApplier {
    signin: Arc<moss_accounts::signin::SignIn>,
    limit: Arc<admission::Limiter>,
    /// What "automatic" means for the limit on this machine.
    automatic_conversions: i64,
    level: Arc<dyn logging::Handle>,
    /// Notified when the debug window's setting changes.
    debug_window: Arc<tokio::sync::Notify>,
    ttl: Arc<AtomicI64>,
    search: Arc<moss_search::Index>,
    policy: Arc<Live<OnlinePolicy>>,
    still_policy: Arc<Live<moss_metadata::StillPolicy>>,
    keep_missing: Arc<Live<bool>>,
    max_age: Arc<AtomicI64>,
    max_size: Arc<AtomicI64>,
    tasks: Arc<tasksettings::TaskSettings>,
    thresholds: Arc<progress::Thresholds>,
    saves: Arc<moss_files::saves::Switches>,
    defaults: Arc<selection::DefaultsHolder>,
    server_name: Arc<Live<String>>,
    trusted_proxies: Arc<TrustedProxies>,
    scrape_access: Arc<ScrapeAccess>,
    library_scan_schedule: Arc<Live<String>>,
    zone: Arc<moss_platform::schedule::ServerZone>,
    /// The scheduler's dispatch wake: a new time zone moves the quiet hours.
    dispatch_wake: Arc<tokio::sync::Notify>,
    changes: Arc<moss_metadata::Tasks>,
    metadata_service: Arc<moss_metadata::Service>,
    /// The title sweep's schedule.
    sweep: Arc<moss_platform::schedule::Live>,
    /// The job history prune's schedule.
    prune: Arc<moss_platform::schedule::Live>,
    /// The database snapshot's schedule.
    snapshot: Arc<moss_platform::schedule::Live>,
    /// The intro and credits detection's schedule.
    segments: Arc<moss_platform::schedule::Live>,
    schedules: Arc<moss_jobs::schedules::Registry>,
    engine: Arc<dyn moss_vodengine::Engine>,
    tmdb: Arc<tmdb::Client>,
    tvdb: Arc<moss_metadata::tvdb::Client>,
    routing: Arc<moss_metadata::Routing>,
    /// `None` while acquisition is off.
    requests: Option<Arc<moss_acquisition::requests::Requests>>,
    /// `None` while acquisition is off.
    releases: Option<Arc<acquisition::ReleaseSettings>>,
    export_strm: Arc<moss_files::jobs::strm::Export>,
    webdav: Arc<moss_files::serve::dav::Switch>,
    sabnzbd: Arc<moss_files::serve::dav::Switch>,
    /// `None` while acquisition is off.
    usenet_jobs: Option<Arc<moss_usenet_api::jobs::Jobs>>,
    usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    nfs: Arc<moss_files::serve::nfs::Nfs>,
    jellyfin: Arc<moss_jellyfin::listener::Listener>,
    discovery: Arc<moss_discovery::Discovery>,
    background: Background,
}

/// The setting refuses a number below 0; one from elsewhere counts as off.
fn usenet_cache_bytes(setting: i64) -> u64 {
    u64::try_from(setting).unwrap_or(0)
}

impl SettingsApplier {
    /// Lets the search answers follow a changed setting or name.
    fn apply_discovery(&self) {
        let discovery = Arc::clone(&self.discovery);
        self.background
            .spawn("discovery.apply", async move { discovery.apply().await });
    }
}

impl live_settings::Components for SettingsApplier {
    fn set_discovery_setting(&self, key: &str, value: &SettingValue) {
        self.discovery.set_settings(|settings| match key {
            discovery::ENABLED_KEY => settings.on = value.text() == "true",
            // Setting::parse already checked it.
            discovery::PORT_KEY => settings.port = u16::try_from(value.integer()).unwrap_or(0),
            _ => {}
        });
        self.apply_discovery();
    }

    fn set_nfs_setting(&self, key: &str, value: &SettingValue) {
        self.nfs.set_setting(key, value);
    }

    fn set_jellyfin_setting(&self, key: &str, value: &SettingValue) {
        self.jellyfin.set_setting(key, value);
    }

    fn set_export_setting(&self, key: &str, value: &SettingValue) {
        // With acquisition off the export holds all files (`strm_settings`).
        if key == moss_files::jobs::strm::FILES_KEY && self.requests.is_none() {
            return;
        }
        self.export_strm.set_setting(key, value.text());
    }

    fn set_webdav_enabled(&self, on: bool) {
        self.webdav.set(on);
    }

    fn set_sabnzbd_setting(&self, key: &str, value: &SettingValue) {
        if key == "KOWNIP_EXPORT_SABNZBD_ENABLED" {
            self.sabnzbd.set(value.text() == "true");
        } else if let Some(jobs) = &self.usenet_jobs {
            jobs.set_categories(value.text());
        }
    }

    fn set_requests_need_approval(&self, on: bool) {
        if let Some(requests) = &self.requests {
            requests.set_approval(on);
        }
    }

    fn set_release_setting(&self, key: &str, value: i64) {
        if let Some(releases) = &self.releases {
            releases.set(key, value);
        }
    }

    fn set_usenet_cache_bytes(&self, bytes: i64) {
        self.usenet.set_disk_cache_limit(usenet_cache_bytes(bytes));
    }

    fn set_signin_setting(&self, key: &str, value: &SettingValue) {
        match key {
            "KOWNIP_SERVER_PUBLIC_URL" => {
                let text = value.text().trim();
                // The settings service checked the URL; an unusable one is off.
                let url = (!text.is_empty())
                    .then(|| config::publicurl::PublicUrl::parse(text).ok())
                    .flatten();
                self.signin.set_public_url(url);
                self.export_strm.set_setting(key, text);
            }
            "KOWNIP_ACCOUNTS_SIGNIN_METHODS" => self.signin.set_methods(
                moss_platform::config::SigninMethods::parse(value.text()).unwrap_or_default(),
            ),
            "KOWNIP_SIGNIN_ARTWORK" => self.signin.set_artwork(
                moss_platform::config::SigninArtwork::parse(value.text()).unwrap_or_default(),
            ),
            _ => {}
        }
    }

    fn set_metadata_provider(&self, choice: &str) {
        if let Some(choice) = moss_metadata::Choice::parse(choice) {
            self.routing.set(choice);
        }
    }

    fn set_secret(&self, key: &str, secret: &Secret) {
        match key {
            "KOWNIP_METADATA_TMDB_API_KEY" => self.tmdb.set_api_key(secret.clone()),
            "KOWNIP_METADATA_TVDB_API_KEY" => self.tvdb.set_api_key(secret.clone()),
            "KOWNIP_METRICS_TOKEN" => self.scrape_access.set_token(secret.clone()),
            _ => {}
        }
    }

    fn set_log_level(&self, level: Level) {
        self.level.set_level(level);
    }

    fn set_logs_setting(&self, key: &str, value: &SettingValue) {
        self.level.set_logs_setting(key, value);
        if key == config::LOGS_DEBUG_UNTIL {
            self.debug_window.notify_one();
        }
    }

    fn set_max_conversions(&self, n: i64) {
        self.limit
            .set_limit(admission::limit_of(n, self.automatic_conversions));
    }

    fn set_playback_link_ttl(&self, ttl: Duration) {
        let ttl = if ttl.nanos() == 0 {
            moss_config::DEFAULT_PLAYBACK_LINK_TTL
        } else {
            ttl
        };
        self.ttl.store(ttl.nanos(), Ordering::Relaxed);
    }

    fn set_playback_setting(&self, key: &str, value: &SettingValue) {
        match key {
            "KOWNIP_PLAYBACK_RESUME_MIN_PERCENT" => self.thresholds.set_min(value.integer()),
            "KOWNIP_PLAYBACK_RESUME_MAX_PERCENT" => self.thresholds.set_max(value.integer()),
            "KOWNIP_PLAYBACK_SAVE_TITLES" => self.saves.set_titles(value.text() == "true"),
            _ => {
                let mut defaults = self.defaults.get();
                match key {
                    "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_LANGUAGE" => {
                        defaults.subtitle_language = value.text().to_string()
                    }
                    "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_MODE" => {
                        defaults.subtitle_mode = value.text().to_string()
                    }
                    "KOWNIP_PLAYBACK_AUDIO_DEFAULT_LANGUAGE" => {
                        defaults.audio_language = value.text().to_string()
                    }
                    "KOWNIP_PLAYBACK_AUDIO_USE_DEFAULT_TRACK" => {
                        defaults.audio_no_default_track = value.text() != "true"
                    }
                    _ => return,
                }
                self.defaults.set(defaults);
            }
        }
    }

    fn set_server_setting(&self, key: &str, value: &SettingValue) {
        match key {
            "KOWNIP_SERVER_NAME" => {
                self.server_name.store(value.text().to_string());
                self.discovery.set_name(value.text());
                self.apply_discovery();
            }
            "KOWNIP_SERVER_TRUSTED_PROXIES" => self
                .trusted_proxies
                .set(client_addr::parse_list(value.text()).unwrap_or_default()),
            "KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE" => {
                self.library_scan_schedule.store(value.text().to_string())
            }
            "KOWNIP_SERVER_TIMEZONE" => {
                self.zone
                    .set(moss_platform::schedule::zone_or_host(value.text()));
                self.changes.zone_changed();
                self.sweep.zone_changed();
                self.prune.zone_changed();
                self.snapshot.zone_changed();
                self.segments.zone_changed();
                self.dispatch_wake.notify_one();
            }
            _ => {}
        }
    }

    fn set_task_setting(&self, key: &str, value: &SettingValue) {
        let timer = match key {
            "KOWNIP_METADATA_CHANGES_SCHEDULE" => Some((
                "metadata.changes",
                moss_config::DEFAULT_METADATA_CHANGES_SCHEDULE,
            )),
            "KOWNIP_METADATA_SWEEP_SCHEDULE" => Some((
                "metadata.sweep",
                moss_config::DEFAULT_METADATA_SWEEP_SCHEDULE,
            )),
            "KOWNIP_JOBS_PRUNE_SCHEDULE" => {
                Some(("tasks.prune", moss_config::DEFAULT_JOBS_PRUNE_SCHEDULE))
            }
            "KOWNIP_JOBS_SNAPSHOT_SCHEDULE" => {
                Some(("db.backup", moss_config::DEFAULT_JOBS_SNAPSHOT_SCHEDULE))
            }
            "KOWNIP_SEGMENTS_SCHEDULE" => {
                Some(("segments.detect", moss_config::DEFAULT_SEGMENTS_SCHEDULE))
            }
            _ => None,
        };
        if let Some((id, default)) = timer {
            let schedule = moss_platform::schedule::Schedule::parse(value.text(), false)
                .unwrap_or_else(|_| {
                    moss_platform::schedule::Schedule::parse(default, false)
                        .expect("the default schedule is valid")
                });
            self.schedules.set_schedule(id, &schedule);
            match id {
                "metadata.changes" => self.changes.set_changes_schedule(schedule),
                "metadata.sweep" => self.sweep.set(schedule),
                "db.backup" => self.snapshot.set(schedule),
                "segments.detect" => self.segments.set(schedule),
                _ => self.prune.set(schedule),
            }
            return;
        }
        self.tasks.set(key, value);
    }

    fn set_search_setting(&self, key: &str, value: &SettingValue) {
        match key {
            "KOWNIP_METADATA_STILLS"
            | "KOWNIP_METADATA_STILLS_MAX_SIZE"
            | "KOWNIP_METADATA_STILLS_MAX_AGE" => {
                let mut policy = self.still_policy.load().as_ref().clone();
                match key {
                    "KOWNIP_METADATA_STILLS" => policy.off = value.text() == "off",
                    "KOWNIP_METADATA_STILLS_MAX_SIZE" => {
                        policy.max_bytes = value.integer().saturating_mul(BYTES_PER_GB)
                    }
                    _ => policy.max_age = Duration::parse(value.text()).unwrap_or_default(),
                }
                self.still_policy.store(policy);
                let service = Arc::clone(&self.metadata_service);
                self.background.spawn("settings.clean_stills", async move {
                    if let Err(error) = service.clean_stills().await {
                        tracing::warn!(%error, "metadata: still cleanup failed");
                    }
                });
            }
            "KOWNIP_METADATA_EPISODES_WITHOUT_FILES" => {
                let keep = value.text() != "off";
                self.keep_missing.store(keep);
                if !keep {
                    let service = Arc::clone(&self.metadata_service);
                    self.background
                        .spawn("settings.clean_episodes", async move {
                            if let Err(error) = service.clean_episodes_without_files().await {
                                tracing::warn!(%error, "metadata: episode cleanup failed");
                            }
                        });
                }
            }
            "KOWNIP_SEARCH_ONLINE_FOR_USERS" | "KOWNIP_SEARCH_ONLINE_PER_MINUTE" => {
                let mut policy = self.policy.load().as_ref().clone();
                if key == "KOWNIP_SEARCH_ONLINE_FOR_USERS" {
                    policy.users_allowed = value.text() == "true";
                } else {
                    policy.per_minute = value.integer();
                }
                self.policy.store(policy);
            }
            "KOWNIP_SEARCH_METADATA_MAX_AGE" => {
                if let Ok(d) = Duration::parse(value.text()) {
                    self.max_age.store(d.nanos(), Ordering::Relaxed);
                }
            }
            "KOWNIP_SEARCH_METADATA_MAX_SIZE" => {
                let gigabytes = value.integer();
                self.max_size.store(gigabytes, Ordering::Relaxed);
                let service = Arc::clone(&self.metadata_service);
                self.background.spawn("settings.cache_size", async move {
                    if let Err(error) = service
                        .sweep_cache_size(gigabytes.saturating_mul(BYTES_PER_GB))
                        .await
                    {
                        tracing::warn!(%error, "metadata: cache size cleanup failed");
                    }
                });
            }
            "KOWNIP_SEARCH_ALIAS_LANGUAGES" | "KOWNIP_SEARCH_ALIAS_COUNTRIES" => {
                let (mut languages, mut countries) = self.search.alias_filter();
                if key == "KOWNIP_SEARCH_ALIAS_LANGUAGES" {
                    languages = split_list(value.text());
                } else {
                    countries = split_list(value.text());
                }
                self.search.set_alias_filter(&languages, &countries);
            }
            _ => {}
        }
    }

    fn set_hardware(&self, hardware: moss_vodengine::HWSettings) {
        let engine = Arc::clone(&self.engine);
        // It applies to streams that start afterwards; a stub engine has
        // nothing to change but accepts the call.
        self.background.spawn("settings.hardware", async move {
            if let Err(e) = engine.set_hardware(&hardware).await {
                tracing::warn!(error = %e, "hardware settings not applied");
            }
        });
    }
}

/// The `.strm` export's settings in `cfg`.
fn strm_settings(cfg: &Config) -> moss_files::jobs::strm::Settings {
    moss_files::jobs::strm::Settings {
        enabled: cfg.export_strm_enabled,
        dir: cfg.export_strm_dir.clone(),
        key: cfg.export_strm_key.clone(),
        base_url: cfg.export_strm_base_url.clone(),
        public_url: cfg.public_url.clone(),
        // With acquisition off no file is on demand, so that choice would
        // export nothing.
        files: if cfg.acquisition_enabled == Some(true) {
            moss_files::jobs::strm::Files::parse(&cfg.export_strm_files)
        } else {
            moss_files::jobs::strm::Files::All
        },
    }
}

/// The NFS export's settings in `cfg`.
fn nfs_settings(cfg: &Config) -> moss_files::serve::nfs::Settings {
    moss_files::serve::nfs::Settings {
        enabled: cfg.export_nfs_enabled,
        port: cfg.export_nfs_port,
        key: cfg.export_mount_key.clone(),
        mount_path: cfg.export_mount_path.clone(),
    }
}

/// The listener for Jellyfin apps, over the app's services, on the host of
/// the web server's address (`KOWNIP_SERVER_HTTP_ADDR`).
#[allow(clippy::too_many_arguments)]
fn jellyfin_listener(
    cfg: &Config,
    server_id: &str,
    auth: &Arc<auth::Service>,
    users: &Arc<users::Service>,
    device_signin: &Arc<devicesignin::Service>,
    server_name: &Arc<Live<String>>,
    signin: &Arc<moss_accounts::signin::SignIn>,
    trusted_proxies: &Arc<TrustedProxies>,
    media: Arc<moss_jellyfin::Media>,
    playback: Arc<moss_jellyfin::Playback>,
    background: &Background,
) -> Arc<moss_jellyfin::listener::Listener> {
    let name = Arc::clone(server_name);
    let public_url = Arc::clone(signin);
    let context = moss_jellyfin::Context {
        auth: Arc::clone(auth),
        users: Arc::clone(users),
        device_signin: Arc::clone(device_signin),
        server: Arc::new(moss_jellyfin::Server::new(
            server_id.to_string(),
            Arc::new(move || name.load().as_ref().clone()),
            Arc::new(move || public_url.public_url()),
        )),
        trusted_proxies: Arc::clone(trusted_proxies),
        media,
        playback,
    };
    let serve = crate::server::listener::serve_other_port(
        moss_jellyfin::router(context),
        Arc::clone(trusted_proxies),
    );
    Arc::new(moss_jellyfin::listener::Listener::new(
        &listen_host(&cfg.http_addr),
        moss_jellyfin::listener::Settings {
            enabled: cfg.export_jellyfin_enabled,
            port: cfg.export_jellyfin_port,
        },
        serve,
        background.clone(),
    ))
}

/// Reads the playback link lifetime at every call.
fn link_ttl(ttl: &Arc<AtomicI64>) -> Arc<dyn Fn() -> Duration + Send + Sync> {
    let ttl = Arc::clone(ttl);
    Arc::new(move || Duration(ttl.load(Ordering::Relaxed)))
}

/// The host of a listen address (`127.0.0.1:8080`, `[::]:8080`, `:8080`):
/// all IPv4 addresses when it names none.
fn listen_host(addr: &str) -> String {
    let host = match addr.rfind(':') {
        Some(i) => &addr[..i],
        None => addr,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        "0.0.0.0".to_string()
    } else {
        host.to_string()
    }
}

/// The community sources of intro and credits times that are on.
fn community_sources(cfg: &Config) -> moss_metadata::segments::community::Sources {
    moss_metadata::segments::community::Sources {
        introdb: cfg.segments_introdb,
        theintrodb: cfg.segments_theintrodb,
        aniskip: cfg.segments_aniskip,
    }
}

/// Maps the playback settings in `cfg` to the track defaults.
fn selection_defaults(cfg: &Config) -> selection::Defaults {
    selection::Defaults {
        audio_language: cfg.audio_default_language.clone(),
        original_language: String::new(),
        audio_no_default_track: !cfg.audio_use_default_track,
        subtitle_language: cfg.subtitle_default_language.clone(),
        subtitle_mode: cfg.subtitle_default_mode.clone(),
    }
}

/// Splits a comma-separated setting into its trimmed parts.
fn split_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Checks the stored transcode work dir against the libraries and the disk. An
/// unusable one is removed from `stored`, so the environment or default
/// applies for this run, and returned so the settings report it.
async fn ignore_unusable_work_dir(
    log: &Arc<dyn Log>,
    store: &Store,
    stored: &mut HashMap<String, String>,
) -> Result<Option<String>> {
    const KEY: &str = "KOWNIP_TRANSCODE_WORK_DIR";
    let Some(raw) = stored.get(KEY).cloned() else {
        return Ok(None);
    };
    let roots = store
        .list_libraries()
        .await
        .map_err(|e| format!("app: library roots: {e}"))?
        .into_iter()
        .map(|library| library.root_path)
        .collect::<Vec<_>>();
    if let Err(reason) = settings::workdir::check_stored_work_dir(&raw, &roots) {
        log.warn(
            "stored setting ignored; using the environment or default for this run",
            &[
                ("key", KEY.to_string()),
                ("stored", raw.clone()),
                ("reason", reason),
            ],
        );
        stored.remove(KEY);
        return Ok(Some(raw));
    }
    Ok(None)
}

/// Builds the real vod engine over the catalog, as Go's `newVodEngine` did.
///
/// The second value is set when the engine came up with transcoding off
/// because the ffmpeg moss found on PATH cannot run vod transcoding (a missing
/// decoder, no libzimg, too old); it holds vod's reason. An ffmpeg the admin
/// named with KOWNIP_TRANSCODE_FFMPEG_PATH is never second-guessed: if vod rejects it,
/// that is the error. Hardware that is missing needs no such step, because
/// vod's own probe and policy already send those streams to software.
fn new_vod_engine(
    cfg: &Config,
    hooks: moss_vodengine::Hooks,
    opener: Arc<dyn moss_vodengine::storage::stream::Opener>,
) -> Result<(Arc<dyn moss_vodengine::Engine>, Option<String>)> {
    let index = moss_vodengine::indexdb::open(&cfg.db_driver, &cfg.db_dsn)
        .map_err(|e| format!("app: video engine: {e}"))?;
    let dialect = if cfg.db_driver == "postgres" {
        moss_vodengine::IndexDialect::Postgres
    } else {
        moss_vodengine::IndexDialect::Sqlite
    };
    let locator = Arc::new(
        local::DbLocator::new(&cfg.db_driver, &cfg.db_dsn)
            .map_err(|e| format!("app: video engine: {e}"))?,
    );
    let source = Arc::new(local::new(locator.clone()).with_opener(opener))
        as Arc<dyn moss_vodengine::Source>;
    let open = |ffmpeg_path: &str| {
        moss_vodengine::adapter::open_engine(moss_vodengine::adapter::EngineOptions {
            source: Arc::clone(&source),
            segment_duration_ms: cfg.segment_duration_ms,
            mkv_cues_min_size: 0,
            media_cache_bytes: cfg.media_cache_bytes,
            index_db: index.clone(),
            index_dialect: dialect.clone(),
            hooks: hooks.clone(),
            transcode: moss_vodengine::TranscodeOptions {
                ffmpeg_path: ffmpeg_path.to_string(),
                work_dir: cfg.transcode_work_dir.clone(),
                cache_bytes: cfg.transcode_cache_bytes,
                // Playback starts have a limit of their own
                // (`moss_playback::admission`). vod's cap counts audio-only
                // runs too and refuses a segment in the middle of a playback.
                max_concurrent: 0,
                hw_accel: cfg.hw_accel.clone(),
                hw_device: cfg.hw_accel_device.clone(),
                hw_decode: cfg.hw_accel_decode.clone(),
                hw_max_sessions: cfg.hw_accel_max_sessions,
                hw_prefer: cfg.hw_accel_prefer.clone(),
                ..moss_vodengine::TranscodeOptions::default()
            },
            authorizer: None,
            probe_store: Some(locator.clone()),
        })
    };
    match open(&cfg.ffmpeg_path) {
        Ok(engine) => Ok((Arc::new(engine), None)),
        Err(first) if !cfg.ffmpeg_path.is_empty() && !cfg.ffmpeg_explicit => {
            // Retry with transcoding off. If that fails too the ffmpeg was not
            // the problem, and the second error is the one worth reporting.
            let engine = open("").map_err(|e| format!("app: video engine: {}", e.message()))?;
            Ok((Arc::new(engine), Some(first.message().to_string())))
        }
        Err(e) => Err(format!("app: video engine: {}", e.message()).into()),
    }
}

/// The one cleanup path for a failure after the engine exists.
async fn fail_engine(
    message: String,
    engine: &Arc<dyn moss_vodengine::Engine>,
    owns_engine: bool,
    recorder: &Arc<activity::Recorder>,
    database: &Db,
    background: &Background,
) -> Error {
    background.close(SHUTDOWN_GRACE).await;
    if owns_engine {
        let _ = engine.close().await;
    }
    let _ = recorder.close().await;
    database.close().await;
    message.into()
}

/// Clears the debug window's setting once it has passed, once per window: a
/// value from the environment cannot be cleared and stays.
async fn clear_debug_window(
    handle: Arc<dyn logging::Handle>,
    settings: Arc<Settings>,
    changed: Arc<tokio::sync::Notify>,
    token: CancellationToken,
) {
    let mut cleared: Option<Timestamp> = None;
    loop {
        let until = handle.debug_until().filter(|until| cleared != Some(*until));
        let Some(until) = until else {
            tokio::select! {
                _ = token.cancelled() => return,
                _ = changed.notified() => continue,
            }
        };
        let wait = Duration((until.0 - Timestamp::now().0).max(0) * 1_000_000);
        tokio::select! {
            _ = token.cancelled() => return,
            _ = changed.notified() => continue,
            _ = tokio::time::sleep(wait.std()) => {}
        }
        if handle.debug_until() != Some(until) {
            continue;
        }
        cleared = Some(until);
        let patch = std::collections::BTreeMap::from([(
            config::LOGS_DEBUG_UNTIL.to_string(),
            serde_json::value::RawValue::from_string("null".to_string()).expect("null is JSON"),
        )]);
        if let Err(e) = settings.patch(settings::service::SERVER, patch).await {
            tracing::warn!(error = ?e, "logs: cannot clear the debug window");
        }
    }
}

/// Whether the database is a SQLite file, the only kind the snapshots cover.
fn snapshots_apply(cfg: &Config) -> bool {
    cfg.db_driver == "sqlite" && !db::is_memory_dsn(&cfg.db_dsn)
}

/// Applies the pending migrations. On a SQLite file that already has applied
/// migrations, it first writes a snapshot, so a failed or wrong migration can
/// be undone by restoring that file. When the snapshot fails, no migration
/// runs and the server does not start. `migrations` is [`db::MIGRATIONS`]
/// outside tests.
async fn migrate_with_snapshot(
    cfg: &Config,
    database: &Db,
    migrations: &[(&'static str, &'static str)],
) -> std::result::Result<(), String> {
    let plan = db::plan_with(database, migrations)
        .await
        .map_err(|e| e.to_string())?;
    if snapshots_apply(cfg) && plan.applied > 0 && !plan.pending.is_empty() {
        let dir = db::backup::dir(&cfg.data_dir);
        let path = db::backup::snapshot(
            database,
            &dir,
            db::backup::LABEL_PRE_MIGRATE,
            Timestamp::now(),
        )
        .await
        .map_err(|e| format!("app: snapshot before migrations (no migration ran): {e}"))?;
        tracing::info!(
            path = %path.display(),
            pending = plan.pending.len(),
            "db: wrote a snapshot before migrations"
        );
        if let Err(e) = db::backup::prune(&dir, db::backup::KEEP) {
            tracing::warn!(error = %e, "db: cannot prune old snapshots");
        }
    }
    db::migrate_with(database, migrations)
        .await
        .map_err(|e| e.to_string())
}

/// A signing key for this run: 32 random bytes in hex. It is kept nowhere, so
/// links issued before a restart stop verifying.
fn generate_signing_key() -> Secret {
    Secret::new(moss_platform::random::hex(32))
}

/// The credits model of `KOWNIP_SEGMENTS_CREDITS_MODEL` (kownip/moss#8):
/// `None` when the setting is empty or the model cannot be opened (logged;
/// detection runs without it).
fn credits_model(
    path: &str,
) -> Option<Arc<dyn moss_metadata::segments::detect::score::FrameScorer>> {
    if path.is_empty() {
        return None;
    }
    match moss_metadata::segments::detect::score::load(std::path::Path::new(path)) {
        Ok(model) => Some(model),
        Err(error) => {
            tracing::warn!(%error, "segments: running without a credits model");
            None
        }
    }
}

/// Readies the built-in Usenet downloaders at start: seals each Usenet client's
/// account passwords the way the clients keep them now, moves the jobs kept per
/// provider account to their downloader, then starts a
/// downloader per enabled Usenet client. Each step does nothing when it already
/// ran; a failure is logged and the server starts.
async fn start_downloaders(
    database: &moss_platform::db::Db,
    usenet: &moss_download::engine_usenet::UsenetRuntimes,
) {
    let clients = moss_acquisition::clients::store::Store::new(database.clone());
    match clients.reseal_account_passwords().await {
        Ok(0) => {}
        Ok(n) => tracing::info!(clients = n, "usenet: account passwords sealed per account"),
        Err(error) => tracing::warn!(%error, "usenet: cannot seal the account passwords"),
    }
    if let Err(error) = moss_acquisition::downloaders::move_legacy_files(database, usenet).await {
        tracing::warn!(%error, "usenet: cannot move the files kept per provider account");
    }
    if let Err(error) = moss_acquisition::downloaders::sync(database, usenet).await {
        tracing::warn!(%error, "usenet: the downloaders did not all start");
    }
}
