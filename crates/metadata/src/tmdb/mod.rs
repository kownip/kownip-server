//! A metadata provider backed by The Movie Database (TMDB) API v3. Port of
//! `internal/catalog/metadata/tmdb`.

pub(crate) mod changes;
mod client;
mod collection;
mod credits;
pub mod limiter;
mod lists;
mod movie;
mod showcase;
mod tv;
mod videos;

#[cfg(test)]
mod tests;

pub use limiter::{Limiter, LimiterConfig, DEFAULT_BURST, DEFAULT_RATE, DEFAULT_TASK_SHARE};

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::Deserialize;

use super::{Candidate, Kind};

use moss_platform::secrets::Secret;
use moss_platform::timestamp::{Duration, Timestamp};

pub(crate) use client::query_escape;
pub use client::ImageConfig;
pub use lists::{Filter, Listed};
pub use showcase::Showcase;

#[derive(Deserialize)]
struct MixedSearchResponse {
    results: Vec<MixedSearchResult>,
}

#[derive(Deserialize)]
#[serde(tag = "media_type", rename_all = "snake_case")]
enum MixedSearchResult {
    Movie(movie::SearchResult),
    Tv(tv::SearchResult),
    #[serde(other)]
    Other,
}

/// A TMDB client. Implements [`Provider`](super::Provider),
/// [`SeriesProvider`](super::SeriesProvider),
/// [`ChangesProvider`](super::ChangesProvider) and
/// [`EpisodeCreditsProvider`](super::EpisodeCreditsProvider).
pub struct Client {
    key: std::sync::RwLock<Secret>,
    base: String,
    hc: reqwest::Client,
    language: String,
    region: String,
    backoff: Duration,
    limiter: Option<std::sync::Arc<Limiter>>,

    cfg: tokio::sync::Mutex<Option<ImageConfig>>,
    overviews: Mutex<BTreeMap<i64, String>>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("tmdb::Client")
            .field("base", &self.base)
            .field("language", &self.language)
            .field("region", &self.region)
            .finish_non_exhaustive()
    }
}

/// The default base URL.
pub const DEFAULT_BASE_URL: &str = "https://api.themoviedb.org/3";
/// The largest response body moss will read.
pub const MAX_BODY: usize = 10 << 20;
/// The longest Retry-After moss honours.
pub const MAX_RETRY_AFTER: Duration = Duration(10 * moss_platform::timestamp::SECOND.0);
/// How many 429s are retried.
pub const MAX_429_RETRIES: i32 = 3;
/// How many 5xx responses are retried.
pub const MAX_5XX_RETRIES: i32 = 2;
/// The base delay between 5xx retries.
pub const DEFAULT_BACKOFF: Duration = Duration(300 * moss_platform::timestamp::MILLISECOND.0);
/// The User-Agent moss sends.
pub const USER_AGENT: &str = "kownip";
/// The poster size a details call asks for.
pub const POSTER_SIZE: &str = "w780";
/// The backdrop size.
pub const BACKDROP_SIZE: &str = "original";
/// The size used when the wanted one is not advertised.
pub const FALLBACK_IMG_SIZE: &str = "original";
/// The poster size of a search result: a list thumbnail.
pub const SEARCH_POSTER_SIZE: &str = "w185";
/// The still size a season asks for.
pub const STILL_SIZE: &str = "w300";
/// The size of an episode still for the episode details.
pub const STILL_LARGE_SIZE: &str = "original";
/// The size of a cast or crew member's photo.
pub const PROFILE_SIZE: &str = "w185";

/// Configures a [`Client`].
#[derive(Default)]
pub struct Config {
    /// A v3 API key or v4 read access token; unset means not configured.
    pub api_key: Secret,
    /// The base URL; tests point it at a local server.
    pub base_url: String,
    /// The HTTP client; default 15 s timeout.
    pub http_client: Option<reqwest::Client>,
    /// Default `en-US`.
    pub language: String,
    /// ISO 3166-1, default `US`; used to pick the certification.
    pub region: String,
    /// Holds requests back to the configured rate.
    pub limiter: Option<std::sync::Arc<Limiter>>,
}

impl Client {
    /// Applies defaults to `cfg` and returns a client.
    pub fn new(cfg: Config) -> crate::Result<Client> {
        let base = cfg.base_url.trim_end_matches('/').to_string();
        let hc = match cfg.http_client {
            Some(hc) => hc,
            None => reqwest::Client::builder()
                .timeout(Duration(15 * moss_platform::timestamp::SECOND.0).std())
                .build()
                .map_err(|e| crate::Error::message(format!("tmdb: http client: {e}")))?,
        };
        Ok(Client {
            key: std::sync::RwLock::new(cfg.api_key),
            base: if base.is_empty() {
                DEFAULT_BASE_URL.to_string()
            } else {
                base
            },
            hc,
            language: if cfg.language.is_empty() {
                "en-US".to_string()
            } else {
                cfg.language
            },
            region: if cfg.region.is_empty() {
                "US".to_string()
            } else {
                cfg.region
            },
            backoff: DEFAULT_BACKOFF,
            limiter: cfg.limiter,
            cfg: tokio::sync::Mutex::new(None),
            overviews: Mutex::new(BTreeMap::new()),
        })
    }

    /// The client's name in external ids and provider data: `tmdb`.
    pub fn name(&self) -> &'static str {
        "tmdb"
    }

    /// Replaces the API key. A request already sent keeps the old one; the
    /// next uses the new one.
    pub fn set_api_key(&self, key: Secret) {
        *self.key.write().expect("tmdb: key lock") = key;
    }

    /// Whether anything asked TMDB in the last `within`, besides
    /// [`yielding_traffic`](crate::yielding_traffic).
    pub fn is_busy(&self, within: Duration) -> bool {
        let limiter = self.limiter.as_ref();
        limiter.is_some_and(|limiter| limiter.is_busy(within))
    }

    /// Whether a key is set.
    pub fn is_configured(&self) -> bool {
        self.key.read().expect("tmdb: key lock").is_set()
    }

    fn api_key(&self) -> Secret {
        self.key.read().expect("tmdb: key lock").clone()
    }

    /// Sets the base delay between 5xx retries, as the tests do.
    pub fn set_backoff(&mut self, backoff: Duration) {
        self.backoff = backoff;
    }

    /// The language a request asks for.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// Searches movies and series together in TMDB relevance order.
    pub async fn search_mixed(&self, query: &str) -> super::Result<Vec<(Kind, Candidate)>> {
        let params = BTreeMap::from([
            ("query".to_string(), query.to_string()),
            ("language".to_string(), self.language().to_string()),
            ("include_adult".to_string(), "false".to_string()),
        ]);
        let body = self.get("/search/multi", params).await?;
        let parsed: MixedSearchResponse = serde_json::from_slice(&body)
            .map_err(|e| super::Error::message(format!("tmdb: decode mixed search: {e}")))?;
        Ok(parsed
            .results
            .into_iter()
            .filter_map(|result| match result {
                MixedSearchResult::Movie(movie) => Some((Kind::Movie, movie.into())),
                MixedSearchResult::Tv(series) => Some((Kind::Series, series.into())),
                MixedSearchResult::Other => None,
            })
            .collect())
    }

    /// The region a certification is picked for.
    pub fn region(&self) -> &str {
        &self.region
    }
}

/// The TMDB client with a fixed base URL, for the tests and the stub.
pub fn new_client(api_key: &str, base_url: &str) -> crate::Result<Client> {
    Client::new(Config {
        api_key: Secret::new(api_key),
        base_url: base_url.to_string(),
        ..Config::default()
    })
}

/// Decodes a string field that TMDB may send as `null`, as Go's decoder leaves
/// a string untouched for `null`.
pub(crate) fn null_string<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize as _;
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// As [`null_string`], for an integer field (an unaired episode's `runtime`).
pub(crate) fn null_i64<'de, D>(deserializer: D) -> std::result::Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize as _;
    Ok(Option::<i64>::deserialize(deserializer)?.unwrap_or_default())
}

/// A timestamp in the shape the changes endpoints take: `YYYY-MM-DD` in UTC.
pub(crate) fn date_only(time: Timestamp) -> String {
    let days = time.0.div_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's days-to-civil conversion, as Go's `time.Date` prints it.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

// --- the provider traits -------------------------------------------------

#[async_trait::async_trait]
impl super::Provider for Client {
    fn name(&self) -> &str {
        "tmdb"
    }

    async fn search_movie(&self, q: &super::Query) -> crate::Result<Vec<super::Candidate>> {
        Client::search_movie(self, q).await
    }

    async fn movie(&self, external_id: &str) -> crate::Result<super::MovieInfo> {
        Client::movie(self, external_id).await
    }

    fn as_series(&self) -> Option<&dyn super::SeriesProvider> {
        Some(self)
    }

    fn as_changes(&self) -> Option<&dyn super::ChangesProvider> {
        Some(self)
    }

    fn as_poster_resolver(&self) -> Option<&dyn super::PosterResolver> {
        Some(self)
    }
}

#[async_trait::async_trait]
impl super::SeriesProvider for Client {
    async fn search_series(&self, q: &super::Query) -> crate::Result<Vec<super::Candidate>> {
        Client::search_series(self, q).await
    }

    async fn series(&self, external_id: &str) -> crate::Result<super::SeriesInfo> {
        Client::series(self, external_id).await
    }

    async fn season(
        &self,
        external_id: &str,
        season_number: i64,
    ) -> crate::Result<super::SeasonInfo> {
        Client::season(self, external_id, season_number).await
    }

    fn as_episode_credits(&self) -> Option<&dyn super::EpisodeCreditsProvider> {
        Some(self)
    }

    fn as_season_groups(&self) -> Option<&dyn super::SeasonGroupsProvider> {
        Some(self)
    }
}

#[async_trait::async_trait]
impl super::SeasonGroupsProvider for Client {
    async fn season_groups(
        &self,
        series_id: &str,
        listed: i64,
    ) -> crate::Result<Option<Vec<moss_catalog::GuideSeason>>> {
        Client::season_groups(self, series_id, listed).await
    }
}

#[async_trait::async_trait]
impl super::EpisodeCreditsProvider for Client {
    async fn episode_credits(
        &self,
        series_id: &str,
        season: i64,
        episode: i64,
    ) -> crate::Result<Vec<moss_catalog::Credit>> {
        Client::episode_credits(self, series_id, season, episode).await
    }
}

#[async_trait::async_trait]
impl super::ChangesProvider for Client {
    fn name(&self) -> &str {
        "tmdb"
    }

    fn changes_window(&self) -> Duration {
        changes::CHANGES_WINDOW
    }

    async fn movie_changes(
        &self,
        since: Timestamp,
        until: Timestamp,
    ) -> crate::Result<Vec<String>> {
        self.changes("/movie/changes", since, until).await
    }

    async fn series_changes(
        &self,
        since: Timestamp,
        until: Timestamp,
    ) -> crate::Result<Vec<String>> {
        self.changes("/tv/changes", since, until).await
    }
}
