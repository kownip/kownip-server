//! Download clients: the programs that fetch a release once moss picked it.
//!
//! One trait, [`DownloadClient`], with one adapter per outside client
//! (SABnzbd, NZBGet, qBittorrent, Transmission, Deluge, and blackhole folders
//! for any other) and, later, the built-in Usenet and torrent engines. The adapters
//! speak each client's own HTTP API; they are written from the clients'
//! public API docs, not from their (GPL) source. Design:
//! `docs/downloaders.md`.
//!
//! moss keeps its downloads apart from the user's own by a category (default
//! `kownip`): [`DownloadClient::items`] lists only items in it.
#![deny(unsafe_code)]

pub mod blackhole;
pub mod deluge;
pub mod engine_torrent;
pub mod engine_usenet;
pub mod indexer;
pub mod nzbget;
pub mod paths;
pub mod qbittorrent;
pub mod sabnzbd;
mod torrent_file;
pub mod transmission;

#[cfg(test)]
mod adapter_tests;
#[cfg(test)]
mod engine_torrent_tests;
#[cfg(test)]
mod engine_usenet_active_tests;
#[cfg(test)]
mod engine_usenet_password_tests;
#[cfg(test)]
mod engine_usenet_resume_tests;
#[cfg(test)]
mod engine_usenet_tests;
#[cfg(test)]
mod engine_usenet_unpack_tests;
#[cfg(test)]
mod engine_viewers_tests;
#[cfg(test)]
mod sabnzbd_mock_tests;
#[cfg(test)]
mod tests;
#[cfg(any(test, feature = "testing"))]
pub mod usenet_testkit;

use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;

use moss_platform::secrets::Secret;
use moss_release::Protocol;

pub use paths::{map_path, PathMapping};
pub use torrent_file::{info_hash_of_file, info_hash_of_magnet};

/// The category moss files its downloads under when none is set.
pub const DEFAULT_CATEGORY: &str = "kownip";

/// How long one call to a client may take.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The kind of a download client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientKind {
    /// SABnzbd, through its HTTP API with an API key.
    Sabnzbd,
    /// NZBGet, through JSON-RPC with a user name and password.
    Nzbget,
    /// qBittorrent, through Web API v2 with a user name and password.
    Qbittorrent,
    /// Transmission, through its RPC.
    Transmission,
    /// Deluge, through its web UI's JSON-RPC with a password.
    Deluge,
    /// A watch folder and a completed folder, for any Usenet client.
    UsenetBlackhole,
    /// A watch folder and a completed folder, for any torrent client.
    TorrentBlackhole,
    /// moss's own torrent engine.
    BuiltinTorrent,
    /// moss's own Usenet engine, against the provider set on the client.
    BuiltinUsenet,
}

impl ClientKind {
    /// Every kind, in the order the admin portal lists them.
    pub const ALL: [ClientKind; 9] = [
        ClientKind::Sabnzbd,
        ClientKind::Nzbget,
        ClientKind::Qbittorrent,
        ClientKind::Transmission,
        ClientKind::Deluge,
        ClientKind::UsenetBlackhole,
        ClientKind::TorrentBlackhole,
        ClientKind::BuiltinTorrent,
        ClientKind::BuiltinUsenet,
    ];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            ClientKind::Sabnzbd => "sabnzbd",
            ClientKind::Nzbget => "nzbget",
            ClientKind::Qbittorrent => "qbittorrent",
            ClientKind::Transmission => "transmission",
            ClientKind::Deluge => "deluge",
            ClientKind::UsenetBlackhole => "usenet_blackhole",
            ClientKind::TorrentBlackhole => "torrent_blackhole",
            ClientKind::BuiltinTorrent => "torrent",
            ClientKind::BuiltinUsenet => "usenet",
        }
    }

    /// The kind with the stored name `key`.
    pub fn from_key(key: &str) -> Option<ClientKind> {
        ClientKind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// What it downloads.
    pub fn protocol(self) -> Protocol {
        match self {
            ClientKind::Sabnzbd
            | ClientKind::Nzbget
            | ClientKind::UsenetBlackhole
            | ClientKind::BuiltinUsenet => Protocol::Usenet,
            ClientKind::Qbittorrent
            | ClientKind::Transmission
            | ClientKind::Deluge
            | ClientKind::TorrentBlackhole
            | ClientKind::BuiltinTorrent => Protocol::Torrent,
        }
    }

    /// The port the client listens on out of the box; 0 for a blackhole.
    pub fn default_port(self) -> u16 {
        match self {
            ClientKind::Sabnzbd | ClientKind::Qbittorrent => 8080,
            ClientKind::Nzbget => 6789,
            ClientKind::Transmission => 9091,
            ClientKind::Deluge => 8112,
            ClientKind::BuiltinUsenet => 563,
            ClientKind::UsenetBlackhole
            | ClientKind::TorrentBlackhole
            | ClientKind::BuiltinTorrent => 0,
        }
    }

    /// Whether it runs inside moss.
    pub fn is_builtin(self) -> bool {
        matches!(self, ClientKind::BuiltinTorrent | ClientKind::BuiltinUsenet)
    }

    /// Whether it needs a host to reach (a built-in Usenet client reaches
    /// its providers through its accounts).
    pub fn needs_host(self) -> bool {
        !self.is_blackhole() && !self.is_builtin()
    }

    /// Whether moss can pause and resume its downloads. A blackhole has no
    /// API for it; the built-in Usenet engine cannot hold a job yet.
    pub fn can_pause(self) -> bool {
        !self.is_blackhole() && self != ClientKind::BuiltinUsenet
    }

    /// Whether it is a pair of folders rather than a program on the network.
    pub fn is_blackhole(self) -> bool {
        matches!(
            self,
            ClientKind::UsenetBlackhole | ClientKind::TorrentBlackhole
        )
    }
}

/// Where a client is and how to sign in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Connection {
    /// Host name or address (an IPv6 address without brackets is fine).
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Whether to use `https`.
    pub tls: bool,
    /// A path prefix when the client sits behind a reverse proxy (`/sabnzbd`).
    pub url_base: String,
    /// The user name (qBittorrent); empty when not used.
    pub username: String,
    /// The API key (SABnzbd) or password (qBittorrent).
    pub secret: Secret,
    /// The category moss uses; empty means [`DEFAULT_CATEGORY`].
    pub category: String,
    /// Blackholes: where moss writes the `.nzb` or `.torrent`.
    pub watch_folder: String,
    /// Blackholes: where finished downloads appear.
    pub completed_folder: String,
    /// Built-in engines: stream on demand instead of downloading.
    pub on_demand: bool,
    /// Built-in torrent engine: stop seeding at this upload ratio.
    pub seed_ratio: Option<f64>,
    /// Built-in torrent engine: stop seeding after this many minutes.
    pub seed_minutes: Option<u32>,
    /// Built-in engines: the download client's id, which names its downloader.
    pub client_id: String,
    /// Built-in Usenet engine: the client's enabled provider accounts.
    pub servers: Vec<engine_usenet::Server>,
    /// Built-in Usenet engine: how many articles a grab checks.
    pub verify: Verify,
    /// Built-in Usenet engine: how many grabs are active at once.
    pub active_jobs: ActiveJobs,
    /// Built-in engines: whether the client is switched on. A switched-off
    /// built-in Usenet client's downloader does not run.
    pub enabled: bool,
    /// Built-in engines in download mode: the stored pause.
    pub pause: Option<engine_usenet::Pause>,
    /// Built-in engines in download mode: the speed limit in bytes per second.
    pub speed_limit: Option<u64>,
}

/// How many articles the built-in Usenet engine checks (STAT) when it adds
/// a release. A missing article fails the grab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verify {
    /// No sweep: the import reads each file's first article (names, sizes,
    /// container signatures) and probes the head and tail of each file. The
    /// file is playable at once; its first health check STATs every article
    /// and starts right after the import.
    #[default]
    Header,
    /// Every article of every playable file (video files and the archive
    /// volumes that hold them), before the file is imported.
    Full,
}

impl Verify {
    /// Every value, in the order the API lists them.
    pub const ALL: [Verify; 2] = [Verify::Header, Verify::Full];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            Verify::Header => "header",
            Verify::Full => "full",
        }
    }

    /// The value with the name `key`.
    pub fn from_key(key: &str) -> Option<Verify> {
        Verify::ALL.into_iter().find(|v| v.key() == key)
    }
}

/// How many grabs a built-in Usenet client in download mode works on at
/// once. A grab is active from the start of its article check until it ends,
/// through its download, repair and extraction; it holds no place while it
/// waits to try the providers again. The others wait their turn, in the order
/// they were added, so the first episodes of a season finish first. The health
/// checks of library files and their PAR2 repairs are not limited by it.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ActiveJobs {
    #[serde(rename = "1")]
    One,
    #[default]
    #[serde(rename = "2")]
    Two,
    #[serde(rename = "3")]
    Three,
    #[serde(rename = "4")]
    Four,
    /// No limit.
    #[serde(rename = "all")]
    All,
}

impl ActiveJobs {
    /// Every value, in the order the API lists them.
    pub const ALL: [ActiveJobs; 5] = [
        ActiveJobs::One,
        ActiveJobs::Two,
        ActiveJobs::Three,
        ActiveJobs::Four,
        ActiveJobs::All,
    ];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            ActiveJobs::One => "1",
            ActiveJobs::Two => "2",
            ActiveJobs::Three => "3",
            ActiveJobs::Four => "4",
            ActiveJobs::All => "all",
        }
    }

    /// The value with the name `key`.
    pub fn from_key(key: &str) -> Option<ActiveJobs> {
        ActiveJobs::ALL.into_iter().find(|v| v.key() == key)
    }

    /// The most jobs active at once; `None` for no limit.
    pub fn limit(self) -> Option<usize> {
        match self {
            ActiveJobs::One => Some(1),
            ActiveJobs::Two => Some(2),
            ActiveJobs::Three => Some(3),
            ActiveJobs::Four => Some(4),
            ActiveJobs::All => None,
        }
    }
}

/// What the built-in Usenet engine's health check does when a file has
/// lost articles (two checks in a row).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnUnhealthy {
    /// Blocklist the release, remove the file and search again when the
    /// title is monitored.
    #[default]
    Research,
    /// Blocklist the release and remove the file; no search.
    Remove,
    /// Keep the file; only write a history event.
    Nothing,
}

impl OnUnhealthy {
    /// Every value, in the order the API lists them.
    pub const ALL: [OnUnhealthy; 3] = [
        OnUnhealthy::Research,
        OnUnhealthy::Remove,
        OnUnhealthy::Nothing,
    ];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            OnUnhealthy::Research => "research",
            OnUnhealthy::Remove => "remove",
            OnUnhealthy::Nothing => "nothing",
        }
    }

    /// The value with the name `key`.
    pub fn from_key(key: &str) -> Option<OnUnhealthy> {
        OnUnhealthy::ALL.into_iter().find(|v| v.key() == key)
    }
}

/// What a finished download that cannot be imported does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnImportFailure {
    /// Park the grab as `import_failed` for an administrator to retry or
    /// remove.
    #[default]
    Wait,
    /// Blocklist the release, fail the grab and search again.
    Research,
}

impl OnImportFailure {
    /// Every value, in the order the API lists them.
    pub const ALL: [OnImportFailure; 2] = [OnImportFailure::Wait, OnImportFailure::Research];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            OnImportFailure::Wait => "wait",
            OnImportFailure::Research => "research",
        }
    }

    /// The value with the name `key`.
    pub fn from_key(key: &str) -> Option<OnImportFailure> {
        OnImportFailure::ALL.into_iter().find(|v| v.key() == key)
    }
}

/// Whether the built-in Usenet engine's health check repairs a file from
/// the release's PAR2 volumes before it runs the `on_unhealthy` action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repair {
    /// Repair when the PAR2 volumes hold enough recovery blocks.
    #[default]
    On,
    /// Never repair; run the action.
    Off,
}

impl Repair {
    /// Every value, in the order the API lists them.
    pub const ALL: [Repair; 2] = [Repair::On, Repair::Off];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            Repair::On => "on",
            Repair::Off => "off",
        }
    }

    /// The value with the name `key`.
    pub fn from_key(key: &str) -> Option<Repair> {
        Repair::ALL.into_iter().find(|v| v.key() == key)
    }
}

/// The output path of an on-demand download: what follows names the item in
/// its engine (`kownip-stream:torrent:<info hash>`). The importer writes
/// stream markers for it instead of moving files.
pub const STREAM_PREFIX: &str = "kownip-stream:torrent:";

impl Connection {
    /// `http(s)://host:port/url_base`, with no trailing slash.
    pub fn base_url(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        let host = self.host.trim();
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        let base = self.url_base.trim().trim_matches('/');
        if base.is_empty() {
            format!("{scheme}://{host}:{}", self.port)
        } else {
            format!("{scheme}://{host}:{}/{base}", self.port)
        }
    }

    /// The category in effect.
    pub fn category(&self) -> &str {
        match self.category.trim() {
            "" => DEFAULT_CATEGORY,
            c => c,
        }
    }
}

/// What to send to a client.
#[derive(Debug, Clone, PartialEq)]
pub struct Grab {
    /// The release name; SABnzbd names the job after it.
    pub name: String,
    /// Where the `.nzb` or `.torrent` comes from.
    pub source: GrabSource,
    /// The torrent info hash, lower case, when the indexer gave it. A torrent
    /// client needs it to find the item again when the source is a URL.
    pub info_hash: Option<String>,
}

/// The `.nzb` or `.torrent` to add.
#[derive(Clone, PartialEq)]
pub enum GrabSource {
    /// A link the client fetches itself.
    Url(String),
    /// The file, already fetched by moss.
    File {
        /// The file name to send (`Name.nzb`).
        file_name: String,
        /// Its bytes.
        bytes: Vec<u8>,
    },
    /// A magnet link.
    Magnet(String),
}

impl std::fmt::Debug for GrabSource {
    // Indexer links carry API keys: show only the kind.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GrabSource::Url(_) => f.write_str("Url([redacted])"),
            GrabSource::File { file_name, bytes } => {
                // `Name{{password}}.nzb` holds the post's password.
                let file_name = crate::engine_usenet::split_name(file_name).0;
                write!(f, "File({file_name:?}, {} bytes)", bytes.len())
            }
            GrabSource::Magnet(_) => f.write_str("Magnet([redacted])"),
        }
    }
}

/// What a client reports about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientStatus {
    /// The client's version text.
    pub version: String,
    /// The folders finished downloads land in, as the client sees them. Map
    /// them with [`map_path`] before reading.
    pub output_dirs: Vec<String>,
}

/// Where an item is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    /// Waiting in the client's queue.
    Queued,
    /// Paused by the user or the client.
    Paused,
    /// Downloading, or being checked, repaired or unpacked.
    Downloading,
    /// The built-in Usenet engine checks the post (reads its headers, maps
    /// its files, checks that its articles exist) before it downloads or
    /// streams it. `step` and `step_percent` say how far it got.
    Checking,
    /// Done; the files are at the output path.
    Completed,
    /// Failed for good.
    Failed,
    /// Stuck or reporting a problem that may pass.
    Warning,
}

/// One item in a client, in moss's category.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadItem {
    /// The client's id: the SABnzbd `nzo_id` or the torrent info hash.
    pub id: String,
    /// The name the client shows.
    pub title: String,
    /// The client's category.
    pub category: String,
    /// The status.
    pub status: ItemStatus,
    /// The total size in bytes, when known.
    pub total_bytes: Option<u64>,
    /// The bytes still to fetch, when known.
    pub remaining_bytes: Option<u64>,
    /// The client's time-left estimate.
    pub eta: Option<Duration>,
    /// The file or folder of the download, as the client sees it.
    pub output_path: Option<String>,
    /// The client's message for a failure or warning.
    pub message: Option<String>,
    /// A completed torrent that is still seeding.
    pub seeding: bool,
    /// What a [`ItemStatus::Checking`] item does now ("Checking articles").
    /// `None` for every other status and every other client.
    pub step: Option<String>,
    /// How far that step got, 0 to 100.
    pub step_percent: Option<u8>,
    /// When the client finished the item (completed or failed), when it
    /// knows. Only the built-in Usenet engine does, and only in memory:
    /// the poller uses it to log how long a finished item waited.
    pub finished_at: Option<std::time::Instant>,
    /// A [`ItemStatus::Failed`] item that failed for a reason that may pass
    /// (the built-in Usenet engine: the providers stayed unavailable through
    /// every retry, or the disk is full), not for a fault of the release. The poller then fails
    /// the grab without blocklisting the release. False for every other
    /// client.
    pub retryable: bool,
}

/// A failed client call.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum Error {
    /// The client could not be reached (connection refused, DNS, TLS,
    /// timeout).
    #[error("download client: cannot connect: {0}")]
    Connect(String),
    /// The client refused the API key, user name or password.
    #[error("download client: the credentials were refused")]
    Auth,
    /// The client answered with an HTTP error.
    #[error("download client: HTTP {0}")]
    Http(u16),
    /// The client answered something moss could not read.
    #[error("download client: unexpected answer: {0}")]
    Answer(String),
    /// The client read the request and refused it.
    #[error("download client: refused: {0}")]
    Refused(String),
    /// The client kind cannot do this.
    #[error("download client: {0} is not supported by this client")]
    Unsupported(&'static str),
}

impl Error {
    pub(crate) fn from_reqwest(e: reqwest::Error) -> Error {
        if let Some(status) = e.status() {
            return Error::Http(status.as_u16());
        }
        if e.is_decode() {
            return Error::Answer(e.to_string());
        }
        // The URL can hold an API key: leave it out of the text.
        Error::Connect(e.without_url().to_string())
    }
}

/// A download client.
#[async_trait]
pub trait DownloadClient: Send + Sync {
    /// The kind of client.
    fn kind(&self) -> ClientKind;

    /// Checks the connection and the credentials, and reads the version and
    /// the output folders.
    async fn test(&self) -> Result<ClientStatus, Error>;

    /// Adds a release in moss's category and returns the client's id for it.
    async fn add(&self, grab: &Grab) -> Result<String, Error>;

    /// The items in moss's category: queued, active and finished.
    async fn items(&self) -> Result<Vec<DownloadItem>, Error>;

    /// Removes an item, and its files when `delete_data` is set. Removing an
    /// item the client no longer has is not an error.
    async fn remove(&self, id: &str, delete_data: bool) -> Result<(), Error>;

    /// Pauses an item; it keeps its data and stays listed. When the client
    /// says it has no such item, that error is returned; when the client
    /// cannot tell, a missing item is not an error.
    async fn pause(&self, id: &str) -> Result<(), Error> {
        let _ = id;
        Err(Error::Unsupported("pause"))
    }

    /// Resumes a paused item. A missing item is handled as in
    /// [`Self::pause`].
    async fn resume(&self, id: &str) -> Result<(), Error> {
        let _ = id;
        Err(Error::Unsupported("resume"))
    }
}

/// The HTTP client the adapters share: a timeout, no proxy surprises.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(moss_platform::USER_AGENT)
        .build()
        .unwrap_or_default()
}

/// The adapter for `kind`.
pub fn build(
    kind: ClientKind,
    connection: Connection,
    http: reqwest::Client,
) -> Box<dyn DownloadClient> {
    build_with(kind, connection, http, None)
}

/// The adapter for `kind`. A [`ClientKind::BuiltinUsenet`] client reaches its
/// own downloader in `usenet` (the one of `connection.client_id`).
pub fn build_with(
    kind: ClientKind,
    connection: Connection,
    http: reqwest::Client,
    usenet: Option<&std::sync::Arc<engine_usenet::UsenetRuntimes>>,
) -> Box<dyn DownloadClient> {
    match kind {
        ClientKind::Sabnzbd => Box::new(sabnzbd::Sabnzbd::new(connection, http)),
        ClientKind::Nzbget => Box::new(nzbget::Nzbget::new(connection, http)),
        ClientKind::Qbittorrent => Box::new(qbittorrent::Qbittorrent::new(connection, http)),
        ClientKind::Transmission => Box::new(transmission::Transmission::new(connection, http)),
        ClientKind::Deluge => Box::new(deluge::Deluge::new(connection, http)),
        ClientKind::UsenetBlackhole => {
            Box::new(blackhole::Blackhole::new(connection, Protocol::Usenet))
        }
        ClientKind::TorrentBlackhole => {
            Box::new(blackhole::Blackhole::new(connection, Protocol::Torrent))
        }
        ClientKind::BuiltinTorrent => Box::new(engine_torrent::BuiltinTorrent::new(connection)),
        ClientKind::BuiltinUsenet => Box::new(engine_usenet::BuiltinUsenet::new(
            connection,
            usenet.cloned(),
        )),
    }
}
