//! The acquisition settings API: indexers and download clients, each with a
//! test action. An outside client keeps its own path mappings in its
//! settings. Design: `docs/downloaders.md`.
//!
//! Routes (all administrator only):
//! - `GET`, `POST /api/v1/admin/indexers`; `GET`, `PUT`, `DELETE
//!   /api/v1/admin/indexers/{id}`.
//! - `POST /api/v1/admin/indexer-tests`: asks the indexer for its caps and
//!   its newest releases.
//! - `GET`, `POST /api/v1/admin/download-clients`; `GET`, `PUT`, `DELETE
//!   /api/v1/admin/download-clients/{id}`.
//! - `GET /api/v1/admin/download-clients/{id}/items`: the client's items in
//!   moss's category.
//! - `GET /api/v1/admin/download-clients/{id}/dependents`: the library files
//!   that would lose their source if the client went. `DELETE`, and a `PUT`
//!   that takes a source away (leaving no enabled on-demand Usenet client,
//!   or removing the only built-in torrent client), answer 409
//!   `client_has_dependents` while there are any, unless `?dependents=keep`
//!   (the files stay and fail to play) or `?dependents=redownload` (a
//!   background job removes them and searches their monitored titles again)
//!   is set.
//! - `GET /api/v1/admin/downloaders`, `GET /api/v1/admin/download-clients/{id}/live`:
//!   what each built-in downloader is doing now; `PUT`, `DELETE
//!   /api/v1/admin/download-clients/{id}/pause`: a download-mode downloader's
//!   pause; `DELETE .../download-clients/{id}/jobs/{job}`: a job another app added
//!   (see `downloader.rs`).
//! - `POST /api/v1/admin/download-client-tests`: version and output folders.
//! - `GET`, `POST /api/v1/admin/grabs`: the newest grabs; send a release to
//!   a client (see [`grabs`]).
//! - `GET`, `DELETE /api/v1/admin/grabs/{id}`, `POST .../pause`, `POST .../resume`,
//!   `GET /api/v1/admin/download-queue` (see `queue.rs`).
//! - `GET /api/v1/admin/delay-profiles`, `PUT .../delay-profiles/{id}` (see
//!   `delays.rs`); `POST /api/v1/admin/held-releases/{id}/grab`, `DELETE
//!   /api/v1/admin/held-releases/{id}` (see `held.rs`).
//! - `GET /api/v1/admin/blocklist`, `DELETE /api/v1/admin/blocklist/{id}`,
//!   `POST /api/v1/admin/blocklist/delete`.
//! - `POST /api/v1/admin/release-searches`: search every enabled indexer and
//!   judge the releases with a quality profile (see [`searches`]).
//!
//! Secrets are write-only: a response says only whether one is set. A test
//! that reaches the outside answers 200 with `ok: false` and the reason when
//! the indexer or client fails; only a bad request body is a 4xx.

mod blocked;
mod delays;
mod downloader;
mod grabs;
mod held;
mod queue;
mod searches;

pub(crate) use grabs::{grab_failure, grab_view, GrabView};
pub(crate) use searches::release_search_response;

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;
use serde_json::json;

use moss_acquisition::clients::model::{
    ClientInput, ClientSettings, IndexerInput, IndexerSettings,
};
use moss_acquisition::clients::store::{Error, Store, Stored, StoredIndexer};
use moss_acquisition::stream_sources;
use moss_download::indexer::{self, Caps, FetchError};
use moss_download::{map_path, DownloadItem, ItemStatus, PathMapping};
use moss_platform::api::{self, ErrorCode, Failure, Level};
use moss_platform::identity::CurrentUser;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

pub(crate) fn protocol_key(p: Protocol) -> &'static str {
    match p {
        Protocol::Usenet => "usenet",
        Protocol::Torrent => "torrent",
    }
}

/// An indexer as the routes show it.
#[derive(Serialize)]
struct IndexerBody<'a> {
    id: &'a str,
    #[serde(flatten)]
    settings: &'a IndexerSettings,
    protocol: &'static str,
    api_key_set: bool,
    /// `secret_unreadable`: the stored key does not open; enter it again.
    secret_problem: Option<&'static str>,
    caps: Option<&'a Caps>,
    status: StatusBody,
    created_at: Timestamp,
    updated_at: Timestamp,
}

/// How an indexer is doing, as the routes show it.
#[derive(Serialize)]
struct StatusBody {
    /// `ok`, `failing` (paused after failures), `limited` (it said its
    /// request limit is reached), `query_limit` or `grab_limit` (a limit set
    /// on it is used up) or `grabs_limited` (it said its download limit is
    /// reached).
    state: &'static str,
    /// Searches skip it until then (`failing`, `limited`, `query_limit`).
    paused_until: Option<Timestamp>,
    /// Grabs skip it until then.
    grabs_paused_until: Option<Timestamp>,
    failures: u32,
    last_error: Option<String>,
    last_failure_at: Option<Timestamp>,
    /// Requests in the current window, and when the oldest leaves it.
    queries_used: u32,
    queries_free_at: Option<Timestamp>,
    /// Files fetched in the current window, and when the oldest leaves it.
    grabs_used: u32,
    grabs_free_at: Option<Timestamp>,
}

fn indexer_body(s: &StoredIndexer, status: StatusBody) -> IndexerBody<'_> {
    IndexerBody {
        id: &s.row.id,
        settings: &s.row.settings,
        protocol: protocol_key(s.row.settings.indexer_kind().protocol()),
        api_key_set: s.row.secret.is_set(),
        secret_problem: secret_problem(s.row.secret_unreadable),
        caps: s.caps.as_ref(),
        status,
        created_at: s.row.created_at,
        updated_at: s.row.updated_at,
    }
}

/// A download client as the routes show it. Fields of a kind or mode the
/// client does not have are absent.
#[derive(Serialize)]
struct ClientBody<'a> {
    id: &'a str,
    #[serde(flatten)]
    settings: ClientSettings,
    protocol: &'static str,
    secret_set: bool,
    /// `secret_unreadable`: the stored password does not open; enter it
    /// again.
    secret_problem: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    accounts: Option<Vec<AccountBody<'a>>>,
    /// Outside clients only (not built-in, not a blackhole).
    #[serde(skip_serializing_if = "Option::is_none")]
    path_mappings: Option<&'a [PathMapping]>,
    /// Download mode only (`null` is no limit).
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_limit_bytes_per_second: Option<Option<u64>>,
    /// Download mode only.
    #[serde(skip_serializing_if = "Option::is_none")]
    paused: Option<bool>,
    /// Download mode only.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_at: Option<Option<Timestamp>>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

/// A Usenet account as the routes show it: its password only as set or not.
#[derive(Serialize)]
struct AccountBody<'a> {
    #[serde(flatten)]
    account: &'a moss_acquisition::clients::model::Account,
    password_set: bool,
}

/// The problem code of a stored secret that does not open.
fn secret_problem(unreadable: bool) -> Option<&'static str> {
    unreadable.then_some("secret_unreadable")
}

fn client_body(s: &Stored<ClientSettings>) -> ClientBody<'_> {
    use moss_acquisition::clients::model::{AccountPasswords, Mode};
    use moss_download::ClientKind;
    let mut settings = s.settings.clone();
    // A client saved before `on_import_failure` works as `wait`.
    settings.on_import_failure = Some(settings.on_import_failure.unwrap_or_default());
    // A client saved before `redownload_failed` works as `true`.
    settings.redownload_failed = Some(settings.redownload_failed.unwrap_or(true));
    let kind = s.settings.client_kind();
    let mode = s.settings.builtin_mode();
    let usenet = kind == ClientKind::BuiltinUsenet;
    // Shown below, with their own rules for what is absent.
    settings.accounts = Vec::new();
    settings.path_mappings = Vec::new();
    settings.speed_limit_bytes_per_second = None;
    settings.paused = false;
    settings.resume_at = None;
    settings.mode = mode;
    if usenet {
        settings.verify = Some(settings.verify.unwrap_or_default());
    }
    if usenet && mode == Some(Mode::Download) {
        settings.active_jobs = Some(settings.active_jobs.unwrap_or_default());
    }
    if usenet && mode == Some(Mode::OnDemand) {
        settings.repair = Some(settings.repair.unwrap_or_default());
        settings.on_unhealthy = Some(settings.on_unhealthy.unwrap_or_default());
    }
    let passwords = AccountPasswords::parse(&s.secret).unwrap_or_default();
    let accounts = usenet.then(|| {
        let mut accounts: Vec<AccountBody> = s
            .settings
            .accounts
            .iter()
            .map(|a| AccountBody {
                account: a,
                password_set: passwords.is_set(&a.id),
            })
            .collect();
        accounts.sort_by_key(|a| a.account.priority);
        accounts
    });
    let download = mode == Some(Mode::Download);
    let pause = s.settings.pause(Timestamp::now());
    ClientBody {
        id: &s.id,
        settings,
        protocol: protocol_key(kind.protocol()),
        secret_set: !kind.is_builtin() && s.secret.is_set(),
        secret_problem: secret_problem(s.secret_unreadable),
        accounts,
        path_mappings: (!kind.is_builtin() && !kind.is_blackhole())
            .then_some(s.settings.path_mappings.as_slice()),
        speed_limit_bytes_per_second: download.then_some(s.settings.speed_limit_bytes_per_second),
        paused: download.then_some(pause.paused()),
        resume_at: download.then_some(pause.resume_at()),
        created_at: s.created_at,
        updated_at: s.updated_at,
    }
}

/// One client item as the items route shows it.
#[derive(Serialize)]
struct ItemBody<'a> {
    id: &'a str,
    title: &'a str,
    category: &'a str,
    status: ItemStatus,
    total_bytes: Option<u64>,
    remaining_bytes: Option<u64>,
    eta_seconds: Option<u64>,
    output_path: Option<&'a str>,
    /// The output path as kownip sees it, through the client's path mappings.
    local_path: Option<String>,
    message: Option<&'a str>,
    seeding: bool,
    /// While `checking`: the step the engine is on, as a label.
    step: Option<&'a str>,
    /// While `checking`: how far the check got, 0 to 100.
    step_percent: Option<u8>,
}

/// The failure of an outside call, as a test result shows it.
#[derive(Serialize)]
pub(super) struct Problem {
    /// `connect`, `auth`, `http`, `limited`, `bad_answer`, `refused`,
    /// `too_large` or `unsupported`.
    code: &'static str,
    message: String,
}

pub(super) fn client_problem(e: &moss_download::Error) -> Problem {
    let code = match e {
        moss_download::Error::Connect(_) => "connect",
        moss_download::Error::Auth => "auth",
        moss_download::Error::Http(_) => "http",
        moss_download::Error::Answer(_) => "bad_answer",
        moss_download::Error::Refused(_) => "refused",
        moss_download::Error::Unsupported(_) => "unsupported",
    };
    Problem {
        code,
        message: e.to_string(),
    }
}

pub(super) fn indexer_problem(e: &FetchError) -> Problem {
    let code = match e {
        FetchError::Url(_) => "unsupported",
        FetchError::Connect(_) => "connect",
        FetchError::AddressRefused(_) => "address_refused",
        FetchError::Auth => "auth",
        FetchError::Http(_) => "http",
        FetchError::Limited { .. } => "limited",
        FetchError::TooLarge => "too_large",
        FetchError::Parse(_) => "bad_answer",
    };
    Problem {
        code,
        message: e.to_string(),
    }
}

fn map_error(taken: (ErrorCode, &'static str)) -> impl Fn(Error) -> Failure {
    move |error| match error {
        Error::Taken => api::conflict(taken.0, taken.1)
            .with_details(json!({ "field": "name" }))
            .into(),
        Error::SecretRequired(e) => e.error().into(),
        other => Failure::internal(other),
    }
}

const INDEXER_TAKEN: (ErrorCode, &str) = (
    crate::codes::INDEXER_NAME_TAKEN,
    "another indexer already has that name",
);
const CLIENT_TAKEN: (ErrorCode, &str) = (
    crate::codes::DOWNLOAD_CLIENT_NAME_TAKEN,
    "another download client already has that name",
);
/// [`map_error`] for a lookup of `resource` `id`: a miss is a 404.
fn lookup_error<'a>(
    resource: &'static str,
    id: &'a str,
    taken: (ErrorCode, &'static str),
) -> impl Fn(Error) -> Failure + 'a {
    move |error| match error {
        Error::NotFound => api::not_found(resource, id, format!("{resource} not found")).into(),
        other => map_error(taken)(other),
    }
}

/// The error of a lookup of `resource` `id` that writes no name: a miss is a
/// 404, the rest is internal.
fn missing<'a>(resource: &'static str, id: &'a str) -> impl Fn(Error) -> Failure + 'a {
    move |error| match error {
        Error::NotFound => api::not_found(resource, id, format!("{resource} not found")).into(),
        other => Failure::internal(other),
    }
}

/// Serves the acquisition routes.
pub struct Handler {
    store: Store,
    events: Option<Arc<dyn moss_acquisition::poll::GrabEvents>>,
    health: moss_acquisition::health::Health,
    searcher: moss_acquisition::search::Searcher,
    grabber: moss_acquisition::grab::Grabber,
    grab_store: moss_acquisition::grab::GrabStore,
    blocklist: moss_acquisition::blocklist::Blocklist,
    delays: moss_acquisition::delays::DelayStore,
    rules: moss_acquisition::live_rules::LiveRules,
    holds: Option<moss_acquisition::holds::Holds>,
    indexer_http: indexer::Outbound,
    client_http: reqwest::Client,
    scheduler: Option<Arc<moss_jobs::tasks::Scheduler>>,
    clients_changed: Option<Arc<dyn Fn() + Send + Sync>>,
    usenet: Option<Arc<moss_download::engine_usenet::UsenetRuntimes>>,
}

/// What `?dependents=` asks for the files of a client's gone source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dependents {
    /// The files stay.
    Keep,
    /// A job removes the files and searches their titles again.
    Redownload,
}

impl Dependents {
    const ALLOWED: [&'static str; 2] = ["keep", "redownload"];

    /// The `dependents` query value of `request`, if set.
    fn of(request: &Request) -> Result<Option<Dependents>, Failure> {
        let query = api::Query::parse(request.uri().query().unwrap_or_default())?;
        match query.get("dependents") {
            None => Ok(None),
            Some("keep") => Ok(Some(Dependents::Keep)),
            Some("redownload") => Ok(Some(Dependents::Redownload)),
            Some(_) => {
                Err(
                    api::Invalid::new("dependents", api::Expected::OneOf, api::Got::Unknown)
                        .allowed(Self::ALLOWED)
                        .error(
                            crate::codes::INVALID_DEPENDENTS,
                            "dependents must be keep or redownload",
                        )
                        .into(),
                )
            }
        }
    }
}

impl Handler {
    /// A handler over `store`, judging releases with the profiles and formats
    /// in `quality`.
    pub fn new(
        store: Store,
        quality: moss_acquisition::quality::Store,
        waker: moss_acquisition::poll::PollWaker,
    ) -> Handler {
        let indexer_http = indexer::Outbound::new();
        let grab_store = moss_acquisition::grab::GrabStore::new(store.db());
        Handler {
            events: None,
            health: moss_acquisition::health::Health::new(store.db()),
            grabber: moss_acquisition::grab::Grabber::new(store.clone(), grab_store.clone(), waker),
            grab_store,
            blocklist: moss_acquisition::blocklist::Blocklist::new(store.db()),
            delays: moss_acquisition::delays::DelayStore::new(store.db()),
            rules: moss_acquisition::live_rules::LiveRules::default(),
            holds: None,
            searcher: moss_acquisition::search::Searcher::new(
                store.clone(),
                quality,
                indexer_http.clone(),
            ),
            store,
            indexer_http,
            client_http: moss_download::http_client(),
            scheduler: None,
            clients_changed: None,
            usenet: None,
        }
    }

    /// Attaches the built-in Usenet downloaders: grabs and items of built-in
    /// Usenet clients, their live state and pause, and applying client
    /// changes to them.
    pub fn with_usenet(
        mut self,
        usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    ) -> Handler {
        self.grabber = self.grabber.clone().with_usenet(Arc::clone(&usenet));
        self.usenet = Some(usenet);
        self
    }

    /// Starts `dependents=redownload` jobs on `scheduler`; without one such
    /// a request with files to remove fails.
    pub fn with_scheduler(mut self, scheduler: Arc<moss_jobs::tasks::Scheduler>) -> Handler {
        self.scheduler = Some(scheduler);
        self
    }

    /// Calls `changed` after a download client is created or updated (the
    /// scanner then forgets its remembered probe failures).
    pub fn with_clients_changed(mut self, changed: Arc<dyn Fn() + Send + Sync>) -> Handler {
        self.clients_changed = Some(changed);
        self
    }

    /// Tells `events` when an administrator removes a grab (requests follow
    /// their grab).
    pub fn with_events(mut self, events: Arc<dyn moss_acquisition::poll::GrabEvents>) -> Handler {
        self.events = Some(events);
        self
    }

    /// Judges releases with the limits in `rules`, and looks at the held
    /// releases again through it after a change of the delay profile.
    pub fn with_rules(mut self, rules: moss_acquisition::live_rules::LiveRules) -> Handler {
        self.searcher = self.searcher.with_rules(rules.clone());
        self.rules = rules;
        self
    }

    /// Shows and acts on the releases that wait in `holds`.
    pub fn with_holds(mut self, holds: moss_acquisition::holds::Holds) -> Handler {
        self.holds = Some(holds);
        self
    }

    /// Registers the routes on `mux`.
    pub fn routes(self, mux: &mut api::Mux) {
        api::routes(mux, Arc::new(self))
            .add("GET /api/v1/admin/indexers", Level::Admin, list_indexers)
            .add("POST /api/v1/admin/indexers", Level::Admin, create_indexer)
            .add("GET /api/v1/admin/indexers/{id}", Level::Admin, get_indexer)
            .add("PUT /api/v1/admin/indexers/{id}", Level::Admin, put_indexer)
            .add(
                "DELETE /api/v1/admin/indexers/{id}",
                Level::Admin,
                delete_indexer,
            )
            .add(
                "POST /api/v1/admin/indexers/{id}/resume",
                Level::Admin,
                resume_indexer,
            )
            .add(
                "POST /api/v1/admin/indexer-tests",
                Level::Admin,
                test_indexer,
            )
            .add(
                "GET /api/v1/admin/download-clients",
                Level::Admin,
                list_clients,
            )
            .add(
                "POST /api/v1/admin/download-clients",
                Level::Admin,
                create_client,
            )
            .add(
                "GET /api/v1/admin/download-clients/{id}",
                Level::Admin,
                get_client,
            )
            .add(
                "PUT /api/v1/admin/download-clients/{id}",
                Level::Admin,
                put_client,
            )
            .add(
                "DELETE /api/v1/admin/download-clients/{id}",
                Level::Admin,
                delete_client,
            )
            .add(
                "GET /api/v1/admin/download-clients/{id}/dependents",
                Level::Admin,
                client_dependents,
            )
            .add(
                "GET /api/v1/admin/download-clients/{id}/items",
                Level::Admin,
                client_items,
            )
            .add(
                "GET /api/v1/admin/downloaders",
                Level::Admin,
                downloader::list_downloaders,
            )
            .add(
                "GET /api/v1/admin/download-clients/{id}/live",
                Level::Admin,
                downloader::get_live,
            )
            .add(
                "PUT /api/v1/admin/download-clients/{id}/pause",
                Level::Admin,
                downloader::put_pause,
            )
            .add(
                "DELETE /api/v1/admin/download-clients/{id}/pause",
                Level::Admin,
                downloader::delete_pause,
            )
            .add(
                "DELETE /api/v1/admin/download-clients/{id}/jobs/{job}",
                Level::Admin,
                downloader::delete_job,
            )
            .add(
                "POST /api/v1/admin/download-client-tests",
                Level::Admin,
                test_client,
            )
            .add(
                "POST /api/v1/admin/release-searches",
                Level::Admin,
                searches::release_search,
            )
            .add("GET /api/v1/admin/grabs", Level::Admin, queue::list_grabs)
            .add("POST /api/v1/admin/grabs", Level::Admin, grabs::create_grab)
            .add(
                "GET /api/v1/admin/grabs/{id}",
                Level::Admin,
                queue::get_grab,
            )
            .add(
                "DELETE /api/v1/admin/grabs/{id}",
                Level::Admin,
                queue::delete_grab,
            )
            .add(
                "POST /api/v1/admin/grabs/{id}/pause",
                Level::Admin,
                queue::pause_grab,
            )
            .add(
                "POST /api/v1/admin/grabs/{id}/resume",
                Level::Admin,
                queue::resume_grab,
            )
            .add(
                "POST /api/v1/admin/grabs/{id}/import",
                Level::Admin,
                queue::retry_grab_import,
            )
            .add(
                "GET /api/v1/admin/download-queue",
                Level::Admin,
                queue::queue,
            )
            .add(
                "POST /api/v1/admin/held-releases/{id}/grab",
                Level::Admin,
                held::grab_held,
            )
            .add(
                "DELETE /api/v1/admin/held-releases/{id}",
                Level::Admin,
                held::delete_held,
            )
            .add(
                "GET /api/v1/admin/delay-profiles",
                Level::Admin,
                delays::list_delay_profiles,
            )
            .add(
                "PUT /api/v1/admin/delay-profiles/{id}",
                Level::Admin,
                delays::put_delay_profile,
            )
            .add(
                "GET /api/v1/admin/acquisition-defaults",
                Level::Admin,
                get_defaults,
            )
            .add(
                "PUT /api/v1/admin/acquisition-defaults",
                Level::Admin,
                put_defaults,
            )
            .add(
                "GET /api/v1/admin/library-profiles",
                Level::Admin,
                list_library_profiles,
            )
            .add(
                "GET /api/v1/admin/libraries/{id}/quality-profile",
                Level::Admin,
                get_library_profile,
            )
            .add(
                "PUT /api/v1/admin/libraries/{id}/quality-profile",
                Level::Admin,
                put_library_profile,
            )
            .add(
                "DELETE /api/v1/admin/libraries/{id}/quality-profile",
                Level::Admin,
                delete_library_profile,
            )
            .add(
                "GET /api/v1/admin/blocklist",
                Level::Admin,
                blocked::list_blocklist,
            )
            .add(
                "DELETE /api/v1/admin/blocklist/{id}",
                Level::Admin,
                blocked::delete_blocked,
            )
            .add(
                "POST /api/v1/admin/blocklist/delete",
                Level::Admin,
                blocked::delete_blocked_many,
            );
    }

    // --- indexers -----------------------------------------------------

    /// The state shown with an indexer: its pauses and its use of the
    /// current limit window.
    async fn status_of(
        &self,
        s: &StoredIndexer,
        status: Option<moss_acquisition::health::Status>,
    ) -> Result<StatusBody, Failure> {
        use moss_acquisition::health::{HitKind, PauseReason};
        let id = s.row.id.as_str();
        let settings = &s.row.settings;
        let now = Timestamp::now();
        let status = match status {
            Some(status) => status,
            None => self.health.status(id).await.map_err(Failure::internal)?,
        };
        let window = settings.limit_period.duration();
        let queries = self
            .health
            .usage(id, HitKind::Query, window, now)
            .await
            .map_err(Failure::internal)?;
        let grabs = self
            .health
            .usage(id, HitKind::Grab, window, now)
            .await
            .map_err(Failure::internal)?;
        let query_full = queries.left(settings.query_limit) == Some(0);
        let grab_full = grabs.left(settings.grab_limit) == Some(0);
        let (state, paused_until) = match status.paused(now) {
            Some((PauseReason::Failing, until)) => ("failing", Some(until)),
            Some((PauseReason::Limit, until)) => ("limited", Some(until)),
            None if query_full => ("query_limit", queries.frees_at),
            None => (
                if status.grabs_paused(now).is_some() {
                    "grabs_limited"
                } else if grab_full {
                    "grab_limit"
                } else {
                    "ok"
                },
                None,
            ),
        };
        let grabs_paused_until =
            status
                .grabs_paused(now)
                .or(if grab_full { grabs.frees_at } else { None });
        Ok(StatusBody {
            state,
            paused_until,
            grabs_paused_until,
            failures: status.failures,
            last_error: status.last_error,
            last_failure_at: status.last_failure_at,
            queries_used: queries.used,
            queries_free_at: queries.frees_at,
            grabs_used: grabs.used,
            grabs_free_at: grabs.frees_at,
        })
    }

    async fn indexer_response(
        &self,
        code: StatusCode,
        s: &StoredIndexer,
    ) -> Result<Response, Failure> {
        let status = self.status_of(s, None).await?;
        Ok(api::write_json(code, &indexer_body(s, status)))
    }

    /// Refuses a `download_client_id` that names no client, or a client of
    /// the other protocol.
    async fn check_pinned_client(&self, settings: &IndexerSettings) -> Result<(), Failure> {
        let Some(client_id) = settings.download_client_id.as_deref() else {
            return Ok(());
        };
        let refuse = |message: String| -> Failure {
            api::Invalid::new(
                "download_client_id",
                api::Expected::String,
                api::Got::Invalid,
            )
            .error(moss_acquisition::codes::INVALID_INDEXER, message)
            .into()
        };
        match self.store.get_client(client_id).await {
            Ok(client) => {
                let wanted = settings.indexer_kind().protocol();
                if client.settings.client_kind().protocol() != wanted {
                    return Err(refuse(format!(
                        "{} does not take {} releases",
                        client.settings.name,
                        protocol_key(wanted)
                    )));
                }
                Ok(())
            }
            Err(Error::NotFound) => Err(refuse("no download client has that id".into())),
            Err(e) => Err(Failure::internal(e)),
        }
    }

    // --- download clients ---------------------------------------------

    /// Before client `id` loses source `gone`: 409 `client_has_dependents`
    /// when something depends on it and `choice` is not set; for
    /// `redownload`, the files to remove (listed now, before the change).
    async fn dependents_plan(
        &self,
        id: &str,
        gone: Option<&stream_sources::Source>,
        choice: Option<Dependents>,
    ) -> Result<Option<moss_acquisition::client_redownload::Plan>, Failure> {
        let db = self.store.db();
        let counts = stream_sources::dependents(&db, id, gone)
            .await
            .map_err(Failure::internal)?;
        if !counts.any() {
            return Ok(None);
        }
        match choice {
            None => Err(api::conflict(
                crate::codes::CLIENT_HAS_DEPENDENTS,
                format!(
                    "{} library files stream from this download client; \
                     set dependents to keep or redownload",
                    counts.files
                ),
            )
            .with_details(counts)
            .into()),
            Some(Dependents::Keep) => Ok(None),
            Some(Dependents::Redownload) => {
                let Some(gone) = gone else { return Ok(None) };
                let files = stream_sources::files(&db, gone)
                    .await
                    .map_err(Failure::internal)?;
                if files.is_empty() {
                    return Ok(None);
                }
                if self.scheduler.is_none() {
                    return Err(Failure::internal(std::io::Error::other(
                        "no scheduler runs the redownload job",
                    )));
                }
                Ok(Some(moss_acquisition::client_redownload::Plan {
                    client_id: id.to_string(),
                    files,
                }))
            }
        }
    }

    /// Moves the stream files of deleted client `id` to the client that
    /// serves them now ([`moss_acquisition::downloaders::serving`]), or to none
    /// when no client can. The delete is saved by now, so a failure here is
    /// logged: a file whose client is gone is served the same way.
    async fn move_stream_files(&self, id: &str) {
        let db = self.store.db();
        let to = match moss_acquisition::downloaders::on_demand_clients(&db).await {
            Ok(clients) => {
                moss_acquisition::downloaders::serving(&clients, None).map(|c| c.id.clone())
            }
            Err(e) => {
                tracing::warn!(client = %id, error = %e, "cannot move the stream files of a deleted client");
                return;
            }
        };
        if let Err(e) =
            moss_vodengine::storage::stream_sources::move_client(&db, id, to.as_deref()).await
        {
            tracing::warn!(client = %id, error = %e, "cannot move the stream files of a deleted client");
        }
    }

    /// After client `id` lost source `gone`: starts the redownload job of `plan`.
    /// The torrent engine serves the whole process and keeps running. The
    /// client change is saved by now, so a failure here is logged.
    async fn source_gone(
        &self,
        id: &str,
        gone: Option<stream_sources::Source>,
        plan: Option<moss_acquisition::client_redownload::Plan>,
        created_by: &str,
    ) {
        if matches!(&gone, Some(stream_sources::Source::Torrent)) {
            tracing::info!(client = %id, "the last built-in torrent client is gone; the torrent engine keeps running until restart");
        }
        if let (Some(plan), Some(scheduler)) = (plan, &self.scheduler) {
            if let Err(e) =
                moss_acquisition::client_redownload::start(scheduler, &plan, created_by).await
            {
                tracing::warn!(client = %id, error = %e, "cannot start the redownload of a removed source");
            }
        }
    }

    /// Brings the built-in downloaders in step with the stored clients
    /// ([`moss_acquisition::downloaders::sync`]). The change is saved by
    /// now, so a failure here is logged.
    async fn sync_downloaders(&self) {
        let Some(usenet) = &self.usenet else { return };
        if let Err(e) = moss_acquisition::downloaders::sync(&self.store.db(), usenet).await {
            tracing::warn!(error = %e, "downloaders: cannot apply the download clients");
        }
    }

    /// 409 `torrent_client_exists` when a built-in torrent client other than
    /// `id` exists: the process has one torrent engine.
    async fn refuse_second_torrent(
        &self,
        settings: &ClientSettings,
        id: &str,
    ) -> Result<(), Failure> {
        if settings.client_kind() != moss_download::ClientKind::BuiltinTorrent {
            return Ok(());
        }
        let clients = self
            .store
            .list_clients()
            .await
            .map_err(map_error(CLIENT_TAKEN))?;
        if clients.iter().any(|c| {
            c.id != id && c.settings.client_kind() == moss_download::ClientKind::BuiltinTorrent
        }) {
            return Err(api::conflict(
                crate::codes::TORRENT_CLIENT_EXISTS,
                "there is a built-in torrent client already; kownip runs one torrent engine",
            )
            .into());
        }
        Ok(())
    }

    /// 409 `client_in_use` when indexers or open requests send their
    /// downloads to client `id`: a delete, or a change of its protocol,
    /// would make their grabs fail.
    async fn refuse_pinned(&self, id: &str, why: &str) -> Result<(), Failure> {
        let indexers: Vec<serde_json::Value> = self
            .store
            .list_indexers()
            .await
            .map_err(map_error(CLIENT_TAKEN))?
            .into_iter()
            .filter(|i| i.row.settings.download_client_id.as_deref() == Some(id))
            .map(|i| json!({ "id": i.row.id, "name": i.row.settings.name }))
            .collect();
        let requests = moss_acquisition::requests::requests_pinning(&self.store.db(), id)
            .await
            .map_err(Failure::internal)?;
        if indexers.is_empty() && requests.is_empty() {
            return Ok(());
        }
        Err(api::conflict(
            crate::codes::CLIENT_IN_USE,
            format!(
                "indexers ({}) or open requests ({}) send their downloads to this client; {why}",
                indexers.len(),
                requests.len()
            ),
        )
        .with_details(json!({ "indexers": indexers, "requests": requests }))
        .into())
    }

    fn notify_clients_changed(&self) {
        if let Some(changed) = &self.clients_changed {
            changed();
        }
    }

    // --- library default profiles -------------------------------------
}

async fn list_indexers(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let stored = h
        .store
        .list_indexers()
        .await
        .map_err(map_error(INDEXER_TAKEN))?;
    let mut statuses = h.health.statuses().await.map_err(Failure::internal)?;
    let mut bodies = Vec::with_capacity(stored.len());
    for s in &stored {
        let status = statuses.remove(&s.row.id).unwrap_or_default();
        bodies.push(h.status_of(s, Some(status)).await?);
    }
    let items: Vec<IndexerBody> = stored
        .iter()
        .zip(bodies)
        .map(|(s, status)| indexer_body(s, status))
        .collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

async fn create_indexer(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let input: IndexerInput = api::decode_json(request).await?;
    let (settings, secret) = input.check()?;
    h.check_pinned_client(&settings).await?;
    let base_local = h.indexer_http.base_is_local(&settings.base_url).await;
    let stored = h
        .store
        .create_indexer(
            &moss_catalog::new_id(),
            &settings,
            &secret.unwrap_or_default(),
            base_local,
            Timestamp::now(),
        )
        .await
        .map_err(map_error(INDEXER_TAKEN))?;
    h.indexer_response(StatusCode::CREATED, &stored).await
}

async fn get_indexer(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let stored =
        h.store
            .get_indexer(&id)
            .await
            .map_err(lookup_error("indexer", &id, INDEXER_TAKEN))?;
    h.indexer_response(StatusCode::OK, &stored).await
}

async fn put_indexer(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let input: IndexerInput = api::decode_json(request).await?;
    let (settings, secret) = input.check()?;
    h.check_pinned_client(&settings).await?;
    let base_local = h.indexer_http.base_is_local(&settings.base_url).await;
    let stored = h
        .store
        .update_indexer(
            &id,
            &settings,
            secret.as_ref(),
            base_local,
            Timestamp::now(),
        )
        .await
        .map_err(lookup_error("indexer", &id, INDEXER_TAKEN))?;
    h.indexer_response(StatusCode::OK, &stored).await
}

async fn delete_indexer(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    h.store
        .delete_indexer(&id)
        .await
        .map_err(lookup_error("indexer", &id, INDEXER_TAKEN))?;
    Ok(no_content())
}

/// Clears the indexer's pauses and failure count, and its cached
/// results, so the next search asks it.
async fn resume_indexer(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let stored =
        h.store
            .get_indexer(&id)
            .await
            .map_err(lookup_error("indexer", &id, INDEXER_TAKEN))?;
    h.health.resume(&id).await.map_err(Failure::internal)?;
    h.health.clear_cache(&id).await.map_err(Failure::internal)?;
    h.indexer_response(StatusCode::OK, &stored).await
}

async fn test_indexer(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let input: IndexerInput = api::decode_json(request).await?;
    let (settings, secret) = input.check()?;
    let saved = match input.id.as_deref() {
        Some(id) => Some(h.store.get_indexer(id).await.map_err(lookup_error(
            "indexer",
            id,
            INDEXER_TAKEN,
        ))?),
        None => None,
    };
    // A saved key goes only to the address it was saved with.
    let secret = match (secret, &saved) {
        (Some(secret), _) => secret,
        (None, Some(saved)) => saved
            .row
            .kept_secret(&settings)
            .map_err(|e| Failure::from(e.error()))?,
        (None, None) => Secret::default(),
    };
    // Decided afresh: a test is how an admin allows a base whose name now
    // points to the local network.
    let base_local = h.indexer_http.base_is_local(&settings.base_url).await;
    if let Some(saved) = saved
        .as_ref()
        .filter(|s| s.row.settings.base_url == settings.base_url)
    {
        h.store
            .set_base_local(&saved.row.id, base_local)
            .await
            .map_err(map_error(INDEXER_TAKEN))?;
    }
    let feed = settings.feed(&secret, base_local == Some(true));
    match test_feed(&h.indexer_http, &feed).await {
        Ok(caps) => {
            // Keep the caps when they belong to the saved indexer as it
            // is stored (same server and key).
            if let Some(saved) = &saved {
                let s = &saved.row.settings;
                if s.base_url == settings.base_url
                    && s.api_path == settings.api_path
                    && s.kind == settings.kind
                    && saved.row.secret == secret
                {
                    h.store
                        .set_caps(&saved.row.id, &caps)
                        .await
                        .map_err(map_error(INDEXER_TAKEN))?;
                    // It answered: it is not failing or limited now.
                    h.health
                        .resume(&saved.row.id)
                        .await
                        .map_err(Failure::internal)?;
                }
            }
            Ok(api::write_json(
                StatusCode::OK,
                &json!({ "ok": true, "caps": caps }),
            ))
        }
        Err(e) => Ok(api::write_json(
            StatusCode::OK,
            &json!({ "ok": false, "error": indexer_problem(&e) }),
        )),
    }
}

/// Asks `feed` for its caps, then reads its newest page. Caps need no API
/// key (the Newznab spec, and most Torznab servers), so a wrong or missing
/// key shows only on the second call: without it a test passed and every
/// search then failed.
async fn test_feed(http: &indexer::Outbound, feed: &indexer::Feed) -> Result<Caps, FetchError> {
    let caps = indexer::fetch_caps(http, feed).await?;
    let mut calls = 0;
    indexer::fetch_results(http, feed, &caps, &indexer::Query::Recent, 1, &mut calls).await?;
    Ok(caps)
}

async fn list_clients(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let stored = h
        .store
        .list_clients()
        .await
        .map_err(map_error(CLIENT_TAKEN))?;
    let items: Vec<ClientBody> = stored.iter().map(client_body).collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

async fn create_client(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let input: ClientInput = api::decode_json(request).await?;
    let id = moss_catalog::new_id();
    let (settings, secret) = input.check(None)?;
    h.refuse_second_torrent(&settings, &id).await?;
    let stored = h
        .store
        .create_client(
            &id,
            &settings,
            &secret.unwrap_or_default(),
            Timestamp::now(),
        )
        .await
        .map_err(map_error(CLIENT_TAKEN))?;
    h.sync_downloaders().await;
    h.notify_clients_changed();
    Ok(api::write_json(StatusCode::CREATED, &client_body(&stored)))
}

async fn get_client(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let stored = h.store.get_client(&id).await.map_err(lookup_error(
        "download client",
        &id,
        CLIENT_TAKEN,
    ))?;
    Ok(api::write_json(StatusCode::OK, &client_body(&stored)))
}

async fn put_client(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let choice = Dependents::of(&request)?;
    let input: ClientInput = api::decode_json(request).await?;
    let clients = h
        .store
        .list_clients()
        .await
        .map_err(map_error(CLIENT_TAKEN))?;
    let Some(before) = clients.iter().find(|c| c.id == id).cloned() else {
        return Err(lookup_error("download client", &id, CLIENT_TAKEN)(
            Error::NotFound,
        ));
    };
    let (settings, secret) = input.check(Some(&before))?;
    if secret.is_none() {
        // Refused before anything is planned; the store checks it again
        // against the row it writes over.
        before
            .kept_secret(&settings)
            .map_err(|e| Failure::from(e.error()))?;
    }
    h.refuse_second_torrent(&settings, &id).await?;
    let before = Some(before);
    if before
        .as_ref()
        .is_some_and(|b| b.settings.client_kind().protocol() != settings.client_kind().protocol())
    {
        h.refuse_pinned(
            &id,
            "they need the client's protocol; set them to another client first",
        )
        .await?;
    }
    let gone = before.as_ref().and_then(|b| {
        let after = Stored {
            settings: settings.clone(),
            secret: secret.clone().unwrap_or_else(|| b.secret.clone()),
            secret_unreadable: secret.is_none() && b.secret_unreadable,
            ..b.clone()
        };
        stream_sources::gone_on_update(&clients, &id, &after)
    });
    let plan = h.dependents_plan(&id, gone.as_ref(), choice).await?;
    let stored = h
        .store
        .update_client(&id, &settings, secret.as_ref(), Timestamp::now())
        .await
        .map_err(lookup_error("download client", &id, CLIENT_TAKEN))?;
    h.sync_downloaders().await;
    h.source_gone(&id, gone, plan, &user.id).await;
    h.notify_clients_changed();
    // A stream client reads from other providers now: suspect and
    // inconclusive files start over.
    let providers = |s: &ClientSettings| {
        let mut p: Vec<(String, u16, String)> = s
            .enabled_accounts()
            .iter()
            .map(|a| (a.host.clone(), a.port, a.username.clone()))
            .collect();
        p.sort();
        p
    };
    let moved = before.is_some_and(|b| {
        stored.settings.usenet_on_demand() && providers(&b.settings) != providers(&stored.settings)
    });
    if moved {
        let db = h.store.db();
        if let Err(e) =
            moss_acquisition::usenet_health::provider_changed(&db, Timestamp::now().0).await
        {
            tracing::warn!(error = %e, "usenet health: cannot reset after a provider change");
        }
    }
    Ok(api::write_json(StatusCode::OK, &client_body(&stored)))
}

async fn delete_client(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let choice = Dependents::of(&request)?;
    let clients = h
        .store
        .list_clients()
        .await
        .map_err(map_error(CLIENT_TAKEN))?;
    let before = clients.iter().find(|c| c.id == id).cloned();
    if before.is_some() {
        h.refuse_pinned(&id, "set them to another client first")
            .await?;
    }
    let gone = stream_sources::gone_on_delete(&clients, &id);
    let plan = h.dependents_plan(&id, gone.as_ref(), choice).await?;
    h.store
        .delete_client(&id)
        .await
        .map_err(lookup_error("download client", &id, CLIENT_TAKEN))?;
    // Its stream files go to the client that serves them from now on.
    if before.is_some() {
        h.move_stream_files(&id).await;
    }
    h.sync_downloaders().await;
    h.source_gone(&id, gone, plan, &user.id).await;
    Ok(no_content())
}

async fn client_dependents(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let clients = h
        .store
        .list_clients()
        .await
        .map_err(map_error(CLIENT_TAKEN))?;
    if !clients.iter().any(|c| c.id == id) {
        return Err(lookup_error("download client", &id, CLIENT_TAKEN)(
            Error::NotFound,
        ));
    }
    let gone = stream_sources::gone_on_delete(&clients, &id);
    let counts = stream_sources::dependents(&h.store.db(), &id, gone.as_ref())
        .await
        .map_err(Failure::internal)?;
    Ok(api::write_json(StatusCode::OK, &counts))
}

async fn client_items(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let stored = h.store.get_client(&id).await.map_err(lookup_error(
        "download client",
        &id,
        CLIENT_TAKEN,
    ))?;
    let connection = stored.connection();
    let client = moss_download::build_with(
        stored.settings.client_kind(),
        connection,
        h.client_http.clone(),
        h.usenet.as_ref(),
    );
    let items: Vec<DownloadItem> = client.items().await.map_err(|e| {
        let problem = client_problem(&e);
        Failure::from(
            api::Error::new(crate::codes::DOWNLOAD_CLIENT_ERROR, problem.message.clone())
                .with_details(json!({ "reason": problem.code })),
        )
    })?;
    let mappings = &stored.settings.path_mappings;
    let body: Vec<ItemBody> = items
        .iter()
        .map(|i| ItemBody {
            id: &i.id,
            title: &i.title,
            category: &i.category,
            status: i.status,
            total_bytes: i.total_bytes,
            remaining_bytes: i.remaining_bytes,
            eta_seconds: i.eta.map(|d| d.as_secs()),
            output_path: i.output_path.as_deref(),
            local_path: i.output_path.as_deref().map(|p| map_path(mappings, p)),
            message: i.message.as_deref(),
            seeding: i.seeding,
            step: i.step.as_deref(),
            step_percent: i.step_percent,
        })
        .collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": body })))
}

async fn test_client(State(h): State<Arc<Handler>>, request: Request) -> Result<Response, Failure> {
    let input: ClientInput = api::decode_json(request).await?;
    let saved = match input.id.as_deref() {
        Some(id) => Some(h.store.get_client(id).await.map_err(lookup_error(
            "download client",
            id,
            CLIENT_TAKEN,
        ))?),
        None => None,
    };
    let (settings, secret) = input.check(saved.as_ref())?;
    // A saved secret goes only to the address it was saved with.
    let secret = match (secret, &saved) {
        (Some(secret), _) => secret,
        (None, Some(saved)) => saved
            .kept_secret(&settings)
            .map_err(|e| Failure::from(e.error()))?,
        (None, None) => Secret::default(),
    };
    let id = saved.as_ref().map_or("test", |s| s.id.as_str());
    let connection = settings.connection(id, &secret, Timestamp::now());
    let client = moss_download::build_with(
        settings.client_kind(),
        connection,
        h.client_http.clone(),
        h.usenet.as_ref(),
    );
    let status = match client.test().await {
        Ok(status) => status,
        Err(e) => {
            return Ok(api::write_json(
                StatusCode::OK,
                &json!({ "ok": false, "error": client_problem(&e) }),
            ))
        }
    };
    // The mappings sent, saved or not.
    let mut dirs = Vec::new();
    for remote in &status.output_dirs {
        let local = map_path(&settings.path_mappings, remote);
        let readable = readable_dir(&local).await;
        dirs.push(json!({ "remote": remote, "local": local, "readable": readable }));
    }
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "ok": true, "version": status.version, "output_dirs": dirs }),
    ))
}

/// The stored defaults, as `GET /admin/acquisition-defaults` answers them.
async fn defaults_body(h: &Handler) -> Result<serde_json::Value, Failure> {
    let quality = moss_acquisition::quality::Store::new(h.store.db());
    let profile = quality.default_profile().await.map_err(Failure::internal)?;
    let movies = h
        .store
        .default_library("movies")
        .await
        .map_err(Failure::internal)?;
    let shows = h
        .store
        .default_library("shows")
        .await
        .map_err(Failure::internal)?;
    Ok(json!({
        "profile_id": profile,
        "movies_library_id": movies,
        "shows_library_id": shows,
    }))
}

async fn get_defaults(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    Ok(api::write_json(StatusCode::OK, &defaults_body(&h).await?))
}

/// Sets the defaults the body names. A field left out keeps its value. The
/// default profile cannot be cleared (a title or request that names no
/// profile needs one); a default library can (`null`).
async fn put_defaults(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        #[serde(default)]
        profile_id: Option<String>,
        #[serde(default, deserialize_with = "present")]
        movies_library_id: Option<Option<String>>,
        #[serde(default, deserialize_with = "present")]
        shows_library_id: Option<Option<String>>,
    }
    fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
        Ok(Some(serde::Deserialize::deserialize(d)?))
    }
    let body: Body = api::decode_json(request).await?;
    if let Some(profile) = body.profile_id.as_deref().map(str::trim) {
        moss_acquisition::quality::Store::new(h.store.db())
            .set_default_profile(profile)
            .await
            .map_err(|e| match e {
                moss_acquisition::quality::Error::NotFound => {
                    Failure::from(api::not_found("profile", profile, "no such profile"))
                }
                other => Failure::internal(other),
            })?;
    }
    for (kind, field, value) in [
        ("movies", "movies_library_id", &body.movies_library_id),
        ("shows", "shows_library_id", &body.shows_library_id),
    ] {
        let Some(value) = value else { continue };
        let id = value.as_deref().map(str::trim).filter(|v| !v.is_empty());
        h.store
            .set_default_library(kind, id)
            .await
            .map_err(|e| match e {
                Error::NotFound => Failure::from(api::not_found(
                    "library",
                    id.unwrap_or_default(),
                    "no such library",
                )),
                Error::WrongKind => Failure::from(
                    api::bad_request(
                        moss_acquisition::codes::INVALID_REQUEST,
                        format!("{field} must name a {kind} library"),
                    )
                    .with_details(json!({ "field": field })),
                ),
                other => Failure::internal(other),
            })?;
    }
    Ok(api::write_json(StatusCode::OK, &defaults_body(&h).await?))
}

async fn list_library_profiles(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let items: Vec<serde_json::Value> = h
        .store
        .library_profiles()
        .await
        .map_err(Failure::internal)?
        .into_iter()
        .map(|(library_id, profile_id)| json!({ "library_id": library_id, "profile_id": profile_id }))
        .collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

async fn get_library_profile(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    h.store
        .known_library(&id)
        .await
        .map_err(missing("library", &id))?;
    let profile = h
        .store
        .library_profile(&id)
        .await
        .map_err(Failure::internal)?;
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "profile_id": profile }),
    ))
}

async fn put_library_profile(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        #[serde(default)]
        profile_id: String,
    }
    let body: Body = api::decode_json(request).await?;
    let profile = body.profile_id.trim().to_string();
    if profile.is_empty() {
        return Err(
            api::Invalid::new("profile_id", api::Expected::String, api::Got::Missing)
                .error(
                    moss_acquisition::codes::INVALID_REQUEST,
                    "profile_id is required",
                )
                .into(),
        );
    }
    h.store
        .set_library_profile(&id, &profile)
        .await
        .map_err(|e| match e {
            Error::NotFound => Failure::from(api::not_found(
                "library or profile",
                &id,
                "no such library or profile",
            )),
            other => Failure::internal(other),
        })?;
    Ok(api::write_json(
        StatusCode::OK,
        &json!({ "profile_id": profile }),
    ))
}

async fn delete_library_profile(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    h.store
        .known_library(&id)
        .await
        .map_err(missing("library", &id))?;
    h.store
        .clear_library_profile(&id)
        .await
        .map_err(Failure::internal)?;
    Ok(no_content())
}

/// Whether moss can list `path` as a folder.
async fn readable_dir(path: &str) -> bool {
    tokio::fs::read_dir(path).await.is_ok()
}

pub(super) fn no_content() -> Response {
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
}

#[cfg(test)]
mod client_dependents_tests;
#[cfg(test)]
mod downloader_tests;
#[cfg(test)]
mod mock_indexer_tests;
#[cfg(test)]
mod tests;
