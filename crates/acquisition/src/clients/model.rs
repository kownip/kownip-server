//! The bodies of the acquisition routes and their checks.
//!
//! A request body carries the settings plus a write-only secret (`api_key`
//! for an indexer, `secret` for a client). On a replace, a secret left out
//! keeps the stored one while the row keeps the address (scheme, host, port)
//! the secret was saved with (`secrets::kept`); an empty one clears it.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use moss_download::engine_usenet::Server;
use moss_download::indexer::{check_base_url, Feed, IndexerKind};
use moss_download::{
    ActiveJobs, ClientKind, Connection, OnImportFailure, OnUnhealthy, PathMapping, Repair, Verify,
    DEFAULT_CATEGORY,
};

use super::downloader::{self, Pause};
use super::store::Stored;
use moss_platform::api::{self, ErrorCode, Expected, Got, Invalid};
use moss_platform::secrets::{self, Destination, Secret, SecretRequired};
use moss_platform::timestamp::Timestamp;
use moss_release::{LANGUAGES, ORIGINAL};

/// The longest name.
pub const MAX_NAME: usize = 100;
/// The longest URL, path, host or folder.
pub const MAX_TEXT: usize = 1000;
/// The longest secret.
pub const MAX_SECRET: usize = 500;
/// The most categories an indexer searches.
pub const MAX_CATEGORIES: usize = 100;
/// Priorities run from 1 (first) to this.
pub const MAX_PRIORITY: i64 = 50;
/// The highest request or grab limit.
pub const MAX_LIMIT: i64 = 1_000_000;
/// The most result pages read per search.
pub const MAX_PAGES: i64 = 10;
/// The longest a search result is kept, in minutes (a day).
pub const MAX_CACHE_MINUTES: i64 = 1440;
/// Result pages read per search when none is set.
pub const DEFAULT_PAGES: u8 = 3;
/// How long a search result is kept when no time is set, in minutes.
pub const DEFAULT_CACHE_MINUTES: u32 = 60;

/// The window an indexer's request and grab limits count over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LimitPeriod {
    /// The last 24 hours.
    #[default]
    Day,
    /// The last hour.
    Hour,
}

impl LimitPeriod {
    /// The keys, as the API takes them.
    pub const KEYS: [&'static str; 2] = ["day", "hour"];

    /// The length of the window.
    pub fn duration(self) -> moss_platform::timestamp::Duration {
        match self {
            LimitPeriod::Day => moss_platform::timestamp::DAY,
            LimitPeriod::Hour => moss_platform::timestamp::HOUR,
        }
    }

    fn from_key(key: &str) -> Option<LimitPeriod> {
        match key {
            "day" => Some(LimitPeriod::Day),
            "hour" => Some(LimitPeriod::Hour),
            _ => None,
        }
    }
}

fn default_pages() -> u8 {
    DEFAULT_PAGES
}

fn default_cache_minutes() -> u32 {
    DEFAULT_CACHE_MINUTES
}

fn default_true() -> bool {
    true
}

/// An indexer's stored settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexerSettings {
    /// The name shown in the admin portal; unique, ignoring case.
    pub name: String,
    /// `newznab` or `torznab`.
    pub kind: String,
    /// The feed's base URL.
    pub base_url: String,
    /// The API path, `/api` by default.
    pub api_path: String,
    /// The categories searched; empty searches all.
    pub categories: Vec<u32>,
    /// Extra query text added to every request.
    pub extra_query: String,
    /// 1 is first; equal releases from a lower number win.
    pub priority: u8,
    /// Used by automatic searches.
    pub enable_automatic_search: bool,
    /// Used by searches an administrator starts.
    pub enable_interactive_search: bool,
    /// Torznab: releases with fewer seeders are refused.
    pub minimum_seeders: u32,
    /// At most this many requests to the indexer per `limit_period` (each
    /// result page and caps call is one); `None` is no limit.
    #[serde(default)]
    pub query_limit: Option<u32>,
    /// At most this many `.nzb` or `.torrent` files fetched from the
    /// indexer per `limit_period`; `None` is no limit.
    #[serde(default)]
    pub grab_limit: Option<u32>,
    /// The window both limits count over.
    #[serde(default)]
    pub limit_period: LimitPeriod,
    /// How many result pages one search reads.
    #[serde(default = "default_pages")]
    pub search_pages: u8,
    /// How long a search's results are reused before the indexer is asked
    /// again, in minutes; 0 turns the cache off.
    #[serde(default = "default_cache_minutes")]
    pub cache_minutes: u32,
    /// Grabs from this indexer go to this client instead of the first one
    /// of the protocol.
    #[serde(default)]
    pub download_client_id: Option<String>,
    /// Tags: a title uses the indexer only when it has none or shares one
    /// with the title (`acquisition::tags`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// The RSS sync job reads the indexer's newest releases
    /// (`acquisition::wanted`).
    #[serde(default = "default_true")]
    pub rss: bool,
    /// The languages that `MULTi` in a release name stands for at this
    /// indexer, each one of [`moss_release::LANGUAGES`] or
    /// [`moss_release::ORIGINAL`].
    #[serde(default)]
    pub multi_languages: Vec<String>,
}

impl IndexerSettings {
    /// The kind; settings are checked before they are stored.
    pub fn indexer_kind(&self) -> IndexerKind {
        IndexerKind::from_key(&self.kind).unwrap_or(IndexerKind::Newznab)
    }

    /// The feed to fetch with `secret` as the API key; `base_local` is
    /// whether the base URL is on the local network (decided on save or
    /// test, see `Outbound::base_is_local`).
    pub fn feed(&self, secret: &Secret, base_local: bool) -> Feed {
        Feed {
            base_url: self.base_url.clone(),
            api_path: self.api_path.clone(),
            api_key: secret.clone(),
            categories: self.categories.clone(),
            extra_query: (!self.extra_query.is_empty()).then(|| self.extra_query.clone()),
            base_local,
        }
    }

    /// Where the key goes: the base URL's scheme, host and port (the API path
    /// starts with `/`, so it cannot name another host).
    pub fn destination(&self) -> Option<Destination> {
        Destination::of_url(&self.base_url)
    }
}

impl Stored<IndexerSettings> {
    /// The stored key, for a save or test as `to` that leaves the key out:
    /// see [`secrets::kept`].
    pub fn kept_secret(&self, to: &IndexerSettings) -> Result<Secret, SecretRequired> {
        secrets::kept(
            &self.secret,
            self.settings.destination().as_ref(),
            to.destination().as_ref(),
            "api_key",
        )
    }
}

/// A download client's stored settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientSettings {
    /// The name shown in the admin portal; unique, ignoring case.
    pub name: String,
    /// `sabnzbd`, `nzbget`, `qbittorrent`, `transmission`, `deluge`,
    /// `usenet_blackhole` or `torrent_blackhole`.
    pub kind: String,
    /// Host name or address.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Whether to use `https`.
    pub use_tls: bool,
    /// A path prefix behind a reverse proxy.
    pub url_base: String,
    /// The user name (qBittorrent).
    pub username: String,
    /// The category moss files its downloads under.
    pub category: String,
    /// 1 is first among clients of one protocol.
    pub priority: u8,
    /// Whether grabs go to it.
    pub enabled: bool,
    /// Remove a download from the client after it is imported.
    pub remove_completed: bool,
    /// Remove a failed download from the client.
    pub remove_failed: bool,
    /// Blackholes: where moss writes the `.nzb` or `.torrent` (absolute).
    #[serde(default)]
    pub watch_folder: String,
    /// Blackholes: where finished downloads appear (absolute).
    #[serde(default)]
    pub completed_folder: String,
    /// Built-in clients: download each grab, or stream it on demand. Set when
    /// the client is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// The built-in Usenet client: its provider accounts, in priority order.
    /// Their passwords are sealed together in the client's secret
    /// ([`AccountPasswords`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<Account>,
    /// The built-in torrent engine: stop seeding at this ratio.
    #[serde(default)]
    pub seed_ratio: Option<f64>,
    /// The built-in torrent engine: stop seeding after this many minutes.
    #[serde(default)]
    pub seed_minutes: Option<u32>,
    /// Built-in clients in download mode: the most bytes per second the
    /// downloads may use; `None` is no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_limit_bytes_per_second: Option<u64>,
    /// The built-in Usenet client: how many articles a grab checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<Verify>,
    /// The built-in Usenet client in download mode: how many grabs are active at
    /// once. `None` for a client saved before the setting (it works as `2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_jobs: Option<ActiveJobs>,
    /// The built-in Usenet client on demand: whether a failed health check
    /// repairs from PAR2 first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<Repair>,
    /// The built-in Usenet client on demand: what a failed health check does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_unhealthy: Option<OnUnhealthy>,
    /// Built-in clients in download mode: paused (kept across a restart).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// When a pause for a set time ends (Unix ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_at: Option<i64>,
    /// What a finished download that cannot be imported does. `None` for a
    /// client saved before the setting (it works as `wait`).
    #[serde(default)]
    pub on_import_failure: Option<OnImportFailure>,
    /// Search again after a failed download. `None` for a client saved
    /// before the setting (it works as `true`).
    #[serde(default)]
    pub redownload_failed: Option<bool>,
    /// Tags: a title's grabs go to the client only when it has none or
    /// shares one with the title (`acquisition::tags`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Outside clients: the folders the client reports, as kownip sees them
    /// ([`moss_download::map_path`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_mappings: Vec<PathMapping>,
}

/// A built-in client's mode, set when it is made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Each grab is downloaded to disk.
    #[default]
    Download,
    /// Nothing is downloaded: each video is added with nothing on disk and
    /// fetched as it is played.
    OnDemand,
}

impl Mode {
    /// Every value, in the order the API lists them.
    pub const ALL: [Mode; 2] = [Mode::Download, Mode::OnDemand];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            Mode::Download => "download",
            Mode::OnDemand => "on_demand",
        }
    }
}

/// One Usenet provider account of a built-in Usenet client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Made by the server; the NNTP client and the API know the account by it.
    pub id: String,
    /// Shown in the account list, the warnings and the jobs.
    pub name: String,
    /// The provider's news server.
    pub host: String,
    pub port: u16,
    pub use_tls: bool,
    pub username: String,
    /// Connections this client opens to the account.
    pub connections: u32,
    /// On-demand mode: connections kept open while nothing plays, inside
    /// `connections`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_connections: Option<u32>,
    /// 0 is the primary; a higher number is asked only after every lower one
    /// missed or failed; equal numbers share the load.
    pub priority: u8,
    pub enabled: bool,
}

impl Account {
    /// Where the account's password goes: its news server, `nntps` with TLS.
    pub fn destination(&self) -> Option<Destination> {
        let scheme = if self.use_tls { "nntps" } else { "nntp" };
        Destination::new(scheme, &self.host, self.port)
    }
}

/// The passwords of a built-in Usenet client's accounts by account id, sealed
/// together as the client's secret (a JSON object).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountPasswords(BTreeMap<String, String>);

impl AccountPasswords {
    /// The map in `secret`; `None` when it holds something else (a single
    /// password sealed before clients had accounts, see
    /// `Store::reseal_account_passwords`).
    pub fn parse(secret: &Secret) -> Option<AccountPasswords> {
        serde_json::from_str(secret.reveal())
            .ok()
            .map(AccountPasswords)
    }

    /// The map as the secret to seal.
    pub fn to_secret(&self) -> Secret {
        Secret::new(serde_json::to_string(&self.0).expect("a map of strings is JSON"))
    }

    /// The password of account `id`; empty when none is set.
    pub fn get(&self, id: &str) -> &str {
        self.0.get(id).map_or("", String::as_str)
    }

    /// Whether account `id` has a password.
    pub fn is_set(&self, id: &str) -> bool {
        !self.get(id).is_empty()
    }

    /// Sets the password of account `id`; an empty one clears it.
    pub fn set(&mut self, id: &str, password: &str) {
        if password.is_empty() {
            self.0.remove(id);
        } else {
            self.0.insert(id.to_string(), password.to_string());
        }
    }

    /// The account ids that have a password.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
}

impl ClientSettings {
    /// The kind; settings are checked before they are stored.
    pub fn client_kind(&self) -> ClientKind {
        ClientKind::from_key(&self.kind).unwrap_or(ClientKind::Sabnzbd)
    }

    /// The mode of a built-in client; `None` for an external one.
    pub fn builtin_mode(&self) -> Option<Mode> {
        self.client_kind()
            .is_builtin()
            .then(|| self.mode.unwrap_or_default())
    }

    /// Whether it is a built-in client in on-demand mode.
    pub fn on_demand(&self) -> bool {
        self.builtin_mode() == Some(Mode::OnDemand)
    }

    /// Whether it is a built-in client in download mode, the only kind that
    /// pauses and has a speed limit.
    pub fn pausable(&self) -> bool {
        self.builtin_mode() == Some(Mode::Download)
    }

    /// Whether it is an on-demand built-in Usenet client.
    pub fn usenet_on_demand(&self) -> bool {
        self.client_kind() == ClientKind::BuiltinUsenet && self.on_demand()
    }

    /// The stored pause as it stands at `now`.
    pub fn pause(&self, now: Timestamp) -> Pause {
        let pause = match (self.paused, self.resume_at) {
            (false, _) => Pause::Running,
            (true, None) => Pause::Held,
            (true, Some(at)) => Pause::Until(Timestamp(at)),
        };
        pause.at(now)
    }

    /// The enabled accounts, the primary first.
    pub fn enabled_accounts(&self) -> Vec<&Account> {
        let mut accounts: Vec<&Account> = self.accounts.iter().filter(|a| a.enabled).collect();
        accounts.sort_by_key(|a| a.priority);
        accounts
    }

    /// The enabled accounts of a built-in Usenet client as the engine takes
    /// them, with their passwords from `secret`.
    pub fn servers(&self, secret: &Secret) -> Vec<Server> {
        let passwords = AccountPasswords::parse(secret).unwrap_or_default();
        let on_demand = self.on_demand();
        self.enabled_accounts()
            .into_iter()
            .map(|a| Server {
                id: a.id.clone(),
                host: a.host.clone(),
                port: a.port,
                tls: a.use_tls,
                username: a.username.clone(),
                password: passwords.get(&a.id).to_string(),
                connections: a.connections as usize,
                idle_connections: if on_demand {
                    a.idle_connections
                        .unwrap_or_else(|| default_idle_connections(a.connections))
                        as usize
                } else {
                    0
                },
                priority: u32::from(a.priority),
            })
            .collect()
    }

    /// Where an outside client's secret goes: the scheme, host and port of
    /// [`Connection::base_url`] (the URL base follows a `/`, so it cannot name
    /// another host). `None` for a built-in client, which has no address.
    pub fn destination(&self) -> Option<Destination> {
        let scheme = if self.use_tls { "https" } else { "http" };
        Destination::new(scheme, &self.host, self.port)
    }

    /// How to reach client `id` with `secret`.
    pub fn connection(&self, id: &str, secret: &Secret, now: Timestamp) -> Connection {
        let usenet = self.client_kind() == ClientKind::BuiltinUsenet;
        Connection {
            host: self.host.clone(),
            port: self.port,
            tls: self.use_tls,
            url_base: self.url_base.clone(),
            username: self.username.clone(),
            secret: if usenet {
                Secret::default()
            } else {
                secret.clone()
            },
            category: self.category.clone(),
            watch_folder: self.watch_folder.clone(),
            completed_folder: self.completed_folder.clone(),
            on_demand: self.on_demand(),
            seed_ratio: self.seed_ratio,
            seed_minutes: self.seed_minutes,
            client_id: id.to_string(),
            servers: if usenet {
                self.servers(secret)
            } else {
                Vec::new()
            },
            verify: self.verify.unwrap_or_default(),
            // An on-demand grab only reads its headers: nothing to queue for.
            active_jobs: if self.pausable() {
                self.active_jobs.unwrap_or_default()
            } else {
                ActiveJobs::All
            },
            enabled: self.enabled,
            pause: if self.pausable() {
                self.pause(now).engine()
            } else {
                None
            },
            speed_limit: if self.pausable() {
                self.speed_limit_bytes_per_second
            } else {
                None
            },
        }
    }
}

impl Stored<ClientSettings> {
    /// How to reach the client now.
    pub fn connection(&self) -> Connection {
        self.settings
            .connection(&self.id, &self.secret, Timestamp::now())
    }

    /// The stored secret, for a save or test as `to` that leaves it out: see
    /// [`secrets::kept`]. An outside client's secret goes to the client's
    /// address. A built-in Usenet client's secret holds its account passwords
    /// by account id: each goes to its account's news server, so every account
    /// of `to` that has a stored password must keep that server (the field is
    /// `accounts.<i>.password`, `i` its place in `to`).
    pub fn kept_secret(&self, to: &ClientSettings) -> Result<Secret, SecretRequired> {
        if self.settings.client_kind() != ClientKind::BuiltinUsenet {
            return secrets::kept(
                &self.secret,
                self.settings.destination().as_ref(),
                to.destination().as_ref(),
                "secret",
            );
        }
        let passwords = AccountPasswords::parse(&self.secret).unwrap_or_default();
        for (i, account) in to.accounts.iter().enumerate() {
            let from = self
                .settings
                .accounts
                .iter()
                .find(|a| a.id == account.id)
                .and_then(Account::destination);
            secrets::kept(
                &Secret::new(passwords.get(&account.id)),
                from.as_ref(),
                account.destination().as_ref(),
                &format!("accounts.{i}.password"),
            )?;
        }
        Ok(self.secret.clone())
    }
}

/// The kept-open connections of an on-demand account when none are set, at most
/// its `connections`.
pub const DEFAULT_IDLE_CONNECTIONS: u32 = 2;

/// The kept-open connections of an account with `connections` when none are set.
pub fn default_idle_connections(connections: u32) -> u32 {
    DEFAULT_IDLE_CONNECTIONS.min(connections)
}

/// The body of an indexer create, replace or test.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexerInput {
    /// Test only: a saved indexer whose key is used when `api_key` is left
    /// out, and whose caps are stored when the test passes.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    api_path: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    categories: Vec<i64>,
    #[serde(default)]
    extra_query: Option<String>,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(default)]
    enable_automatic_search: Option<bool>,
    #[serde(default)]
    enable_interactive_search: Option<bool>,
    #[serde(default)]
    minimum_seeders: Option<i64>,
    #[serde(default)]
    query_limit: Option<i64>,
    #[serde(default)]
    grab_limit: Option<i64>,
    #[serde(default)]
    limit_period: Option<String>,
    #[serde(default)]
    search_pages: Option<i64>,
    #[serde(default)]
    cache_minutes: Option<i64>,
    #[serde(default)]
    download_client_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    rss: Option<bool>,
    #[serde(default)]
    multi_languages: Vec<String>,
}

/// The body of a client create, replace or test.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientInput {
    /// Test only: a saved client whose secret is used when `secret` is left
    /// out.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default)]
    use_tls: bool,
    #[serde(default)]
    url_base: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    remove_completed: Option<bool>,
    #[serde(default)]
    remove_failed: Option<bool>,
    #[serde(default)]
    watch_folder: String,
    #[serde(default)]
    completed_folder: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    accounts: Option<Vec<AccountInput>>,
    #[serde(default)]
    seed_ratio: Option<f64>,
    #[serde(default)]
    seed_minutes: Option<i64>,
    #[serde(default)]
    speed_limit_bytes_per_second: Option<i64>,
    #[serde(default)]
    verify: Option<String>,
    #[serde(default)]
    active_jobs: Option<String>,
    #[serde(default)]
    repair: Option<String>,
    #[serde(default)]
    on_unhealthy: Option<String>,
    #[serde(default)]
    on_import_failure: Option<String>,
    #[serde(default)]
    redownload_failed: Option<bool>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    path_mappings: Vec<PathMappingInput>,
}

/// One path mapping of an outside client, as sent.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathMappingInput {
    #[serde(default)]
    remote_path: String,
    #[serde(default)]
    local_path: String,
}

/// One account of a built-in Usenet client, as sent.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountInput {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: Option<i64>,
    #[serde(default)]
    use_tls: bool,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    connections: Option<i64>,
    #[serde(default)]
    idle_connections: Option<i64>,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(default)]
    enabled: Option<bool>,
}

fn text_error(code: ErrorCode, field: &str, got: Got, max: usize) -> api::Error {
    let message = match got {
        Got::Missing => format!("{field} is required"),
        Got::TooLong => format!("{field} has at most {max} characters"),
        _ => format!("{field} is not valid"),
    };
    Invalid::new(field.to_string(), Expected::String, got)
        .max(max)
        .error(code, message)
}

/// A trimmed text field of at most `max` characters; `required` refuses an
/// empty one. Control characters are refused.
fn text(
    code: ErrorCode,
    field: &str,
    value: &str,
    max: usize,
    required: bool,
) -> Result<String, api::Error> {
    let value = value.trim();
    if required && value.is_empty() {
        return Err(text_error(code, field, Got::Missing, max));
    }
    if value.chars().count() > max {
        return Err(text_error(code, field, Got::TooLong, max));
    }
    if value.chars().any(char::is_control) {
        return Err(text_error(code, field, Got::Malformed, max));
    }
    Ok(value.to_string())
}

fn priority(code: ErrorCode, value: Option<i64>, default: u8) -> Result<u8, api::Error> {
    match value {
        None => Ok(default),
        Some(p) if (1..=MAX_PRIORITY).contains(&p) => Ok(p as u8),
        Some(_) => Err(Invalid::new("priority", Expected::Integer, Got::OutOfRange)
            .range(1, MAX_PRIORITY)
            .error(code, "priority runs from 1 to 50")),
    }
}

/// A secret: `None` keeps the stored one, `Some("")` clears it.
fn secret(
    code: ErrorCode,
    field: &'static str,
    value: Option<&str>,
) -> Result<Option<Secret>, api::Error> {
    match value {
        None => Ok(None),
        Some(s) if s.trim().chars().count() > MAX_SECRET => {
            Err(text_error(code, field, Got::TooLong, MAX_SECRET))
        }
        Some(s) => Ok(Some(Secret::new(s.trim()))),
    }
}

fn kind_error<const N: usize>(keys: [&'static str; N], got: &str) -> api::Error {
    let got_kind = if got.trim().is_empty() {
        Got::Missing
    } else {
        Got::Unknown
    };
    Invalid::new("kind", Expected::OneOf, got_kind)
        .allowed(keys)
        .error(
            api::codes::INVALID_KIND,
            format!("kind must be one of {}", keys.join(", ")),
        )
}

/// The languages of `MULTi`, as [`LANGUAGES`] writes them and each one once.
fn multi_languages(code: ErrorCode, values: &[String]) -> Result<Vec<String>, api::Error> {
    let known = || LANGUAGES.iter().copied().chain([ORIGINAL]);
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let Some(name) = known().find(|k| k.eq_ignore_ascii_case(value.trim())) else {
            return Err(
                Invalid::new("multi_languages", Expected::OneOf, Got::Unknown)
                    .allowed(known())
                    .error(
                        code,
                        "multi_languages holds a language that kownip does not know",
                    ),
            );
        };
        if !out.iter().any(|l| l == name) {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

impl IndexerInput {
    /// The checked settings and the secret (`None`: keep the stored one).
    pub fn check(&self) -> Result<(IndexerSettings, Option<Secret>), api::Error> {
        const CODE: ErrorCode = crate::codes::INVALID_INDEXER;
        let name = text(CODE, "name", &self.name, MAX_NAME, true)?;
        let kind = IndexerKind::from_key(self.kind.trim())
            .ok_or_else(|| kind_error(IndexerKind::ALL.map(IndexerKind::key), &self.kind))?;
        let base_url = text(CODE, "base_url", &self.base_url, MAX_TEXT, true)?;
        if check_base_url(&base_url).is_err() {
            return Err(
                Invalid::new("base_url", Expected::String, Got::Malformed).error(
                    CODE,
                    "base_url must start with http:// or https:// and name a host, with no query",
                ),
            );
        }
        let api_path = text(
            CODE,
            "api_path",
            self.api_path.as_deref().unwrap_or("/api"),
            MAX_TEXT,
            false,
        )?;
        let api_path = match api_path.as_str() {
            "" => "/api".to_string(),
            p if p.starts_with('/') => p.to_string(),
            p => format!("/{p}"),
        };
        if api_path.contains(['?', '#', ' ']) {
            return Err(text_error(CODE, "api_path", Got::Malformed, MAX_TEXT));
        }
        if self.categories.len() > MAX_CATEGORIES {
            return Err(Invalid::new("categories", Expected::List, Got::TooLong)
                .max(MAX_CATEGORIES)
                .error(CODE, "at most 100 categories"));
        }
        let mut categories = Vec::new();
        for &c in &self.categories {
            let Ok(c) = u32::try_from(c) else {
                return Err(
                    Invalid::new("categories", Expected::Integer, Got::OutOfRange)
                        .min(0)
                        .error(CODE, "a category is a whole number of 0 or more"),
                );
            };
            if !categories.contains(&c) {
                categories.push(c);
            }
        }
        let extra_query = text(
            CODE,
            "extra_query",
            self.extra_query.as_deref().unwrap_or(""),
            MAX_TEXT,
            false,
        )?;
        let extra_query = extra_query.trim_start_matches(['&', '?']).to_string();
        if extra_query.contains(['#', ' ']) {
            return Err(text_error(CODE, "extra_query", Got::Malformed, MAX_TEXT));
        }
        let minimum_seeders = match self.minimum_seeders {
            None => 1,
            Some(n) => u32::try_from(n).map_err(|_| {
                Invalid::new("minimum_seeders", Expected::Integer, Got::OutOfRange)
                    .min(0)
                    .error(CODE, "minimum_seeders is 0 or more")
            })?,
        };
        let limit = |field: &'static str, value: Option<i64>| -> Result<Option<u32>, api::Error> {
            match value {
                None => Ok(None),
                Some(n) if (1..=MAX_LIMIT).contains(&n) => Ok(Some(n as u32)),
                Some(_) => Err(Invalid::new(field, Expected::Integer, Got::OutOfRange)
                    .range(1, MAX_LIMIT)
                    .error(
                        CODE,
                        format!("{field} runs from 1 to {MAX_LIMIT}; leave it out for no limit"),
                    )),
            }
        };
        let query_limit = limit("query_limit", self.query_limit)?;
        let grab_limit = limit("grab_limit", self.grab_limit)?;
        let limit_period = match self.limit_period.as_deref().map(str::trim) {
            None | Some("") => LimitPeriod::Day,
            Some(key) => LimitPeriod::from_key(key).ok_or_else(|| {
                Invalid::new("limit_period", Expected::OneOf, Got::Unknown)
                    .allowed(LimitPeriod::KEYS)
                    .error(CODE, "limit_period must be one of day, hour")
            })?,
        };
        let search_pages = match self.search_pages {
            None => DEFAULT_PAGES,
            Some(n) if (1..=MAX_PAGES).contains(&n) => n as u8,
            Some(_) => {
                return Err(
                    Invalid::new("search_pages", Expected::Integer, Got::OutOfRange)
                        .range(1, MAX_PAGES)
                        .error(CODE, "search_pages runs from 1 to 10"),
                )
            }
        };
        let cache_minutes = match self.cache_minutes {
            None => DEFAULT_CACHE_MINUTES,
            Some(n) if (0..=MAX_CACHE_MINUTES).contains(&n) => n as u32,
            Some(_) => {
                return Err(
                    Invalid::new("cache_minutes", Expected::Integer, Got::OutOfRange)
                        .range(0, MAX_CACHE_MINUTES)
                        .error(CODE, "cache_minutes runs from 0 to 1440"),
                )
            }
        };
        let download_client_id = text(
            CODE,
            "download_client_id",
            self.download_client_id.as_deref().unwrap_or(""),
            MAX_NAME,
            false,
        )?;
        let settings = IndexerSettings {
            name,
            kind: kind.key().to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_path,
            categories,
            extra_query,
            priority: priority(CODE, self.priority, 25)?,
            enable_automatic_search: self.enable_automatic_search.unwrap_or(true),
            enable_interactive_search: self.enable_interactive_search.unwrap_or(true),
            minimum_seeders,
            query_limit,
            grab_limit,
            limit_period,
            search_pages,
            cache_minutes,
            download_client_id: (!download_client_id.is_empty()).then_some(download_client_id),
            tags: crate::tags::check(CODE, "tags", &self.tags)?,
            rss: self.rss.unwrap_or(true),
            multi_languages: multi_languages(CODE, &self.multi_languages)?,
        };
        Ok((settings, secret(CODE, "api_key", self.api_key.as_deref())?))
    }
}

/// The most accounts one built-in Usenet client holds.
pub const MAX_ACCOUNTS: usize = 20;
/// The most path mappings a client has.
pub const MAX_PATH_MAPPINGS: usize = 50;
/// The most connections one account opens.
pub const MAX_CONNECTIONS: i64 = 200;
/// The highest account priority (0 is the primary).
pub const MAX_ACCOUNT_PRIORITY: i64 = 99;

/// 422 `field_not_for_mode`: `field` belongs to the other mode.
fn not_for_mode(field: &str, mode: Mode) -> api::Error {
    api::Error::new(
        crate::codes::FIELD_NOT_FOR_MODE,
        format!("{field} is not for a client in {} mode", mode.key()),
    )
    .with_details(serde_json::json!({ "field": field }))
}

/// 400: `field` belongs to another kind of client.
fn not_for_kind(field: &str, kind: ClientKind) -> api::Error {
    Invalid::new(field.to_string(), Expected::Object, Got::Invalid).error(
        crate::codes::INVALID_DOWNLOAD_CLIENT,
        format!("{field} is not for the {} kind", kind.key()),
    )
}

/// A whole number from `min` to `max`; `default` when not sent.
fn whole(
    field: &str,
    value: Option<i64>,
    default: i64,
    min: i64,
    max: i64,
) -> Result<i64, api::Error> {
    match value {
        None => Ok(default),
        Some(v) if (min..=max).contains(&v) => Ok(v),
        Some(_) => Err(
            Invalid::new(field.to_string(), Expected::Integer, Got::OutOfRange)
                .range(min, max)
                .error(
                    crate::codes::INVALID_DOWNLOAD_CLIENT,
                    format!("{field} runs from {min} to {max}"),
                ),
        ),
    }
}

fn check_host(
    code: ErrorCode,
    field: &str,
    host: &str,
    required: bool,
) -> Result<String, api::Error> {
    let host = text(code, field, host, 253, required)?;
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    if host.contains(['/', ' ', '?', '#', '@']) || host.contains("://") {
        return Err(
            Invalid::new(field.to_string(), Expected::String, Got::Malformed).error(
                code,
                format!("{field} is a host name or address, without a scheme or path"),
            ),
        );
    }
    Ok(host)
}

impl AccountInput {
    /// The checked account `i` of a client in `mode`, with the id it keeps
    /// (`saved`: the accounts the saved client has, by id) and its password.
    /// A password left out keeps the saved one (`kept`) only while the account
    /// stays on the address it was saved with ([`secrets::kept`]).
    fn check(
        &self,
        i: usize,
        mode: Mode,
        saved: &std::collections::HashMap<&str, &Account>,
        kept: &AccountPasswords,
    ) -> Result<(Account, String), api::Error> {
        const CODE: ErrorCode = crate::codes::INVALID_DOWNLOAD_CLIENT;
        let field = |name: &str| format!("accounts.{i}.{name}");
        let id = match self.id.as_deref().map(str::trim) {
            None => moss_platform::random::uuid_v4(),
            Some(id) if saved.contains_key(id) => id.to_string(),
            Some(_) => {
                return Err(
                    Invalid::new(field("id"), Expected::String, Got::Unknown).error(
                        CODE,
                        format!(
                            "{} is not an account of this client; leave it out for a new account",
                            field("id")
                        ),
                    ),
                )
            }
        };
        let name = text(CODE, &field("name"), &self.name, MAX_NAME, true)?;
        let host = check_host(CODE, &field("host"), &self.host, true)?;
        let port = match self.port {
            None => {
                return Err(Invalid::new(field("port"), Expected::Integer, Got::Missing)
                    .range(1, 65535)
                    .error(CODE, format!("{} is required", field("port"))))
            }
            Some(p) => whole(&field("port"), Some(p), 0, 1, 65535)? as u16,
        };
        let username = text(
            CODE,
            &field("username"),
            &self.username,
            MAX_NAME * 2,
            false,
        )?;
        let connections = whole(
            &field("connections"),
            self.connections,
            moss_download::engine_usenet::DEFAULT_CONNECTIONS as i64,
            1,
            MAX_CONNECTIONS,
        )? as u32;
        let idle_connections = match (mode, self.idle_connections) {
            (Mode::Download, None) => None,
            (Mode::Download, Some(_)) => {
                return Err(not_for_mode(&field("idle_connections"), mode))
            }
            (Mode::OnDemand, sent) => Some(whole(
                &field("idle_connections"),
                sent,
                i64::from(default_idle_connections(connections)),
                0,
                i64::from(connections),
            )? as u32),
        };
        let priority = whole(
            &field("priority"),
            self.priority,
            0,
            0,
            MAX_ACCOUNT_PRIORITY,
        )? as u8;
        let account = Account {
            id,
            name,
            host,
            port,
            use_tls: self.use_tls,
            username,
            connections,
            idle_connections,
            priority,
            enabled: self.enabled.unwrap_or(true),
        };
        let password = match self.password.as_deref() {
            None => {
                let password = kept.get(&account.id);
                let from = saved.get(account.id.as_str()).and_then(|a| a.destination());
                secrets::kept(
                    &Secret::new(password),
                    from.as_ref(),
                    account.destination().as_ref(),
                    &field("password"),
                )
                .map_err(|e| e.error())?;
                password.to_string()
            }
            Some(p) if p.trim().chars().count() > MAX_SECRET => {
                return Err(text_error(
                    CODE,
                    &field("password"),
                    Got::TooLong,
                    MAX_SECRET,
                ))
            }
            Some(p) => p.trim().to_string(),
        };
        Ok((account, password))
    }
}

impl ClientInput {
    /// The checked settings and the secret to store (`None`: keep the stored
    /// one). `stored` is the saved client a replace changes or a test names;
    /// its kind and mode stay, and its passwords and pause are kept where the
    /// body leaves them out.
    pub fn check(
        &self,
        stored: Option<&Stored<ClientSettings>>,
    ) -> Result<(ClientSettings, Option<Secret>), api::Error> {
        const CODE: ErrorCode = crate::codes::INVALID_DOWNLOAD_CLIENT;
        let name = text(CODE, "name", &self.name, MAX_NAME, true)?;
        let kind = ClientKind::from_key(self.kind.trim())
            .ok_or_else(|| kind_error(ClientKind::ALL.map(ClientKind::key), &self.kind))?;
        let blackhole = kind.is_blackhole();
        let builtin = kind.is_builtin();
        let usenet = kind == ClientKind::BuiltinUsenet;
        let old = stored.map(|s| &s.settings);

        let mode = match (builtin, self.mode.as_deref()) {
            (false, None) => None,
            (false, Some(_)) => return Err(not_for_kind("mode", kind)),
            (true, None) => Some(
                old.and_then(ClientSettings::builtin_mode)
                    .unwrap_or_default(),
            ),
            (true, Some(m)) => Some(downloader::choice(
                "mode",
                Some(m),
                Mode::Download,
                Mode::ALL,
                Mode::key,
            )?),
        };
        if let Some(old) = old {
            let old_kind = old.client_kind();
            if (old_kind.is_builtin() || builtin)
                && (old_kind != kind || old.builtin_mode() != mode)
            {
                return Err(api::Error::new(
                    crate::codes::MODE_FIXED,
                    "a built-in client keeps the kind and mode it was made with, and an external client cannot become a built-in one",
                ));
            }
        }

        if builtin {
            let sent = [
                ("host", !self.host.trim().is_empty()),
                ("port", self.port.is_some()),
                ("use_tls", self.use_tls),
                ("url_base", !self.url_base.trim().is_empty()),
                ("username", !self.username.trim().is_empty()),
                (
                    "secret",
                    self.secret.as_deref().is_some_and(|s| !s.is_empty()),
                ),
            ];
            if let Some((field, _)) = sent.iter().find(|(_, sent)| *sent) {
                return Err(not_for_kind(field, kind));
            }
        }
        let host = if builtin {
            String::new()
        } else {
            check_host(CODE, "host", &self.host, kind.needs_host())?
        };
        let folder = |field: &'static str, value: &str| -> Result<String, api::Error> {
            let value = text(CODE, field, value, MAX_TEXT, blackhole)?;
            if blackhole && !std::path::Path::new(&value).is_absolute() {
                return Err(Invalid::new(field, Expected::AbsolutePath, Got::Malformed)
                    .error(CODE, format!("{field} must be an absolute path")));
            }
            Ok(value)
        };
        let seed_ratio = match self.seed_ratio {
            None => None,
            Some(r) if r.is_finite() && (0.0..=1000.0).contains(&r) => Some(r),
            Some(_) => {
                return Err(
                    Invalid::new("seed_ratio", Expected::Integer, Got::OutOfRange)
                        .range(0, 1000)
                        .error(CODE, "seed_ratio runs from 0 to 1000"),
                )
            }
        };
        let seed_minutes = match self.seed_minutes {
            None => None,
            Some(m) => Some(
                u32::try_from(m)
                    .ok()
                    .filter(|m| *m <= 5_256_000)
                    .ok_or_else(|| {
                        Invalid::new("seed_minutes", Expected::Integer, Got::OutOfRange)
                            .range(0, 5_256_000)
                            .error(CODE, "seed_minutes runs from 0 to 5256000 (ten years)")
                    })?,
            ),
        };
        let on_import_failure = match self.on_import_failure.as_deref() {
            None => Some(OnImportFailure::default()),
            Some(v) => Some(OnImportFailure::from_key(v.trim()).ok_or_else(|| {
                let keys = OnImportFailure::ALL.map(OnImportFailure::key);
                Invalid::new("on_import_failure", Expected::OneOf, Got::Unknown)
                    .allowed(keys)
                    .error(
                        CODE,
                        format!("on_import_failure must be one of {}", keys.join(", ")),
                    )
            })?),
        };
        let watch_folder = folder("watch_folder", &self.watch_folder)?;
        let completed_folder = folder("completed_folder", &self.completed_folder)?;
        let port = match (builtin, self.port) {
            (true, _) => 0,
            (false, None) => kind.default_port(),
            (false, Some(p)) => u16::try_from(p).ok().filter(|&p| p > 0).ok_or_else(|| {
                Invalid::new("port", Expected::Integer, Got::OutOfRange)
                    .range(1, 65535)
                    .error(CODE, "port runs from 1 to 65535")
            })?,
        };
        let url_base = text(CODE, "url_base", &self.url_base, MAX_TEXT, false)?;
        if url_base.contains(['?', '#', ' ']) {
            return Err(text_error(CODE, "url_base", Got::Malformed, MAX_TEXT));
        }
        let username = text(CODE, "username", &self.username, MAX_NAME * 2, false)?;
        let category = text(
            CODE,
            "category",
            self.category.as_deref().unwrap_or(DEFAULT_CATEGORY),
            MAX_NAME,
            false,
        )?;
        let category = if category.is_empty() {
            DEFAULT_CATEGORY.to_string()
        } else {
            category
        };
        if (builtin || blackhole) && !self.path_mappings.is_empty() {
            return Err(not_for_kind("path_mappings", kind));
        }
        let path_mappings = check_path_mappings(&self.path_mappings)?;

        // What each kind and mode takes.
        let on_demand_usenet = usenet && mode == Some(Mode::OnDemand);
        let usenet_only = [
            ("accounts", self.accounts.is_some()),
            ("verify", self.verify.is_some()),
            ("active_jobs", self.active_jobs.is_some()),
            ("repair", self.repair.is_some()),
            ("on_unhealthy", self.on_unhealthy.is_some()),
        ];
        if !usenet {
            if let Some((field, _)) = usenet_only.iter().find(|(_, sent)| *sent) {
                return Err(not_for_kind(field, kind));
            }
        }
        if !builtin && self.speed_limit_bytes_per_second.is_some() {
            return Err(not_for_kind("speed_limit_bytes_per_second", kind));
        }
        if let Some(mode) = mode {
            let on_demand_only = [
                ("repair", self.repair.is_some()),
                ("on_unhealthy", self.on_unhealthy.is_some()),
            ];
            let download_only = [
                (
                    "speed_limit_bytes_per_second",
                    self.speed_limit_bytes_per_second.is_some(),
                ),
                ("active_jobs", self.active_jobs.is_some()),
            ];
            let wrong = match mode {
                Mode::Download => on_demand_only
                    .iter()
                    .find(|(_, sent)| *sent)
                    .map(|(f, _)| *f),
                Mode::OnDemand => download_only
                    .iter()
                    .find(|(_, sent)| *sent)
                    .map(|(f, _)| *f),
            };
            if let Some(field) = wrong {
                return Err(not_for_mode(field, mode));
            }
        }

        let (accounts, secret) = if usenet {
            let (accounts, passwords) = self.check_accounts(mode.unwrap_or_default(), stored)?;
            (accounts, Some(passwords.to_secret()))
        } else {
            (Vec::new(), secret(CODE, "secret", self.secret.as_deref())?)
        };
        let pausable = mode == Some(Mode::Download);
        let kept_pause = old.filter(|o| o.pausable() && pausable);
        let settings = ClientSettings {
            name,
            kind: kind.key().to_string(),
            host,
            port,
            use_tls: self.use_tls && !builtin,
            url_base,
            username,
            category,
            priority: priority(CODE, self.priority, 1)?,
            enabled: self.enabled.unwrap_or(true),
            remove_completed: self.remove_completed.unwrap_or(true),
            remove_failed: self.remove_failed.unwrap_or(true),
            watch_folder,
            completed_folder,
            mode,
            accounts,
            seed_ratio,
            seed_minutes,
            speed_limit_bytes_per_second: if pausable {
                downloader::check_speed_limit(self.speed_limit_bytes_per_second)?
            } else {
                None
            },
            verify: if usenet {
                Some(downloader::choice(
                    "verify",
                    self.verify.as_deref(),
                    Verify::default(),
                    Verify::ALL,
                    Verify::key,
                )?)
            } else {
                None
            },
            active_jobs: if usenet && pausable {
                Some(downloader::choice(
                    "active_jobs",
                    self.active_jobs.as_deref(),
                    ActiveJobs::default(),
                    ActiveJobs::ALL,
                    ActiveJobs::key,
                )?)
            } else {
                None
            },
            repair: if on_demand_usenet {
                Some(downloader::choice(
                    "repair",
                    self.repair.as_deref(),
                    Repair::default(),
                    Repair::ALL,
                    Repair::key,
                )?)
            } else {
                None
            },
            on_unhealthy: if on_demand_usenet {
                Some(downloader::choice(
                    "on_unhealthy",
                    self.on_unhealthy.as_deref(),
                    OnUnhealthy::default(),
                    OnUnhealthy::ALL,
                    OnUnhealthy::key,
                )?)
            } else {
                None
            },
            paused: kept_pause.is_some_and(|o| o.paused),
            resume_at: kept_pause.and_then(|o| o.resume_at),
            on_import_failure,
            redownload_failed: Some(self.redownload_failed.unwrap_or(true)),
            tags: crate::tags::check(CODE, "tags", &self.tags)?,
            path_mappings,
        };
        Ok((settings, secret))
    }

    /// The accounts of a built-in Usenet client in `mode`, the primary first,
    /// and their passwords. An account `id` must be one of `stored`'s, whose
    /// password it keeps when none is sent.
    fn check_accounts(
        &self,
        mode: Mode,
        stored: Option<&Stored<ClientSettings>>,
    ) -> Result<(Vec<Account>, AccountPasswords), api::Error> {
        const CODE: ErrorCode = crate::codes::INVALID_DOWNLOAD_CLIENT;
        let list = self.accounts.as_deref().unwrap_or_default();
        if list.is_empty() {
            return Err(Invalid::new("accounts", Expected::List, Got::Missing)
                .min(1)
                .error(CODE, "a Usenet client needs at least one account"));
        }
        if list.len() > MAX_ACCOUNTS {
            return Err(Invalid::new("accounts", Expected::List, Got::TooLong)
                .max(MAX_ACCOUNTS)
                .error(
                    CODE,
                    format!("a Usenet client has at most {MAX_ACCOUNTS} accounts"),
                ));
        }
        let saved = stored.filter(|s| s.settings.client_kind() == ClientKind::BuiltinUsenet);
        let accounts_saved: std::collections::HashMap<&str, &Account> = saved
            .map(|s| {
                s.settings
                    .accounts
                    .iter()
                    .map(|a| (a.id.as_str(), a))
                    .collect()
            })
            .unwrap_or_default();
        let kept = saved
            .and_then(|s| AccountPasswords::parse(&s.secret))
            .unwrap_or_default();
        let mut accounts = Vec::with_capacity(list.len());
        let mut passwords = AccountPasswords::default();
        for (i, input) in list.iter().enumerate() {
            let (account, password) = input.check(i, mode, &accounts_saved, &kept)?;
            if accounts.iter().any(|a: &Account| a.id == account.id) {
                return Err(Invalid::new(
                    format!("accounts.{i}.id"),
                    Expected::String,
                    Got::Invalid,
                )
                .error(CODE, "an account is listed twice"));
            }
            passwords.set(&account.id, &password);
            accounts.push(account);
        }
        if !accounts.iter().any(|a| a.enabled) {
            return Err(Invalid::new("accounts", Expected::List, Got::Invalid)
                .error(CODE, "at least one account must be enabled"));
        }
        accounts.sort_by_key(|a| a.priority);
        Ok((accounts, passwords))
    }
}

/// The checked, trimmed path mappings of an outside client, in the order
/// sent. A remote folder is listed once (trailing `/` and `\` do not count),
/// and a local folder is absolute.
fn check_path_mappings(list: &[PathMappingInput]) -> Result<Vec<PathMapping>, api::Error> {
    const CODE: ErrorCode = crate::codes::INVALID_PATH_MAPPING;
    if list.len() > MAX_PATH_MAPPINGS {
        return Err(Invalid::new("path_mappings", Expected::List, Got::TooLong)
            .max(MAX_PATH_MAPPINGS)
            .error(
                CODE,
                format!("a client has at most {MAX_PATH_MAPPINGS} path mappings"),
            ));
    }
    let folder = |path: &str| path.trim_end_matches(['/', '\\']).to_string();
    let mut mappings: Vec<PathMapping> = Vec::with_capacity(list.len());
    for (i, input) in list.iter().enumerate() {
        let field = |name: &str| format!("path_mappings.{i}.{name}");
        let remote_path = text(
            CODE,
            &field("remote_path"),
            &input.remote_path,
            MAX_TEXT,
            true,
        )?;
        let local_path = text(
            CODE,
            &field("local_path"),
            &input.local_path,
            MAX_TEXT,
            true,
        )?;
        if !std::path::Path::new(&local_path).is_absolute() {
            return Err(
                Invalid::new(field("local_path"), Expected::AbsolutePath, Got::Malformed).error(
                    CODE,
                    format!("{} must be an absolute path", field("local_path")),
                ),
            );
        }
        if mappings
            .iter()
            .any(|m| folder(&m.remote_path) == folder(&remote_path))
        {
            return Err(
                Invalid::new(field("remote_path"), Expected::String, Got::Invalid)
                    .error(CODE, format!("{} is mapped twice", field("remote_path"))),
            );
        }
        mappings.push(PathMapping {
            remote_path,
            local_path,
        });
    }
    Ok(mappings)
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
