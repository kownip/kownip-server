//! Fetching from an indexer over HTTP: build the URL, send it, read the
//! answer.

use std::time::Duration;

use thiserror::Error;

use super::outbound::{Outbound, OutboundError, Trusted};
use super::{
    parse_caps, parse_results, parse_total, search_url, Caps, Feed, IndexerRelease, ParseError,
    Query,
};
use super::{UrlError, MAX_PAGE};

/// How long one indexer call may take.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// The largest answer read, in bytes.
const MAX_BODY: usize = 16 * 1024 * 1024;

/// A failed indexer call. The text never holds the URL (it carries the API
/// key).
#[derive(Debug, Clone, Error, PartialEq)]
pub enum FetchError {
    /// The request could not be built.
    #[error(transparent)]
    Url(#[from] UrlError),
    /// The indexer could not be reached.
    #[error("indexer: cannot connect: {0}")]
    Connect(String),
    /// The request or one of its redirects went to a local network address
    /// that is not the indexer's base URL (`super::outbound`).
    #[error("indexer: {0}")]
    AddressRefused(String),
    /// The indexer refused the API key or the account.
    #[error("indexer: the API key was refused")]
    Auth,
    /// An HTTP error status.
    #[error("indexer: HTTP {0}")]
    Http(u16),
    /// The indexer says its request limit is used up (HTTP 429, or Newznab
    /// error 500 or 501). `retry_after` is the wait it asked for, in
    /// seconds, when it named one.
    #[error("indexer: the request limit is reached")]
    Limited {
        /// Seconds until the indexer takes requests again, if it said.
        retry_after: Option<u64>,
    },
    /// The answer is too large.
    #[error("indexer: the answer is larger than 16 MiB")]
    TooLarge,
    /// The answer could not be read.
    #[error(transparent)]
    Parse(ParseError),
}

impl FetchError {
    /// The API's code for this kind of failure.
    pub fn code(&self) -> &'static str {
        match self {
            FetchError::Url(_) => "unsupported",
            FetchError::Connect(_) => "connect",
            FetchError::AddressRefused(_) => "address_refused",
            FetchError::Auth => "auth",
            FetchError::Http(_) => "http",
            FetchError::Limited { .. } => "limited",
            FetchError::TooLarge => "too_large",
            FetchError::Parse(_) => "bad_answer",
        }
    }
}

impl From<ParseError> for FetchError {
    fn from(e: ParseError) -> FetchError {
        if e.is_auth() {
            FetchError::Auth
        } else if e.is_limit() {
            FetchError::Limited { retry_after: None }
        } else {
            FetchError::Parse(e)
        }
    }
}

/// The `Retry-After` header in seconds: a number of seconds, or an HTTP
/// date.
pub fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds);
    }
    let at = moss_platform::timestamp::Timestamp::parse_rfc2822(value)?;
    let ms = at.since_ms(moss_platform::timestamp::Timestamp::now());
    Some(u64::try_from(ms / 1000).unwrap_or(0))
}

async fn fetch(http: &Outbound, feed: &Feed, url: &str) -> Result<String, FetchError> {
    let trusted = Trusted::of_base_url(&feed.base_url, feed.base_local);
    let response = http
        .get(
            url,
            trusted.as_ref(),
            REQUEST_TIMEOUT,
            Some("application/rss+xml, application/xml, text/xml"),
        )
        .await
        .map_err(|e| match e {
            OutboundError::Refused(_) | OutboundError::BaseNowLocal(_) => {
                FetchError::AddressRefused(e.to_string())
            }
            OutboundError::BadUrl => FetchError::Url(UrlError::BadBaseUrl),
            e => FetchError::Connect(e.to_string()),
        })?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(FetchError::Auth);
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(FetchError::Limited {
            retry_after: retry_after(response.headers()),
        });
    }
    if !status.is_success() {
        return Err(FetchError::Http(status.as_u16()));
    }
    let bytes = super::read_body(response, MAX_BODY)
        .await
        .map_err(|e| match e {
            super::BodyError::TooLarge => FetchError::TooLarge,
            super::BodyError::Read(m) => FetchError::Connect(m),
        })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Asks `feed` what it supports.
pub async fn fetch_caps(http: &Outbound, feed: &Feed) -> Result<Caps, FetchError> {
    let url = search_url(feed, &Caps::default(), &Query::Caps, 0)?;
    Ok(parse_caps(&fetch(http, feed, &url).await?)?)
}

/// Runs `query` against `feed` and reads up to `pages` pages of results.
/// `calls` counts every request sent, failed ones too.
///
/// Each page starts where the results so far end. When the answer says how
/// many results there are (`newznab:response total`), reading stops once
/// that many are read, so a first page that holds them all costs one
/// request. Without it, reading stops at a page shorter than a full one: the
/// caps limit when the indexer gives one, else the first page (an indexer
/// without `limits` in its caps may serve fewer than moss asks for, 50 say,
/// and still have more). An empty page always ends it. An item the indexer
/// already listed is kept once (by guid; an item without one has its link
/// as guid), and a page with nothing new ends the reading: the indexer
/// ignores `offset`.
pub async fn fetch_results(
    http: &Outbound,
    feed: &Feed,
    caps: &Caps,
    query: &Query,
    pages: u32,
    calls: &mut u32,
) -> Result<Vec<IndexerRelease>, FetchError> {
    let mut full = caps.limit_max.map(|l| l.clamp(1, MAX_PAGE) as usize);
    let mut out: Vec<IndexerRelease> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut offset: u32 = 0;
    for _ in 0..pages.max(1) {
        let url = search_url(feed, caps, query, offset)?;
        *calls += 1;
        let text = fetch(http, feed, &url).await?;
        let items = parse_results(&text)?;
        let total = parse_total(&text);
        let len = items.len();
        offset = offset.saturating_add(u32::try_from(len).unwrap_or(u32::MAX));
        let before = out.len();
        // The parser never leaves a guid empty: an item without `<guid>`
        // has its link as guid, so it is kept once too.
        out.extend(items.into_iter().filter(|i| seen.insert(i.guid.clone())));
        let full = *full.get_or_insert(len);
        let done = match total {
            Some(total) => offset >= total,
            None => len < full,
        };
        if len == 0 || done || out.len() == before {
            break;
        }
    }
    Ok(out)
}
