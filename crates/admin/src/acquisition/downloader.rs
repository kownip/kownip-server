//! The built-in downloaders, one per built-in client:
//!
//! - `GET /api/v1/admin/downloaders`: a brief live state of each, for the Clients
//!   list, which asks every couple of seconds.
//! - `GET /api/v1/admin/download-clients/{id}/live`: the full state of one, for its
//!   own page.
//! - `PUT`, `DELETE /api/v1/admin/download-clients/{id}/pause`: the pause of a
//!   downloader in `download` mode.
//!
//! - `DELETE /api/v1/admin/download-clients/{id}/jobs/{job}`: removes a job another
//!   app added. kownip's own are removed with their grabs (`queue.rs`).
//!
//! The pause is kept in the client's stored settings, the one place that says what
//! the downloader is held to. A change reaches the running downloader in the same
//! request, after the write: [`moss_acquisition::downloaders::sync`] reads the pause
//! back and tells the engine, as the start does. A timed pause ends in the engine by
//! itself; the stored one reads as over from its end ([`Pause::at`]) and is cleared
//! at the next sync.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;
use serde_json::json;

use super::{lookup_error, Handler, CLIENT_TAKEN};
use moss_acquisition::clients::downloader::{Pause, PauseInput};
use moss_acquisition::clients::model::{ClientSettings, Mode};
use moss_acquisition::clients::store::Stored;
use moss_acquisition::outside_jobs;
use moss_download::engine_torrent::{self, TorrentSnapshot, TorrentState};
use moss_download::engine_usenet::{DiskState, JobState, Level, ServerState, UsenetSnapshot};
use moss_download::ClientKind;
use moss_platform::api::{self, Failure};
use moss_platform::timestamp::Timestamp;

#[derive(Serialize)]
pub(super) struct UsenetBody {
    kind: &'static str,
    client_id: String,
    mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_at: Option<Option<Timestamp>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_limit_bytes_per_second: Option<Option<u64>>,
    rate_bytes_per_second: u64,
    rate_history: Vec<u64>,
    remaining_bytes: u64,
    eta_seconds: Option<u64>,
    working_folder: String,
    free_bytes: Option<u64>,
    activity: ActivityBody,
    streams: Vec<StreamBody>,
    cache: CacheBody,
    accounts: Vec<AccountBody>,
    jobs: Vec<JobBody>,
    warnings: Vec<WarningBody>,
}

#[derive(Serialize)]
struct ActivityBody {
    streams: usize,
    downloads: usize,
}

/// One open playback stream.
#[derive(Serialize)]
struct StreamBody {
    file_id: String,
    name: String,
    opened_at: Timestamp,
    bytes_read: u64,
    rate_bytes_per_second: u64,
    readers: usize,
}

#[derive(Serialize)]
struct CacheBody {
    used_bytes: u64,
    capacity_bytes: u64,
    hits: u64,
    misses: u64,
    disk: DiskCacheBody,
}

#[derive(Serialize)]
struct DiskCacheBody {
    state: &'static str,
    used_bytes: u64,
    capacity_bytes: u64,
    hits: u64,
}

#[derive(Serialize)]
struct AccountBody {
    id: String,
    name: String,
    host: String,
    port: u16,
    tls: bool,
    username: String,
    priority: u32,
    state: &'static str,
    connections: ConnectionsBody,
    rate_bytes_per_second: u64,
    articles: ArticlesBody,
    bytes: u64,
    error: Option<String>,
    error_at: Option<Timestamp>,
}

#[derive(Serialize)]
struct ConnectionsBody {
    open: usize,
    busy: usize,
    connecting: usize,
    limit: usize,
}

#[derive(Serialize)]
struct ArticlesBody {
    ok: u64,
    missing: u64,
    failed: u64,
}

#[derive(Serialize)]
struct JobBody {
    id: String,
    client_id: Option<String>,
    grab_id: Option<String>,
    outside: bool,
    name: String,
    category: String,
    state: &'static str,
    step: Option<String>,
    step_percent: Option<u32>,
    total_bytes: Option<u64>,
    remaining_bytes: Option<u64>,
    rate_bytes_per_second: Option<u64>,
    eta_seconds: Option<u64>,
    articles: JobArticlesBody,
    message: Option<String>,
    added_at: Timestamp,
    finished_at: Option<Timestamp>,
}

#[derive(Serialize)]
struct JobArticlesBody {
    done: u64,
    missing: u64,
}

#[derive(Serialize)]
struct WarningBody {
    at: Timestamp,
    level: &'static str,
    /// The account's id.
    account: Option<String>,
    job: Option<String>,
    text: String,
    repeats: u32,
}

#[derive(Serialize)]
struct TorrentBody {
    kind: &'static str,
    client_id: String,
    mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_at: Option<Option<Timestamp>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_limit_bytes_per_second: Option<Option<u64>>,
    rate_bytes_per_second: u64,
    upload_bytes_per_second: u64,
    torrents: Vec<TorrentJobBody>,
}

#[derive(Serialize)]
struct TorrentJobBody {
    id: String,
    client_id: Option<String>,
    grab_id: Option<String>,
    name: String,
    state: &'static str,
    progress_percent: u32,
    total_bytes: Option<u64>,
    done_bytes: Option<u64>,
    rate_bytes_per_second: u64,
    upload_bytes_per_second: u64,
    peers: u32,
    ratio: Option<f64>,
    eta_seconds: Option<u64>,
    message: Option<String>,
}

/// One downloader in the Clients list.
#[derive(Serialize)]
struct SummaryBody {
    client_id: String,
    kind: &'static str,
    mode: Mode,
    state: &'static str,
    rate_bytes_per_second: u64,
    queue: usize,
    streams: usize,
    connections: Option<SummaryConnections>,
    error: Option<String>,
}

#[derive(Serialize)]
struct SummaryConnections {
    open: usize,
    busy: usize,
    limit: usize,
}

fn timestamp(at: SystemTime) -> Timestamp {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => Timestamp(i64::try_from(d.as_millis()).unwrap_or(i64::MAX)),
        Err(e) => Timestamp(-i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX)),
    }
}

/// The grab that follows a job, and the client it went to.
pub(super) struct Followed {
    pub(super) grab_id: String,
    pub(super) client_id: Option<String>,
}

/// The pause fields of a downloader body: there in `download` mode only.
type PauseFields = (Option<bool>, Option<Option<Timestamp>>, Option<Option<u64>>);

fn pause_fields(client: &Stored<ClientSettings>) -> PauseFields {
    let s = &client.settings;
    if !s.pausable() {
        return (None, None, None);
    }
    let pause = s.pause(Timestamp::now());
    (
        Some(pause.paused()),
        Some(pause.resume_at()),
        Some(s.speed_limit_bytes_per_second),
    )
}

/// The body of Usenet client `client` from its downloader's `snapshot`. Every
/// account is listed, in priority order: one the downloader does not run (it or the
/// client is switched off) is `disabled`. `outside` has the jobs other apps added.
pub(super) fn usenet_body(
    client: &Stored<ClientSettings>,
    snapshot: UsenetSnapshot,
    grabs: &HashMap<String, Followed>,
    outside: &HashSet<String>,
) -> UsenetBody {
    let s = &client.settings;
    let mut accounts: Vec<&moss_acquisition::clients::model::Account> = s.accounts.iter().collect();
    accounts.sort_by_key(|a| a.priority);
    let accounts: Vec<AccountBody> = accounts
        .into_iter()
        .map(|account| {
            let running = snapshot.servers.iter().find(|r| r.id == account.id);
            match running {
                Some(server) if s.enabled && account.enabled => AccountBody {
                    id: account.id.clone(),
                    name: account.name.clone(),
                    host: server.host.clone(),
                    port: server.port,
                    tls: server.tls,
                    username: server.username.clone(),
                    priority: server.priority,
                    state: match server.state {
                        ServerState::Connected => "connected",
                        ServerState::Connecting => "connecting",
                        ServerState::Idle => "idle",
                        ServerState::Error => "error",
                    },
                    connections: ConnectionsBody {
                        open: server.connections.open,
                        busy: server.connections.busy,
                        connecting: server.connections.connecting,
                        limit: server.connections.limit,
                    },
                    rate_bytes_per_second: server.rate_bytes_per_second,
                    articles: ArticlesBody {
                        ok: server.articles.ok,
                        missing: server.articles.missing,
                        failed: server.articles.failed,
                    },
                    bytes: server.bytes,
                    error: server.error.clone(),
                    error_at: server.error_at.map(timestamp),
                },
                _ => AccountBody {
                    id: account.id.clone(),
                    name: account.name.clone(),
                    host: account.host.clone(),
                    port: account.port,
                    tls: account.use_tls,
                    username: account.username.clone(),
                    priority: u32::from(account.priority),
                    state: if s.enabled && account.enabled {
                        "idle"
                    } else {
                        "disabled"
                    },
                    connections: ConnectionsBody {
                        open: 0,
                        busy: 0,
                        connecting: 0,
                        limit: account.connections as usize,
                    },
                    rate_bytes_per_second: 0,
                    articles: ArticlesBody {
                        ok: 0,
                        missing: 0,
                        failed: 0,
                    },
                    bytes: 0,
                    error: None,
                    error_at: None,
                },
            }
        })
        .collect();

    let jobs = snapshot
        .jobs
        .into_iter()
        .map(|job| {
            let followed = grabs.get(&job.id);
            JobBody {
                client_id: followed.and_then(|f| f.client_id.clone()),
                grab_id: followed.map(|f| f.grab_id.clone()),
                outside: outside.contains(&job.id),
                id: job.id,
                name: job.name,
                category: job.category,
                state: match job.state {
                    JobState::Waiting => "waiting",
                    JobState::Checking => "checking",
                    JobState::Downloading => "downloading",
                    JobState::Completed => "completed",
                    JobState::Failed => "failed",
                },
                step: job.step,
                step_percent: job.step_percent,
                total_bytes: job.total_bytes,
                remaining_bytes: job.remaining_bytes,
                rate_bytes_per_second: job.rate_bytes_per_second,
                eta_seconds: job.eta_seconds,
                articles: JobArticlesBody {
                    done: job.articles_done,
                    missing: job.articles_missing,
                },
                message: job.message,
                added_at: timestamp(job.added_at),
                finished_at: job.finished_at.map(timestamp),
            }
        })
        .collect();

    let warnings = snapshot
        .warnings
        .into_iter()
        .map(|w| WarningBody {
            at: timestamp(w.at),
            level: match w.level {
                Level::Warning => "warning",
                Level::Error => "error",
            },
            account: w.server,
            job: w.job,
            text: w.text,
            repeats: w.repeats,
        })
        .collect();

    let (paused, resume_at, speed_limit_bytes_per_second) = pause_fields(client);
    UsenetBody {
        kind: "usenet",
        client_id: client.id.clone(),
        mode: s.builtin_mode().unwrap_or_default(),
        paused,
        resume_at,
        speed_limit_bytes_per_second,
        rate_bytes_per_second: snapshot.rate_bytes_per_second,
        rate_history: snapshot.rate_history,
        remaining_bytes: snapshot.remaining_bytes,
        eta_seconds: snapshot.eta_seconds,
        working_folder: snapshot.working_folder.display().to_string(),
        free_bytes: snapshot.free_bytes,
        activity: ActivityBody {
            streams: snapshot.streams,
            downloads: snapshot.downloads,
        },
        streams: snapshot
            .open_streams
            .into_iter()
            .map(|s| StreamBody {
                file_id: s.file_id,
                name: s.name,
                opened_at: timestamp(s.opened_at),
                bytes_read: s.bytes_read,
                rate_bytes_per_second: s.rate_bytes_per_second,
                readers: s.readers,
            })
            .collect(),
        cache: CacheBody {
            used_bytes: snapshot.cache.used_bytes,
            capacity_bytes: snapshot.cache.capacity_bytes,
            hits: snapshot.cache.hits,
            misses: snapshot.cache.misses,
            disk: DiskCacheBody {
                state: match snapshot.cache.disk.state {
                    DiskState::Off => "off",
                    DiskState::On => "on",
                    DiskState::NoSpace => "no_space",
                    DiskState::Failed => "failed",
                },
                used_bytes: snapshot.cache.disk.used_bytes,
                capacity_bytes: snapshot.cache.disk.limit_bytes,
                hits: snapshot.cache.disk.hits,
            },
        },
        accounts,
        jobs,
        warnings,
    }
}

fn torrent_body(
    client: &Stored<ClientSettings>,
    snapshot: TorrentSnapshot,
    grabs: &HashMap<String, Followed>,
) -> TorrentBody {
    let (paused, resume_at, speed_limit_bytes_per_second) = pause_fields(client);
    TorrentBody {
        kind: "torrent",
        client_id: client.id.clone(),
        mode: client.settings.builtin_mode().unwrap_or_default(),
        paused,
        resume_at,
        speed_limit_bytes_per_second,
        rate_bytes_per_second: snapshot.rate_bytes_per_second,
        upload_bytes_per_second: snapshot.upload_bytes_per_second,
        torrents: snapshot
            .torrents
            .into_iter()
            .map(|t| {
                let followed = grabs.get(&t.id.to_ascii_lowercase());
                TorrentJobBody {
                    client_id: followed.and_then(|f| f.client_id.clone()),
                    grab_id: followed.map(|f| f.grab_id.clone()),
                    id: t.id,
                    name: t.name,
                    state: torrent_state(t.state),
                    progress_percent: t.progress_percent,
                    total_bytes: t.total_bytes,
                    done_bytes: t.done_bytes,
                    rate_bytes_per_second: t.rate_bytes_per_second,
                    upload_bytes_per_second: t.upload_bytes_per_second,
                    peers: t.peers,
                    ratio: t.ratio,
                    eta_seconds: t.eta_seconds,
                    message: t.message,
                }
            })
            .collect(),
    }
}

fn torrent_state(state: TorrentState) -> &'static str {
    match state {
        TorrentState::Checking => "checking",
        TorrentState::Downloading => "downloading",
        TorrentState::Seeding => "seeding",
        TorrentState::Paused => "paused",
        TorrentState::Completed => "completed",
        TorrentState::Failed => "failed",
    }
}

/// The torrent engine's state; empty when it does not run.
async fn torrent_snapshot() -> TorrentSnapshot {
    match engine_torrent::running() {
        Some(engine) => engine.snapshot().await,
        None => TorrentSnapshot {
            pause: None,
            speed_limit_bytes_per_second: None,
            rate_bytes_per_second: 0,
            upload_bytes_per_second: 0,
            torrents: Vec::new(),
        },
    }
}

impl Handler {
    /// The snapshot of the downloader of Usenet client `client`; an idle one
    /// when it does not run (switched off).
    async fn usenet_snapshot(
        &self,
        client: &Stored<ClientSettings>,
    ) -> Result<UsenetSnapshot, Failure> {
        let usenet = self.usenet()?;
        Ok(match usenet.get(&client.id).await {
            Some(runtime) if client.settings.enabled => runtime.snapshot().await,
            _ => usenet.idle_snapshot().await,
        })
    }

    /// The open grabs by their job id (lower case): Usenet job ids are random
    /// UUIDs and torrent ids are hashes, so one map serves both.
    async fn followed(&self) -> Result<HashMap<String, Followed>, Failure> {
        let mut grabs = HashMap::new();
        for grab in self.grab_store.active().await.map_err(Failure::internal)? {
            grabs.insert(
                grab.client_item_id.to_ascii_lowercase(),
                Followed {
                    grab_id: grab.id,
                    client_id: grab.client_id,
                },
            );
        }
        Ok(grabs)
    }

    /// The built-in Usenet downloaders; the app always has them.
    fn usenet(&self) -> Result<&Arc<moss_download::engine_usenet::UsenetRuntimes>, Failure> {
        self.usenet.as_ref().ok_or_else(|| {
            Failure::internal(std::io::Error::other(
                "the Usenet downloaders are not set up",
            ))
        })
    }

    /// Client `id`; 404 when there is none.
    async fn client(&self, id: &str) -> Result<Stored<ClientSettings>, Failure> {
        self.store
            .get_client(id)
            .await
            .map_err(lookup_error("download client", id, CLIENT_TAKEN))
    }
}

fn usenet_summary(client: &Stored<ClientSettings>, snapshot: &UsenetSnapshot) -> SummaryBody {
    let s = &client.settings;
    let running = s.enabled;
    let enabled = snapshot
        .servers
        .iter()
        .filter(|server| s.accounts.iter().any(|a| a.id == server.id && a.enabled));
    let (mut open, mut busy, mut limit) = (0, 0, 0);
    for server in enabled.clone() {
        open += server.connections.open;
        busy += server.connections.busy;
        limit += server.connections.limit;
    }
    let failing: Vec<_> = enabled.collect();
    let error =
        (running && !failing.is_empty() && failing.iter().all(|a| a.state == ServerState::Error))
            .then(|| {
                failing
                    .iter()
                    .find_map(|a| a.error.clone())
                    .unwrap_or_else(|| "no account answers".to_string())
            });
    let queue = snapshot.jobs.iter().filter(|j| j.is_active()).count();
    let state = if !running {
        "idle"
    } else if snapshot.paused {
        "paused"
    } else if snapshot.downloads > 0 {
        "downloading"
    } else if !snapshot.open_streams.is_empty() {
        "streaming"
    } else if error.is_some() {
        "error"
    } else {
        "idle"
    };
    SummaryBody {
        client_id: client.id.clone(),
        kind: "usenet",
        mode: s.builtin_mode().unwrap_or_default(),
        state,
        rate_bytes_per_second: snapshot.rate_bytes_per_second,
        queue,
        streams: snapshot.open_streams.len(),
        connections: Some(SummaryConnections { open, busy, limit }),
        error,
    }
}

fn torrent_summary(client: &Stored<ClientSettings>, snapshot: &TorrentSnapshot) -> SummaryBody {
    let s = &client.settings;
    let over = |state: TorrentState| {
        matches!(
            state,
            TorrentState::Seeding | TorrentState::Completed | TorrentState::Failed
        )
    };
    let queue = snapshot.torrents.iter().filter(|t| !over(t.state)).count();
    let downloading = snapshot
        .torrents
        .iter()
        .any(|t| t.state == TorrentState::Downloading);
    let state = if !s.enabled {
        "idle"
    } else if s.pausable() && snapshot.pause.is_some() {
        "paused"
    } else if downloading {
        "downloading"
    } else {
        "idle"
    };
    SummaryBody {
        client_id: client.id.clone(),
        kind: "torrent",
        mode: s.builtin_mode().unwrap_or_default(),
        state,
        rate_bytes_per_second: snapshot.rate_bytes_per_second,
        queue,
        streams: 0,
        connections: None,
        error: None,
    }
}

pub(super) async fn list_downloaders(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let clients = h.store.list_clients().await.map_err(Failure::internal)?;
    let mut items = Vec::new();
    for client in &clients {
        match client.settings.client_kind() {
            ClientKind::BuiltinUsenet => {
                let snapshot = h.usenet_snapshot(client).await?;
                items.push(usenet_summary(client, &snapshot));
            }
            ClientKind::BuiltinTorrent => {
                items.push(torrent_summary(client, &torrent_snapshot().await));
            }
            _ => {}
        }
    }
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

pub(super) async fn get_live(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let client = h.client(&id).await?;
    match client.settings.client_kind() {
        ClientKind::BuiltinUsenet => {
            let snapshot = h.usenet_snapshot(&client).await?;
            let jobs = snapshot
                .jobs
                .iter()
                .map(|j| (j.id.as_str(), j.category.as_str()));
            let outside = outside_jobs::outside(&h.store, jobs).await;
            let outside = outside.map_err(Failure::internal)?;
            let body = usenet_body(&client, snapshot, &h.followed().await?, &outside);
            Ok(api::write_json(StatusCode::OK, &body))
        }
        ClientKind::BuiltinTorrent => {
            let snapshot = if client.settings.enabled {
                torrent_snapshot().await
            } else {
                TorrentSnapshot {
                    pause: None,
                    speed_limit_bytes_per_second: None,
                    rate_bytes_per_second: 0,
                    upload_bytes_per_second: 0,
                    torrents: Vec::new(),
                }
            };
            let body = torrent_body(&client, snapshot, &h.followed().await?);
            Ok(api::write_json(StatusCode::OK, &body))
        }
        _ => Err(api::conflict(
            crate::codes::NOT_BUILTIN_CLIENT,
            "an external client shows what it is doing in its own app",
        )
        .into()),
    }
}

/// Removes job `job` of downloader `id`, which another app added, and what it wrote.
pub(super) async fn delete_job(
    State(h): State<Arc<Handler>>,
    Path((id, job)): Path<(String, String)>,
) -> Result<StatusCode, Failure> {
    h.client(&id).await?;
    let gone = || api::not_found("download", &job, "download not found");
    let runtime = h.usenet()?.get(&id).await.ok_or_else(gone)?;
    let engine = runtime.engine();
    let found = engine.entries().into_iter().find(|e| e.job.id == job);
    let category = found.ok_or_else(gone)?.job.category;
    let outside = outside_jobs::outside(&h.store, [(job.as_str(), category.as_str())]).await;
    if outside.map_err(Failure::internal)?.is_empty() {
        return Err(api::conflict(
            crate::codes::NOT_OUTSIDE_JOB,
            "kownip added this download; remove it on the Downloads page",
        )
        .into());
    }
    engine.remove(&job, true).await.map_err(Failure::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The body of a pause answer.
fn pause_body(pause: Pause) -> serde_json::Value {
    json!({ "paused": pause.paused(), "resume_at": pause.resume_at() })
}

impl Handler {
    /// Client `id` when it pauses: 409 `not_pausable` for an on-demand or an
    /// external client.
    async fn pausable(&self, id: &str) -> Result<Stored<ClientSettings>, Failure> {
        let client = self.client(id).await?;
        if !client.settings.pausable() {
            return Err(api::conflict(
                crate::codes::NOT_PAUSABLE,
                if client.settings.client_kind().is_builtin() {
                    "an on-demand downloader has no pause: it would hold playback"
                } else {
                    "an external client is paused in its own app"
                },
            )
            .into());
        }
        Ok(client)
    }

    async fn set_pause(&self, id: &str, pause: Pause) -> Result<(), Failure> {
        self.store.set_pause(id, pause).await.map_err(lookup_error(
            "download client",
            id,
            CLIENT_TAKEN,
        ))?;
        self.sync_downloaders().await;
        Ok(())
    }
}

pub(super) async fn put_pause(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    h.pausable(&id).await?;
    let input: PauseInput = api::decode_json(request).await?;
    let minutes = input.check()?;
    let pause = Pause::for_minutes(minutes, Timestamp::now());
    h.set_pause(&id, pause).await?;
    Ok(api::write_json(StatusCode::OK, &pause_body(pause)))
}

pub(super) async fn delete_pause(
    State(h): State<Arc<Handler>>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    h.pausable(&id).await?;
    h.set_pause(&id, Pause::Running).await?;
    Ok(api::write_json(StatusCode::OK, &pause_body(Pause::Running)))
}
