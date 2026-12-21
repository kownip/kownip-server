//! Indexers: the sites that list releases. moss speaks the two feed protocols
//! almost every indexer (and Prowlarr) offers: Newznab for Usenet and Torznab
//! for torrents. Both are RSS 2.0 with extra `newznab:attr` / `torznab:attr`
//! fields, so one parser serves both.
//!
//! This module holds the protocol only: reading a caps answer, building a
//! search URL from it, and reading a result feed into [`IndexerRelease`]s,
//! which become [`moss_release::Release`]s for the decision engine. Storage
//! and the admin API live elsewhere (`docs/downloaders.md`).

pub mod client;
mod feed;
pub mod newznab;
pub mod outbound;

#[cfg(test)]
mod mock_tests;
#[cfg(test)]
mod tests;

use crate::engine_usenet::split_name;
use moss_platform::timestamp::Timestamp;
use moss_release::{Protocol, Release};

pub use client::{fetch_caps, fetch_results, FetchError};
pub use feed::{parse_caps, parse_results, parse_total, ParseError};
pub use newznab::{check_base_url, search_url, Feed, Query, UrlError, MAX_PAGE};
pub use outbound::{read_body, BodyError, Outbound, Trusted};

/// The feed protocol an indexer speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IndexerKind {
    /// Newznab: Usenet posts.
    Newznab,
    /// Torznab: torrents.
    Torznab,
}

impl IndexerKind {
    /// Every kind, in the order the admin portal lists them.
    pub const ALL: [IndexerKind; 2] = [IndexerKind::Newznab, IndexerKind::Torznab];

    /// The stored and API name.
    pub fn key(self) -> &'static str {
        match self {
            IndexerKind::Newznab => "newznab",
            IndexerKind::Torznab => "torznab",
        }
    }

    /// The kind with the stored name `key`.
    pub fn from_key(key: &str) -> Option<IndexerKind> {
        IndexerKind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// How releases from this kind are fetched.
    pub fn protocol(self) -> Protocol {
        match self {
            IndexerKind::Newznab => Protocol::Usenet,
            IndexerKind::Torznab => Protocol::Torrent,
        }
    }
}

/// What an indexer says it supports (`t=caps`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Caps {
    /// The server's own title, when it gives one.
    pub server_title: Option<String>,
    /// The most results one page may hold.
    pub limit_max: Option<u32>,
    /// Results per page when no limit is sent.
    pub limit_default: Option<u32>,
    /// Plain text search (`t=search`).
    pub search: SearchMode,
    /// TV search (`t=tvsearch`).
    pub tv_search: SearchMode,
    /// Movie search (`t=movie`).
    pub movie_search: SearchMode,
    /// The categories, top level first, each with its subcategories.
    pub categories: Vec<Category>,
}

/// One search mode in a caps answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SearchMode {
    /// Whether the mode can be used.
    pub available: bool,
    /// The parameters it accepts (`q`, `season`, `ep`, `imdbid`, `tvdbid`,
    /// `tmdbid`, ...), lower case.
    pub params: Vec<String>,
}

impl SearchMode {
    /// Whether the mode is available and accepts `param`.
    pub fn supports(&self, param: &str) -> bool {
        self.available && self.params.iter().any(|p| p == param)
    }
}

/// A Newznab category (`2000` Movies, `5040` TV/HD, ...).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Category {
    /// The number.
    pub id: u32,
    /// The name the indexer gives.
    pub name: String,
    /// Its subcategories.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcategories: Vec<Category>,
}

/// One item of a result feed, with every field moss uses. It is stored in
/// the result cache as JSON.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct IndexerRelease {
    /// The release name.
    pub title: String,
    /// The indexer's unique id for the item (`<guid>`), or the link when it
    /// has none.
    pub guid: String,
    /// The `.nzb` or `.torrent` link.
    pub download_url: Option<String>,
    /// A magnet link (Torznab `magneturl`).
    pub magnet_url: Option<String>,
    /// The item's page on the indexer.
    pub info_url: Option<String>,
    /// When it was posted.
    #[serde(with = "millis")]
    pub published: Option<Timestamp>,
    /// The size in bytes.
    pub size: Option<u64>,
    /// How many times it was downloaded.
    pub grabs: Option<u32>,
    /// Torrent seeders.
    pub seeders: Option<u32>,
    /// Torrent peers (seeders and leechers). When the feed only gives
    /// leechers, this is seeders plus leechers.
    pub peers: Option<u32>,
    /// The torrent info hash, lower case.
    pub info_hash: Option<String>,
    /// The category numbers.
    pub categories: Vec<u32>,
    /// The IMDb id, `tt` and at least seven digits.
    pub imdb_id: Option<String>,
    /// The TMDB id.
    pub tmdb_id: Option<u32>,
    /// The TVDB id.
    pub tvdb_id: Option<u32>,
    /// The share of the size counted against a tracker ratio (0 is
    /// freeleech).
    pub download_volume_factor: Option<f64>,
    /// The share of the upload credited (2 is double upload).
    pub upload_volume_factor: Option<f64>,
    /// Indexer flags, lower case: `freeleech`, `freeleech75`, `freeleech25`,
    /// `halfleech`, `doubleupload`, `internal`, `scene`, `nuked`.
    pub flags: Vec<String>,
    /// The audio languages the indexer gives, by their English names. One that
    /// kownip has no name for is left out.
    pub languages: Vec<String>,
}

impl IndexerRelease {
    /// The release as the decision engine sees it. `priority` is the
    /// indexer's (1 first); `now` dates a Usenet post.
    pub fn to_release(&self, protocol: Protocol, priority: u8, now: Timestamp) -> Release {
        let mut release = Release::new(&self.title, protocol);
        release.size_bytes = self.size;
        release.flags = self.flags.clone();
        release.languages = self.languages.clone();
        release.info_hash = self.info_hash.clone();
        release.indexer_priority = priority;
        if protocol == Protocol::Torrent {
            release.seeders = self.seeders;
            release.peers = self.peers;
        } else if let Some(published) = self.published {
            let minutes = now.since_ms(published).max(0) / 60_000;
            release.age_minutes = Some(minutes as u64);
        }
        release
    }
}

/// The password in the name the indexer gives the NZB (`Name{{password}}.nzb` in
/// `Content-Disposition`), else the one in the release's `title`. Never log it.
pub fn nzb_password(headers: &reqwest::header::HeaderMap, title: &str) -> Option<String> {
    let given = headers
        .get(reqwest::header::CONTENT_DISPOSITION)
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
        .unwrap_or_default();
    // `filename*=UTF-8''...` is percent-encoded.
    let decoded = percent_encoding::percent_decode_str(&given).decode_utf8_lossy();
    split_name(&given)
        .1
        .or_else(|| split_name(&decoded).1)
        .or_else(|| split_name(title).1)
}

/// `raw` as a link to a release's page on its indexer (`info_url`), or
/// `None` when it is not an `http` or `https` URL. An indexer writes the
/// value, and the admin UI puts it in a link, so any other scheme
/// (`javascript:`, `data:`, ...) is dropped here and never stored or sent.
/// The URL comes back as parsed (`url::Url`), so what is kept is what was
/// checked.
pub fn page_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.into())
}

/// An optional timestamp as Unix milliseconds, for the result cache
/// (`Timestamp` writes itself as RFC 3339 text but reads milliseconds).
mod millis {
    use serde::{Deserialize, Deserializer, Serializer};

    use moss_platform::timestamp::Timestamp;

    pub fn serialize<S: Serializer>(t: &Option<Timestamp>, s: S) -> Result<S::Ok, S::Error> {
        match t {
            Some(t) => s.serialize_some(&t.0),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Timestamp>, D::Error> {
        Ok(Option::<i64>::deserialize(d)?.map(Timestamp))
    }
}
