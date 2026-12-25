//! Deluge, through the web UI's JSON-RPC (`/json`, a password and a
//! `_session_id` cookie). Written from Deluge's web API docs. Categories use
//! Deluge's Label plugin, which must be enabled; the test says so when it is
//! not.

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::{
    info_hash_of_file, info_hash_of_magnet, ClientKind, ClientStatus, Connection, DownloadClient,
    DownloadItem, Error, Grab, GrabSource, ItemStatus,
};

/// A Deluge web UI.
pub struct Deluge {
    connection: Connection,
    http: reqwest::Client,
    cookie: Mutex<Option<String>>,
}

impl Deluge {
    /// An adapter for the web UI at `connection`.
    pub fn new(connection: Connection, http: reqwest::Client) -> Deluge {
        Deluge {
            connection,
            http,
            cookie: Mutex::new(None),
        }
    }

    fn url(&self) -> String {
        format!("{}/json", self.connection.base_url())
    }

    async fn send(
        &self,
        method: &str,
        params: Value,
        cookie: Option<&str>,
    ) -> Result<(Value, Option<String>), Error> {
        let mut request = self
            .http
            .post(self.url())
            .json(&json!({ "method": method, "params": params, "id": 1 }));
        if let Some(c) = cookie {
            request = request.header(reqwest::header::COOKIE, c);
        }
        let response = request.send().await.map_err(Error::from_reqwest)?;
        let status = response.status();
        if !status.is_success() {
            return Err(Error::Http(status.as_u16()));
        }
        let set_cookie = response
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| {
                let pair = v.split(';').next()?.trim();
                pair.starts_with("_session_id=").then(|| pair.to_string())
            });
        let value: Value = response
            .json()
            .await
            .map_err(|e| Error::Answer(format!("not JSON: {}", e.without_url())))?;
        if let Some(err) = value.get("error").filter(|e| !e.is_null()) {
            let message = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Deluge refused the call");
            // Code 1 is "Not authenticated".
            if err.get("code").and_then(Value::as_i64) == Some(1) {
                return Err(Error::Auth);
            }
            return Err(Error::Refused(message.to_string()));
        }
        Ok((
            value.get("result").cloned().unwrap_or(Value::Null),
            set_cookie,
        ))
    }

    /// Signs in, and connects the web UI to its first daemon when it is not
    /// connected yet.
    async fn login(&self) -> Result<String, Error> {
        let (ok, cookie) = self
            .send("auth.login", json!([self.connection.secret.reveal()]), None)
            .await?;
        if ok != Value::Bool(true) {
            return Err(Error::Auth);
        }
        let cookie = cookie.unwrap_or_default();
        let (connected, _) = self.send("web.connected", json!([]), Some(&cookie)).await?;
        if connected != Value::Bool(true) {
            let (hosts, _) = self.send("web.get_hosts", json!([]), Some(&cookie)).await?;
            let host = hosts
                .as_array()
                .and_then(|h| h.first())
                .and_then(|h| h.get(0))
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Refused("Deluge has no daemon to connect to".into()))?
                .to_string();
            self.send("web.connect", json!([host]), Some(&cookie))
                .await?;
        }
        Ok(cookie)
    }

    /// Calls with the session, signing in again once when it ended.
    async fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        let mut renewed = false;
        loop {
            let cookie = {
                let mut guard = self.cookie.lock().await;
                if guard.is_none() || renewed {
                    *guard = Some(self.login().await?);
                }
                guard.clone().unwrap_or_default()
            };
            match self.send(method, params.clone(), Some(&cookie)).await {
                Err(Error::Auth) if !renewed => {
                    renewed = true;
                    continue;
                }
                other => return other.map(|(v, _)| v),
            }
        }
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn item(hash: &str, t: &Value) -> DownloadItem {
    let state = t.get("state").and_then(Value::as_str).unwrap_or("");
    let finished = t
        .get("is_finished")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (status, seeding, message) = match state {
        "Paused" if finished => (ItemStatus::Completed, false, None),
        "Paused" => (ItemStatus::Paused, false, None),
        "Queued" | "Checking" | "Allocating" => (ItemStatus::Queued, false, None),
        "Seeding" => (ItemStatus::Completed, true, None),
        "Error" => (
            ItemStatus::Warning,
            false,
            text(t.get("message")).or(Some("Deluge reports an error".into())),
        ),
        _ => (ItemStatus::Downloading, false, None),
    };
    let total = t.get("total_size").and_then(Value::as_u64);
    let done = t.get("total_done").and_then(Value::as_u64);
    let save = text(t.get("save_path")).unwrap_or_default();
    let name = text(t.get("name")).unwrap_or_default();
    DownloadItem {
        id: hash.to_ascii_lowercase(),
        title: name.clone(),
        category: text(t.get("label")).unwrap_or_default(),
        status,
        total_bytes: total,
        remaining_bytes: match (total, done) {
            (Some(t), Some(d)) => Some(t.saturating_sub(d)),
            _ => None,
        },
        eta: t
            .get("eta")
            .and_then(Value::as_f64)
            .filter(|&e| e > 0.0)
            .map(|e| Duration::from_secs(e as u64)),
        output_path: (!save.is_empty() && !name.is_empty())
            .then(|| format!("{}/{name}", save.trim_end_matches(['/', '\\']))),
        message,
        seeding,
        step: None,
        step_percent: None,
        finished_at: None,
        retryable: false,
    }
}

#[async_trait]
impl DownloadClient for Deluge {
    fn kind(&self) -> ClientKind {
        ClientKind::Deluge
    }

    async fn test(&self) -> Result<ClientStatus, Error> {
        let version = self.call("daemon.info", json!([])).await?;
        let version = version
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::Answer("no version in the answer".into()))?;
        let plugins = self.call("core.get_enabled_plugins", json!([])).await?;
        let has_label = plugins
            .as_array()
            .is_some_and(|p| p.iter().any(|n| n.as_str() == Some("Label")));
        if !has_label {
            return Err(Error::Refused(
                "enable Deluge's Label plugin: kownip files its torrents under a label".into(),
            ));
        }
        let category = self.connection.category().to_ascii_lowercase();
        let labels = self.call("label.get_labels", json!([])).await?;
        if !labels
            .as_array()
            .is_some_and(|l| l.iter().any(|n| n.as_str() == Some(category.as_str())))
        {
            self.call("label.add", json!([category])).await?;
        }
        let dir = self
            .call("core.get_config_value", json!(["download_location"]))
            .await?;
        Ok(ClientStatus {
            version,
            output_dirs: dir.as_str().map(str::to_string).into_iter().collect(),
        })
    }

    async fn add(&self, grab: &Grab) -> Result<String, Error> {
        let (method, params, hash) = match &grab.source {
            GrabSource::Magnet(m) => (
                "core.add_torrent_magnet",
                json!([m, {}]),
                info_hash_of_magnet(m).or_else(|| grab.info_hash.clone()),
            ),
            GrabSource::Url(u) => (
                "core.add_torrent_url",
                json!([u, {}]),
                grab.info_hash.clone(),
            ),
            GrabSource::File { file_name, bytes } => (
                "core.add_torrent_file",
                json!([
                    file_name,
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                    {}
                ]),
                info_hash_of_file(bytes).or_else(|| grab.info_hash.clone()),
            ),
        };
        let answer = self.call(method, params).await?;
        let hash = text(Some(&answer))
            .or(hash)
            .map(|h| h.to_ascii_lowercase())
            .ok_or_else(|| Error::Refused("Deluge did not add the torrent".into()))?;
        let label = self.connection.category().to_ascii_lowercase();
        self.call("label.set_torrent", json!([hash, label])).await?;
        Ok(hash)
    }

    async fn items(&self) -> Result<Vec<DownloadItem>, Error> {
        let label = self.connection.category().to_ascii_lowercase();
        let answer = self
            .call(
                "web.update_ui",
                json!([
                    ["name", "state", "total_size", "total_done", "eta", "save_path", "label",
                     "is_finished", "message"],
                    { "label": label }
                ]),
            )
            .await?;
        let torrents = answer
            .get("torrents")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        Ok(torrents
            .iter()
            .map(|(hash, t)| item(hash, t))
            .filter(|i| i.category.eq_ignore_ascii_case(&label))
            .collect())
    }

    async fn remove(&self, id: &str, delete_data: bool) -> Result<(), Error> {
        match self
            .call(
                "core.remove_torrent",
                json!([id.to_ascii_lowercase(), delete_data]),
            )
            .await
        {
            // An unknown torrent is already gone.
            Err(Error::Refused(m)) if m.to_ascii_lowercase().contains("not found") => Ok(()),
            other => other.map(|_| ()),
        }
    }

    async fn pause(&self, id: &str) -> Result<(), Error> {
        // Deluge 2 takes one id; an unknown one is refused.
        self.call("core.pause_torrent", json!([id.to_ascii_lowercase()]))
            .await?;
        Ok(())
    }

    async fn resume(&self, id: &str) -> Result<(), Error> {
        self.call("core.resume_torrent", json!([id.to_ascii_lowercase()]))
            .await?;
        Ok(())
    }
}
