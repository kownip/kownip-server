//! Request and load events: what the engine and the HTTP front end report to
//! an embedding caller (Go's `httpx.RequestEvent` and `httpx.LoadEvent`).
//!
//! Events never carry a URL, a token or a storage identifier.
use crate::error::Error;
use crate::source::Id;
use std::time::Duration;

/// RequestEvent describes one served request. `kind` uses the Go names
/// ("master", "index", "iframes", "manifest", "init", "segment", "fragment",
/// "subtitle", "subtitle_ass", "subtitle_pgs", "attachment").
#[derive(Clone, Debug, Default)]
pub struct RequestEvent {
    /// The exact request ID bytes (a non-UTF-8 name is a real ID on Unix).
    pub id: Id,
    pub kind: String,
    /// 1-based segment number for kind "segment", else 0.
    pub segment: i64,
    pub status: u16,
    pub bytes: i64,
    pub range: bool,
    /// Media time covered by a segment/fragment response, else 0.
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration: Duration,
    pub err: Option<Error>,
}

/// LoadEvent describes one metadata load. It fires only on a memory miss,
/// never per request.
#[derive(Clone, Debug, Default)]
pub struct LoadEvent {
    /// The exact request ID bytes.
    pub id: Id,
    pub version: String,
    /// "index" (database hit) or "parse" (read from the file).
    pub source: String,
    /// Set for a Source "parse" of an MKV with an index store: whether the save
    /// succeeded.
    pub index_saved: bool,
    pub read_at_calls: u64,
    pub bytes_read: i64,
    pub duration: Duration,
    pub err: Option<Error>,
}

/// AuthorizerRequest is what an Authorizer sees: Go passes `*http.Request`, and
/// this carries the same method, path, query and headers without the HTTP
/// types.
#[derive(Clone, Debug, Default)]
pub struct AuthorizerRequest {
    pub method: String,
    /// The PERCENT-DECODED request path bytes, i.e. Go's `r.URL.Path`: the
    /// route grammar is parsed from the escaped path, but an Authorizer in Go
    /// inspects the decoded one, and a non-UTF-8 name reaches it as raw bytes
    /// (which `String` cannot carry).
    pub path: Vec<u8>,
    /// The raw query bytes without the `?`, i.e. Go's `r.URL.RawQuery`. Use
    /// [`AuthorizerRequest::query_values`] for Go's `r.URL.Query()`, or
    /// [`AuthorizerRequest::query_get`] for one value.
    pub query: Vec<u8>,
    /// Go's `r.Header`: lower-case names, byte-string values in wire order.
    /// `get` is `Header.Get` (first value); a non-UTF-8 value stays bytes
    /// rather than being dropped.
    pub headers: super::Headers,
}

impl AuthorizerRequest {
    /// The decoded path as text for callers that only compare UTF-8 paths.
    pub fn path_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.path)
    }

    /// The raw query as text for callers that only compare UTF-8 queries.
    pub fn query_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.query)
    }

    /// Go's `r.URL.Query()`: `url.ParseQuery` over the raw query, with its
    /// exact shape. Keys and values are byte strings (Go strings can hold
    /// invalid UTF-8), a repeated key keeps every value in order, a pair with
    /// a malformed escape or a `;` is dropped, `+` decodes to a space, and a
    /// missing `=` means an empty value.
    pub fn query_values(&self) -> std::collections::BTreeMap<Vec<u8>, Vec<Vec<u8>>> {
        super::parse_query(&self.query)
    }

    /// Go's `r.URL.Query().Get(name)`: the first value of the first pair for
    /// `name`, byte-exact, or None when no pair survives parsing.
    pub fn query_get(&self, name: &str) -> Option<Vec<u8>> {
        self.query_values()
            .get(name.as_bytes())
            .and_then(|values| values.first().cloned())
    }
}

/// The request kind name the Go server reports for a route kind.
pub fn request_kind(kind: super::Kind) -> &'static str {
    use super::Kind;
    match kind {
        Kind::HlsMaster => "master",
        Kind::HlsIndex => "index",
        Kind::HlsIframes => "iframes",
        Kind::DashManifest => "manifest",
        Kind::HlsInit | Kind::DashInit | Kind::DashWebmInit => "init",
        Kind::HlsTs => "segment",
        Kind::HlsFmp4 => "segment",
        Kind::DashFragment | Kind::DashWebmFragment => "fragment",
        Kind::HlsVtt | Kind::DashVtt | Kind::DashTtml => "subtitle",
        Kind::HlsAss => "subtitle_ass_segment",
        Kind::HlsPgs => "subtitle_pgs_segment",
        Kind::SubtitleAss => "subtitle_ass",
        Kind::SubtitleAssHead => "subtitle_ass_head",
        Kind::SubtitlePgs => "subtitle_pgs",
        Kind::Attachment => "attachment",
        Kind::HlsEncryptionKey => "",
    }
}
