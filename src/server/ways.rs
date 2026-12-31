//! Every way to this server, for an app that signed in, and the proof that an
//! address leads to it.
//!
//! An app keeps the ways and tries them after each change of network. Before it
//! sends its session to one, the server there proves with its key that it is
//! the server the app signed in to.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::response::Response;
use http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use url::Host;

use super::oidc_flow::no_store;
use super::Deps;
use moss_accounts::signin::SignIn;
use moss_platform::api::{self, Failure, Level};
use moss_platform::config::publicurl::PublicUrl;
use moss_platform::http::client_addr;
use moss_platform::ratelimit::{retry_after_secs, SlidingWindow};
use moss_platform::server_key::{ServerKey, CHALLENGE_LEN};

/// The proofs one client address gets a second: each costs a signature, and
/// anyone may ask.
const PROOFS_PER_SECOND: usize = 10;
/// The same for an address that is not of the internet. Everybody behind a
/// proxy that is not in the list, or behind Docker's gateway, has the same one.
const SHARED_PROOFS_PER_SECOND: usize = 200;
/// The most client addresses counted at once.
const MAX_CLIENTS: usize = 1024;
/// The longest address a proof is given for.
const ADDRESS_MAX: usize = 512;

#[derive(Clone)]
struct Ctx {
    id: String,
    key: Option<Arc<ServerKey>>,
    /// The addresses in the house.
    local: Arc<dyn Fn() -> Vec<String> + Send + Sync>,
    signin: Arc<SignIn>,
    proofs: Arc<SlidingWindow<IpAddr>>,
}

impl Ctx {
    fn key(&self) -> Result<&ServerKey, Failure> {
        self.key.as_deref().ok_or_else(|| {
            Failure::internal(std::io::Error::other(
                "no key: the database could not give it at the start",
            ))
        })
    }
}

/// Mounts both routes.
pub(super) fn routes(mux: &mut api::Mux, deps: &Deps) {
    let ctx = Ctx {
        id: deps.server_id.clone(),
        key: deps.server_key.clone(),
        local: Arc::clone(&deps.local_urls),
        signin: Arc::clone(&deps.signin),
        proofs: Arc::new(SlidingWindow::new(Duration::from_secs(1), MAX_CLIENTS)),
    };
    api::routes(mux, ctx)
        .add("GET /api/v1/server/addresses", Level::User, addresses)
        .add("POST /api/v1/server/proof", Level::Public, prove);
}

#[derive(Serialize)]
struct AddressesBody {
    id: String,
    public_key: String,
    addresses: Vec<AddressBody>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct AddressBody {
    url: String,
    kind: &'static str,
}

/// `GET /api/v1/server/addresses`. Signed in only: it names addresses inside
/// the house, and the key that the app trusts from then on.
async fn addresses(State(ctx): State<Ctx>) -> Result<Response, Failure> {
    let key = ctx.key()?;
    let public = ctx.signin.public_url();
    Ok(no_store(api::write_json(
        StatusCode::OK,
        &AddressesBody {
            id: ctx.id.clone(),
            public_key: key.public(),
            addresses: ways(public.as_ref(), (ctx.local)()),
        },
    )))
}

/// The address the administrator set, then those of the house.
fn ways(set: Option<&PublicUrl>, local: Vec<String>) -> Vec<AddressBody> {
    let set = set.and_then(|url| {
        let kind = match literal_ip(url) {
            Some(ip) if ip.is_loopback() => return None,
            Some(ip) if moss_discovery::is_near(ip) => "local",
            // Over plain http the session would cross the internet readable.
            _ if url.as_str().starts_with("https://") && !is_localhost(url) => "public",
            _ => return None,
        };
        Some(AddressBody {
            url: url.as_str(),
            kind,
        })
    });
    let mut all: Vec<AddressBody> = set.into_iter().collect();
    for url in local {
        if all.iter().all(|way| way.url != url) {
            all.push(AddressBody { url, kind: "local" });
        }
    }
    all
}

fn is_localhost(url: &PublicUrl) -> bool {
    url.host() == "localhost" || url.host().ends_with(".localhost")
}

/// The IP address in `url`; `None` for a name.
fn literal_ip(url: &PublicUrl) -> Option<IpAddr> {
    match Host::parse(url.host()).ok()? {
        Host::Ipv4(ip) => Some(ip.into()),
        Host::Ipv6(ip) => Some(IpAddr::V6(ip).to_canonical()),
        Host::Domain(_) => None,
    }
}

#[derive(Deserialize)]
struct ProofRequest {
    challenge: String,
    address: String,
}

#[derive(Serialize)]
struct ProofBody {
    signature: String,
}

/// `POST /api/v1/server/proof`: signs the app's challenge for the address the
/// app reaches this server at.
async fn prove(State(ctx): State<Ctx>, request: Request) -> Result<Response, Failure> {
    let client = client_addr::client_addr(&request);
    // Without an address (no real connection) all share one limit.
    let counted = client.map_or(IpAddr::from([0, 0, 0, 0]), counted_as);
    if let Err(wait) = ctx.proofs.take(&counted, proofs_per_second(counted)) {
        return Err(
            api::error(api::codes::RATE_LIMITED, "too many proofs; try again later")
                .with_retry_after(retry_after_secs(wait))
                .into(),
        );
    }
    let outside = from_internet(client, request.headers());
    let body: ProofRequest = api::decode_json(request).await?;
    let challenge = challenge(&body.challenge)
        .ok_or_else(|| invalid("challenge", "challenge must be 64 hex characters"))?;
    let url = address(&body.address).ok_or_else(|| {
        invalid(
            "address",
            "address must be the server's address, http or https",
        )
    })?;
    if outside && is_inside(&url) {
        return Err(api::error(
            crate::codes::PROOF_REFUSED,
            "the address is inside a house, but the request came from the internet",
        )
        .into());
    }
    Ok(no_store(api::write_json(
        StatusCode::OK,
        &ProofBody {
            signature: ctx.key()?.prove(&challenge, &body.address, &ctx.id),
        },
    )))
}

fn invalid(field: &'static str, message: &str) -> api::Error {
    super::invalid_string(
        field,
        crate::codes::INVALID_PROOF_REQUEST,
        message.to_string(),
    )
}

fn proofs_per_second(client: IpAddr) -> usize {
    if is_internet(client) {
        PROOFS_PER_SECOND
    } else {
        SHARED_PROOFS_PER_SECOND
    }
}

/// One home has a whole /64 of IPv6 addresses.
fn counted_as(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            let mut parts = v6.segments();
            parts[4..].fill(0);
            IpAddr::from(parts)
        }
    }
}

fn challenge(text: &str) -> Option<[u8; CHALLENGE_LEN]> {
    hex::decode(text).ok()?.try_into().ok()
}

fn address(text: &str) -> Option<PublicUrl> {
    let fits = text.len() <= ADDRESS_MAX && text.bytes().all(|b| b.is_ascii_graphic());
    fits.then(|| PublicUrl::parse(text).ok()).flatten()
}

/// Whether `url` leads to a machine in the house of whoever uses it: another
/// machine in each house. If the app speaks to one while its request comes in
/// from the internet, that machine is not this server: it passes the question
/// on to get this server's signature.
fn is_inside(url: &PublicUrl) -> bool {
    match Host::parse(url.host()) {
        Ok(Host::Domain(name)) => is_house_name(&name),
        Ok(Host::Ipv4(ip)) => !is_internet(ip.into()),
        Ok(Host::Ipv6(ip)) => !is_internet(ip.into()),
        Err(_) => true,
    }
}

/// A name that no public DNS server has. `name` is in lower case.
fn is_house_name(name: &str) -> bool {
    const ENDS: [&str; 7] = [
        ".local",
        ".lan",
        ".home",
        ".internal",
        ".home.arpa",
        ".localhost",
        ".localdomain",
    ];
    let name = name.strip_suffix('.').unwrap_or(name);
    !name.contains('.') || ENDS.iter().any(|end| name.ends_with(end))
}

/// Whether the request came in from the internet, as far as the server sees.
/// A proxy need not be in the list for that: it takes nothing from the headers
/// but a reason to refuse. A sender can add addresses to them, but cannot
/// remove the one that the proxy adds.
fn from_internet(client: Option<IpAddr>, headers: &HeaderMap) -> bool {
    client.is_some_and(is_internet) || hops(headers).any(|hop| hop.is_none_or(is_internet))
}

/// Every address that proxies name in the headers; `None` for one that cannot
/// be read.
fn hops(headers: &HeaderMap) -> impl Iterator<Item = Option<IpAddr>> + '_ {
    let listed = |name: &'static str| {
        headers
            .get_all(name)
            .iter()
            .flat_map(|value| value.to_str().unwrap_or_default().split(','))
    };
    listed("x-forwarded-for")
        .map(hop)
        .chain(listed("forwarded").map(|element| {
            let node = element.split(';').find_map(|pair| {
                let (key, value) = pair.split_once('=')?;
                key.trim().eq_ignore_ascii_case("for").then_some(value)
            });
            hop(node?.trim().trim_matches('"'))
        }))
}

/// `192.0.2.1`, `192.0.2.1:80`, `2001:db8::1`, `[2001:db8::1]` or
/// `[2001:db8::1]:80`.
fn hop(text: &str) -> Option<IpAddr> {
    let text = text.trim();
    let bare = text.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
    bare.unwrap_or(text)
        .parse()
        .ok()
        .or_else(|| Some(text.parse::<SocketAddr>().ok()?.ip()))
}

/// An address that is not of a private network. 100.64.0.0/10 counts as
/// private here: providers and networks such as Tailscale use it.
fn is_internet(ip: IpAddr) -> bool {
    let shared = match ip.to_canonical() {
        IpAddr::V4(v4) => v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64,
        IpAddr::V6(_) => false,
    };
    !shared && !moss_discovery::is_near(ip)
}

#[cfg(test)]
#[path = "ways_tests.rs"]
mod tests;
