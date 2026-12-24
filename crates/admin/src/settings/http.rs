//! `GET` and `PATCH /api/v1/admin/config`, and `POST
//! /api/v1/admin/server/restart`. Port of `internal/admin/settings/http.go`.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;
use serde_json::Value;

use moss_platform::api::{self, Failure, Level};
use moss_platform::config::{Resolved, Setting, SettingType, SettingValue, Settings, Source};
use moss_platform::http::client_addr::TrustedProxies;
use moss_platform::identity::{self, CurrentUser};

use super::service::Service;

/// Starts a restart of the whole server. It returns at once: the server
/// stops after the answer to the request that asked for it.
pub type Restart = Arc<dyn Fn() + Send + Sync>;

/// Serves `GET` and `PATCH /api/v1/admin/config`, and `POST
/// /api/v1/admin/server/restart` when the process can restart itself.
pub struct Handler {
    svc: Arc<Service>,
    proxies: Option<Arc<TrustedProxies>>,
    restart: Option<Restart>,
    /// What the automatic value of a setting is on this server, by key.
    automatic: BTreeMap<&'static str, i64>,
}

impl Handler {
    /// Builds the handler over `svc`.
    pub fn new(svc: Arc<Service>) -> Handler {
        Handler {
            svc,
            proxies: None,
            restart: None,
            automatic: BTreeMap::new(),
        }
    }

    /// Lets an admin restart the server: serves `POST
    /// /api/v1/admin/server/restart`, which calls `restart`, and reports
    /// `can_restart` in the settings answer.
    pub fn with_restart(mut self, restart: Restart) -> Handler {
        self.restart = Some(restart);
        self
    }

    /// Reports the last untrusted address that sent `X-Forwarded-For`.
    pub fn with_proxies(mut self, proxies: Arc<TrustedProxies>) -> Handler {
        self.proxies = Some(proxies);
        self
    }

    /// Reports `n` as what the setting `key` comes to while it is automatic.
    pub fn with_automatic(mut self, key: &'static str, n: i64) -> Handler {
        self.automatic.insert(key, n);
        self
    }

    fn to_json(&self, resolved: &[Resolved]) -> ConfigJson {
        ConfigJson {
            items: resolved
                .iter()
                .map(|r| SettingJson {
                    automatic: self.automatic.get(r.key()).copied(),
                    ..item_json(r)
                })
                .collect(),
            untrusted_proxy: self
                .proxies
                .as_ref()
                .and_then(|proxies| proxies.untrusted_forwarder())
                .map(|ip| ip.to_string()),
            can_restart: self.restart.is_some(),
        }
    }

    /// Registers the endpoints on `mux`.
    pub fn routes(self, mux: &mut api::Mux) {
        let restartable = self.restart.is_some();
        let mut routes = api::routes(mux, Arc::new(self));
        routes
            .add("GET /api/v1/admin/config", Level::Admin, get)
            .add("PATCH /api/v1/admin/config", Level::Admin, patch);
        if restartable {
            routes.add(
                "POST /api/v1/admin/server/restart",
                Level::Admin,
                restart_server,
            );
        }
    }
}

/// The settings `patch` sends, each with its value. The settings service
/// accepts the dotted name too, so a check on a setting reads this list and
/// cannot be passed by the other name. An unknown key is left out; the service
/// refuses it.
fn resolve_keys<'a>(
    settings: &'a dyn Settings,
    patch: &'a BTreeMap<String, Box<serde_json::value::RawValue>>,
) -> Vec<(&'a Setting, &'a serde_json::value::RawValue)> {
    patch
        .iter()
        .filter_map(|(name, raw)| settings.find(name).map(|s| (s, raw.as_ref())))
        .collect()
}

pub(super) async fn get(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let resolved = h.svc.get().await?;
    Ok(api::write_json(StatusCode::OK, &h.to_json(&resolved)))
}

pub(super) async fn patch(
    State(h): State<Arc<Handler>>,
    CurrentUser(caller): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let recent = identity::signed_in_recently(request.extensions());
    let patch: BTreeMap<String, Box<serde_json::value::RawValue>> =
        api::decode_json(request).await?;
    let sent = resolve_keys(h.svc.settings(), &patch);
    if !recent && sent.iter().any(|(setting, _)| setting.recent_sign_in) {
        return Err(identity::recent_sign_in_required(
            "changing a setting that controls access",
        ));
    }
    let resolved = h.svc.patch(&caller.id, patch).await?;
    Ok(api::write_json(StatusCode::OK, &h.to_json(&resolved)))
}

/// Starts the restart and answers `202`. The server stops taking requests
/// after this answer is sent, so the caller sees the answer.
pub(super) async fn restart_server(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    if let Some(restart) = &h.restart {
        restart();
    }
    Ok(api::write_json(
        StatusCode::ACCEPTED,
        &serde_json::json!({}),
    ))
}

/// The wire shape of one resolved setting. Field order and `omitempty` follow
/// Go's `settingJSON`.
#[derive(Serialize)]
struct SettingJson {
    key: String,
    name: String,
    label: String,
    page: String,
    #[serde(rename = "type")]
    setting_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    set: Option<bool>,
    source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<Value>,
    writable: bool,
    advanced: bool,
    restart_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    maximum: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    automatic: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<Vec<String>>,
    description: String,
}

#[derive(Serialize)]
struct ConfigJson {
    items: Vec<SettingJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    untrusted_proxy: Option<String>,
    can_restart: bool,
}

fn item_json(r: &Resolved) -> SettingJson {
    let mut item = SettingJson {
        key: r.setting.key.clone(),
        name: r.setting.name.clone(),
        label: r.setting.label.clone(),
        page: r.setting.page.clone(),
        setting_type: r.setting.setting_type.as_str(),
        value: None,
        set: None,
        source: source_str(r.source),
        default: None,
        writable: r.setting.writable,
        advanced: r.setting.advanced,
        restart_required: r.restart_required,
        minimum: None,
        maximum: None,
        automatic: None,
        options: None,
        description: r.setting.description.clone(),
    };
    if r.setting.setting_type == SettingType::Secret {
        item.set = Some(r.set);
        return item;
    }
    item.value = Some(match r.value {
        SettingValue::Integer(n) => Value::from(n),
        SettingValue::Text(ref text) => Value::from(text.clone()),
    });

    if r.setting.has_default {
        let default = if r.setting.setting_type == SettingType::Integer {
            // The registry stores defaults as text; the wire type is an
            // integer, matching value.
            let n = match r.setting.parse(&r.setting.default) {
                Ok(SettingValue::Integer(n)) => n,
                _ => 0,
            };
            Value::from(n)
        } else {
            Value::from(r.setting.default.clone())
        };
        item.default = Some(default);
    }
    if r.setting.setting_type == SettingType::Integer {
        item.minimum = Some(r.setting.min);
        if r.setting.max > 0 {
            item.maximum = Some(r.setting.max);
        }
    }
    if r.setting.setting_type == SettingType::Enum && !r.setting.options.is_empty() {
        item.options = Some(r.setting.options.clone());
    }
    item
}

fn source_str(source: Source) -> &'static str {
    source.as_str()
}
