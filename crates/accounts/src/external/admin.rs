//! The admin side: adding, changing, testing and deleting providers, with
//! every field check.

use std::sync::Arc;

use super::metadata::{Discovered, Status};
use super::store::{Provider, SecretChange, UnknownUsers};
use super::{Error, Result, Service};
use moss_platform::random;
use moss_platform::secrets::Secret;

/// The longest label, in characters.
pub const MAX_LABEL_CHARS: usize = 40;
/// The longest issuer, in bytes.
pub const MAX_ISSUER_BYTES: usize = 2048;
/// The longest client id, in bytes.
pub const MAX_CLIENT_ID_BYTES: usize = 255;
/// The longest scope list, in bytes.
pub const MAX_SCOPES_BYTES: usize = 512;
/// The longest CA certificate field, in bytes.
pub const MAX_CA_CERT_BYTES: usize = 64 * 1024;
/// The scopes asked for when the admin gives none.
pub const DEFAULT_SCOPES: &str = "openid profile email";

/// A provider as the admin sends it. `client_secret` left out keeps the
/// stored secret; an empty one clears it.
#[derive(Debug, Clone, Default)]
pub struct Input {
    /// The button label.
    pub label: String,
    /// Whether the provider is on.
    pub enabled: bool,
    /// The issuer URL.
    pub issuer: String,
    /// The client id.
    pub client_id: String,
    /// The client secret, when sent.
    pub client_secret: Option<Secret>,
    /// The scopes; the default when left out.
    pub scopes: Option<String>,
    /// `refuse`, `pending` or `create`; `refuse` when left out.
    pub unknown_users: Option<String>,
    /// Whether plain http is allowed on the issuer's host.
    pub allow_http: bool,
    /// Extra trusted CA certificates, PEM; empty or left out for none.
    pub ca_cert: Option<String>,
    /// The button order; the end of the list when left out on create, the
    /// current place on replace.
    pub position: Option<i64>,
}

/// A provider with what the admin page shows beside it.
#[derive(Debug, Clone)]
pub struct View {
    /// The stored provider.
    pub provider: Provider,
    /// Where the provider sends people back; `None` without a public URL.
    pub redirect_uri: Option<String>,
    /// How many outside accounts are linked through it.
    pub link_count: i64,
    /// How many accounts it made wait for approval.
    pub pending_count: i64,
    /// The last fetch from the provider.
    pub status: Status,
}

/// What a passing test found.
#[derive(Debug, Clone)]
pub struct TestResult {
    /// The issuer.
    pub issuer: String,
    /// The provider's sign-in page.
    pub authorization_endpoint: String,
    /// The token endpoint.
    pub token_endpoint: String,
    /// The userinfo endpoint, when it has one.
    pub userinfo_endpoint: Option<String>,
    /// How many signing keys it publishes.
    pub signing_keys: usize,
}

fn invalid(field: &'static str, message: impl Into<String>) -> Error {
    Error::Invalid {
        field,
        message: message.into(),
    }
}

/// Checks and normalises the label.
fn check_label(label: &str) -> Result<String> {
    let label = label.trim();
    let chars = label.chars().count();
    if chars == 0 || chars > MAX_LABEL_CHARS || label.chars().any(char::is_control) {
        return Err(invalid(
            "label",
            format!("the label must be 1 to {MAX_LABEL_CHARS} characters"),
        ));
    }
    Ok(label.to_string())
}

/// Checks the issuer: an absolute URL with a host and no query, fragment or
/// user info; https unless plain http is allowed. A literal address that
/// moss would never reach is refused here already.
pub fn check_issuer(issuer: &str, allow_http: bool) -> Result<String> {
    let issuer = issuer.trim();
    if issuer.is_empty() || issuer.len() > MAX_ISSUER_BYTES {
        return Err(invalid(
            "issuer",
            format!("the issuer must be 1 to {MAX_ISSUER_BYTES} bytes"),
        ));
    }
    let url = url::Url::parse(issuer).map_err(|_| invalid("issuer", "not an absolute URL"))?;
    if url.host_str().is_none_or(str::is_empty) {
        return Err(invalid("issuer", "the issuer has no host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "issuer",
            "the issuer may not hold a user name or password",
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid(
            "issuer",
            "the issuer may not have a query or fragment",
        ));
    }
    let literal = match url.host() {
        Some(url::Host::Ipv4(ip)) => Some(std::net::IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => Some(std::net::IpAddr::V6(ip)),
        _ => None,
    };
    match url.scheme() {
        "https" => {}
        "http" if !allow_http => {
            return Err(invalid(
                "issuer",
                "the issuer must be https; plain http needs allow_http",
            ))
        }
        "http" => {
            if literal.is_some_and(|ip| !super::fetch::home_network(ip)) {
                return Err(invalid(
                    "issuer",
                    "plain http is only for a provider on a home-network address",
                ));
            }
        }
        _ => return Err(invalid("issuer", "the issuer must be an https URL")),
    }
    if literal.is_some_and(super::fetch::never) {
        return Err(invalid("issuer", "kownip never connects to that address"));
    }
    // The text is kept as typed: discovery must name the same issuer.
    Ok(issuer.to_string())
}

/// Checks the scopes (RFC 6749 3.3 scope tokens) and that `openid` is one.
fn check_scopes(scopes: Option<&str>) -> Result<String> {
    let text = scopes.unwrap_or(DEFAULT_SCOPES);
    if text.len() > MAX_SCOPES_BYTES {
        return Err(invalid(
            "scopes",
            format!("the scopes may be at most {MAX_SCOPES_BYTES} bytes"),
        ));
    }
    let mut tokens: Vec<&str> = Vec::new();
    for token in text.split_ascii_whitespace() {
        let ok = token
            .bytes()
            .all(|b| b == 0x21 || (0x23..=0x5b).contains(&b) || (0x5d..=0x7e).contains(&b));
        if !ok {
            return Err(invalid("scopes", format!("{token:?} is not a scope")));
        }
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    if !tokens.contains(&"openid") {
        return Err(invalid("scopes", "the scopes must contain openid"));
    }
    Ok(tokens.join(" "))
}

fn check_ca_cert(ca_cert: Option<&str>) -> Result<Option<String>> {
    let Some(pem) = ca_cert.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    if pem.len() > MAX_CA_CERT_BYTES || super::fetch::parse_ca_cert(pem).is_err() {
        return Err(invalid(
            "ca_cert",
            "the CA certificate is not PEM certificates",
        ));
    }
    Ok(Some(pem.to_string()))
}

impl Service {
    /// Where provider `id` sends people back: `<public url>/auth/external/<id>/callback`.
    /// `None` while the public URL is unset.
    pub fn redirect_uri(&self, id: &str) -> Option<String> {
        self.signin
            .public_url()
            .map(|url| format!("{}/auth/external/{id}/callback", url.as_str()))
    }

    async fn view(&self, provider: Provider, counts: &Counts) -> View {
        View {
            redirect_uri: self.redirect_uri(&provider.id),
            link_count: counts.links.get(&provider.id).copied().unwrap_or(0),
            pending_count: counts.pending.get(&provider.id).copied().unwrap_or(0),
            status: self.metadata.status(&provider.id),
            provider,
        }
    }

    async fn counts(&self) -> Result<Counts> {
        Ok(Counts {
            links: self.store.link_counts().await?,
            pending: self.store.pending_counts().await?,
        })
    }

    /// Every provider, in button order.
    pub async fn list(&self) -> Result<Vec<View>> {
        let counts = self.counts().await?;
        let mut out = Vec::new();
        for provider in self.store.list().await? {
            out.push(self.view(provider, &counts).await);
        }
        Ok(out)
    }

    /// Provider `id`.
    pub async fn get(&self, id: &str) -> Result<View> {
        let provider = self.store.get(id).await?;
        let counts = self.counts().await?;
        Ok(self.view(provider, &counts).await)
    }

    /// The provider `input` describes, checked, over `base` (its id and
    /// creation time).
    async fn checked(&self, base: Provider, input: &Input) -> Result<Provider> {
        let label = check_label(&input.label)?;
        let issuer = check_issuer(&input.issuer, input.allow_http)?;
        let client_id = input.client_id.trim().to_string();
        if client_id.len() > MAX_CLIENT_ID_BYTES || client_id.chars().any(char::is_control) {
            return Err(invalid(
                "client_id",
                format!("the client id may be at most {MAX_CLIENT_ID_BYTES} bytes"),
            ));
        }
        let unknown_users = match input.unknown_users.as_deref() {
            None => UnknownUsers::Refuse,
            Some(text) => UnknownUsers::parse(text).ok_or_else(|| {
                invalid(
                    "unknown_users",
                    "unknown_users is refuse, pending or create",
                )
            })?,
        };
        let position = input.position.unwrap_or(base.position);
        if position < 0 {
            return Err(invalid("position", "the position may not be negative"));
        }
        Ok(Provider {
            label,
            enabled: input.enabled,
            issuer,
            client_id,
            scopes: check_scopes(input.scopes.as_deref())?,
            unknown_users,
            allow_http: input.allow_http,
            ca_cert: check_ca_cert(input.ca_cert.as_deref())?,
            position,
            updated_at: (self.now)(),
            ..base
        })
    }

    /// The checks of turning a provider on: a public URL, a client id, a
    /// passing test, and a secret unless the provider takes public clients.
    async fn check_turning_on(&self, provider: &Provider) -> Result<()> {
        if self.signin.public_url().is_none() {
            return Err(Error::PublicUrlRequired);
        }
        if provider.client_id.is_empty() {
            return Err(invalid(
                "client_id",
                "turning the provider on needs a client id",
            ));
        }
        let found = self
            .metadata
            .test(provider)
            .await
            .map_err(Error::Unreachable)?;
        if !provider.secret.is_set() && !found.takes_public_clients() {
            return Err(invalid(
                "client_secret",
                "turning the provider on needs a client secret: it does not take clients without one",
            ));
        }
        Ok(())
    }

    /// Adds a provider. It may be saved on before the redirect URI exists
    /// at the provider only if every check of turning on passes.
    pub async fn create(&self, input: Input) -> Result<View> {
        let now = (self.now)();
        let base = Provider {
            id: random::hex(16),
            label: String::new(),
            enabled: false,
            issuer: String::new(),
            client_id: String::new(),
            secret: input.client_secret.clone().unwrap_or_default(),
            secret_unreadable: false,
            scopes: String::new(),
            unknown_users: UnknownUsers::Refuse,
            allow_http: false,
            ca_cert: None,
            position: self.store.next_position().await?,
            created_at: now,
            updated_at: now,
        };
        let provider = self.checked(base, &input).await?;
        if provider.enabled {
            self.check_turning_on(&provider).await?;
        }
        self.store.insert(&provider).await?;
        self.get(&provider.id).await
    }

    /// Replaces provider `id` with `input`, for the admin `caller`; see
    /// [`super::store::Store::update`].
    pub async fn replace(&self, id: &str, input: Input, caller: &str) -> Result<View> {
        let current = self.store.get(id).await?;
        let secret = match &input.client_secret {
            Some(secret) => SecretChange::Set(secret.clone()),
            None => SecretChange::Keep,
        };
        let mut base = current.clone();
        if let SecretChange::Set(secret) = &secret {
            base.secret = secret.clone();
        }
        let provider = self.checked(base, &input).await?;
        if provider.enabled {
            self.check_turning_on(&provider).await?;
        }
        {
            let ways = self.users.ways();
            let held = ways.hold().await;
            self.store.update(&provider, &secret, &held, caller).await?;
        }
        if provider.issuer != current.issuer
            || provider.allow_http != current.allow_http
            || provider.ca_cert != current.ca_cert
        {
            // Turning on already fetched with the new settings.
            if !provider.enabled {
                self.metadata.forget(id);
            }
        }
        self.get(id).await
    }

    /// Deletes provider `id` with its links for the admin `caller`, and ends
    /// the sessions they made; see [`super::store::Store::delete`].
    pub async fn delete(&self, id: &str, remove_dependents: bool, caller: &str) -> Result<()> {
        let ended = {
            let ways = self.users.ways();
            let held = ways.hold().await;
            self.store
                .delete(id, remove_dependents, (self.now)(), &held, caller)
                .await?
        };
        self.metadata.forget(id);
        self.users
            .link_ended(ended.sessions, &ended.users)
            .await
            .map_err(Error::Users)
    }

    /// Runs discovery and fetches the keys of provider `id` now.
    pub async fn test(&self, id: &str) -> Result<TestResult> {
        let provider = self.store.get(id).await?;
        let found: Arc<Discovered> = self
            .metadata
            .test(&provider)
            .await
            .map_err(Error::Unreachable)?;
        Ok(TestResult {
            issuer: found.issuer.clone(),
            authorization_endpoint: found.authorization_endpoint.to_string(),
            token_endpoint: found.token_endpoint.to_string(),
            userinfo_endpoint: found.userinfo_endpoint.as_ref().map(|u| u.to_string()),
            signing_keys: found.keys.len(),
        })
    }
}

struct Counts {
    links: std::collections::HashMap<String, i64>,
    pending: std::collections::HashMap<String, i64>,
}

#[cfg(test)]
#[path = "admin_tests.rs"]
mod tests;
