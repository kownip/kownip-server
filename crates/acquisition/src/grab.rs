//! Grabbing: send a chosen release to a download client and record it.
//!
//! moss fetches the `.nzb` or `.torrent` itself and uploads the file, as
//! Sonarr does: the client may not reach the indexer, a torrent client needs
//! the info hash to find the item again, and a bad link fails here with a
//! clear reason instead of inside the client. A link that redirects to a
//! magnet link is sent as that magnet link.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value as Json;
use thiserror::Error;

use super::health::{Health, HitKind};
use super::search::MatchedFormat;
use crate::clients::model::ClientSettings;
use crate::clients::store::{Store as ClientStore, Stored};
use moss_download::engine_usenet::split_name;
use moss_download::indexer::{nzb_password, page_url, Outbound, Trusted};
use moss_download::{Grab, GrabSource};
use moss_platform::changes::Change;
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

/// The largest `.nzb` or `.torrent` moss fetches.
const MAX_FILE: usize = 20 * 1024 * 1024;

/// How long fetching the file may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);

/// A grab's states.
pub mod state {
    /// Sent to the client.
    pub const GRABBED: &str = "grabbed";
    /// The client is fetching it.
    pub const DOWNLOADING: &str = "downloading";
    /// The client finished; not imported yet.
    pub const COMPLETED: &str = "completed";
    /// The poller is importing the finished download. A grab left here by a
    /// stop goes back to `completed` when the poller starts.
    pub const IMPORTING: &str = "importing";
    /// The client finished but the import failed; waits for an
    /// administrator to retry the import or remove the download.
    pub const IMPORT_FAILED: &str = "import_failed";
    /// The files are in the library.
    pub const IMPORTED: &str = "imported";
    /// The download failed.
    pub const FAILED: &str = "failed";
    /// The client no longer has it.
    pub const LOST: &str = "lost";
    /// An administrator removed it from the client.
    pub const REMOVED: &str = "removed";
    /// Every state, in the order a download moves through them.
    pub const ALL: [&str; 9] = [
        GRABBED,
        DOWNLOADING,
        COMPLETED,
        IMPORTING,
        IMPORT_FAILED,
        IMPORTED,
        FAILED,
        LOST,
        REMOVED,
    ];
    /// The states of a download that is not over.
    pub const OPEN: [&str; 4] = [GRABBED, DOWNLOADING, COMPLETED, IMPORTING];
    /// The states of a download that still shows: open, or waiting for an
    /// administrator.
    pub const ACTIVE: [&str; 5] = [GRABBED, DOWNLOADING, COMPLETED, IMPORTING, IMPORT_FAILED];
}

/// The protocol's stored name.
pub fn protocol_key(p: Protocol) -> &'static str {
    match p {
        Protocol::Usenet => "usenet",
        Protocol::Torrent => "torrent",
    }
}

pub(super) fn protocol_of(key: &str) -> Protocol {
    if key == "torrent" {
        Protocol::Torrent
    } else {
        Protocol::Usenet
    }
}

/// The key in a [`GrabRequest`] target that names the request the grab is
/// for; [`Grabber::grab_as`] moves it to `grabs.request_id`.
pub const REQUEST_KEY: &str = "request_id";

/// A release to grab, as a search listed it.
#[derive(Debug, Clone, PartialEq)]
pub struct GrabRequest {
    /// The indexer that listed it, if known.
    pub indexer_id: Option<String>,
    /// The release name.
    pub title: String,
    /// The indexer's id for the item.
    pub guid: String,
    /// How it is fetched.
    pub protocol: Protocol,
    /// The `.nzb` or `.torrent` link.
    pub download_url: Option<String>,
    /// A magnet link.
    pub magnet_url: Option<String>,
    /// The info hash the indexer gave.
    pub info_hash: Option<String>,
    /// The release's page on its indexer. Only an http or https URL is
    /// kept ([`moss_download::indexer::page_url`]).
    pub info_url: Option<String>,
    /// The size the indexer gave.
    pub size: Option<u64>,
    /// The quality key read from the name.
    pub quality: Option<String>,
    /// The custom formats it matched, with their scores under the profile.
    pub custom_formats: Vec<MatchedFormat>,
    /// The audio languages its name names (`release::LANGUAGES`).
    pub languages: Vec<String>,
    /// What the release is for (JSON), if anything.
    pub target: Option<Json>,
}

/// What the import found about the title in the names of a download's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleCheck {
    /// They name another title: an administrator decides.
    OtherTitle,
    /// An administrator said to import it anyway.
    Trusted,
}

impl TitleCheck {
    /// The stored key.
    pub fn key(self) -> &'static str {
        match self {
            TitleCheck::OtherTitle => "other_title",
            TitleCheck::Trusted => "trusted",
        }
    }

    fn from_key(key: &str) -> Option<TitleCheck> {
        [TitleCheck::OtherTitle, TitleCheck::Trusted]
            .into_iter()
            .find(|c| c.key() == key)
    }
}

/// A stored grab.
#[derive(Debug, Clone, PartialEq)]
pub struct GrabRecord {
    /// What the import found about the title in the file names.
    pub title_check: Option<TitleCheck>,
    /// The id.
    pub id: String,
    /// The client, `None` once it was deleted.
    pub client_id: Option<String>,
    /// The client's name when the grab was made.
    pub client_name: String,
    /// The client's id for the item.
    pub client_item_id: String,
    /// How it is fetched.
    pub protocol: Protocol,
    /// The indexer that listed it.
    pub indexer_id: Option<String>,
    /// The release name.
    pub release_title: String,
    /// The indexer's id for the item.
    pub guid: String,
    /// The torrent info hash.
    pub info_hash: Option<String>,
    /// The release's page on its indexer, an http or https URL. `None` when
    /// the indexer gave none, or for a grab from before grabs kept it.
    pub info_url: Option<String>,
    /// The size in bytes.
    pub size: Option<u64>,
    /// The quality key.
    pub quality: Option<String>,
    /// The custom formats it was grabbed with, with their scores.
    pub custom_formats: Vec<MatchedFormat>,
    /// The audio languages its name names.
    pub languages: Vec<String>,
    /// What it is for.
    pub target: Option<Json>,
    /// One of [`state`].
    pub state: String,
    /// The last message from the client or the import.
    pub message: Option<String>,
    /// When it was grabbed.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
    /// The request whose search made it, if one did.
    pub request_id: Option<String>,
    /// The client category it was sent with. `None` for a grab from before
    /// grabs kept it: it is in the client's category now.
    pub category: Option<String>,
}

impl GrabRecord {
    /// The connection to reach this grab in `client` (its client): the
    /// client's settings, in the category the grab was sent with. A change
    /// of the client's category so does not lose open downloads.
    pub fn connection(&self, client: &Stored<ClientSettings>) -> moss_download::Connection {
        let mut connection = client.connection();
        if let Some(category) = self.category.as_deref().filter(|c| !c.trim().is_empty()) {
            connection.category = category.to_string();
        }
        connection
    }
}

/// A grab that did not happen.
#[derive(Debug, Error)]
pub enum GrabError {
    /// No enabled client downloads this protocol.
    #[error("grab: no enabled download client for {}", protocol_key(*.0))]
    NoClient(Protocol),
    /// Enabled clients download this protocol, but the title's tags allow
    /// none of them (each has tags and shares none with the title).
    #[error(
        "grab: no enabled download client for {} matches the title's tags",
        protocol_key(*.0)
    )]
    NoTaggedClient(Protocol),
    /// The release has no link moss can use.
    #[error("grab: {0}")]
    BadRelease(String),
    /// The `.nzb` or `.torrent` could not be fetched.
    #[error("grab: the indexer link failed: {0}")]
    Fetch(String),
    /// The indexer's grab limit is used up, or it said its download limit
    /// is reached.
    #[error("grab: {indexer} takes no more grabs for now: {text}")]
    Limited {
        /// The indexer's name.
        indexer: String,
        /// Why, in a sentence.
        text: &'static str,
        /// When it frees up, if known.
        until: Option<Timestamp>,
    },
    /// The client the indexer sends its grabs to is gone, disabled, or of
    /// the other protocol.
    #[error("grab: {0}")]
    PinnedClient(String),
    /// The client refused or failed.
    #[error(transparent)]
    Client(moss_download::Error),
    /// The same release is already being downloaded (an active grab has
    /// its guid and indexer, or its info hash).
    #[error("grab: the release is already being downloaded")]
    AlreadyGrabbed {
        /// The active grab.
        grab_id: String,
    },
    /// The request it is for was closed (cancelled, say) meanwhile.
    #[error("grab: the request it is for is closed")]
    RequestClosed,
    /// The database failed.
    #[error("grab: {0}")]
    Store(String),
}

/// Why fetching a release's file failed.
#[derive(Debug)]
enum SourceError {
    /// The indexer said its download limit is reached (HTTP 429 or Newznab
    /// error 500 or 501), with the wait it asked for in seconds.
    Limited(Option<u64>),
    /// Anything else.
    Other(GrabError),
}

impl From<GrabError> for SourceError {
    fn from(e: GrabError) -> SourceError {
        SourceError::Other(e)
    }
}

/// The error an indexer sent instead of a file, if the body is a Newznab
/// error document.
fn indexer_refusal(bytes: &[u8]) -> Option<SourceError> {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
    match moss_download::indexer::parse_caps(&text) {
        Err(e) if e.is_limit() => Some(SourceError::Limited(None)),
        Err(e @ moss_download::indexer::ParseError::Indexer { .. }) => {
            Some(GrabError::Fetch(e.to_string()).into())
        }
        _ => None,
    }
}

/// GETs the file link `url` of a release: an http or https link, every hop
/// checked by `http` (the local network only on the base URL `trusted`). A
/// redirect `http` does not follow is the answer.
async fn get_file(
    http: &Outbound,
    url: &str,
    trusted: Option<&Trusted>,
) -> Result<reqwest::Response, SourceError> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(GrabError::BadRelease("the download link is not http or https".into()).into());
    }
    let response = http
        .get(url, trusted, FETCH_TIMEOUT, None)
        .await
        .map_err(|e| GrabError::Fetch(e.to_string()))?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(SourceError::Limited(
            moss_download::indexer::client::retry_after(response.headers()),
        ));
    }
    Ok(response)
}

/// Where a redirect leads.
fn redirect_of(response: &reqwest::Response) -> Option<&str> {
    if !response.status().is_redirection() {
        return None;
    }
    let location = response.headers().get(reqwest::header::LOCATION)?;
    location.to_str().ok()
}

/// The file in the answer to [`get_file`], up to [`MAX_FILE`].
async fn read_file(response: reqwest::Response) -> Result<Vec<u8>, SourceError> {
    let status = response.status();
    if status.is_redirection() {
        return Err(GrabError::Fetch(format!("redirected with HTTP {status}")).into());
    }
    if !status.is_success() {
        return Err(GrabError::Fetch(format!("HTTP {}", status.as_u16())).into());
    }
    moss_download::indexer::read_body(response, MAX_FILE)
        .await
        .map_err(|e| match e {
            moss_download::indexer::BodyError::TooLarge => {
                GrabError::Fetch("the file is larger than 20 MiB".into()).into()
            }
            moss_download::indexer::BodyError::Read(m) => GrabError::Fetch(m).into(),
        })
}

/// Refuses a file that is not an NZB, with the indexer's own error when it
/// sent one instead.
fn must_be_nzb(bytes: &[u8]) -> Result<(), SourceError> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_lowercase();
    if head.contains("<nzb") {
        return Ok(());
    }
    Err(indexer_refusal(bytes)
        .unwrap_or_else(|| GrabError::Fetch("the indexer did not send an NZB".into()).into()))
}

/// An NZB fetched from a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedNzb {
    /// The file.
    pub bytes: Vec<u8>,
    /// The file name the server gave it (`Content-Disposition`).
    pub name: Option<String>,
}

/// Fetches the NZB at `url`, a link from outside kownip (the `addurl` of the
/// SABnzbd API), by the rules of a grab: the same address check on every hop,
/// the same size and time limits. No indexer stands for the link, so it never
/// reaches the local network.
pub async fn fetch_nzb(http: &Outbound, url: &str) -> Result<FetchedNzb, GrabError> {
    let fetched = async {
        let response = get_file(http, url, None).await?;
        let name = response
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
            .and_then(disposition_name);
        let bytes = read_file(response).await?;
        must_be_nzb(&bytes)?;
        Ok(FetchedNzb { bytes, name })
    };
    fetched.await.map_err(|e| match e {
        SourceError::Limited(_) => {
            GrabError::Fetch("the indexer says its download limit is reached".into())
        }
        SourceError::Other(e) => e,
    })
}

/// The file name in a `Content-Disposition` value: `filename*` (RFC 8187,
/// UTF-8) before `filename`.
fn disposition_name(value: &str) -> Option<String> {
    // A `;` inside quotes belongs to the name.
    let mut quoted = false;
    let parts: Vec<&str> = value
        .split(|c| {
            quoted ^= c == '"';
            c == ';' && !quoted
        })
        .collect();
    let parameter = |name: &str| {
        parts.iter().skip(1).find_map(|part| {
            let (key, text) = part.split_once('=')?;
            let found = key.trim().eq_ignore_ascii_case(name);
            found.then(|| text.trim().trim_matches('"'))
        })
    };
    let extended = || {
        let (charset, rest) = parameter("filename*")?.split_once('\'')?;
        let (_, encoded) = rest.split_once('\'')?;
        if !charset.eq_ignore_ascii_case("utf-8") {
            return None;
        }
        let name = percent_encoding::percent_decode_str(encoded).decode_utf8();
        Some(name.ok()?.into_owned())
    };
    extended()
        .or_else(|| parameter("filename").map(str::to_string))
        .filter(|name| !name.is_empty())
}

/// Keeps grabs.
#[derive(Clone)]
pub struct GrabStore {
    db: Db,
}

const COLUMNS: &str = "id, client_id, client_name, client_item_id, protocol, indexer_id, \
     release_title, guid, info_hash, size, quality, target, state, message, created_at, updated_at, \
     request_id, custom_formats, languages, category, info_url, title_check";

/// The JSON `text` of `column` (`table.column`), read into `T`.
pub(super) fn json_column<T: serde::de::DeserializeOwned>(
    column: &str,
    text: &str,
) -> Result<T, db::Error> {
    serde_json::from_str(text).map_err(|e| db::Error::Query {
        context: format!("read {column}"),
        detail: e.to_string(),
    })
}

fn scan(row: &Row) -> Result<GrabRecord, db::Error> {
    let protocol: String = row.get("protocol")?;
    let size: Option<i64> = row.get("size")?;
    let target: Option<String> = row.get("target")?;
    let custom_formats: String = row.get("custom_formats")?;
    let languages: String = row.get("languages")?;
    let title_check: Option<String> = row.get("title_check")?;
    Ok(GrabRecord {
        title_check: title_check.as_deref().and_then(TitleCheck::from_key),
        id: row.get("id")?,
        client_id: row.get("client_id")?,
        client_name: row.get("client_name")?,
        client_item_id: row.get("client_item_id")?,
        protocol: protocol_of(&protocol),
        indexer_id: row.get("indexer_id")?,
        release_title: row.get("release_title")?,
        guid: row.get("guid")?,
        info_hash: row.get("info_hash")?,
        size: size.and_then(|s| u64::try_from(s).ok()),
        quality: row.get("quality")?,
        custom_formats: json_column("grabs.custom_formats", &custom_formats)?,
        languages: json_column("grabs.languages", &languages)?,
        target: target.and_then(|t| serde_json::from_str(&t).ok()),
        state: row.get("state")?,
        message: row.get("message")?,
        created_at: Timestamp(row.get("created_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
        request_id: row.get("request_id")?,
        category: row.get("category")?,
        info_url: row.get("info_url")?,
    })
}

impl GrabStore {
    /// A store over `db`.
    pub fn new(db: Db) -> GrabStore {
        GrabStore { db }
    }

    /// The database, for the history writers.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Records a grab (with the request that made it, so the request can
    /// find every grab it holds). An `info_url` that is not http or https
    /// is stored as NULL.
    pub async fn insert(&self, g: &GrabRecord) -> Result<(), db::Error> {
        let sql = format!(
            "INSERT INTO grabs ({COLUMNS}) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        );
        self.db
            .query(&sql)
            .bind(g.id.as_str())
            .bind(g.client_id.clone())
            .bind(g.client_name.as_str())
            .bind(g.client_item_id.as_str())
            .bind(protocol_key(g.protocol))
            .bind(g.indexer_id.clone())
            .bind(g.release_title.as_str())
            .bind(g.guid.as_str())
            .bind(g.info_hash.clone())
            .bind(g.size.and_then(|s| i64::try_from(s).ok()))
            .bind(g.quality.clone())
            .bind(g.target.as_ref().map(Json::to_string))
            .bind(g.state.as_str())
            .bind(g.message.clone())
            .bind(g.created_at.0)
            .bind(g.updated_at.0)
            .bind(g.request_id.clone())
            .bind(serde_json::to_string(&g.custom_formats).expect("formats are JSON"))
            .bind(serde_json::to_string(&g.languages).expect("languages are JSON"))
            .bind(g.category.clone())
            .bind(g.info_url.as_deref().and_then(page_url))
            .bind(g.title_check.map(TitleCheck::key))
            .execute(&self.db)
            .await?;
        // The client has this download again (a torrent keeps its id): an
        // owed removal of the earlier one would delete it.
        self.db
            .query(
                "UPDATE grabs SET removal_owed = ? WHERE removal_owed = ? AND client_id = ? \
                 AND LOWER(client_item_id) = LOWER(?)",
            )
            .bind(false)
            .bind(true)
            .bind(g.client_id.clone())
            .bind(g.client_item_id.as_str())
            .execute(&self.db)
            .await?;
        self.db.announce(vec![Change::grab(g.id.as_str())]);
        Ok(())
    }

    /// Deletes a download that is over, and its files, from its client. When
    /// the client cannot do it now, the removal stays owed and the poller asks
    /// again ([`GrabStore::removals_owed`]). It is written down before the
    /// client is asked, so a stop in between loses nothing.
    pub async fn remove_from_client(
        &self,
        grab: &GrabRecord,
        client: &dyn moss_download::DownloadClient,
    ) -> Result<(), moss_download::Error> {
        self.set_removal_owed(&grab.id, true).await;
        let removed = client.remove(&grab.client_item_id, true).await;
        match &removed {
            Ok(()) => self.set_removal_owed(&grab.id, false).await,
            Err(e) => {
                tracing::warn!(grab = %grab.id, error = %e, "downloads: the client did not remove the download; it is asked again")
            }
        }
        removed
    }

    /// The downloads that are over and still have to leave their client.
    pub async fn removals_owed(&self) -> Result<Vec<GrabRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM grabs WHERE removal_owed = ? AND state NOT IN ({}) \
             ORDER BY created_at, id",
            placeholders(state::OPEN.len())
        );
        let query = self.db.query(&sql).bind(true);
        let rows = bind_states(query, &state::OPEN).fetch_all(&self.db).await?;
        rows.iter().map(scan).collect()
    }

    /// Keeps what the import found about the title of grab `id`, or what an
    /// administrator said of it.
    pub async fn set_title_check(
        &self,
        id: &str,
        check: Option<TitleCheck>,
    ) -> Result<(), db::Error> {
        self.db
            .query("UPDATE grabs SET title_check = ? WHERE id = ?")
            .bind(check.map(TitleCheck::key))
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Says whether the client still has to remove grab `id`; a failure is
    /// logged.
    pub(super) async fn set_removal_owed(&self, id: &str, owed: bool) {
        let saved = self
            .db
            .query("UPDATE grabs SET removal_owed = ? WHERE id = ?")
            .bind(owed)
            .bind(id)
            .execute(&self.db)
            .await;
        if let Err(e) = saved {
            tracing::error!(grab = %id, error = %e, "downloads: cannot save that a removal is owed");
        }
    }

    /// The request that made grab `id`, if one did.
    pub async fn request_of(&self, id: &str) -> Result<Option<String>, db::Error> {
        let row = self
            .db
            .query("SELECT request_id FROM grabs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        Ok(match row {
            Some(row) => row.get("request_id")?,
            None => None,
        })
    }

    /// The grabs request `request_id` made, newest first.
    pub async fn of_request(&self, request_id: &str) -> Result<Vec<GrabRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM grabs WHERE request_id = ? ORDER BY created_at DESC, id"
        );
        self.db
            .query(&sql)
            .bind(request_id)
            .fetch_all(&self.db)
            .await?
            .iter()
            .map(scan)
            .collect()
    }

    /// One grab.
    pub async fn get(&self, id: &str) -> Result<Option<GrabRecord>, db::Error> {
        let sql = format!("SELECT {COLUMNS} FROM grabs WHERE id = ?");
        let row = self
            .db
            .query(&sql)
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        row.as_ref().map(scan).transpose()
    }

    /// The newest grabs first, at most `limit`.
    pub async fn list(&self, limit: i64) -> Result<Vec<GrabRecord>, db::Error> {
        let sql = format!("SELECT {COLUMNS} FROM grabs ORDER BY created_at DESC, id LIMIT ?");
        let rows = self.db.query(&sql).bind(limit).fetch_all(&self.db).await?;
        rows.iter().map(scan).collect()
    }

    /// One page of grabs, newest first: those in `states` (every state when
    /// empty) and, with `request_id`, only that request's, after the grab
    /// `after` (its `created_at` and id) when given.
    /// Up to `limit` grabs.
    pub async fn page(
        &self,
        states: &[&str],
        request_id: Option<&str>,
        after: Option<(Timestamp, &str)>,
        limit: i64,
    ) -> Result<Vec<GrabRecord>, db::Error> {
        let mut sql = format!("SELECT {COLUMNS} FROM grabs WHERE 1 = 1");
        if request_id.is_some() {
            sql.push_str(" AND request_id = ?");
        }
        if !states.is_empty() {
            let marks = vec!["?"; states.len()].join(", ");
            sql.push_str(&format!(" AND state IN ({marks})"));
        }
        if after.is_some() {
            sql.push_str(" AND (created_at < ? OR (created_at = ? AND id > ?))");
        }
        sql.push_str(" ORDER BY created_at DESC, id LIMIT ?");
        let mut query = self.db.query(&sql);
        if let Some(request_id) = request_id {
            query = query.bind(request_id);
        }
        for s in states {
            query = query.bind(*s);
        }
        if let Some((at, id)) = after {
            query = query.bind(at.0).bind(at.0).bind(id);
        }
        let rows = query.bind(limit).fetch_all(&self.db).await?;
        rows.iter().map(scan).collect()
    }

    /// Grabs whose download is not over yet ([`state::OPEN`]), oldest
    /// first.
    pub async fn open(&self) -> Result<Vec<GrabRecord>, db::Error> {
        self.in_states(&state::OPEN).await
    }

    /// Grabs in one of `states`, oldest first.
    async fn in_states(&self, states: &[&str]) -> Result<Vec<GrabRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM grabs WHERE state IN ({}) ORDER BY created_at, id",
            placeholders(states.len())
        );
        let mut query = self.db.query(&sql);
        for s in states {
            query = query.bind(*s);
        }
        let rows = query.fetch_all(&self.db).await?;
        rows.iter().map(scan).collect()
    }

    /// Puts grabs left `importing` (the app stopped during their import)
    /// back to `completed`, so the next pass imports them again; how many.
    pub async fn reset_importing(&self, now: Timestamp) -> Result<u64, db::Error> {
        let rows = self
            .db
            .query("UPDATE grabs SET state = ?, updated_at = ? WHERE state = ? RETURNING id")
            .bind(state::COMPLETED)
            .bind(now.0)
            .bind(state::IMPORTING)
            .fetch_all(&self.db)
            .await?;
        let mut changes = Vec::with_capacity(rows.len());
        for row in &rows {
            changes.push(Change::grab(row.get::<String>("id")?));
        }
        self.db.announce(changes);
        Ok(rows.len() as u64)
    }

    /// Grabs imported at `since` or later whose files are not all in the
    /// catalog yet: an import mark (see `import_marks`) without a live
    /// catalog file. The mark goes when the scan saves the file. Oldest
    /// first.
    pub async fn lingering_imports(&self, since: Timestamp) -> Result<Vec<GrabRecord>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM grabs WHERE state = ? AND updated_at >= ? AND EXISTS (\
             SELECT 1 FROM import_marks m WHERE m.grab_id = grabs.id AND NOT EXISTS (\
             SELECT 1 FROM video_files f WHERE f.library_id = m.library_id \
             AND f.rel_path = m.rel_path AND f.removed_at IS NULL)) \
             ORDER BY created_at, id"
        );
        let rows = self
            .db
            .query(&sql)
            .bind(state::IMPORTED)
            .bind(since.0)
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan).collect()
    }

    /// The active grab of the same release: the same non-empty `guid` from
    /// the same indexer, or the same non-empty `info_hash`.
    pub async fn find_active(
        &self,
        guid: &str,
        indexer_id: Option<&str>,
        info_hash: Option<&str>,
    ) -> Result<Option<GrabRecord>, db::Error> {
        let guid = if guid.is_empty() { None } else { Some(guid) };
        let hash = info_hash.filter(|h| !h.is_empty());
        if guid.is_none() && hash.is_none() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {COLUMNS} FROM grabs WHERE state IN ({}) AND (\
             (? IS NOT NULL AND guid = ? AND COALESCE(indexer_id, '') = ?) \
             OR (? IS NOT NULL AND LOWER(info_hash) = LOWER(?))) \
             ORDER BY created_at, id LIMIT 1",
            placeholders(state::ACTIVE.len())
        );
        let mut query = self.db.query(&sql);
        for s in state::ACTIVE {
            query = query.bind(s);
        }
        let row = query
            .bind(guid.map(str::to_string))
            .bind(guid.unwrap_or("").to_string())
            .bind(indexer_id.unwrap_or("").to_string())
            .bind(hash.map(str::to_string))
            .bind(hash.unwrap_or("").to_string())
            .fetch_optional(&self.db)
            .await?;
        row.as_ref().map(scan).transpose()
    }

    /// Grabs that still show (open, or waiting for an administrator after a
    /// failed import), oldest first.
    pub async fn active(&self) -> Result<Vec<GrabRecord>, db::Error> {
        self.in_states(&state::ACTIVE).await
    }

    /// Counts one more poll that did not find the grab in its client, and
    /// returns the count.
    pub async fn mark_missing(&self, id: &str, now: Timestamp) -> Result<i64, db::Error> {
        self.db
            .query(
                "UPDATE grabs SET missing_polls = missing_polls + 1, updated_at = ? WHERE id = ?",
            )
            .bind(now.0)
            .bind(id)
            .execute(&self.db)
            .await?;
        self.db.announce(vec![Change::grab(id)]);
        let row = self
            .db
            .query("SELECT missing_polls FROM grabs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => row.get("missing_polls"),
            None => Ok(0),
        }
    }

    /// Moves a grab that is in one of `from` to `to`, with `message`, and
    /// clears its missed polls; whether it moved. The old state is checked
    /// in the same statement, so a writer that read the grab before another
    /// one changed it cannot put it back: it gets `false` (it lost the
    /// race) and the other writer's state stands.
    pub async fn transition(
        &self,
        id: &str,
        from: &[&str],
        to: &str,
        message: Option<&str>,
        now: Timestamp,
    ) -> Result<bool, db::Error> {
        let moved = self
            .db
            .query(&transition_sql(from.len()))
            .bind(to)
            .bind(message.map(str::to_string))
            .bind(now.0)
            .bind(id);
        let moved = bind_states(moved, from).execute(&self.db).await? > 0;
        if moved {
            self.db.announce(vec![Change::grab(id)]);
        }
        Ok(moved)
    }

    /// [`GrabStore::transition`] inside `tx`, so that what goes with the
    /// move (a blocklist entry) is written only when the grab moved.
    pub async fn transition_tx(
        tx: &mut db::Tx,
        id: &str,
        from: &[&str],
        to: &str,
        message: Option<&str>,
        now: Timestamp,
    ) -> Result<bool, db::Error> {
        let query = tx
            .query(&transition_sql(from.len()))
            .bind(to)
            .bind(message.map(str::to_string))
            .bind(now.0)
            .bind(id);
        let moved = bind_states(query, from).execute_tx(tx).await? > 0;
        if moved {
            tx.announce(Change::grab(id));
        }
        Ok(moved)
    }

    /// Puts a grab in `to` whatever its state: a test fixture.
    #[cfg(any(test, feature = "testing"))]
    pub async fn put_state(
        &self,
        id: &str,
        to: &str,
        message: Option<&str>,
        now: Timestamp,
    ) -> Result<(), db::Error> {
        self.transition(id, &state::ALL, to, message, now).await?;
        Ok(())
    }
}

/// Sends releases to clients.
#[derive(Clone)]
pub struct Grabber {
    clients: ClientStore,
    grabs: GrabStore,
    /// Wakes the download poller after a grab.
    waker: super::poll::PollWaker,
    health: Health,
    client_http: reqwest::Client,
    /// Fetches `.nzb` and `.torrent` links: an indexer gave them, so they
    /// go through the address rule (`indexer::outbound`). A redirect to a
    /// magnet link is not followed, so the link can be read.
    fetch_http: Outbound,
    usenet: Option<Arc<moss_download::engine_usenet::UsenetRuntimes>>,
}

/// A file name for the release: its name with path and control characters
/// replaced, and the extension.
fn file_name(title: &str, ext: &str) -> String {
    let (title, _) = split_name(title);
    let clean: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '"' | '*' | '?' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .take(200)
        .collect();
    format!("{}.{ext}", clean.trim())
}

impl Grabber {
    /// A grabber over the client store and the grab store.
    pub fn new(clients: ClientStore, grabs: GrabStore, waker: super::poll::PollWaker) -> Grabber {
        Grabber {
            health: Health::new(clients.db()),
            clients,
            grabs,
            waker,
            client_http: moss_download::http_client(),
            fetch_http: Outbound::new(),
            usenet: None,
        }
    }

    /// Attaches the built-in Usenet downloaders.
    pub fn with_usenet(
        mut self,
        usenet: Arc<moss_download::engine_usenet::UsenetRuntimes>,
    ) -> Grabber {
        self.usenet = Some(usenet);
        self
    }

    /// The built-in Usenet downloaders, when configured.
    pub fn usenet(&self) -> Option<&Arc<moss_download::engine_usenet::UsenetRuntimes>> {
        self.usenet.as_ref()
    }

    /// The enabled client that takes `protocol`: the lowest priority number,
    /// then the name. With `tags` (a grab for a title), only clients those
    /// tags allow (`super::tags::applies`) are picked; there is no fall back
    /// to the others.
    pub async fn client_for(
        &self,
        protocol: Protocol,
        tags: Option<&[String]>,
    ) -> Result<Stored<ClientSettings>, GrabError> {
        let enabled: Vec<Stored<ClientSettings>> = self
            .clients
            .list_clients()
            .await
            .map_err(|e| GrabError::Store(e.to_string()))?
            .into_iter()
            .filter(|c| c.settings.enabled && c.settings.client_kind().protocol() == protocol)
            .collect();
        if enabled.is_empty() {
            return Err(GrabError::NoClient(protocol));
        }
        let mut clients: Vec<Stored<ClientSettings>> = enabled
            .into_iter()
            .filter(|c| tags.is_none_or(|t| super::tags::applies(t, &c.settings.tags)))
            .collect();
        clients.sort_by(client_order);
        clients
            .into_iter()
            .next()
            .ok_or(GrabError::NoTaggedClient(protocol))
    }

    /// The client store.
    pub fn client_store(&self) -> &ClientStore {
        &self.clients
    }

    /// The grab store.
    pub fn grab_store(&self) -> &GrabStore {
        &self.grabs
    }

    /// The enabled clients a title with `tags` may use (the tag rule), in
    /// [`client_order`]: the clients a request may pin. The first of each
    /// protocol is the one an unpinned grab picks.
    pub async fn eligible_clients(
        &self,
        tags: &[String],
    ) -> Result<Vec<Stored<ClientSettings>>, GrabError> {
        let mut clients: Vec<Stored<ClientSettings>> = self
            .clients
            .list_clients()
            .await
            .map_err(|e| GrabError::Store(e.to_string()))?
            .into_iter()
            .filter(|c| c.settings.enabled && super::tags::applies(tags, &c.settings.tags))
            .collect();
        clients.sort_by(client_order);
        Ok(clients)
    }

    /// Checks a client a request pins, when the request is made: it exists,
    /// is enabled and a title with `tags` may use it. The message says why
    /// not. (The protocol is checked per release in the grab.)
    pub async fn check_request_pin(&self, id: &str, tags: &[String]) -> Result<(), String> {
        let client = match self.clients.get_client(id).await {
            Ok(c) => c,
            Err(crate::clients::store::Error::NotFound) => {
                return Err("no such download client".into())
            }
            Err(e) => return Err(e.to_string()),
        };
        if !client.settings.enabled {
            return Err(format!("{} is disabled", client.settings.name));
        }
        if !super::tags::applies(tags, &client.settings.tags) {
            return Err(format!(
                "{} does not match the title's tags",
                client.settings.name
            ));
        }
        Ok(())
    }

    /// Fetches the release's file, or its magnet link. The link may reach
    /// the local network only on the host and port of `indexer`'s base URL. For the
    /// `builtin` engine, the file name of an NZB holds the password its indexer names.
    async fn source(
        &self,
        req: &GrabRequest,
        indexer: Option<&crate::clients::store::StoredIndexer>,
        builtin: bool,
    ) -> Result<GrabSource, SourceError> {
        let Some(url) = req.download_url.as_deref() else {
            return match (&req.magnet_url, req.protocol) {
                (Some(m), Protocol::Torrent) => Ok(GrabSource::Magnet(m.clone())),
                _ => Err(GrabError::BadRelease("the release has no download link".into()).into()),
            };
        };
        if url.starts_with("magnet:") {
            return Ok(GrabSource::Magnet(url.to_string()));
        }
        let trusted = indexer.and_then(|i| {
            Trusted::of_base_url(&i.row.settings.base_url, i.base_local == Some(true))
        });
        let response = get_file(&self.fetch_http, url, trusted.as_ref()).await?;
        let location = redirect_of(&response).unwrap_or("");
        if location.starts_with("magnet:") && req.protocol == Protocol::Torrent {
            return Ok(GrabSource::Magnet(location.to_string()));
        }
        let password = nzb_password(response.headers(), &req.title);
        let bytes = read_file(response).await?;
        match req.protocol {
            Protocol::Usenet => {
                must_be_nzb(&bytes)?;
                let mut name = file_name(&req.title, "nzb");
                if let (true, Some(password)) = (builtin, &password) {
                    name = format!("{}{{{{{password}}}}}.nzb", name.trim_end_matches(".nzb"));
                }
                Ok(GrabSource::File {
                    file_name: name,
                    bytes,
                })
            }
            Protocol::Torrent => {
                if bytes.first() != Some(&b'd') {
                    return Err(indexer_refusal(&bytes).unwrap_or_else(|| {
                        GrabError::Fetch("the indexer did not send a torrent file".into()).into()
                    }));
                }
                Ok(GrabSource::File {
                    file_name: file_name(&req.title, "torrent"),
                    bytes,
                })
            }
        }
    }

    /// The client a grab from `indexer` goes to: the one the indexer names,
    /// else the first enabled one of the protocol. `tags` (a grab for a
    /// title) must allow the client, the pinned one too.
    async fn client_of(
        &self,
        indexer: Option<&crate::clients::store::StoredIndexer>,
        protocol: Protocol,
        tags: Option<&[String]>,
    ) -> Result<Stored<ClientSettings>, GrabError> {
        let Some((name, pinned)) = indexer.and_then(|i| {
            let s = &i.row.settings;
            s.download_client_id
                .as_deref()
                .map(|c| (s.name.as_str(), c))
        }) else {
            return self.client_for(protocol, tags).await;
        };
        self.pinned_client(pinned, name, protocol, tags).await
    }

    /// The client `pinned` (set for `name`: an indexer, or the request) when
    /// it exists, is enabled, takes `protocol` and `tags` allow it.
    async fn pinned_client(
        &self,
        pinned: &str,
        name: &str,
        protocol: Protocol,
        tags: Option<&[String]>,
    ) -> Result<Stored<ClientSettings>, GrabError> {
        let client = match self.clients.get_client(pinned).await {
            Ok(c) => c,
            Err(crate::clients::store::Error::NotFound) => {
                return Err(GrabError::PinnedClient(format!(
                    "the download client set for {name} no longer exists"
                )))
            }
            Err(e) => return Err(GrabError::Store(e.to_string())),
        };
        if !client.settings.enabled {
            return Err(GrabError::PinnedClient(format!(
                "{}, the download client set for {name}, is disabled",
                client.settings.name
            )));
        }
        if client.settings.client_kind().protocol() != protocol {
            return Err(GrabError::PinnedClient(format!(
                "{}, the download client set for {name}, does not take {} releases",
                client.settings.name,
                protocol_key(protocol)
            )));
        }
        if let Some(tags) = tags {
            if !super::tags::applies(tags, &client.settings.tags) {
                return Err(GrabError::PinnedClient(format!(
                    "{}, the download client set for {name}, does not match the title's tags",
                    client.settings.name
                )));
            }
        }
        Ok(client)
    }

    /// Sends `req` to a client and records the grab: the indexer's client
    /// when it names one, else the first enabled client of the protocol.
    /// A grab with a target is for a title: the title's tags (none when it
    /// is not in the library yet) must allow the client. A
    /// grab from an indexer whose grab limit is used up, or that said its
    /// download limit is reached, is refused before anything is fetched. A
    /// grab for a request that is closed by the time the client would get it
    /// is refused ([`GrabError::RequestClosed`]).
    pub async fn grab(&self, req: &GrabRequest) -> Result<GrabRecord, GrabError> {
        self.grab_as(req, false).await
    }

    /// As [`Self::grab`]; `manual` when an administrator picked the release
    /// (kept in the `grabbed` history row).
    pub async fn grab_as(&self, req: &GrabRequest, manual: bool) -> Result<GrabRecord, GrabError> {
        // At most one open grab per release (the same guid from the same
        // indexer, or the same info hash). The check and the insert below
        // run under a lock on the release's keys, so two grabs of one
        // release at once make one grab and the other finds it
        // (`AlreadyGrabbed`). An in-process lock and not a unique index:
        // the client add comes before the insert (a failed insert would
        // leave an item in the client that no grab knows), and live data
        // can already hold two active grabs of one release, which an index
        // would refuse to build on. moss is one process per database.
        let _held = GRAB_LOCKS.lock(release_keys(req)).await;
        let now = Timestamp::now();
        if let Some(active) = self
            .grabs
            .find_active(
                &req.guid,
                req.indexer_id.as_deref(),
                req.info_hash.as_deref(),
            )
            .await
            .map_err(|e| GrabError::Store(e.to_string()))?
        {
            return Err(GrabError::AlreadyGrabbed { grab_id: active.id });
        }
        // An indexer that is gone (or a grab with none) has no limits.
        let indexer = match req.indexer_id.as_deref() {
            Some(id) => self.clients.get_indexer(id).await.ok(),
            None => None,
        };
        if let Some(indexer) = &indexer {
            let id = indexer.row.id.as_str();
            let settings = &indexer.row.settings;
            let status = self.health.status(id).await.unwrap_or_default();
            if let Some(until) = status.grabs_paused(now) {
                return Err(GrabError::Limited {
                    indexer: settings.name.clone(),
                    text: "it said its download limit is reached",
                    until: Some(until),
                });
            }
            if settings.grab_limit.is_some() {
                let usage = self
                    .health
                    .usage(id, HitKind::Grab, settings.limit_period.duration(), now)
                    .await
                    .unwrap_or_default();
                if usage.left(settings.grab_limit) == Some(0) {
                    return Err(GrabError::Limited {
                        indexer: settings.name.clone(),
                        text: "the grab limit set for it is used up",
                        until: usage.frees_at,
                    });
                }
            }
        }
        // A request's grab names the request in its target (`request_id`);
        // it goes to its own column and not into the stored target.
        let request_id = req
            .target
            .as_ref()
            .and_then(|t| t.get(REQUEST_KEY))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let stored_target = req.target.clone().map(|mut t| {
            if let Some(map) = t.as_object_mut() {
                map.remove(REQUEST_KEY);
            }
            t
        });
        let tags = match &req.target {
            Some(target) => Some(
                super::tags::of_target(&self.clients.db(), target)
                    .await
                    .map_err(|e| GrabError::Store(e.to_string()))?,
            ),
            None => None,
        };
        // A request that pinned a client sends there, ahead of the
        // indexer's client; the pin still has to pass the tag rule.
        let request_pin = req
            .target
            .as_ref()
            .and_then(|t| t.get("client_id"))
            .and_then(serde_json::Value::as_str)
            .filter(|c| !c.is_empty());
        let client = match request_pin {
            Some(pinned) => {
                self.pinned_client(pinned, "the request", req.protocol, tags.as_deref())
                    .await?
            }
            None => {
                self.client_of(indexer.as_ref(), req.protocol, tags.as_deref())
                    .await?
            }
        };
        let fetches = req
            .download_url
            .as_deref()
            .is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"));
        let source = self
            .source(
                req,
                indexer.as_ref(),
                client.settings.client_kind() == moss_download::ClientKind::BuiltinUsenet,
            )
            .await;
        if let (Some(indexer), true) = (&indexer, fetches) {
            let _ = self
                .health
                .record(&indexer.row.id, HitKind::Grab, 1, now)
                .await;
        }
        let source = match source {
            Ok(source) => source,
            Err(SourceError::Other(e)) => return Err(e),
            Err(SourceError::Limited(retry_after)) => {
                let name = match &indexer {
                    Some(indexer) => {
                        let _ = self
                            .health
                            .grabs_limited(&indexer.row.id, retry_after, now)
                            .await;
                        indexer.row.settings.name.clone()
                    }
                    None => "the indexer".into(),
                };
                let status = match &indexer {
                    Some(i) => self.health.status(&i.row.id).await.unwrap_or_default(),
                    None => Default::default(),
                };
                return Err(GrabError::Limited {
                    indexer: name,
                    text: "it said its download limit is reached",
                    until: status.grabs_paused_until,
                });
            }
        };
        let connection = client.connection();
        let category = connection.category().to_string();
        let (title, _) = split_name(&req.title);
        let adapter = moss_download::build_with(
            client.settings.client_kind(),
            connection,
            self.client_http.clone(),
            self.usenet.as_ref(),
        );
        let grab = Grab {
            name: title.clone(),
            source,
            info_hash: req.info_hash.clone(),
        };
        // Last, because the searches and fetches before take long: a request
        // closed by now starts no download. One closed after this line finds
        // the download open, and leaves it.
        if let Some(id) = &request_id {
            let open = super::requests::RequestStore::new(self.grabs.db().clone())
                .wants_downloads(id)
                .await
                .map_err(|e| GrabError::Store(e.to_string()))?;
            if !open {
                return Err(GrabError::RequestClosed);
            }
        }
        let item_id = adapter.add(&grab).await.map_err(GrabError::Client)?;
        let info_hash = match req.protocol {
            Protocol::Torrent => Some(item_id.clone()),
            Protocol::Usenet => None,
        };
        let record = GrabRecord {
            title_check: None,
            id: moss_catalog::new_id(),
            client_id: Some(client.id.clone()),
            client_name: client.settings.name.clone(),
            client_item_id: item_id,
            protocol: req.protocol,
            indexer_id: req.indexer_id.clone(),
            release_title: title,
            guid: req.guid.clone(),
            info_hash,
            info_url: req.info_url.as_deref().and_then(page_url),
            size: req.size,
            quality: req.quality.clone(),
            custom_formats: req.custom_formats.clone(),
            languages: req.languages.clone(),
            target: stored_target,
            state: state::GRABBED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id,
            category: Some(category),
        };
        self.grabs
            .insert(&record)
            .await
            .map_err(|e| GrabError::Store(e.to_string()))?;
        let indexer_name = indexer.as_ref().map(|i| i.row.settings.name.as_str());
        crate::grab_history::grabbed(self.grabs.db(), &record, indexer_name, manual).await;
        // Follow the new grab now rather than at the poller's next tick.
        self.waker.wake();
        Ok(record)
    }
}

/// The keys of the release `req` names, for [`GRAB_LOCKS`]: its guid from
/// its indexer and its info hash, when set.
fn release_keys(req: &GrabRequest) -> Vec<String> {
    let mut keys = Vec::new();
    if !req.guid.is_empty() {
        keys.push(format!(
            "guid|{}|{}",
            req.indexer_id.as_deref().unwrap_or(""),
            req.guid
        ));
    }
    if let Some(hash) = req.info_hash.as_deref().filter(|h| !h.is_empty()) {
        keys.push(format!("hash|{}", hash.to_ascii_lowercase()));
    }
    keys.sort();
    keys
}

/// The releases being grabbed now (see [`Grabber::grab_as`]).
static GRAB_LOCKS: KeyLocks = KeyLocks::new();

/// Async locks by key, made on demand and dropped when no one holds or
/// waits for them.
pub(super) struct KeyLocks(std::sync::Mutex<Option<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>);

impl KeyLocks {
    pub(super) const fn new() -> KeyLocks {
        KeyLocks(std::sync::Mutex::new(None))
    }

    /// Locks every key in `keys` (sorted, so two callers never wait on
    /// each other in a cycle) and holds them until the guards drop.
    pub(super) async fn lock(&self, keys: Vec<String>) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let locks: Vec<Arc<tokio::sync::Mutex<()>>> = {
            let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let map = map.get_or_insert_with(HashMap::new);
            map.retain(|_, l| Arc::strong_count(l) > 1);
            keys.into_iter()
                .map(|k| Arc::clone(map.entry(k).or_default()))
                .collect()
        };
        let mut guards = Vec::with_capacity(locks.len());
        for l in locks {
            guards.push(l.lock_owned().await);
        }
        guards
    }
}

/// The update of [`GrabStore::transition`] for `n` old states.
fn transition_sql(n: usize) -> String {
    format!(
        "UPDATE grabs SET state = ?, message = ?, missing_polls = 0, updated_at = ? \
         WHERE id = ? AND state IN ({})",
        placeholders(n)
    )
}

/// `query` with `states` bound, in order.
fn bind_states(mut query: db::Query, states: &[&str]) -> db::Query {
    for s in states {
        query = query.bind(*s);
    }
    query
}

/// `n` SQL placeholders, comma-separated: "?, ?, ?".
fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

/// The order unpinned grabs pick clients in: by priority, then the oldest
/// first. Never by name, so renaming a client does not move grabs to
/// another one.
pub fn client_order(a: &Stored<ClientSettings>, b: &Stored<ClientSettings>) -> std::cmp::Ordering {
    a.settings
        .priority
        .cmp(&b.settings.priority)
        .then_with(|| a.created_at.0.cmp(&b.created_at.0))
        .then_with(|| a.id.cmp(&b.id))
}

#[cfg(test)]
mod tests {
    use super::disposition_name;

    #[test]
    fn a_fetched_file_has_the_name_its_server_gave_it() {
        for (value, name) in [
            (
                "attachment; filename=\"Show.S01E01.nzb\"",
                Some("Show.S01E01.nzb"),
            ),
            ("attachment;FileName=plain.nzb", Some("plain.nzb")),
            (
                "attachment; filename=\"a; b.nzb\"; size=3",
                Some("a; b.nzb"),
            ),
            (
                "attachment; filename=\"a.nzb\"; filename*=UTF-8''%C3%A9t%C3%A9.nzb",
                Some("été.nzb"),
            ),
            // Not a charset this reads, so the plain name counts.
            (
                "attachment; filename*=x''%E9.nzb; filename=b.nzb",
                Some("b.nzb"),
            ),
            ("attachment; filename=\"\"", None),
            ("attachment", None),
            ("", None),
        ] {
            assert_eq!(disposition_name(value).as_deref(), name, "{value}");
        }
    }
}
