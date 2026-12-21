//! SABnzbd, through its HTTP API (`/api?mode=...&apikey=...&output=json`).
//! Written from the public API docs (sabnzbd.org/wiki/configuration/api).

use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;

use super::{
    ClientKind, ClientStatus, Connection, DownloadClient, DownloadItem, Error, Grab, GrabSource,
    ItemStatus,
};

/// How many history entries one poll reads.
const HISTORY_LIMIT: u32 = 200;

/// A SABnzbd server.
pub struct Sabnzbd {
    connection: Connection,
    http: reqwest::Client,
}

impl Sabnzbd {
    /// An adapter for the server at `connection`.
    pub fn new(connection: Connection, http: reqwest::Client) -> Sabnzbd {
        Sabnzbd { connection, http }
    }

    fn url(&self) -> String {
        format!("{}/api", self.connection.base_url())
    }

    fn params<'a>(
        &'a self,
        mode: &'a str,
        extra: &[(&'a str, &'a str)],
    ) -> Vec<(&'a str, &'a str)> {
        let mut params = vec![
            ("mode", mode),
            ("output", "json"),
            ("apikey", self.connection.secret.reveal()),
        ];
        params.extend_from_slice(extra);
        params
    }

    async fn get(&self, mode: &str, extra: &[(&str, &str)]) -> Result<Value, Error> {
        let response = self
            .http
            .get(self.url())
            .query(&self.params(mode, extra))
            .send()
            .await
            .map_err(Error::from_reqwest)?;
        read(response).await
    }
}

/// Reads an answer: HTTP errors, SABnzbd's `{"status": false, "error": ...}`
/// and the old plain-text `error: ...` form.
///
/// A `"status": false` with no `error` is not a refusal: it is how SABnzbd
/// says that an action matched nothing (`queue&name=delete`, `pause` or
/// `resume` of an id its queue does not hold, an `addfile` that added no
/// job). The answer is returned for the caller to read.
async fn read(response: reqwest::Response) -> Result<Value, Error> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(Error::Auth);
    }
    if !status.is_success() {
        return Err(Error::Http(status.as_u16()));
    }
    let text = response.text().await.map_err(Error::from_reqwest)?;
    let trimmed = text.trim();
    if let Some(message) = trimmed.strip_prefix("error:") {
        return Err(refusal(message.trim()));
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|e| Error::Answer(format!("not JSON: {e}")))?;
    if value.get("status") == Some(&Value::Bool(false)) {
        if let Some(error) = value.get("error") {
            return Err(refusal(error.as_str().unwrap_or("")));
        }
    }
    Ok(value)
}

fn refusal(message: &str) -> Error {
    let lower = message.to_ascii_lowercase();
    if lower.contains("api key") || lower.contains("apikey") || lower.contains("not allowed") {
        Error::Auth
    } else {
        Error::Refused(message.to_string())
    }
}

/// A number SABnzbd may write as a JSON number or as text (`"1024.50"`).
fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `H:MM:SS` or `D:HH:MM:SS` to a duration; `0:00:00` and junk are `None`.
fn time_left(text: &str) -> Option<Duration> {
    let parts: Vec<u64> = text
        .trim()
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let secs = match parts[..] {
        [h, m, s] => h * 3600 + m * 60 + s,
        [d, h, m, s] => d * 86_400 + h * 3600 + m * 60 + s,
        _ => return None,
    };
    (secs > 0).then(|| Duration::from_secs(secs))
}

const MIB: f64 = 1024.0 * 1024.0;

/// What the queue as a whole says: paused, or running with no data coming
/// in (`"status": "Idle"`: SABnzbd's speed is 0).
#[derive(Debug, Clone, Copy)]
struct QueueState {
    paused: bool,
    idle: bool,
}

/// The message of a download that stalls.
const STALLED: &str = "stalled: SABnzbd gets no data for it";

fn queue_item(slot: &Value, queue: QueueState) -> Option<DownloadItem> {
    let id = text(slot.get("nzo_id"))?;
    let raw = slot.get("status").and_then(Value::as_str).unwrap_or("");
    let total = number(slot.get("mb")).map(|mb| (mb * MIB) as u64);
    let left = number(slot.get("mbleft")).map(|mb| (mb * MIB) as u64);
    let status = match raw {
        "Paused" => ItemStatus::Paused,
        "Queued" | "Grabbing" | "Propagating" | "Fetching" if !queue.paused => ItemStatus::Queued,
        _ if queue.paused => ItemStatus::Paused,
        // SABnzbd has no stalled state for a job: a job that downloads while
        // the whole queue gets no data is stuck (the servers give nothing,
        // the articles do not come).
        "Downloading" if queue.idle && left.is_some_and(|l| l > 0) => ItemStatus::Warning,
        _ => ItemStatus::Downloading,
    };
    Some(DownloadItem {
        id,
        title: text(slot.get("filename")).unwrap_or_default(),
        category: text(slot.get("cat")).unwrap_or_default(),
        status,
        total_bytes: total,
        remaining_bytes: left,
        eta: slot
            .get("timeleft")
            .and_then(Value::as_str)
            .and_then(time_left),
        output_path: None,
        message: (status == ItemStatus::Warning).then(|| STALLED.to_string()),
        seeding: false,
        step: None,
        step_percent: None,
        finished_at: None,
        retryable: false,
    })
}

fn history_item(slot: &Value) -> Option<DownloadItem> {
    let id = text(slot.get("nzo_id"))?;
    let raw = slot.get("status").and_then(Value::as_str).unwrap_or("");
    let fail = text(slot.get("fail_message"));
    let status = match raw {
        "Failed" => ItemStatus::Failed,
        "Completed" => ItemStatus::Completed,
        // Queued (for post-processing), QuickCheck, Verifying, Repairing,
        // Fetching (extra blocks), Extracting, Moving, Running (a script).
        _ => ItemStatus::Downloading,
    };
    let total = number(slot.get("bytes")).map(|b| b as u64);
    Some(DownloadItem {
        id,
        title: text(slot.get("name")).unwrap_or_default(),
        category: text(slot.get("category")).unwrap_or_default(),
        status,
        total_bytes: total,
        remaining_bytes: (status == ItemStatus::Completed).then_some(0),
        eta: None,
        output_path: text(slot.get("storage")),
        message: if status == ItemStatus::Failed {
            fail.or_else(|| Some("SABnzbd reports the download failed".into()))
        } else {
            fail
        },
        seeding: false,
        step: None,
        step_percent: None,
        finished_at: None,
        retryable: false,
    })
}

/// The folder a category's downloads land in: its own folder (absolute, or
/// under the complete folder), else the complete folder.
fn category_dir(config: &Value, category: &str) -> Option<String> {
    let complete = text(config.pointer("/config/misc/complete_dir"))?;
    let dir = config
        .pointer("/config/categories")
        .and_then(Value::as_array)
        .and_then(|cats| {
            cats.iter()
                .find(|c| c.get("name").and_then(Value::as_str) == Some(category))
        })
        .and_then(|c| text(c.get("dir")));
    Some(match dir {
        Some(d) if d.starts_with('/') || d.as_bytes().get(1) == Some(&b':') => d,
        Some(d) => format!("{}/{}", complete.trim_end_matches(['/', '\\']), d),
        None => complete,
    })
}

fn first_id(value: &Value) -> Result<String, Error> {
    value
        .get("nzo_ids")
        .and_then(Value::as_array)
        .and_then(|ids| ids.first())
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::Refused("SABnzbd did not add the NZB".into()))
}

#[async_trait]
impl DownloadClient for Sabnzbd {
    fn kind(&self) -> ClientKind {
        ClientKind::Sabnzbd
    }

    async fn test(&self) -> Result<ClientStatus, Error> {
        // `version` needs no key; `get_config` checks it.
        let version = self.get("version", &[]).await?;
        let version = text(version.get("version"))
            .ok_or_else(|| Error::Answer("no version in the answer".into()))?;
        let config = self.get("get_config", &[]).await?;
        let output_dirs = category_dir(&config, self.connection.category())
            .into_iter()
            .collect();
        Ok(ClientStatus {
            version,
            output_dirs,
        })
    }

    async fn add(&self, grab: &Grab) -> Result<String, Error> {
        let category = self.connection.category();
        let answer = match &grab.source {
            GrabSource::Url(url) => {
                self.get(
                    "addurl",
                    &[("name", url), ("nzbname", &grab.name), ("cat", category)],
                )
                .await?
            }
            GrabSource::File { file_name, bytes } => {
                let part = reqwest::multipart::Part::bytes(bytes.clone())
                    .file_name(file_name.clone())
                    .mime_str("application/x-nzb")
                    .map_err(Error::from_reqwest)?;
                let form = reqwest::multipart::Form::new().part("name", part);
                let response = self
                    .http
                    .post(self.url())
                    .query(&self.params("addfile", &[("nzbname", &grab.name), ("cat", category)]))
                    .multipart(form)
                    .send()
                    .await
                    .map_err(Error::from_reqwest)?;
                read(response).await?
            }
            GrabSource::Magnet(_) => {
                return Err(Error::Refused("SABnzbd cannot add a magnet link".into()))
            }
        };
        first_id(&answer)
    }

    async fn items(&self) -> Result<Vec<DownloadItem>, Error> {
        let category = self.connection.category();
        let queue = self
            .get(
                "queue",
                &[("cat", category), ("start", "0"), ("limit", "0")],
            )
            .await?;
        let state = QueueState {
            paused: queue.pointer("/queue/paused") == Some(&Value::Bool(true)),
            idle: queue.pointer("/queue/status").and_then(Value::as_str) == Some("Idle"),
        };
        let limit = HISTORY_LIMIT.to_string();
        let history = self
            .get(
                "history",
                &[("cat", category), ("start", "0"), ("limit", &limit)],
            )
            .await?;
        let in_category = |item: &DownloadItem| item.category.eq_ignore_ascii_case(category);
        let mut items: Vec<DownloadItem> = queue
            .pointer("/queue/slots")
            .and_then(Value::as_array)
            .map(|slots| slots.iter().filter_map(|s| queue_item(s, state)).collect())
            .unwrap_or_default();
        if let Some(slots) = history.pointer("/history/slots").and_then(Value::as_array) {
            items.extend(slots.iter().filter_map(history_item));
        }
        items.retain(in_category);
        Ok(items)
    }

    async fn remove(&self, id: &str, delete_data: bool) -> Result<(), Error> {
        let del = if delete_data { "1" } else { "0" };
        // The id is in the queue or in the history; deleting a missing id
        // is not an error in either.
        self.get(
            "queue",
            &[("name", "delete"), ("value", id), ("del_files", del)],
        )
        .await?;
        self.get(
            "history",
            &[("name", "delete"), ("value", id), ("del_files", del)],
        )
        .await?;
        Ok(())
    }

    async fn pause(&self, id: &str) -> Result<(), Error> {
        // Only a queued job can be paused; an unknown id is not an error
        // (the API does not tell).
        self.get("queue", &[("name", "pause"), ("value", id)])
            .await?;
        Ok(())
    }

    async fn resume(&self, id: &str) -> Result<(), Error> {
        self.get("queue", &[("name", "resume"), ("value", id)])
            .await?;
        Ok(())
    }
}
