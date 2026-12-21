//! Values that must not leak into logs, JSON or error messages: API keys,
//! signing keys. Port of `internal/platform/secrets`.
//!
//! A stored secret is also bound to the address it was saved with
//! ([`Destination`]): a save or a test that leaves the secret out keeps it
//! only for that address ([`kept`]), so nobody who may edit a row can send its
//! secret to a host of their choosing without knowing it.

use std::fmt;

use serde::Serialize;

/// What every secret prints as. The log scrubber uses the same text.
pub const REDACTED: &str = "[redacted]";

/// A sensitive string. Every way of printing or encoding it — `Debug`,
/// `Display`, JSON — shows `[redacted]`; the real value is only reachable
/// through [`Secret::reveal`], so a stray log line or a debug dump cannot leak
/// it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret {
    value: String,
}

impl Secret {
    /// Wraps `value`.
    pub fn new(value: impl Into<String>) -> Self {
        Secret {
            value: value.into(),
        }
    }

    /// The real value. Use it only where the secret is actually needed, such as
    /// building a request header.
    pub fn reveal(&self) -> &str {
        &self.value
    }

    /// Whether the secret holds a value.
    pub fn is_set(&self) -> bool {
        !self.value.is_empty()
    }

    /// Whether a value is present, without showing it.
    pub fn redacted(&self) -> &'static str {
        if self.value.is_empty() {
            ""
        } else {
            REDACTED
        }
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.redacted())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.redacted())
    }
}

impl Serialize for Secret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.redacted())
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Secret::new(value)
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Secret::new(value)
    }
}

/// Where a stored secret is sent: the scheme, host and port it was saved
/// with. A path is not part of it: the same server gets the secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    scheme: String,
    host: url::Host<String>,
    port: u16,
}

impl Destination {
    /// The destination of `url` as an HTTP client reaches it: the host the
    /// `url` crate parses (so `https://a@b` is `b`), and the port with the
    /// scheme's default filled in. `None` when `url` names no host or port.
    pub fn of_url(url: &str) -> Option<Destination> {
        let url = url::Url::parse(url.trim()).ok()?;
        Some(Destination {
            scheme: url.scheme().to_string(),
            host: url.host()?.to_owned(),
            port: url.port_or_known_default()?,
        })
    }

    /// The destination `host` and `port` under `scheme` (a name of the
    /// protocol, such as `nntps`). `host` is a name or address, an IPv6 one
    /// with or without brackets, read as a URL host is (lower case,
    /// international names in ASCII). `None` when it is not a host.
    pub fn new(scheme: &str, host: &str, port: u16) -> Option<Destination> {
        let host = host.trim();
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        Some(Destination {
            scheme: scheme.to_ascii_lowercase(),
            host: url::Host::parse(&host).ok()?,
            port,
        })
    }
}

/// A stored secret that the request leaves out, and that would go to another
/// destination than the one it was saved with: it must be sent again.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: the stored secret was saved for another address")]
pub struct SecretRequired {
    /// The secret's field in the request body (`api_key`,
    /// `accounts.0.password`).
    pub field: String,
}

impl SecretRequired {
    /// The 400 `secret_required`; `details.field` names the secret.
    pub fn error(&self) -> crate::api::Error {
        // The message shows under the field, so it does not name it.
        crate::api::Error::new(
            crate::api::codes::SECRET_REQUIRED,
            "type it again: a saved one goes only to the address it was saved with",
        )
        .with_details(serde_json::json!({ "field": self.field }))
    }
}

/// The stored `saved` secret, for a request that leaves out its `field` and
/// would send it to `to`. It was saved with `from`. Kept only when both are
/// known and the same, or when `saved` holds no value; otherwise
/// [`SecretRequired`]. The one rule for every stored secret that goes to an
/// address the row names.
pub fn kept(
    saved: &Secret,
    from: Option<&Destination>,
    to: Option<&Destination>,
    field: &str,
) -> Result<Secret, SecretRequired> {
    match (from, to) {
        _ if !saved.is_set() => Ok(saved.clone()),
        (Some(from), Some(to)) if from == to => Ok(saved.clone()),
        _ => Err(SecretRequired {
            field: field.to_string(),
        }),
    }
}

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;
