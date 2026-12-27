//! The server's public URL (`KOWNIP_SERVER_PUBLIC_URL`) and what it allows:
//! the WebAuthn relying party ID, the origin and the OIDC issuer.

/// A checked public URL. Scheme http or https, a host, an optional port and
/// path; no user info, query or fragment. Stored without a trailing slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicUrl {
    url: url::Url,
}

/// Why a public URL was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// The text is not a URL.
    #[error("is not a valid address: {0}")]
    Invalid(&'static str),
    /// The scheme is not http or https.
    #[error("must start with https:// or http://")]
    Scheme,
    /// The URL has no host.
    #[error("is not a valid address: the server name is missing")]
    NoHost,
    /// The URL has a user name or password.
    #[error("must not contain a user name or password")]
    UserInfo,
    /// The URL has a query or fragment.
    #[error("must not contain a ? or a #")]
    Query,
}

/// The sign-in features the public URL allows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Features {
    /// Passkey sign-in can be offered.
    pub passkeys: bool,
    /// Other apps can sign in through this server (OpenID Connect).
    pub oidc_provider: bool,
}

impl Features {
    /// The features for an optional public URL; none when it is unset.
    pub fn of(url: Option<&PublicUrl>) -> Features {
        url.map(PublicUrl::features).unwrap_or_default()
    }
}

impl PublicUrl {
    /// Check and normalize a public URL.
    pub fn parse(raw: &str) -> Result<PublicUrl, Error> {
        let url = url::Url::parse(raw.trim()).map_err(|e| match e {
            // An address without its scheme, such as `films.example.com`.
            url::ParseError::RelativeUrlWithoutBase => Error::Scheme,
            url::ParseError::EmptyHost => Error::NoHost,
            url::ParseError::InvalidPort => Error::Invalid("the port number is wrong"),
            _ => Error::Invalid("the server name is wrong"),
        })?;
        if url.scheme() != "http" && url.scheme() != "https" {
            return Err(Error::Scheme);
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(Error::NoHost);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Error::UserInfo);
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(Error::Query);
        }
        Ok(PublicUrl { url })
    }

    /// The URL text without a trailing slash.
    pub fn as_str(&self) -> String {
        format!("{}{}", self.origin(), self.url.path().trim_end_matches('/'))
    }

    /// The origin: `scheme://host[:port]`.
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }

    /// The host, as the `url` crate renders it (IPv6 in brackets).
    pub fn host(&self) -> &str {
        self.url.host_str().unwrap_or_default()
    }

    /// The WebAuthn relying party ID: the host when it is a domain name,
    /// none for an IP address.
    pub fn rp_id(&self) -> Option<&str> {
        match self.url.host() {
            Some(url::Host::Domain(d)) => Some(d),
            _ => None,
        }
    }

    /// The OIDC issuer.
    pub fn issuer(&self) -> String {
        self.as_str()
    }

    /// Whether browsers treat the address as a secure context: https, or a
    /// loopback host.
    pub fn is_secure_context(&self) -> bool {
        if self.url.scheme() == "https" {
            return true;
        }
        match self.url.host() {
            Some(url::Host::Domain(d)) => d == "localhost" || d.ends_with(".localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        }
    }

    /// The sign-in features this URL allows.
    pub fn features(&self) -> Features {
        let secure = self.is_secure_context();
        Features {
            passkeys: secure && self.rp_id().is_some(),
            oidc_provider: secure,
        }
    }
}

#[cfg(test)]
#[path = "publicurl_tests.rs"]
mod tests;
