//! `POST /api/v1/admin/release-searches`: an administrator's release search.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{indexer_problem, protocol_key, Handler, Problem};
use moss_acquisition::search::{Error as SearchError, Found, SearchInput, Searcher};
use moss_download::indexer::{page_url, Query};
use moss_platform::api::{self, Expected, Failure, Got, Invalid};
use moss_platform::timestamp::Timestamp;

/// The longest title or query text.
const MAX_QUERY: usize = 300;

/// The body of a search.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchBody {
    /// `movie`, `episode` or `text`.
    #[serde(default)]
    kind: String,
    /// The quality profile that judges the releases.
    #[serde(default)]
    profile_id: String,
    /// The film or show title (`movie`, `episode`) or the text (`text`).
    #[serde(default)]
    title: String,
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    tmdb_id: Option<u32>,
    #[serde(default)]
    tvdb_id: Option<u32>,
    #[serde(default)]
    season: Option<u32>,
    #[serde(default)]
    episode: Option<u32>,
    /// The show-wide episode number of an anime episode.
    #[serde(default)]
    absolute_episode: Option<u32>,
    /// The runtime of the film or one episode, for the size limits.
    #[serde(default)]
    runtime_minutes: Option<f64>,
    #[serde(default)]
    anime: bool,
    /// Ask every indexer even when it has cached results.
    #[serde(default)]
    refresh: bool,
}

/// One release as the route shows it.
#[derive(Serialize)]
struct ReleaseBody<'a> {
    indexer_id: &'a str,
    indexer_name: &'a str,
    protocol: &'static str,
    title: &'a str,
    guid: &'a str,
    download_url: Option<&'a str>,
    magnet_url: Option<&'a str>,
    /// Checked again here: the result cache may hold items read before
    /// the feed parser dropped links that are not http or https.
    info_url: Option<String>,
    published: Option<Timestamp>,
    age_minutes: Option<u64>,
    size: Option<u64>,
    grabs: Option<u32>,
    seeders: Option<u32>,
    peers: Option<u32>,
    info_hash: Option<&'a str>,
    categories: &'a [u32],
    flags: &'a [String],
    quality: &'static str,
    score: i32,
    accepted: bool,
    rank: Option<usize>,
    rejections: Vec<RefusalBody<'a>>,
    languages: &'a [&'static str],
    custom_formats: Vec<FormatBody<'a>>,
}

#[derive(Serialize)]
struct FormatBody<'a> {
    name: &'a str,
    score: i32,
}

#[derive(Serialize)]
struct RefusalBody<'a> {
    code: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct SkippedBody<'a> {
    indexer_id: &'a str,
    indexer_name: &'a str,
    reason: &'static str,
    message: &'static str,
    until: Option<Timestamp>,
}

#[derive(Serialize)]
struct CachedBody<'a> {
    indexer_id: &'a str,
    indexer_name: &'a str,
    fetched_at: Timestamp,
}

#[derive(Serialize)]
struct FailureBody<'a> {
    indexer_id: &'a str,
    indexer_name: &'a str,
    #[serde(flatten)]
    problem: Problem,
}

fn release_body(f: &Found) -> ReleaseBody<'_> {
    ReleaseBody {
        indexer_id: &f.indexer_id,
        indexer_name: &f.indexer_name,
        protocol: protocol_key(f.protocol),
        title: &f.item.title,
        guid: &f.item.guid,
        download_url: f.item.download_url.as_deref(),
        magnet_url: f.item.magnet_url.as_deref(),
        info_url: f.item.info_url.as_deref().and_then(page_url),
        published: f.item.published,
        age_minutes: f.release.age_minutes,
        size: f.item.size,
        grabs: f.item.grabs,
        seeders: f.item.seeders,
        peers: f.item.peers,
        info_hash: f.item.info_hash.as_deref(),
        categories: &f.item.categories,
        flags: &f.item.flags,
        quality: f.decision.quality.key(),
        score: f.decision.score,
        accepted: f.accepted(),
        rank: f.rank,
        rejections: f
            .refusals
            .iter()
            .map(|r| RefusalBody {
                code: r.code,
                text: &r.text,
            })
            .collect(),
        languages: &f.release.parsed.languages,
        custom_formats: f
            .custom_formats
            .iter()
            .map(|c| FormatBody {
                name: &c.name,
                score: c.score,
            })
            .collect(),
    }
}

fn query_error(field: &'static str, got: Got, message: &str) -> Failure {
    Invalid::new(field, Expected::String, got)
        .error(api::codes::INVALID_QUERY, message)
        .into()
}

impl SearchBody {
    fn check(self) -> Result<SearchInput, Failure> {
        let title = self.title.trim().to_string();
        if title.chars().count() > MAX_QUERY {
            return Err(query_error(
                "title",
                Got::TooLong,
                "title has at most 300 characters",
            ));
        }
        if self.profile_id.trim().is_empty() {
            return Err(query_error(
                "profile_id",
                Got::Missing,
                "profile_id is required",
            ));
        }
        let imdb_id = self
            .imdb_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(id) = &imdb_id {
            let digits = id.strip_prefix("tt").unwrap_or(id);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(query_error(
                    "imdb_id",
                    Got::Malformed,
                    "imdb_id looks like tt0133093",
                ));
            }
        }
        if let Some(r) = self.runtime_minutes {
            if !(r.is_finite() && r > 0.0 && r <= 1440.0) {
                return Err(
                    Invalid::new("runtime_minutes", Expected::Integer, Got::OutOfRange)
                        .range(1, 1440)
                        .error(
                            api::codes::INVALID_QUERY,
                            "runtime_minutes runs from 1 to 1440",
                        )
                        .into(),
                );
            }
        }
        let query = match self.kind.trim() {
            "text" => {
                if title.is_empty() {
                    return Err(query_error(
                        "title",
                        Got::Missing,
                        "a text search needs a title",
                    ));
                }
                Query::Text(title)
            }
            "movie" => {
                if title.is_empty() && imdb_id.is_none() && self.tmdb_id.is_none() {
                    return Err(query_error(
                        "title",
                        Got::Missing,
                        "a film search needs a title, imdb_id or tmdb_id",
                    ));
                }
                Query::Movie {
                    title,
                    year: self.year,
                    imdb_id,
                    tmdb_id: self.tmdb_id,
                }
            }
            "episode" => {
                if title.is_empty()
                    && imdb_id.is_none()
                    && self.tmdb_id.is_none()
                    && self.tvdb_id.is_none()
                {
                    return Err(query_error(
                        "title",
                        Got::Missing,
                        "an episode search needs a title or an id",
                    ));
                }
                if self.absolute_episode == Some(0) {
                    return Err(Invalid::new(
                        "absolute_episode",
                        Expected::Integer,
                        Got::OutOfRange,
                    )
                    .range(1, i64::from(u32::MAX))
                    .error(api::codes::INVALID_QUERY, "absolute_episode starts at 1")
                    .into());
                }
                if self.episode.is_some() && self.season.is_none() {
                    return Err(query_error(
                        "season",
                        Got::Missing,
                        "an episode needs its season",
                    ));
                }
                Query::Episode {
                    title,
                    tvdb_id: self.tvdb_id,
                    tmdb_id: self.tmdb_id,
                    imdb_id,
                    season: self.season,
                    episode: self.episode,
                    absolute: self.absolute_episode,
                }
            }
            other => {
                let got = if other.is_empty() {
                    Got::Missing
                } else {
                    Got::Unknown
                };
                return Err(Invalid::new("kind", Expected::OneOf, got)
                    .allowed(["movie", "episode", "text"])
                    .error(
                        api::codes::INVALID_KIND,
                        "kind must be one of movie, episode, text",
                    )
                    .into());
            }
        };
        Ok(SearchInput {
            query,
            profile_id: self.profile_id.trim().to_string(),
            runtime_minutes: self.runtime_minutes,
            // No title is named, so nothing says what its seasons hold.
            season_episodes: Default::default(),
            original_language: None,
            anime: self.anime,
            interactive: true,
            blocklist: Vec::new(),
            refresh: self.refresh,
            held: None,
            // A search made for no title asks every indexer.
            tags: None,
        })
    }
}

pub(super) async fn release_search(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let body: SearchBody = api::decode_json(request).await?;
    let input = body.check()?;
    release_search_response(&h.searcher, &input).await
}

/// Runs `input` and answers with a `ReleaseSearchResult`: the path of
/// `searchReleases`, shared with the title routes that fill the input from a
/// title. A profile that is gone is a 404.
pub(crate) async fn release_search_response(
    searcher: &Searcher,
    input: &SearchInput,
) -> Result<Response, Failure> {
    let outcome = match searcher.search(input).await {
        Ok(outcome) => outcome,
        Err(SearchError::ProfileNotFound) => {
            return Err(api::not_found("profile", &input.profile_id, "profile not found").into())
        }
        Err(e) => return Err(Failure::internal(e)),
    };
    let releases: Vec<ReleaseBody> = outcome.found.iter().map(release_body).collect();
    let failures: Vec<FailureBody> = outcome
        .failures
        .iter()
        .map(|f| FailureBody {
            indexer_id: &f.indexer_id,
            indexer_name: &f.indexer_name,
            problem: indexer_problem(&f.error),
        })
        .collect();
    let skipped: Vec<SkippedBody> = outcome
        .skipped
        .iter()
        .map(|s| SkippedBody {
            indexer_id: &s.indexer_id,
            indexer_name: &s.indexer_name,
            reason: s.reason.key(),
            message: s.reason.text(),
            until: s.until,
        })
        .collect();
    let cached: Vec<CachedBody> = outcome
        .cached
        .iter()
        .map(|c| CachedBody {
            indexer_id: &c.indexer_id,
            indexer_name: &c.indexer_name,
            fetched_at: c.fetched_at,
        })
        .collect();
    Ok(api::write_json(
        StatusCode::OK,
        &serde_json::json!({
            "indexers_asked": outcome.asked,
            "releases": releases,
            "indexer_errors": failures,
            "indexers_skipped": skipped,
            "indexers_cached": cached,
        }),
    ))
}
