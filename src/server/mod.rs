//! The HTTP surface of moss. It mounts every feature's routes in one place so
//! the full route list can be pinned by a test. Port of `internal/server`.
//!
//! Reserved prefixes: `/api/` answers JSON only, `/video/` is vod's media
//! handler, `/images/` serves artwork, `/healthz` is the health check,
//! `/metrics` is the Prometheus scrape endpoint, `/sabnzbd/api` is the SABnzbd
//! API, `/oidc/` is the OpenID Connect browser endpoints. Anything else is left
//! for the web UI.

mod device_signin;
pub mod events;
mod external;
mod https_redirect;
pub mod listener;
mod login_codes;
mod oidc;
mod oidc_flow;
mod oidc_logout;
mod oidc_token;
pub mod openapi;
mod passkeys;
pub mod playback;
pub mod video;
mod ways;
pub mod webapp;

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use http::{header, HeaderValue, StatusCode};
use serde::{Deserialize, Serialize};

use moss_accounts::{auth, preferences, users};
use moss_platform::api::requestid::RequestId;
use moss_platform::api::{self, Failure, Level};
use moss_platform::db::Db;
use moss_platform::http::client_addr::{self, TrustedProxies};
use moss_platform::http::origin;
use moss_platform::identity::{self, CurrentUser};
use moss_platform::metrics::scrape::ScrapeAccess;
use moss_platform::metrics::Registry;
use moss_platform::timestamp::Timestamp;

/// `info.version` of `api/openapi.yaml`, the contract this binary serves. The
/// spec test fails when the two drift apart.
pub const SPEC_VERSION: &str = "0.46.0";

/// The metadata sources, read on every dashboard request.
pub type MetadataProvidersFn =
    Arc<dyn Fn() -> Vec<moss_admin::dashboard::MetadataProvider> + Send + Sync>;

/// What a server needs from the rest of the program.
#[derive(Clone)]
pub struct Deps {
    /// The database the health check pings.
    pub db: Db,
    /// The users service.
    pub users: Arc<users::Service>,
    /// The sign-in service.
    pub auth: Arc<auth::Service>,
    /// Passkey ceremonies and storage.
    pub passkeys: Arc<moss_accounts::passkeys::Service>,
    /// The one-time login codes service.
    pub login_codes: Arc<moss_accounts::logincodes::Service>,
    /// Device sign-in.
    pub device_signin: Arc<moss_accounts::devicesignin::Service>,
    /// The live sign-in settings: the public URL, passkeys and the OpenID
    /// Connect provider. Read per request, so a settings change shows at once.
    pub signin: Arc<moss_accounts::signin::SignIn>,
    /// The OpenID Connect clients; always available.
    pub oidc_clients: Arc<moss_accounts::oidc::clients::Clients>,
    /// Signing in with outside OpenID Connect providers.
    pub external: Arc<moss_accounts::external::Service>,
    /// The preferences handler.
    pub preferences: Arc<preferences::Handler>,
    /// The catalog store.
    pub catalog: Option<Arc<moss_catalog::Store>>,
    /// Background downloads for missing stills.
    pub still_fetcher: Option<Arc<dyn moss_catalog::StillFetcher>>,
    /// The task scheduler; when set, the job, task and queue routes are served.
    pub scheduler: Option<Arc<moss_jobs::tasks::Scheduler>>,
    /// The metadata tasks; when set, the metadata refresh routes are served.
    pub metadata: Option<Arc<moss_metadata::Tasks>>,
    /// The search handler; when set, the search routes are served.
    pub search: Option<Arc<moss_search::Handler>>,
    /// The admin search handler; when set, `GET /api/v1/admin/search` is served.
    pub admin_search: Option<Arc<moss_admin::adminsearch::Handler>>,
    /// The index rebuild starter; when set, the reindex route is served.
    pub reindex: Option<Arc<dyn moss_admin::jobsapi::ReindexStarter>>,
    /// The `.strm` export; when set, its rebuild route is served.
    pub strm: Option<Arc<dyn moss_admin::jobsapi::StrmStarter>>,
    /// The playback start handler; when set, `POST /api/v1/items/{id}/playback`
    /// is served.
    pub playback: Option<Arc<moss_playback::start::Handler>>,
    /// The playback session handler; when set, a player can stop its session
    /// and report how it went.
    pub playback_sessions: Option<Arc<moss_playback::session_http::Handler>>,
    /// The watch-progress handler; when set, the progress and
    /// continue-watching routes are served.
    pub progress: Option<Arc<moss_playback::progress::http::Handler>>,
    /// The playback activity recorder; when set, `GET /api/v1/activity` is
    /// served.
    pub activity: Option<Arc<moss_playback::activity::Recorder>>,
    /// The `/video/` mount; when set, vod serves signed media requests.
    pub video: Option<Arc<crate::server::video::VideoMount>>,
    /// The original-file downloads; when set, `POST /api/v1/files/{id}/download`
    /// is served (the link it issues is served by `video`).
    pub downloads: Option<Arc<moss_files::download::Downloads>>,
    /// The titles that people keep on a device; when set, the
    /// `/api/v1/saves` routes are served (the links are served by `video`).
    pub saves: Option<Arc<moss_files::saves::Saves>>,
    /// Other apps' access: when set, the `/x/` per-file URLs and the
    /// access-key admin routes are served.
    pub exports: Option<Arc<moss_files::Exports>>,
    /// The SABnzbd API over the built-in Usenet downloaders. `None` while
    /// acquisition is off.
    pub sabnzbd: Option<Arc<moss_usenet_api::sabnzbd::Sabnzbd>>,
    /// The access service, used to scope what a user may see.
    pub access: Option<Arc<moss_accounts::access::Service>>,
    /// `KOWNIP_SERVER_DATA_DIR`.
    pub data_dir: String,
    /// `KOWNIP_SERVER_WEB_DIR`; empty serves no web app.
    pub web_dir: String,
    /// `KOWNIP_SERVER_NAME`; empty for none. Read per request, so a settings
    /// change shows at once.
    pub server_name: Arc<dyn Fn() -> String + Send + Sync>,
    /// The id the server keeps for its whole life.
    pub server_id: String,
    /// The key with which it proves that it is this server.
    pub server_key: Option<Arc<moss_platform::server_key::ServerKey>>,
    /// Its addresses in the house, for people who are signed in.
    pub local_urls: Arc<dyn Fn() -> Vec<String> + Send + Sync>,
    /// The build version clients show.
    pub version: String,
    /// When the app was built; the dashboard reports uptime from it.
    pub started_at: Timestamp,
    /// The metadata sources this build registers and whether each is
    /// configured, for the dashboard.
    pub metadata_providers: MetadataProvidersFn,
    /// The metrics registry `/metrics` renders.
    pub metrics: Arc<Registry>,
    /// The live trusted proxy list the client address resolver reads.
    pub trusted_proxies: Arc<TrustedProxies>,
    /// HTTPS, for its status route.
    pub tls: Arc<crate::tls::Tls>,
    /// Who may read `/metrics`.
    pub scrape_access: Arc<ScrapeAccess>,
    /// The dashboard's process memory figures; `None` reports none.
    pub memory: Option<Arc<dyn moss_admin::dashboard::MemoryStats>>,
    /// The settings service; when set, `GET` and `PATCH
    /// /api/v1/admin/config` are served.
    pub settings: Option<Arc<moss_admin::settings::service::Service>>,
    /// Restarts the whole process; when set, `POST
    /// /api/v1/admin/server/restart` is served and the settings answer says
    /// `can_restart`.
    pub restart: Option<moss_admin::settings::http::Restart>,
    /// The metrics history; when set, `GET /api/v1/admin/metrics` is served.
    pub metrics_history: Option<Arc<moss_admin::metricshistory::Ring>>,
    /// Mounts the admin file browser at `GET /api/v1/admin/fs`.
    pub fs: bool,
    /// When set, the schedules and services routes are served.
    pub schedules: Option<ScheduleDeps>,
    /// The hardware section's source; when set, the hardware route is served.
    pub hardware_source: Option<Arc<dyn moss_admin::hardware::Source>>,
    /// The streams section's sessions; when set, the streams route is served
    /// and the dashboard's streams section is filled.
    pub streams_source: Option<Arc<dyn moss_admin::streams::Source>>,
    /// The streams section's saved positions.
    pub streams_positions: Option<Arc<dyn moss_admin::streams::Positions>>,
    /// The dashboard's recently watched section; `None` leaves it out.
    pub watching_source: Option<moss_admin::dashboard::http::WatchingSource>,
    /// The users with an open playback session; when set, the insights routes
    /// (`/api/v1/admin/insights/...`) are served.
    pub insights_live: Option<moss_admin::insights::LiveFn>,
    /// Mounts the user administration routes. It needs `access`.
    pub useradmin: bool,
    /// Watch Party, told when access or a library changes.
    pub watch_party: Option<moss_playback::watch_party::registry::Registry>,
    /// Mounts the library-grant administration routes.
    pub accessadmin: bool,
    /// The scan/metadata busy check a library delete goes through.
    pub libraries_busy: Option<Arc<dyn moss_catalog::libraries::Busy>>,
    /// Drops vod's cache for a deleted file.
    pub libraries_invalidator: Option<Arc<dyn moss_catalog::libraries::Invalidator>>,
    /// The scan interval a library created without one gets.
    pub library_scan_schedule: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    /// The stored log and the report; when set, the admin log and
    /// diagnostics routes are served.
    pub diagnostics: Option<Arc<moss_admin::diagnostics::Diagnostics>>,
    /// Issues users sent; when set, the issue routes are served.
    pub issues: Option<Arc<moss_admin::issues::Service>>,
    /// The admin segment routes (`/api/v1/admin/segments/...`).
    pub segments: Option<Arc<moss_metadata::segments::http::Handler>>,
    /// Data licence lines shown in `GET /api/v1/server` (the IntroDB ODbL
    /// line while that source is on).
    pub attributions: Vec<String>,
    /// Finding and downloading new media; `None` when it is off, and then none
    /// of its routes are served.
    pub acquisition: Option<AcquisitionDeps>,
    /// The app's tracked background work: a search a route starts (remove
    /// and blocklist) runs on it, so shutdown stops and waits for it.
    pub background: moss_platform::background::Background,
}

/// What the schedules and services routes read.
#[derive(Clone)]
pub struct ScheduleDeps {
    /// The server timers.
    pub registry: Arc<moss_jobs::schedules::Registry>,
    /// The libraries, for their scan schedules.
    pub libraries: Arc<dyn moss_scan::LibraryLister>,
    /// The state of the services that run all the time.
    pub services: Arc<moss_jobs::services::Services>,
}

/// The acquisition services the routes use.
#[derive(Clone, Default)]
pub struct AcquisitionDeps {
    /// Title requests (`/api/v1/requests`, `/api/v1/admin/requests/...`).
    pub requests: Option<Arc<moss_acquisition::requests::Requests>>,
    /// Wakes the download poller after a grab made through the routes.
    pub poll_waker: moss_acquisition::poll::PollWaker,
    /// The limits every release must pass (the app's, so a change of them or
    /// of the delay profile reaches the held releases at once).
    pub rules: moss_acquisition::live_rules::LiveRules,
    /// The Usenet health checks the check-now route runs (the app's, so a
    /// check by hand and the job share one set of claims and repairs).
    pub usenet_health: Option<Arc<moss_acquisition::usenet_health::UsenetHealth>>,
    /// The built-in Usenet downloaders, one per client (each with its own NNTP pool and jobs; the segment cache is shared).
    pub usenet_runtime: Option<Arc<moss_download::engine_usenet::UsenetRuntimes>>,
    /// Called after a download client is created or updated; the app makes
    /// the scanner forget remembered probe failures.
    pub download_clients_changed: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// The process log the request middleware writes through. Go logged both
/// through the app's `*slog.Logger`.
///
/// Every method gets the request's ids: the server-made id, and the client's
/// `X-Request-Id`, which is logged as `client_request_id` and nothing else.
pub trait RequestLog: Send + Sync {
    /// One `/api/` request, after the response.
    /// `code` is the error code the response sent, if any ([`failed`] says
    /// whether the request failed).
    fn api_request(
        &self,
        ids: &RequestId,
        method: &str,
        path: &str,
        status: u16,
        code: Option<api::ErrorCode>,
        duration_ms: i64,
    );
    /// A handler that panicked, answered with the JSON 500.
    fn handler_panic(&self, ids: &RequestId, method: &str, path: &str, panic: &str);
    /// The cause of an internal 500, which the response did not carry. Go's
    /// `api.WriteError` logged it through the app's logger.
    fn internal_error(&self, ids: &RequestId, method: &str, path: &str, cause: &str) {
        let _ = (ids, method, path, cause);
    }
    /// Whether [`RequestLog::api_request`] or [`RequestLog::internal_error`]
    /// would record anything. [`access_log`] builds its labels only when it
    /// would, so a filtered-out level costs the request nothing (profile P6).
    fn wants_api_log(&self) -> bool {
        true
    }
    /// Whether every request is logged. When not, only failed (4xx, 5xx)
    /// and slow requests are, so the `info` and `warn` levels keep the fast
    /// path for normal traffic.
    fn wants_every_request(&self) -> bool {
        true
    }
}

/// Whether an answer is a failed request. A 404 whose code is a normal answer
/// ([`api::ErrorCode::is_normal`]: a preference that was never set) is not.
fn failed(status: u16, code: Option<api::ErrorCode>) -> bool {
    status >= 400 && !code.is_some_and(api::ErrorCode::is_normal)
}

/// Writes the request log through `tracing`.
pub struct TracingRequestLog;

impl RequestLog for TracingRequestLog {
    fn api_request(
        &self,
        ids: &RequestId,
        method: &str,
        path: &str,
        status: u16,
        code: Option<api::ErrorCode>,
        duration_ms: i64,
    ) {
        // Failed and slow requests are warnings, so the `info` and `warn`
        // levels store them. A normal request is a debug line: at `info` the
        // log holds what happened, not every request. Every request line
        // keeps the normal priority.
        let warn = failed(status, code);
        let code = code.map(api::ErrorCode::as_str);
        if warn || duration_ms >= moss_platform::logs::SLOW_REQUEST_MS {
            tracing::warn!(
                request_id = %ids.id,
                client_request_id = ids.client.as_deref(),
                client_addr = ids.addr.map(tracing::field::display),
                method = %method,
                path = %path,
                status = status,
                code,
                duration_ms,
                priority = moss_platform::logs::priority::NORMAL,
                "api request"
            );
        } else {
            tracing::debug!(
                request_id = %ids.id,
                client_request_id = ids.client.as_deref(),
                client_addr = ids.addr.map(tracing::field::display),
                method = %method,
                path = %path,
                status = status,
                code,
                duration_ms,
                priority = moss_platform::logs::priority::NORMAL,
                "api request"
            );
        }
    }

    fn handler_panic(&self, ids: &RequestId, method: &str, path: &str, panic: &str) {
        tracing::error!(
            request_id = %ids.id,
            client_request_id = ids.client.as_deref(),
            client_addr = ids.addr.map(tracing::field::display),
            method = %method,
            path = %path,
            panic = %panic,
            "handler panic"
        );
    }

    fn internal_error(&self, ids: &RequestId, method: &str, path: &str, cause: &str) {
        tracing::error!(
            request_id = %ids.id,
            client_addr = ids.addr.map(tracing::field::display),
            method = %method,
            path = %path,
            error = %cause,
            "api: internal error"
        );
    }

    fn wants_api_log(&self) -> bool {
        // The target the events above record with.
        tracing::enabled!(target: "moss::server", tracing::Level::WARN)
            || tracing::enabled!(target: "moss::server", tracing::Level::ERROR)
    }

    fn wants_every_request(&self) -> bool {
        tracing::enabled!(target: "moss::server", tracing::Level::DEBUG)
    }
}

/// The HTTP server's route table and the pieces that run before it.
pub struct Server {
    mux: api::Mux,
    auth: Arc<auth::Service>,
    metrics: Arc<Registry>,
    trusted_proxies: Arc<TrustedProxies>,
    signin: Arc<moss_accounts::signin::SignIn>,
}

impl Server {
    /// Builds the full route table.
    pub fn new(deps: Deps) -> Server {
        let mut mux = api::Mux::new();
        let auth = Arc::clone(&deps.auth);

        // --- health, information and the contract ------------------------
        api::routes(&mut mux, deps.db.clone()).add("GET /healthz", Level::Public, health);
        let signin_art = deps
            .catalog
            .clone()
            .map(|store| Arc::new(moss_catalog::signin_art::SigninArt::new(store)));
        let info = ServerInfo {
            id: deps.server_id.clone(),
            name: Arc::clone(&deps.server_name),
            version: deps.version.clone(),
            signin: Arc::clone(&deps.signin),
            external: Arc::clone(&deps.external),
            art: signin_art.clone(),
            acquisition: deps.acquisition.is_some(),
            saves: deps.saves.clone(),
            attributions: deps.attributions.clone(),
        };
        api::routes(&mut mux, Arc::new(info)).add("GET /api/v1/server", Level::Public, server_info);
        ways::routes(&mut mux, &deps);
        if let (Some(art), Some(store)) = (signin_art, deps.catalog.clone()) {
            let posters = SigninPosters {
                art,
                browse: moss_catalog::browse::Handler::new(store, &deps.data_dir),
                signin: Arc::clone(&deps.signin),
            };
            api::routes(&mut mux, Arc::new(posters)).add(
                "GET /images/signin/{slot}",
                Level::Public,
                signin_poster,
            );
        }
        api::routes(&mut mux, ())
            .add("GET /openapi.yaml", Level::Admin, spec_yaml)
            .add("GET /openapi.json", Level::Admin, spec_json);
        let scrape = Scrape {
            registry: Arc::clone(&deps.metrics),
            access: Arc::clone(&deps.scrape_access),
        };
        api::routes(&mut mux, scrape).add("GET /metrics", Level::Public, metrics);

        // --- sign-in -----------------------------------------------------
        let accounts = Accounts {
            auth: Arc::clone(&deps.auth),
            signin: Arc::clone(&deps.signin),
            saves: deps.saves.clone(),
        };
        api::routes(&mut mux, accounts)
            .add("POST /api/v1/auth/login", Level::Public, login)
            .add("POST /api/v1/auth/logout", Level::Public, logout)
            .add("GET /api/v1/auth/me", Level::User, me)
            .add("POST /api/v1/auth/password", Level::User, password)
            .add("GET /api/v1/auth/setup", Level::Public, setup_state)
            .add("POST /api/v1/auth/setup", Level::Public, setup);
        passkeys::routes(&mut mux, &deps);
        login_codes::routes(&mut mux, &deps);
        device_signin::routes(&mut mux, &deps);
        oidc::routes(&mut mux, &deps);
        external::routes(&mut mux, &deps);

        // --- preferences -------------------------------------------------
        api::routes(&mut mux, Arc::clone(&deps.preferences))
            .add(
                "GET /api/v1/me/preferences/{key}",
                Level::User,
                preference_get,
            )
            .add(
                "PUT /api/v1/me/preferences/{key}",
                Level::User,
                preference_put,
            )
            .add(
                "DELETE /api/v1/me/preferences/{key}",
                Level::User,
                preference_delete,
            )
            .add("GET /api/v1/me/settings", Level::User, settings_list);

        // The catalog, browse, collections and libraries routes.
        if let Some(store) = deps.catalog.clone() {
            let access = deps.access.clone().map(|a| a as Arc<dyn identity::Access>);
            moss_catalog::routes_with(
                &mut mux,
                store,
                access,
                &deps.data_dir,
                moss_catalog::RouteOptions {
                    still_fetcher: deps.still_fetcher.clone(),
                    busy: deps.libraries_busy.clone(),
                    invalidator: deps.libraries_invalidator.clone(),
                    watch_party: deps.watch_party.clone().map(|watch_party| {
                        Arc::new(watch_party) as Arc<dyn moss_catalog::libraries::WatchPartyRooms>
                    }),
                    default_scan_schedule: deps.library_scan_schedule.clone(),
                },
            );
        }

        // The event stream: which rows changed, for every signed-in user.
        let access = deps.access.clone().map(|a| a as Arc<dyn identity::Access>);
        let rooms = deps
            .watch_party
            .clone()
            .map(|w| Arc::new(w) as Arc<dyn events::RoomLists>);
        events::Handler::new(
            deps.db.changes().clone(),
            Arc::clone(&deps.users),
            access,
            rooms,
        )
        .routes(&mut mux);

        // The Watch Party routes.
        if let (Some(watch_party), Some(store), Some(access)) = (
            deps.watch_party.clone(),
            deps.catalog.clone(),
            deps.access.clone(),
        ) {
            Arc::new(moss_playback::watch_party::http::Handler::new(
                watch_party,
                store,
                Arc::clone(&deps.users),
                access,
            ))
            .routes(&mut mux);
        }

        // The job, task and queue routes (admin only), with the scan and
        // metadata collaborators when they are available.
        let mut jobs = None;
        if let Some(scheduler) = deps.scheduler.clone() {
            use moss_admin::jobsapi::collaborators;
            let mut handler = moss_admin::jobsapi::Handler::new(scheduler.clone());
            if let Some(store) = deps.catalog.clone() {
                handler = handler
                    .with_scans(Arc::new(moss_scan::Starter::new(
                        scheduler.clone(),
                        store.clone(),
                    )))
                    .with_titles(store.clone())
                    .with_libraries(store.clone())
                    .with_probes(Arc::new(collaborators::ScanProbes::new(
                        scheduler.store().clone(),
                    )))
                    .with_results(Arc::new(collaborators::Results::new(
                        scheduler.store().clone(),
                    )))
                    .with_subjects(Arc::new(moss_admin::jobsapi::CatalogSubjects::new(
                        store.db().clone(),
                    )));
            }
            if let Some(metadata) = deps.metadata.clone() {
                handler = handler.with_metadata(metadata);
            }
            if let Some(reindex) = deps.reindex.clone() {
                handler = handler.with_reindex(reindex);
            }
            if let Some(strm) = deps.strm.clone() {
                handler = handler.with_strm(strm);
            }
            // Jobs that acquisition left behind show again when it is on.
            if deps.acquisition.is_none() {
                handler = handler.without_kinds(&crate::app::acquisition::JOB_KINDS);
            }
            let handler = Arc::new(handler);
            Arc::clone(&handler).register(&mut mux);
            jobs = Some(handler);
        }

        // The search routes and the admin site's search box.
        if let Some(search) = deps.search.clone() {
            search.routes(&mut mux);
        }
        if let Some(admin_search) = deps.admin_search.clone() {
            admin_search.routes(&mut mux);
        }

        // The playback, progress and activity routes.
        if let Some(playback) = deps.playback.clone() {
            playback.routes(&mut mux);
        }
        if let Some(sessions) = deps.playback_sessions.clone() {
            sessions.routes(&mut mux);
        }
        if let Some(progress) = deps.progress.clone() {
            progress.routes(&mut mux);
        }
        if let Some(activity) = deps.activity.clone() {
            activity.routes(&mut mux);
        }

        // --- the admin portal -------------------------------------------
        moss_admin::images::routes(
            &mut mux,
            Arc::new(moss_catalog::Store::new(deps.db.clone())),
        );
        if let Some(settings) = deps.settings.clone() {
            let mut handler = moss_admin::settings::http::Handler::new(settings)
                .with_proxies(Arc::clone(&deps.trusted_proxies))
                .with_automatic(
                    "KOWNIP_TRANSCODE_MAX_CONVERSIONS",
                    moss_playback::admission::automatic(moss_platform::machine::Machine::here()),
                );
            if let Some(restart) = deps.restart.clone() {
                handler = handler.with_restart(restart);
            }
            handler.routes(&mut mux);
        }
        if let Some(history) = deps.metrics_history.clone() {
            moss_admin::metricshistory::http::Handler::new(history).routes(&mut mux);
        }
        if deps.fs {
            moss_catalog::fs::http::Handler::new().routes(&mut mux);
        }
        let mut quality = moss_admin::quality::Handler::new(moss_acquisition::quality::Store::new(
            deps.db.clone(),
        ));
        let mut titles = moss_admin::titles::Handler::new(moss_admin::titles::store::Store::new(
            deps.db.clone(),
        ))
        .with_invalidator(deps.libraries_invalidator.clone())
        .with_busy(deps.libraries_busy.clone())
        // The `title-move` job kind is registered in `app` (step 20).
        .with_moves(deps.scheduler.clone());
        if let Some(metadata) = deps.metadata.clone() {
            titles = titles.with_regroup(metadata);
        }
        if let Some(catalog) = deps.catalog.clone() {
            titles = titles.with_catalog(catalog);
        }
        if let Some(acquisition) = &deps.acquisition {
            titles = acquisition_routes(&mut mux, &deps, acquisition, titles);
        } else {
            quality = quality.library_only();
            titles = titles.library_only();
        }
        quality.routes(&mut mux);
        titles.routes(&mut mux);
        if let Some(catalog) = deps.catalog.clone() {
            moss_admin::naming::Handler::new(
                moss_acquisition::naming::Store::new(deps.db.clone()),
                moss_acquisition::quality::Store::new(deps.db.clone()),
                catalog,
            )
            .with_busy(deps.libraries_busy.clone())
            .with_invalidator(deps.libraries_invalidator.clone())
            .routes(&mut mux);
        }
        if let Some(schedules) = deps.schedules.clone() {
            moss_admin::schedules::Handler::new(schedules.registry, schedules.libraries)
                .routes(&mut mux);
            moss_admin::services::Handler::new(schedules.services).routes(&mut mux);
        }
        api::routes(&mut mux, Arc::clone(&deps.tls)).add(
            "GET /api/v1/admin/server/tls",
            Level::Admin,
            tls_status,
        );
        if let Some(source) = deps.hardware_source.clone() {
            moss_admin::hardware::Handler::new(source).routes(&mut mux);
        }
        if let Some(source) = deps.streams_source.clone() {
            moss_admin::streams::Handler::new(source)
                .with_positions(deps.streams_positions.clone())
                .routes(&mut mux);
        }
        if deps.useradmin {
            if let Some(access) = deps.access.clone() {
                moss_admin::useradmin::Handler::new(Arc::clone(&deps.users), access)
                    .with_watch_party(deps.watch_party.clone())
                    .with_permissions(moss_accounts::permissions::Store::new(deps.db.clone()))
                    .with_history(moss_playback::history::Store::new(deps.db.clone()))
                    .with_preferences(moss_accounts::preferences::Store::new(
                        deps.db.clone(),
                        None,
                    ))
                    .routes(&mut mux);
            }
        }
        if deps.accessadmin {
            if let Some(access) = deps.access.clone() {
                moss_admin::accessadmin::Handler::new(access)
                    .with_watch_party(deps.watch_party.clone())
                    .routes(&mut mux);
            }
        }
        moss_admin::dashboard::Handler::new(dashboard_sources(&deps, jobs.as_ref()))
            .routes(&mut mux);
        if let Some(live) = deps.insights_live.clone() {
            moss_admin::insights::Handler::new(deps.db.clone(), live).routes(&mut mux);
        }
        if let Some(diagnostics) = deps.diagnostics.clone() {
            moss_admin::diagnostics::http::Handler::new(diagnostics).routes(&mut mux);
        }
        if let Some(issues) = deps.issues.clone() {
            moss_admin::issues::http::Handler::new(issues).routes(&mut mux);
        }
        #[cfg(feature = "bug-reports")]
        moss_admin::bug_reports::http::Handler::new(&deps.data_dir).routes(&mut mux);
        if let Some(segments) = deps.segments.clone() {
            segments.routes(&mut mux);
        }

        // vod serves paths without a prefix. Every /video/ request must carry a
        // valid signed token as its first segment; the mount checks it and
        // strips it. vod's own authorizer stays allow-all: the signed link is
        // its authority.
        if let Some(video) = deps.video.clone() {
            video.routes(&mut mux);
        }
        if let Some(downloads) = deps.downloads.clone() {
            downloads.routes(&mut mux);
        }
        if let Some(saves) = deps.saves.clone() {
            saves.routes(&mut mux);
        }
        // /x/ carries its own credential (an access key and a per-file mac),
        // like /video/, so it sits outside the session gate.
        if let Some(exports) = deps.exports.clone() {
            exports.routes(&mut mux);
        }
        // So is the SABnzbd API: its credential is an access key.
        if let Some(sabnzbd) = deps.sabnzbd.clone() {
            sabnzbd.routes(&mut mux);
        }

        // The built web app at /app/, with the redirects into it. Nothing is
        // registered without KOWNIP_SERVER_WEB_DIR.
        webapp::mount(&mut mux, &deps.web_dir);

        // Anything else under /api/ is a JSON 404, never an HTML page. The
        // mux answers a wrong method under /api/ the same way.
        api::routes(&mut mux, ()).add(api::mux::API_PREFIX, Level::Public, || async {
            Failure::Api(api::no_endpoint())
        });

        Server {
            mux,
            auth,
            metrics: deps.metrics,
            trusted_proxies: deps.trusted_proxies,
            signin: deps.signin,
        }
    }

    /// Every registered route pattern, sorted, as Go's `Server.Routes` returns
    /// them.
    pub fn routes(&self) -> Vec<String> {
        self.mux.routes()
    }

    /// Every registered pattern with its access level, sorted. See
    /// [`api::Mux::routes_with_levels`].
    #[cfg(test)]
    pub(crate) fn routes_with_levels(&self) -> Vec<(String, &'static str)> {
        self.mux.routes_with_levels()
    }

    /// The axum router to serve.
    pub fn into_router(self) -> axum::routing::Router {
        self.into_router_with(Arc::new(TracingRequestLog))
    }

    /// [`into_router`](Self::into_router) with a request log the caller reads.
    pub fn into_router_with(self, log: Arc<dyn RequestLog>) -> axum::routing::Router {
        let state = AuthState {
            auth: Arc::clone(&self.auth),
        };
        let pages = SameOrigin {
            auth: Arc::clone(&self.auth),
            signin: Arc::clone(&self.signin),
        };
        // `.layer` wraps inside-out, so the last one is outermost. The client
        // address is outermost, so every layer and handler can read it. The
        // request id is next, so the metrics, the recoverer, the access log
        // and the gate all run inside it and see the id. Then Go's order:
        // metrics, so a panic answered with a 500 is counted; the recoverer;
        // the access log; the gate. The page check runs before the session
        // is looked up: a refused request costs no database read.
        self.mux
            .router()
            .layer(axum::middleware::from_fn_with_state(state, authenticate))
            .layer(axum::middleware::from_fn_with_state(pages, same_origin))
            .layer(axum::middleware::from_fn_with_state(
                Arc::clone(&log),
                access_log,
            ))
            .layer(axum::middleware::from_fn_with_state(
                Arc::clone(&log),
                recoverer,
            ))
            .layer(axum::middleware::from_fn_with_state(
                Arc::clone(&self.metrics),
                moss_platform::metrics::http::track,
            ))
            .layer(axum::middleware::from_fn(browser_headers))
            .layer(axum::middleware::from_fn(api::requestid::assign))
            .layer(axum::middleware::from_fn_with_state(
                self.trusted_proxies,
                client_addr::assign,
            ))
    }
}

/// The mounts whose answers go out as their handler made them: vod's bytes
/// and headers are compared with fixed files, and the players and WebDAV
/// clients that read the other two are not browsers showing pages.
const BYTE_MOUNTS: &[&str] = &["/video/", "/x/", "/dav/"];

/// Adds the headers that tell a browser how far to trust an answer, to
/// every answer outside [`BYTE_MOUNTS`] that does not set them itself:
///
/// - `X-Content-Type-Options: nosniff`: the declared type is the type, so an
///   image or a subtitle file from a library is never run as a page or a
///   script.
/// - `X-Frame-Options: SAMEORIGIN` and `Content-Security-Policy:
///   frame-ancestors 'self'`: only kownip's own pages may show kownip in a
///   frame. A page on a sibling host (same home domain, so the session
///   cookie is sent) could otherwise lay the admin pages under its own
///   buttons. An answer with its own policy keeps it.
/// - `Referrer-Policy: same-origin`: a link out of kownip does not tell the
///   other site where it came from.
async fn browser_headers(request: Request, next: Next) -> Response {
    let exact = BYTE_MOUNTS
        .iter()
        .any(|mount| request.uri().path().starts_with(mount));
    let mut response = next.run(request).await;
    if exact {
        return response;
    }
    let headers = response.headers_mut();
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "SAMEORIGIN"),
        (header::REFERRER_POLICY, "same-origin"),
        (header::CONTENT_SECURITY_POLICY, "frame-ancestors 'self'"),
    ] {
        if !headers.contains_key(&name) {
            headers.insert(name, HeaderValue::from_static(value));
        }
    }
    response
}

/// Turns a handler panic into a JSON 500 and a log entry instead of a dropped
/// connection. Port of Go's `recoverer`.
async fn recoverer(
    State(log): State<Arc<dyn RequestLog>>,
    request: Request,
    next: Next,
) -> Response {
    use futures_util::FutureExt as _;
    let method = request.method().as_str().to_string();
    let path = request.uri().path().to_string();
    let result = std::panic::AssertUnwindSafe(next.run(request))
        .catch_unwind()
        .await;
    match result {
        Ok(response) => response,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".to_string());
            log.handler_panic(&current_ids(), &method, &path, &message);
            api::write_error(api::error(api::codes::INTERNAL, "internal error").into())
        }
    }
}

/// Logs API requests only. Media requests are left alone: there are many per
/// playback, and vod's hooks are the place to observe them. Port of Go's
/// `accessLog`.
async fn access_log(
    State(log): State<Arc<dyn RequestLog>>,
    request: Request,
    next: Next,
) -> Response {
    if !request.uri().path().starts_with("/api/") {
        return next.run(request).await;
    }
    // A filtered-out level costs nothing: no labels are built and no event is
    // written (profile P6). An unfiltered level builds them once, as before.
    if !log.wants_api_log() {
        return next.run(request).await;
    }
    let every = log.wants_every_request();
    // Cheap clones (the URI shares its bytes); text is made only for a line
    // that is written.
    let method = request.method().clone();
    let uri = request.uri().clone();
    let started = std::time::Instant::now();
    let response = next.run(request).await;
    let duration_ms = started.elapsed().as_millis() as i64;
    let status = response.status().as_u16();
    let cause = response
        .extensions()
        .get::<api::InternalCause>()
        .map(|cause| cause.to_string());
    let code = response.extensions().get::<api::ErrorCode>().copied();
    let quiet = cause.is_none()
        && !failed(status, code)
        && duration_ms < moss_platform::logs::SLOW_REQUEST_MS;
    if quiet && !every {
        return response;
    }
    let ids = current_ids();
    if let Some(cause) = cause {
        log.internal_error(&ids, method.as_str(), uri.path(), &cause);
    }
    log.api_request(&ids, method.as_str(), uri.path(), status, code, duration_ms);
    response
}

/// The ids of the request this task serves. Empty outside the request id
/// middleware.
fn current_ids() -> RequestId {
    api::requestid::current().unwrap_or_default()
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("routes", &self.routes().len())
            .finish()
    }
}

/// Registers the acquisition routes and gives the title routes their searches,
/// health checks and grab events.
fn acquisition_routes(
    mux: &mut api::Mux,
    deps: &Deps,
    acquisition: &AcquisitionDeps,
    mut titles: moss_admin::titles::Handler,
) -> moss_admin::titles::Handler {
    let search = || {
        let search = moss_acquisition::titles::TitleSearch::from_db(
            deps.db.clone(),
            acquisition.poll_waker.clone(),
        )
        .with_rules(acquisition.rules.clone());
        Arc::new(match acquisition.usenet_runtime.clone() {
            Some(usenet) => search.with_usenet(usenet),
            None => search,
        })
    };
    if let Some(usenet) = acquisition.usenet_runtime.clone() {
        titles = titles.with_usenet(usenet);
    }
    let events = |requests: &Arc<moss_acquisition::requests::Requests>| {
        moss_acquisition::redownload::events(
            Arc::clone(requests),
            search(),
            deps.background.clone(),
        )
    };

    let mut admin = moss_admin::acquisition::Handler::new(
        moss_acquisition::clients::store::Store::new(deps.db.clone()),
        moss_acquisition::quality::Store::new(deps.db.clone()),
        acquisition.poll_waker.clone(),
    )
    .with_rules(acquisition.rules.clone());
    if let Some(usenet) = acquisition.usenet_runtime.clone() {
        admin = admin.with_usenet(usenet);
    }
    if let Some(scheduler) = deps.scheduler.clone() {
        admin = admin.with_scheduler(scheduler);
    }
    if let Some(changed) = acquisition.download_clients_changed.clone() {
        admin = admin.with_clients_changed(changed);
    }
    if let Some(requests) = &acquisition.requests {
        admin =
            admin
                .with_events(events(requests))
                .with_holds(moss_acquisition::holds::Holds::new(
                    search(),
                    Arc::clone(requests),
                ));
        titles = titles.with_events(events(requests));
        let mut handler = moss_acquisition::http::Handler::new(Arc::clone(requests))
            .with_permissions(moss_accounts::permissions::Store::new(deps.db.clone()))
            .with_access(deps.access.clone().map(|a| a as Arc<dyn identity::Access>));
        if let Some(store) = deps.catalog.clone() {
            handler = handler.with_images(Arc::new(moss_catalog::browse::Handler::new(
                store,
                &deps.data_dir,
            )));
        }
        handler.routes(mux);
    }
    admin.routes(mux);
    if let Some(health) = acquisition.usenet_health.clone() {
        titles = titles.with_health(health);
    }
    // The `title-search` job kind is registered with acquisition in `app`; the
    // routes only start jobs of it.
    titles.with_search(
        search(),
        deps.scheduler
            .clone()
            .map(moss_acquisition::titles::Starter::new),
    )
}

/// Builds the whole server from a running [`crate::app::App`]: Go's
/// `internal/server.New(a)`.
pub async fn from_app(app: &Arc<crate::app::App>) -> Server {
    use moss_admin::adminsearch;
    use moss_platform::registry;
    use moss_playback::progress as playback_progress;
    use moss_playback::start;

    let access: Arc<dyn identity::Access> = Arc::clone(&app.access) as Arc<dyn identity::Access>;

    // The user settings registry as search entries.
    let user_settings: Vec<registry::Entry> = moss_accounts::preferences::REGISTRY
        .iter()
        .map(|s| registry::Entry {
            kind: "setting".to_string(),
            name: s.name.to_string(),
            label: s.label.to_string(),
            description: s.description.to_string(),
            page: s.page.to_string(),
        })
        .collect();

    // The server settings registry as search entries: the admin search and an
    // administrator's app search use it. With acquisition off, the settings that
    // only it uses are not found.
    let admin_settings: Vec<registry::Entry> = moss_config::settings()
        .into_iter()
        .filter(|s| {
            app.acquisition.is_some() || !crate::app::acquisition::is_only_setting(&s.key, &s.page)
        })
        .map(|s| registry::Entry {
            kind: "setting".to_string(),
            name: s.name,
            label: s.label,
            description: s.description,
            page: s.page,
        })
        .collect();
    let mut search = moss_search::Handler::new(Arc::clone(&app.search))
        .with_access(Some(Arc::clone(&access)))
        .with_titles(Arc::clone(&app.store) as Arc<dyn moss_search::Titles>)
        .with_discover(Arc::clone(&app.discover))
        .with_settings(user_settings)
        .with_admin_settings(admin_settings.clone());
    // A title that no library holds is found only where it can be requested.
    if app.acquisition.is_some() {
        search = search.with_online(Arc::clone(&app.online));
    } else {
        search = search.with_held_titles_only();
    }
    let search = Arc::new(search);
    {
        let search = Arc::clone(&search);
        moss_search::discover::timer().spawn(app.background(), None, move |_| {
            let search = Arc::clone(&search);
            async move { search.make_old_pages().await }
        });
    }

    // The admin search: the settings and pages registries, files, accounts
    // and jobs.
    let admin_search = {
        let store = Arc::clone(&app.store);
        let users = Arc::clone(&app.users);
        let name_store = Arc::clone(&app.store);
        Arc::new(adminsearch::Handler::new(adminsearch::Sources {
            settings: admin_settings,
            pages: adminsearch::pages(),
            files: Some(Arc::new(move |q: &str, limit: i64| {
                let store = Arc::clone(&store);
                let q = q.to_string();
                Box::pin(async move {
                    let matches = store
                        .search_files(&q, limit)
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(matches
                        .into_iter()
                        .map(|m| adminsearch::File {
                            id: m.id,
                            library_id: m.library_id,
                            library_name: m.library_name,
                            path: m.rel_path,
                            owner_kind: m.owner_kind,
                            owner_id: m.owner_id,
                            removed: m.removed,
                        })
                        .collect())
                })
                    as adminsearch::BoxFuture<
                        '_,
                        std::result::Result<Vec<adminsearch::File>, String>,
                    >
            })),
            users: Some(Arc::new(move || {
                let users = Arc::clone(&users);
                Box::pin(async move {
                    let list = users.list().await.map_err(|e| e.to_string())?;
                    Ok(list
                        .into_iter()
                        .map(|u| adminsearch::User {
                            id: u.id,
                            username: u.username,
                            display_name: u.display_name,
                            is_admin: u.is_admin,
                            disabled: u.disabled,
                        })
                        .collect())
                })
                    as adminsearch::BoxFuture<
                        'static,
                        std::result::Result<Vec<adminsearch::User>, String>,
                    >
            })),
            jobs: None,
            library_name: Some(Arc::new(move |id: &str| {
                let store = Arc::clone(&name_store);
                let id = id.to_string();
                Box::pin(async move {
                    store
                        .get_library(&id)
                        .await
                        .map(|library| library.name)
                        .unwrap_or_default()
                }) as adminsearch::BoxFuture<'_, String>
            })),
        }))
    };

    // The playback start, with every collaborator the app holds.
    let playback = Arc::new(
        crate::server::playback::start_service(app.start_parts())
            .with_room_passes(Arc::clone(&app.watch_party) as Arc<dyn start::RoomPasses>),
    );
    let playback_sessions = Arc::new(
        moss_playback::session_http::Handler::new(
            Arc::clone(&app.sessions),
            moss_playback::history::Store::new(app.db.clone()),
            moss_playback::history::reports::Store::new(app.db.clone()),
        )
        .with_on_stop(
            Arc::new(crate::server::playback::PlaybackStop::new(Arc::clone(
                &app.engine,
            )))
            .hook(),
        ),
    );

    let progress = Arc::new(
        playback_progress::http::Handler::new(
            Arc::clone(&app.progress),
            Arc::new(playback_progress::items::CatalogItems::new(Arc::clone(
                &app.store,
            ))),
        )
        .with_access(
            Arc::clone(&access),
            Arc::clone(&app.store) as Arc<dyn playback_progress::http::OwnerLibraries>,
        )
        .with_thresholds(Some(Arc::clone(&app.thresholds))),
    );

    let downloads = Arc::new(
        moss_files::download::Downloads::new(Arc::clone(&app.store), Arc::clone(&app.signer), {
            let app = Arc::clone(app);
            Arc::new(move || app.playback_link_ttl())
        })
        .with_access(Arc::clone(&access))
        .with_opener(Arc::clone(&app.opener))
        .with_turns(Arc::clone(&app.save_turns)),
    );
    let saves = Arc::new(moss_files::saves::Saves::new(
        Arc::clone(&app.store),
        Arc::clone(&access),
        Arc::clone(&playback),
        Arc::clone(&app.save_signer),
        Arc::clone(&app.save_switches),
        Arc::clone(&app.save_turns),
    ));
    let video = Arc::new(
        video::VideoMount::new(
            Arc::clone(&app.signer),
            Arc::clone(&app.engine),
            Arc::clone(&app.media_bytes),
            Some(Arc::clone(&app.sessions)),
        )
        .with_downloads(Arc::clone(&downloads))
        .with_saves(video::SaveLinks {
            saves: Arc::clone(&saves),
            db: app.db.clone(),
            opener: Arc::clone(&app.opener),
        })
        .with_gate(Arc::new(video::Gate::new(
            Arc::clone(&app.users),
            Arc::clone(&app.store),
            Arc::clone(&access),
        ))),
    );
    let exports = Arc::new(
        moss_files::Exports::new(Arc::clone(&app.store), Arc::clone(&app.media_bytes))
            .with_access(Arc::clone(&access))
            .with_opener(Arc::clone(&app.opener))
            .with_webdav(Arc::clone(&app.webdav))
            .with_roots(usenet_roots(app)),
    );
    let sabnzbd = app.acquisition.as_ref().map(|on| {
        Arc::new(moss_usenet_api::sabnzbd::Sabnzbd::new(
            Arc::clone(&app.sabnzbd),
            moss_files::keys::Keys::new(app.db.clone()),
            Arc::clone(&on.usenet_jobs),
        ))
    });

    // The streams section: the session registry and the saved positions.
    let names = {
        let users = Arc::clone(&app.users);
        Arc::new(move |id: String| {
            let users = Arc::clone(&users);
            Box::pin(async move {
                match users.by_id(&id).await {
                    Ok(user) => Some(user.display_name),
                    Err(_) => None,
                }
            }) as moss_admin::streams::BoxFuture<'static, Option<String>>
        }) as crate::server::playback::NameLookup
    };
    let streams_source: Arc<dyn moss_admin::streams::Source> = Arc::new(
        crate::server::playback::SessionViews::new(Arc::clone(&app.sessions), names),
    );

    let passkeys_service = Arc::new(moss_accounts::passkeys::Service::new(
        app.db.clone(),
        Arc::clone(&app.users),
        Arc::clone(&app.signin),
        Arc::new(Timestamp::now),
    ));

    let server_name = {
        let app = Arc::clone(app);
        Arc::new(move || app.server_name()) as Arc<dyn Fn() -> String + Send + Sync>
    };
    let library_scan_schedule = {
        let app = Arc::clone(app);
        Arc::new(move || app.library_scan_schedule_default())
            as Arc<dyn Fn() -> String + Send + Sync>
    };
    let invalidator: Arc<dyn moss_catalog::libraries::Invalidator> =
        Arc::new(crate::app::EngineInvalidator {
            engine: Arc::clone(&app.engine),
        });
    let busy: Arc<dyn moss_catalog::libraries::Busy> =
        Arc::clone(app) as Arc<dyn moss_catalog::libraries::Busy>;

    let diagnostics = Arc::new(
        moss_admin::diagnostics::Diagnostics::new(
            Arc::clone(&app.log_handle),
            app.db.clone(),
            crate::app::build_version(),
            app.started_at,
        )
        .with_tasks(Arc::clone(&app.tasks))
        .with_settings(Arc::clone(&app.settings)),
    );
    let deps = Deps {
        db: app.db.clone(),
        users: Arc::clone(&app.users),
        auth: Arc::clone(&app.auth),
        passkeys: passkeys_service,
        login_codes: Arc::clone(&app.login_codes),
        device_signin: Arc::clone(&app.device_signin),
        signin: Arc::clone(&app.signin),
        oidc_clients: Arc::new(moss_accounts::oidc::clients::Clients::new(
            app.db.clone(),
            Arc::new(Timestamp::now),
        )),
        external: Arc::new(moss_accounts::external::Service::new(
            app.db.clone(),
            Arc::clone(&app.signin),
            Arc::clone(&app.users),
            Arc::new(Timestamp::now),
        )),
        preferences: Arc::new(moss_accounts::preferences::Handler::new(
            (*app.preferences).clone(),
        )),
        catalog: Some(Arc::clone(&app.store)),
        still_fetcher: Some(Arc::clone(&app.still_fetcher) as Arc<dyn moss_catalog::StillFetcher>),
        scheduler: Some(Arc::clone(&app.tasks)),
        metadata: Some(Arc::clone(&app.metadata)),
        search: Some(search),
        admin_search: Some(admin_search),
        reindex: Some(Arc::new(crate::app::starters::Reindex(Arc::clone(
            &app.reindex,
        )))),
        strm: Some(Arc::new(crate::app::starters::Strm(
            moss_files::jobs::strm::Starter::new(
                Arc::clone(&app.export_strm),
                Arc::clone(&app.tasks),
            ),
        ))),
        playback: Some(playback),
        playback_sessions: Some(playback_sessions),
        progress: Some(progress),
        activity: Some(Arc::clone(&app.activity)),
        video: Some(video),
        downloads: Some(downloads),
        saves: Some(saves),
        exports: Some(exports),
        sabnzbd,
        access: Some(Arc::clone(&app.access)),
        data_dir: app.config.data_dir.clone(),
        web_dir: app.config.web_dir.clone(),
        server_name,
        server_id: app.server_id.clone(),
        server_key: app.server_key.clone(),
        local_urls: {
            let discovery = Arc::clone(&app.discovery);
            Arc::new(move || discovery.local_urls())
        },
        version: crate::app::build_version(),
        started_at: app.started_at,
        metadata_providers: {
            let providers = Arc::clone(&app.metadata_providers);
            Arc::new(move || {
                providers()
                    .into_iter()
                    .map(|p| moss_admin::dashboard::MetadataProvider {
                        name: p.name,
                        configured: p.configured,
                        in_use: p.in_use,
                    })
                    .collect()
            })
        },
        metrics: Arc::clone(&app.metrics),
        trusted_proxies: Arc::clone(&app.trusted_proxies),
        tls: Arc::clone(&app.tls),
        scrape_access: Arc::clone(&app.scrape_access),
        memory: Some(Arc::clone(&app.memory)),
        settings: Some(Arc::clone(&app.settings)),
        restart: app.restart.clone(),
        metrics_history: Some(Arc::clone(&app.history)),
        fs: true,
        schedules: Some(ScheduleDeps {
            registry: Arc::clone(&app.schedules),
            libraries: Arc::clone(&app.store) as Arc<dyn moss_scan::LibraryLister>,
            services: Arc::clone(&app.services),
        }),
        hardware_source: Some(Arc::new(EngineHardware {
            engine: Arc::clone(&app.engine),
        })),
        streams_source: Some(streams_source),
        streams_positions: Some(Arc::new(crate::server::playback::ProgressPositions::new(
            Arc::clone(&app.progress),
        ))),
        watching_source: Some(Arc::new(crate::server::playback::RecentWatching::new(
            Arc::clone(&app.progress),
            Arc::clone(&app.store),
            Arc::clone(&app.users),
        ))),
        insights_live: Some({
            let registry = Arc::clone(&app.sessions);
            Arc::new(move |now| {
                registry
                    .snapshot(now)
                    .into_iter()
                    .map(|view| view.session.user.id)
                    .collect()
            })
        }),
        useradmin: true,
        watch_party: Some(app.watch_party.as_ref().clone()),
        accessadmin: true,
        libraries_busy: Some(busy),
        libraries_invalidator: Some(invalidator),
        library_scan_schedule: Some(library_scan_schedule),
        issues: Some(Arc::new(moss_admin::issues::Service::new(
            moss_admin::issues::Store::new(app.db.clone()),
            Arc::clone(&diagnostics),
        ))),
        diagnostics: Some(diagnostics),
        acquisition: app.acquisition.as_ref().map(|on| AcquisitionDeps {
            requests: Some(Arc::clone(&on.requests)),
            poll_waker: on.poll_waker.clone(),
            rules: on.releases.rules.clone(),
            usenet_health: Some(Arc::clone(&on.usenet_health)),
            usenet_runtime: Some(Arc::clone(&app.usenet_runtime)),
            download_clients_changed: Some({
                let scanner = Arc::clone(&app.scanner);
                Arc::new(move || scanner.forget_probe_failures())
            }),
        }),
        background: app.background().clone(),
        segments: Some(Arc::new(moss_metadata::segments::http::Handler::new(
            app.db.clone(),
            app.segments.clone(),
        ))),
        attributions: app.attributions.clone(),
    };
    Server::new(deps)
}

/// The folders of the Usenet downloads in the WebDAV share; none while
/// acquisition is off.
fn usenet_roots(app: &crate::app::App) -> Vec<Arc<dyn moss_files::serve::dav::Root>> {
    let Some(on) = &app.acquisition else {
        return Vec::new();
    };
    let jobs = &on.usenet_jobs;
    vec![
        Arc::new(moss_usenet_api::dav::Content::new(
            Arc::clone(jobs),
            Arc::clone(&app.media_bytes),
        )),
        Arc::new(moss_usenet_api::dav::Nzbs::new(Arc::clone(jobs))),
    ]
}

/// The fields of an `api request` line.
#[cfg(test)]
pub(crate) fn api_request_attrs(
    ids: &RequestId,
    method: &str,
    path: &str,
    status: u16,
    code: Option<api::ErrorCode>,
    duration_ms: i64,
) -> Vec<(&'static str, String)> {
    let mut attrs = id_attrs(ids);
    attrs.extend([
        ("method", method.to_string()),
        ("path", path.to_string()),
        ("status", status.to_string()),
    ]);
    if let Some(code) = code {
        attrs.push(("code", code.to_string()));
    }
    attrs.push(("duration_ms", duration_ms.to_string()));
    attrs
}

/// The fields of a `handler panic` line.
#[cfg(test)]
pub(crate) fn handler_panic_attrs(
    ids: &RequestId,
    method: &str,
    path: &str,
    panic: &str,
) -> Vec<(&'static str, String)> {
    let mut attrs = id_attrs(ids);
    attrs.extend([
        ("method", method.to_string()),
        ("path", path.to_string()),
        ("panic", panic.to_string()),
    ]);
    attrs
}

/// The fields of an `api: internal error` line.
#[cfg(test)]
pub(crate) fn internal_error_attrs(
    ids: &RequestId,
    method: &str,
    path: &str,
    cause: &str,
) -> Vec<(&'static str, String)> {
    let mut attrs = id_attrs(ids);
    attrs.extend([
        ("method", method.to_string()),
        ("path", path.to_string()),
        ("error", cause.to_string()),
    ]);
    attrs
}

/// `request_id`, and `client_request_id` when the client sent one.
#[cfg(test)]
fn id_attrs(ids: &RequestId) -> Vec<(&'static str, String)> {
    let mut attrs = vec![("request_id", ids.id.clone())];
    if let Some(client) = &ids.client {
        attrs.push(("client_request_id", client.clone()));
    }
    attrs
}

/// The hardware section over the engine's capabilities.
struct EngineHardware {
    engine: Arc<dyn moss_vodengine::Engine>,
}

impl moss_admin::hardware::Source for EngineHardware {
    fn capabilities(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = moss_vodengine::Capabilities> + Send + '_>,
    > {
        let engine = Arc::clone(&self.engine);
        Box::pin(async move { engine.capabilities().await })
    }
}

#[derive(Clone)]
struct SameOrigin {
    auth: Arc<auth::Service>,
    signin: Arc<moss_accounts::signin::SignIn>,
}

/// Refuses a state-changing API request that a page of another site sent
/// (cross-site request forgery). A browser sends the session cookie with a
/// form or `fetch` from a sibling host under the same home domain, so the
/// cookie alone does not show that moss's own pages sent the request. The
/// sign-in routes are checked too, so another page cannot sign the browser
/// in to an account of its choosing. A request with a bearer token is left
/// alone: a page cannot add that header to a cross-site form, and other
/// apps send it from anywhere.
async fn same_origin(State(state): State<SameOrigin>, request: Request, next: Next) -> Response {
    let changes = matches!(
        *request.method(),
        http::Method::POST | http::Method::PUT | http::Method::PATCH | http::Method::DELETE
    );
    if !changes || !request.uri().path().starts_with(api::mux::API_PREFIX) {
        return next.run(request).await;
    }
    let (token, from_cookie) = state
        .auth
        .cookie(request.extensions())
        .token_from(request.headers());
    if !token.is_empty() && !from_cookie {
        return next.run(request).await;
    }
    let public = state.signin.public_url().map(|url| url.origin());
    if origin::source_allowed(request.headers(), public.as_deref()) {
        return next.run(request).await;
    }
    api::write_error(
        api::error(
            moss_playback::codes::FORBIDDEN_ORIGIN,
            "the request came from a page of another site",
        )
        .into(),
    )
}

#[derive(Clone)]
struct AuthState {
    auth: Arc<auth::Service>,
}

/// Resolves the request's token to an identity and stores it in the extensions.
/// A missing, unknown, revoked, expired or disabled session is not an error: the
/// request continues without an identity and a route decides whether that is
/// allowed. A store failure answers 500.
async fn authenticate(
    State(state): State<AuthState>,
    mut request: Request,
    next: Next,
) -> Response {
    let cookie = state.auth.cookie(request.extensions());
    let (token, from_cookie) = cookie.token_from(request.headers());
    if token.is_empty() {
        return next.run(request).await;
    }
    let result = state.auth.authenticate(&token).await;
    match result {
        Ok(resolved) => {
            // The request span's user, for the stored request rows.
            tracing::Span::current().record("user_id", resolved.user.id.as_str());
            // Set the user before the request runs, also when the cookie is renewed.
            identity::with_user(
                request.extensions_mut(),
                identity::User {
                    id: resolved.user.id,
                    username: resolved.user.username,
                    display_name: resolved.user.display_name,
                    is_admin: resolved.user.is_admin,
                },
            );
            identity::with_session(request.extensions_mut(), resolved.session.id.clone());
            if state.auth.signed_in_recently(resolved.session.signed_in_at) {
                identity::with_recent_sign_in(request.extensions_mut());
            }
            let renewed = (resolved.renewed && from_cookie)
                .then(|| cookie.set(&token, resolved.session.expires_at));
            let mut response = next.run(request).await;
            if let Some(cookie) = renewed {
                if let Ok(value) = HeaderValue::from_str(&cookie) {
                    response.headers_mut().append(header::SET_COOKIE, value);
                }
            }
            response
        }
        Err(auth::Error::Users(users::Error::NotFound)) => next.run(request).await,
        Err(e) => api::finish(Err(Failure::internal(e))),
    }
}

// --- health and information --------------------------------------------

async fn health(State(db): State<Db>) -> Result<Response, Failure> {
    let ping = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        db.query("SELECT 1").fetch_one(&db),
    )
    .await;
    match ping {
        Ok(Ok(_)) => Ok(api::write_json(
            StatusCode::OK,
            &StatusBody { status: "ok" },
        )),
        other => {
            if let Ok(Err(e)) = &other {
                tracing::error!(error = %e, "health check: database");
            }
            Err(api::error(crate::codes::UNHEALTHY, "database unavailable").into())
        }
    }
}

#[derive(Serialize)]
struct StatusBody {
    status: &'static str,
}

/// What `GET /api/v1/server` answers from.
struct ServerInfo {
    id: String,
    name: Arc<dyn Fn() -> String + Send + Sync>,
    version: String,
    signin: Arc<moss_accounts::signin::SignIn>,
    external: Arc<moss_accounts::external::Service>,
    art: Option<Arc<moss_catalog::signin_art::SigninArt>>,
    acquisition: bool,
    saves: Option<Arc<moss_files::saves::Saves>>,
    attributions: Vec<String>,
}

#[derive(Serialize)]
struct ServerInfoBody {
    id: String,
    name: String,
    version: String,
    spec_version: String,
    signin: SigninInfoBody,
    oidc_provider: bool,
    acquisition: bool,
    saving: SavingBody,
    attributions: Vec<String>,
}

/// What an app may keep on a device.
#[derive(Serialize)]
struct SavingBody {
    titles: bool,
    on_demand: bool,
    smaller: bool,
}

#[derive(Serialize)]
struct SigninInfoBody {
    methods: Vec<&'static str>,
    /// The outside sign-in buttons, in order.
    providers: Vec<SigninProviderBody>,
    artwork: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    posters: Option<Vec<String>>,
}

#[derive(Serialize)]
struct SigninProviderBody {
    id: String,
    label: String,
}

/// What the sign-in page offers and shows. Posters fall back to the forest
/// photo when the libraries hold too few.
async fn signin_info(
    signin: &moss_accounts::signin::SignIn,
    external: &moss_accounts::external::Service,
    art: Option<&moss_catalog::signin_art::SigninArt>,
) -> SigninInfoBody {
    use moss_platform::config::SigninArtwork;
    let mut artwork = SigninArtwork::Forest;
    let mut posters = None;
    if let (SigninArtwork::Posters, Some(art)) = (signin.artwork(), art) {
        let pick = art.pick().await;
        if pick.usable() {
            artwork = SigninArtwork::Posters;
            posters = Some(pick.paths());
        }
    }
    // The page still loads when the buttons cannot be read.
    let providers = match external.sign_in_buttons().await {
        Ok(list) => list
            .into_iter()
            .map(|p| SigninProviderBody {
                id: p.id,
                label: p.label,
            })
            .collect(),
        Err(e) => {
            tracing::error!(error = %e, "reading the sign-in providers");
            Vec::new()
        }
    };
    SigninInfoBody {
        methods: signin.methods(),
        providers,
        artwork: artwork.as_str(),
        posters,
    }
}

async fn server_info(State(info): State<Arc<ServerInfo>>) -> Response {
    let switches = info.saves.as_ref().map(|saves| saves.switches());
    let signin = signin_info(&info.signin, &info.external, info.art.as_deref()).await;
    api::write_json(
        StatusCode::OK,
        &ServerInfoBody {
            id: info.id.clone(),
            name: (info.name)(),
            version: info.version.clone(),
            spec_version: SPEC_VERSION.to_string(),
            signin,
            oidc_provider: info.signin.features().oidc_provider,
            acquisition: info.acquisition,
            saving: SavingBody {
                titles: switches.is_some_and(|switches| switches.titles()),
                on_demand: switches.is_some_and(|switches| switches.on_demand()),
                smaller: false,
            },
            attributions: info.attributions.clone(),
        },
    )
}

/// What the sign-in posters are served from.
struct SigninPosters {
    art: Arc<moss_catalog::signin_art::SigninArt>,
    browse: moss_catalog::browse::Handler,
    signin: Arc<moss_accounts::signin::SignIn>,
}

/// `GET /images/signin/{slot}`: one poster of the sign-in pick. 404 unless
/// the setting is posters and the pick is usable, so no other artwork is
/// public.
async fn signin_poster(
    State(posters): State<Arc<SigninPosters>>,
    request: Request,
) -> Result<Response, Failure> {
    let not_found = || Failure::Api(api::error(api::codes::NOT_FOUND, "no such sign-in image"));
    if posters.signin.artwork() != moss_platform::config::SigninArtwork::Posters {
        return Err(not_found());
    }
    let slot: usize = request
        .uri()
        .path()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .parse()
        .map_err(|_| not_found())?;
    let pick = posters.art.pick().await;
    if !pick.usable() {
        return Err(not_found());
    }
    let (kind, id) = pick.owners.get(slot).ok_or_else(not_found)?;
    let kind = match kind.as_str() {
        "movie" => moss_catalog::OWNER_MOVIE,
        "series" => moss_catalog::OWNER_SERIES,
        _ => return Err(not_found()),
    };
    posters
        .browse
        .serve_poster_unchecked(request, kind, id)
        .await
}

async fn spec_yaml() -> Response {
    serve_spec("application/yaml; charset=utf-8", openapi::YAML.as_bytes())
}

async fn spec_json() -> Result<Response, Failure> {
    let json = openapi::json().map_err(|e| Failure::internal(SpecError(e)))?;
    Ok(serve_spec("application/json; charset=utf-8", json))
}

/// Serves one format of the contract with Go's headers.
fn serve_spec(content_type: &'static str, body: &[u8]) -> Response {
    let mut response = Response::new(Body::from(body.to_vec()));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

#[derive(Debug, thiserror::Error)]
#[error("openapi: {0}")]
struct SpecError(String);

/// What `GET /metrics` needs.
#[derive(Clone)]
struct Scrape {
    registry: Arc<Registry>,
    access: Arc<ScrapeAccess>,
}

async fn tls_status(State(tls): State<Arc<crate::tls::Tls>>) -> Response {
    api::write_json(StatusCode::OK, &tls.status())
}

async fn metrics(
    State(scrape): State<Scrape>,
    user: Option<CurrentUser>,
    request: Request,
) -> Result<Response, Failure> {
    let allowed = scrape.access.allows(
        user.is_some_and(|CurrentUser(user)| user.is_admin),
        client_addr::client_addr(&request),
        request.headers(),
    );
    if !allowed {
        return Err(api::no_endpoint().into());
    }
    let mut response = Response::new(Body::from(scrape.registry.render()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(moss_platform::metrics::CONTENT_TYPE),
    );
    Ok(response)
}

// --- sign-in handlers --------------------------------------------------

/// What the sign-in routes need.
#[derive(Clone)]
struct Accounts {
    auth: Arc<auth::Service>,
    signin: Arc<moss_accounts::signin::SignIn>,
    /// A sign-out removes the saves of its sign-in.
    saves: Option<Arc<moss_files::saves::Saves>>,
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct PasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
struct SetupRequest {
    username: String,
    display_name: String,
    password: String,
}

#[derive(Serialize)]
struct UserBody {
    id: String,
    username: String,
    display_name: String,
    is_admin: bool,
}

fn user_body(user: &users::User) -> UserBody {
    UserBody {
        id: user.id.clone(),
        username: user.username.clone(),
        display_name: user.display_name.clone(),
        is_admin: user.is_admin,
    }
}

#[derive(Serialize)]
struct LoginResponse {
    token: String,
    expires_at: Timestamp,
    user: UserBody,
}

fn login_response(result: auth::LoginResult) -> LoginResponse {
    LoginResponse {
        token: result.token,
        expires_at: result.expires_at,
        user: user_body(&result.user),
    }
}

/// The answer when a checked sign-in gets no session. The user was disabled
/// or removed between the check and the session, which is the same 401 as
/// any other refused sign-in.
fn session_refused(e: auth::Error) -> Failure {
    match e {
        auth::Error::Users(users::Error::InvalidCredentials) => {
            api::error(crate::codes::INVALID_CREDENTIALS, "sign-in failed").into()
        }
        e => Failure::internal(e),
    }
}

/// The answer to a sign-in: the session as JSON and as a cookie.
fn signed_in(cookie: auth::SessionCookie, result: auth::LoginResult) -> Response {
    let cookie = cookie.set(&result.token, result.expires_at);
    auth::with_set_cookie(
        api::write_json(StatusCode::OK, &login_response(result)),
        &cookie,
    )
}

async fn login(
    State(Accounts { auth, signin, .. }): State<Accounts>,
    request: Request,
) -> Result<Response, Failure> {
    if !signin.password_allowed() {
        return Err(api::error(
            crate::codes::PASSWORD_SIGNIN_OFF,
            "password sign-in is off; sign in with a passkey",
        )
        .into());
    }
    let peer = client_addr::client_addr(&request);
    let cookie = auth.cookie(request.extensions());
    let body: LoginRequest = api::decode_json(request).await?;
    let result = auth
        .login_from(&body.username, &body.password, peer)
        .await
        .map_err(|e| match e {
            auth::Error::TooManyAttempts(wait) => {
                auth::too_many_attempts(wait, "too many failed sign-in attempts; try again later")
            }
            auth::Error::Users(users::Error::InvalidCredentials) => api::error(
                crate::codes::INVALID_CREDENTIALS,
                "invalid username or password",
            )
            .into(),
            e => Failure::internal(e),
        })?;
    Ok(signed_in(cookie, result))
}

async fn logout(
    State(Accounts { auth, saves, .. }): State<Accounts>,
    request: Request,
) -> Result<Response, Failure> {
    if let (Some(saves), Some(session)) = (saves, identity::session_from(request.extensions())) {
        saves.signed_out(session).await.map_err(Failure::internal)?;
    }
    let cookie = auth.cookie(request.extensions());
    let (token, _) = cookie.token_from(request.headers());
    if !token.is_empty() {
        match auth.logout(&token).await {
            Ok(()) | Err(auth::Error::Users(users::Error::NotFound)) => {}
            Err(e) => return Err(Failure::internal(e)),
        }
    }
    Ok(auth::with_set_cookie(auth::no_content(), &cookie.clear()))
}

async fn me(CurrentUser(user): CurrentUser) -> Response {
    api::write_json(
        StatusCode::OK,
        &UserBody {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            is_admin: user.is_admin,
        },
    )
}

async fn password(
    State(Accounts { auth, .. }): State<Accounts>,
    request: Request,
) -> Result<Response, Failure> {
    let cookie = auth.cookie(request.extensions());
    let (token, _) = cookie.token_from(request.headers());
    let body: PasswordRequest = api::decode_json(request).await?;
    auth.change_password(&token, &body.current_password, &body.new_password)
        .await
        .map_err(|e| match e {
            auth::Error::TooManyAttempts(wait) => {
                auth::too_many_attempts(wait, "too many failed attempts; try again later")
            }
            auth::Error::Users(users::Error::NotFound) => identity::sign_in_required(),
            auth::Error::Users(users::Error::InvalidCredentials) => api::error(
                crate::codes::INVALID_CREDENTIALS,
                "the current password is wrong",
            )
            .into(),
            auth::Error::Users(e @ users::Error::InvalidPassword(_)) => invalid_string(
                "new_password",
                crate::codes::INVALID_PASSWORD,
                e.to_string(),
            )
            .into(),
            e => Failure::internal(e),
        })?;
    Ok(auth::no_content())
}

/// A 400 for a text field that breaks a users rule; the message says which.
fn invalid_string(field: &'static str, code: api::ErrorCode, message: String) -> api::Error {
    api::Invalid::new(field, api::Expected::String, api::Got::Invalid).error(code, message)
}

#[derive(Serialize)]
struct SetupStateBody {
    needs_setup: bool,
}

/// The dashboard's sources, as `internal/server/server.go` wires them.
fn dashboard_sources(
    deps: &Deps,
    jobs: Option<&Arc<moss_admin::jobsapi::Handler>>,
) -> moss_admin::dashboard::Sources {
    use moss_admin::dashboard;
    use moss_platform::timestamp::Timestamp;

    let ping_db = deps.db.clone();
    let ping = Arc::new(move || {
        let db = ping_db.clone();
        Box::pin(async move {
            db.query("SELECT 1")
                .fetch_one(&db)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }) as dashboard::http::BoxFuture<'static, std::result::Result<(), String>>
    });

    let library_store = deps.catalog.clone();
    let libraries: dashboard::http::LibrariesFn = Arc::new(move || {
        let store = library_store.clone();
        Box::pin(async move {
            let Some(store) = store else {
                return Ok(Vec::new());
            };
            store.list_libraries().await.map_err(|e| e.to_string())
        })
    });
    let counts_store = deps.catalog.clone();
    let library_counts: Option<dashboard::http::CountsFn> = counts_store.map(|store| {
        Arc::new(move || {
            let store = Arc::clone(&store);
            Box::pin(async move { store.library_counts().await.map_err(|e| e.to_string()) })
                as dashboard::http::BoxFuture<
                    'static,
                    std::result::Result<Vec<moss_catalog::LibraryCounts>, String>,
                >
        }) as dashboard::http::CountsFn
    });

    let name = Arc::clone(&deps.server_name);
    let version = deps.version.clone();
    let started_at = deps.started_at;
    let server = Some(Arc::new(move || dashboard::ServerInfo {
        name: name(),
        version: version.clone(),
        spec_version: SPEC_VERSION.to_string(),
        started_at,
    })
        as Arc<dyn Fn() -> dashboard::ServerInfo + Send + Sync>);

    let jobs_source: Option<dashboard::http::JobsFn> = jobs.map(|handler| {
        let handler = Arc::clone(handler);
        Arc::new(move |recent: usize| {
            let handler = Arc::clone(&handler);
            Box::pin(async move {
                let (running, paused, queued, items) =
                    handler.summary(recent).await.map_err(|e| e.to_string())?;
                Ok(dashboard::JobsSummary {
                    running,
                    paused,
                    queued,
                    recent: items,
                })
            })
                as dashboard::http::BoxFuture<
                    'static,
                    std::result::Result<dashboard::JobsSummary, String>,
                >
        }) as dashboard::http::JobsFn
    });

    let recorder = deps.activity.clone();
    let activity: dashboard::http::ActivityFn = Arc::new(move |limit: usize| {
        let Some(recorder) = &recorder else {
            return (Vec::new(), 0);
        };
        let (events, dropped) = recorder.recent(limit);
        (
            events.iter().map(moss_jobs::tasks::to_raw).collect(),
            dropped,
        )
    });

    let resources_store = deps.catalog.clone();
    let resources_libraries: Option<dashboard::http::LibrariesFn> = resources_store.map(|store| {
        Arc::new(move || {
            let store = Arc::clone(&store);
            Box::pin(async move { store.list_libraries().await.map_err(|e| e.to_string()) })
                as dashboard::http::BoxFuture<
                    'static,
                    std::result::Result<Vec<moss_catalog::Library>, String>,
                >
        }) as dashboard::http::LibrariesFn
    });
    let memory = deps
        .memory
        .clone()
        .unwrap_or_else(|| Arc::new(dashboard::NoMemory));
    let resources: Option<dashboard::http::ResourcesFn> = Some(Arc::new(
        dashboard::resources_source(deps.data_dir.clone(), resources_libraries, memory),
    ));

    let providers = deps.metadata_providers.clone();
    let metadata_providers: Option<dashboard::http::ProvidersFn> =
        Some(Arc::new(move || Ok(providers())));

    let streams = deps.streams_source.clone().map(|source| {
        let positions = deps.streams_positions.clone();
        Arc::new(move || {
            let source = Arc::clone(&source);
            let positions = positions.clone();
            Box::pin(async move {
                let body = moss_admin::streams::body_of(source, positions, Timestamp::now()).await;
                Ok(moss_jobs::tasks::to_raw(&body))
            })
                as dashboard::http::BoxFuture<
                    'static,
                    std::result::Result<moss_jobs::tasks::RawJson, String>,
                >
        }) as dashboard::http::StreamsFn
    });

    dashboard::Sources {
        ping,
        libraries,
        library_counts,
        server,
        jobs: jobs_source,
        activity,
        resources,
        metadata_providers,
        streams,
        watching: deps.watching_source.clone(),
    }
}

async fn setup_state(State(Accounts { auth, .. }): State<Accounts>) -> Result<Response, Failure> {
    let needs_setup = auth.needs_setup().await.map_err(Failure::internal)?;
    Ok(api::write_json(
        StatusCode::OK,
        &SetupStateBody { needs_setup },
    ))
}

async fn setup(
    State(Accounts { auth, .. }): State<Accounts>,
    request: Request,
) -> Result<Response, Failure> {
    let cookie = auth.cookie(request.extensions());
    let body: SetupRequest = api::decode_json(request).await?;
    let result = auth
        .setup(&body.username, &body.display_name, &body.password)
        .await
        .map_err(|e| match e {
            auth::Error::AlreadySetUp => api::conflict(
                crate::codes::ALREADY_SET_UP,
                "an administrator already exists",
            )
            .into(),
            auth::Error::Users(e @ users::Error::InvalidUsername(_)) => {
                invalid_string("username", crate::codes::INVALID_USERNAME, e.to_string()).into()
            }
            auth::Error::Users(e @ users::Error::InvalidPassword(_)) => {
                invalid_string("password", crate::codes::INVALID_PASSWORD, e.to_string()).into()
            }
            e => Failure::internal(e),
        })?;
    Ok(signed_in(cookie, result))
}

// --- preference handlers -----------------------------------------------

use moss_accounts::preferences::Handler as Preferences;

async fn preference_get(
    State(preferences): State<Arc<Preferences>>,
    CurrentUser(user): CurrentUser,
    Path(key): Path<String>,
) -> Result<Response, Failure> {
    preferences.get(&user, &key).await
}

async fn preference_put(
    State(preferences): State<Arc<Preferences>>,
    CurrentUser(user): CurrentUser,
    Path(key): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let body = api::read_json_body(request).await?;
    preferences.put(&user, &key, body).await
}

async fn preference_delete(
    State(preferences): State<Arc<Preferences>>,
    CurrentUser(user): CurrentUser,
    Path(key): Path<String>,
) -> Result<Response, Failure> {
    preferences.delete(&user, &key).await
}

async fn settings_list(
    State(preferences): State<Arc<Preferences>>,
    CurrentUser(user): CurrentUser,
) -> Result<Response, Failure> {
    preferences.list_settings(&user).await
}

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod app_tests_acquisition;
#[cfg(test)]
mod app_tests_deleted_titles;
#[cfg(test)]
mod app_tests_discovery;
#[cfg(test)]
mod app_tests_enforce;
#[cfg(test)]
mod app_tests_jellyfin;
#[cfg(test)]
mod app_tests_media;
#[cfg(test)]
mod app_tests_nfs;
#[cfg(test)]
mod app_tests_online;
#[cfg(test)]
mod app_tests_request_seasons;
#[cfg(test)]
mod app_tests_watch_party;
#[cfg(test)]
mod app_tests_watch_party_socket;
#[cfg(test)]
mod bug_reports_tests;
#[cfg(test)]
mod hardening_tests;
#[cfg(test)]
mod hostile_input_tests;
#[cfg(test)]
mod https_tests;
#[cfg(test)]
mod job_result_spec_tests;
#[cfg(test)]
mod link_gate_tests;
#[cfg(test)]
mod oidc_logout_tests;
#[cfg(test)]
mod oidc_token_tests;
#[cfg(test)]
mod passkeys_tests;
#[cfg(test)]
mod recent_sign_in_tests;
#[cfg(test)]
mod routing_tests;
#[cfg(test)]
mod same_origin_tests;
#[cfg(test)]
mod save_tests;
#[cfg(test)]
mod search_old_index_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod spec_check;

#[cfg(test)]
mod tests;
