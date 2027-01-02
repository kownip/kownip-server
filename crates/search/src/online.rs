//! Online search: ask every configured metadata provider, store the results as
//! `titles_metadata` rows and answer once all of them have replied. Port of
//! `internal/catalog/search/online.go`.
//!
//! Online search (decision Q1a, task 13.7) runs only when a user asks to search
//! online; type-ahead never calls it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::extract::{self, Request};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;
use thiserror::Error as ThisError;

use super::details::{Cache, DetailsProvider};
use super::http::{to_hit_json, HitJson};
use super::normalize::trailing_year;
use super::{fold, Handler, Index, KIND_MOVIE, KIND_SERIES, MAX_QUERY_LEN};
use moss_catalog::{Store, TitleMetadata};
use moss_metadata::{SeasonInfo, TitleDetails};
use moss_platform::api::{self, Failure, Query as QueryString};
use moss_platform::identity::{self, CurrentUser};
use moss_platform::ratelimit::{self, SlidingWindow};
use moss_platform::timestamp::Timestamp;

/// A provider that searches one remote metadata source. `kind` is
/// [`KIND_MOVIE`] or [`KIND_SERIES`].
#[async_trait]
pub trait OnlineProvider: Send + Sync {
    /// The provider's name, as `titles_metadata.provider` stores it.
    fn name(&self) -> &str;

    /// Whether the provider answers searches for `kind` now. A provider the
    /// administrator has not chosen for that kind is not asked.
    fn serves(&self, _kind: &str) -> bool {
        true
    }

    /// The provider's mixed search, when it can rank movies and series together.
    fn as_mixed(&self) -> Option<&dyn MixedOnlineProvider> {
        None
    }

    /// Searches the provider.
    async fn search(
        &self,
        kind: &str,
        query: &str,
        year: i64,
    ) -> std::result::Result<Vec<OnlineResult>, ProviderError>;
}

/// Searches movies and series together in the provider's relevance order.
#[async_trait]
pub trait MixedOnlineProvider: Send + Sync {
    /// Returns each hit with its movie or series kind.
    async fn search_mixed(
        &self,
        query: &str,
    ) -> Result<Vec<(&'static str, OnlineResult)>, ProviderError>;
}

/// Why a provider failed.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
pub enum ProviderError {
    /// The provider has no credentials; it is skipped rather than counted as a
    /// failure.
    #[error("search: provider not configured")]
    NotConfigured,
    /// Anything else.
    #[error("{0}")]
    Failed(String),
}

/// One search result from a provider.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnlineResult {
    /// The provider's id for the title.
    pub provider_id: String,
    /// The title.
    pub title: String,
    /// The original title.
    pub original_title: String,
    /// The original language.
    pub original_language: String,
    /// The year; 0 unknown.
    pub year: i64,
    /// The release date.
    pub date: String,
    /// The overview.
    pub overview: String,
    /// The provider's image URL.
    pub poster_url: String,
    /// The provider's popularity score.
    pub popularity: f64,
}

/// Stores provider results as `titles_metadata` rows.
#[async_trait]
pub trait OnlineStore: Send + Sync {
    /// Inserts or updates `t`, and fills in its id.
    async fn upsert_title_metadata(&self, t: &mut TitleMetadata) -> moss_catalog::Result<()>;

    /// Which of `ids` still have a row.
    async fn title_metadata_present(&self, ids: &[String])
        -> moss_catalog::Result<HashSet<String>>;
}

#[async_trait]
impl OnlineStore for Store {
    async fn upsert_title_metadata(&self, t: &mut TitleMetadata) -> moss_catalog::Result<()> {
        Store::upsert_title_metadata(self, t).await
    }

    async fn title_metadata_present(
        &self,
        ids: &[String],
    ) -> moss_catalog::Result<HashSet<String>> {
        Store::title_metadata_present(self, ids).await
    }
}

/// The part of online search an administrator configures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlinePolicy {
    /// Lets users who are not administrators search online. It is the online
    /// search permission, granted to everyone by default.
    pub users_allowed: bool,
    /// Caps the requests one user sends to the providers in a minute; Cached
    /// answers do not count. 0 means no cap.
    pub per_minute: i64,
}

/// The policy without stored settings.
pub const DEFAULT_ONLINE_POLICY: OnlinePolicy = OnlinePolicy {
    users_allowed: true,
    per_minute: 10,
};

/// How long the answer to one query is reused, so the same query repeated does
/// not spend provider quota again.
pub const ONLINE_CACHE_TTL: i64 = 10 * 60 * 1000;

/// Why an online search did not answer.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
pub enum OnlineError {
    /// Online search is turned off for users.
    #[error("search: online search is not allowed for this user")]
    Forbidden,
    /// No metadata provider is configured.
    #[error("search: no metadata provider is configured")]
    NoProviders,
    /// Every provider failed.
    #[error("search: every provider failed")]
    AllFailed,
    /// The per-user rate limit was reached; the wait is in milliseconds.
    #[error("search: online search rate limit reached")]
    RateLimited(i64),
}

/// What a provider answered.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ProviderStatus {
    /// The provider's name.
    pub name: String,
    /// Whether it answered.
    pub ok: bool,
    /// Whether every answer came from the cache.
    pub cached: bool,
    /// How many results it returned.
    pub results: i64,
    /// Why it did not answer.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// The answer to one online search, with the failure that ended it.
#[derive(Debug, Clone, Default)]
pub struct OnlineAnswer {
    /// The `titles_metadata` ids, in provider order.
    pub ids: Vec<String>,
    /// How each provider answered.
    pub providers: Vec<ProviderStatus>,
    /// Why the search failed, if it did.
    pub error: Option<OnlineError>,
    /// The query that found the results when the one asked for found nothing
    /// and they do not match all of it (see [`retries`]).
    pub retried_query: Option<String>,
}

#[derive(Debug, Clone)]
struct Cached {
    ids: Vec<String>,
    at: Timestamp,
}

#[derive(Debug, Default)]
struct State {
    cache: HashMap<String, Cached>,
}

/// The window of the per-user limit, [`OnlinePolicy::per_minute`].
const SENT_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);
/// The most users the per-user limit tracks at once.
const SENT_MAX_USERS: usize = 10_000;
/// For each title that a user may open, the requests for its parts.
const SHELVES_PER_TITLE: i64 = 3;

/// The status error of a provider that has no credentials.
const NOT_CONFIGURED: &str = "not configured";

/// The most other queries one online search tries after it found nothing.
/// Each goes to every provider and kind, and counts against the per-user limit.
pub const MAX_RETRIES: usize = 4;

/// Words a remembered title often gets wrong or adds ("was" for "got", an extra
/// "the"). Compared folded.
const FILLER_WORDS: &[&str] = &[
    "a", "an", "the", "i", "was", "is", "am", "are", "were", "be", "been", "of", "to", "in", "on",
    "at", "and", "or", "my", "me", "it", "its", "that", "this",
];

/// Shorter queries to try, in order, when `query` found nothing. A provider such
/// as TMDB answers only when every word of the query is in a title, so one wrong
/// word hides the title. First the query without filler words, then (for 3 to 8
/// words) the query without one other word at a time, in word order. A query is
/// never empty, never the original, and never listed twice.
pub fn retry_queries(query: &str) -> Vec<String> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let is_filler = |w: &str| FILLER_WORDS.contains(&fold(w).as_str());
    let original = words.join(" ");
    let mut out: Vec<String> = Vec::new();
    let mut push = |candidate: Vec<&str>| {
        let candidate = candidate.join(" ");
        if !fold(&candidate).is_empty() && candidate != original && !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    push(words.iter().copied().filter(|w| !is_filler(w)).collect());
    if (3..=8).contains(&words.len()) {
        for (i, word) in words.iter().enumerate() {
            if is_filler(word) {
                continue;
            }
            let rest: Vec<&str> = words
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, w)| *w)
                .collect();
            if rest.iter().all(|w| is_filler(w)) {
                continue;
            }
            push(rest);
        }
    }
    out
}

/// Another way to ask for a query that found nothing.
struct Retry {
    query: String,
    year: i64,
    /// It asks for all that the person typed, so its results need no remark.
    as_asked: bool,
}

/// What to try, in order, when `query` with the year filter `year` (0 none)
/// found nothing. A query that ends with a year is a title and its year: first
/// the title of that year, then the title of any year. A `year` filter wins over
/// the year in the text. Then the [`retry_queries`] of the title.
fn retries(query: &str, year: i64, now: Timestamp) -> Vec<Retry> {
    let mut out = Vec::new();
    let mut title = query;
    if let Some((words, typed)) = trailing_year(query, now) {
        title = words;
        let filter = if year == 0 { typed } else { year };
        out.push(Retry {
            query: title.to_string(),
            year: filter,
            as_asked: filter == typed,
        });
        if year == 0 {
            out.push(Retry {
                query: title.to_string(),
                year: 0,
                as_asked: false,
            });
        }
    }
    out.extend(retry_queries(title).into_iter().map(|query| Retry {
        query,
        year,
        as_asked: false,
    }));
    out
}

enum SearchBatch<'a> {
    Single(&'a str),
    Mixed(&'a dyn MixedOnlineProvider),
}

/// One question for one provider.
struct Ask<'a> {
    provider: &'a dyn OnlineProvider,
    batch: SearchBatch<'a>,
    key: String,
    /// The cached answer, when it can be used. Decided once, before the
    /// per-user limit is counted.
    cached: Option<Vec<String>>,
}

/// Runs online searches.
pub struct Online {
    index: Arc<Index>,
    store: Arc<dyn OnlineStore>,
    providers: Vec<Arc<dyn OnlineProvider>>,
    policy: Box<dyn Fn() -> OnlinePolicy + Send + Sync>,
    pub(super) now: ratelimit::Clock,
    state: Mutex<State>,
    /// Searches that reached a provider, per user.
    sent: SlidingWindow<String>,
    pub(super) details: Option<Arc<dyn DetailsProvider>>,
    pub(super) details_cache: Cache<String, TitleDetails>,
    /// Details requests that reached a provider, per user.
    details_sent: SlidingWindow<String>,
    /// By the series row and the season number.
    pub(super) seasons_cache: Cache<(String, i64), SeasonInfo>,
    /// Requests for the parts of an open title, per user.
    shelves_sent: SlidingWindow<String>,
}

impl std::fmt::Debug for Online {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("search::Online")
            .field("providers", &self.providers.len())
            .finish_non_exhaustive()
    }
}

impl Online {
    /// An online search over `providers`. `policy` is read on every request;
    /// `None` means [`DEFAULT_ONLINE_POLICY`].
    pub fn new(
        index: Arc<Index>,
        store: Arc<dyn OnlineStore>,
        providers: Vec<Arc<dyn OnlineProvider>>,
        policy: Option<Box<dyn Fn() -> OnlinePolicy + Send + Sync>>,
    ) -> Online {
        Online {
            index,
            store,
            providers,
            policy: policy.unwrap_or_else(|| Box::new(|| DEFAULT_ONLINE_POLICY)),
            now: Arc::new(Timestamp::now),
            state: Mutex::new(State::default()),
            sent: SlidingWindow::new(SENT_WINDOW, SENT_MAX_USERS),
            details: None,
            details_cache: Cache::default(),
            details_sent: SlidingWindow::new(SENT_WINDOW, SENT_MAX_USERS),
            seasons_cache: Cache::default(),
            shelves_sent: SlidingWindow::new(SENT_WINDOW, SENT_MAX_USERS),
        }
    }

    /// Serves [`details`](Online::details) from `provider`.
    pub fn with_details(self, provider: Arc<dyn DetailsProvider>) -> Online {
        Online {
            details: Some(provider),
            ..self
        }
    }

    /// Replaces the clock, for tests.
    pub fn with_clock(mut self, now: Box<dyn Fn() -> Timestamp + Send + Sync>) -> Online {
        let now: ratelimit::Clock = Arc::from(now);
        self.sent = SlidingWindow::with_clock(SENT_WINDOW, SENT_MAX_USERS, Arc::clone(&now));
        self.details_sent =
            SlidingWindow::with_clock(SENT_WINDOW, SENT_MAX_USERS, Arc::clone(&now));
        self.shelves_sent =
            SlidingWindow::with_clock(SENT_WINDOW, SENT_MAX_USERS, Arc::clone(&now));
        self.now = now;
        self
    }

    /// The index underneath.
    pub fn index(&self) -> &Arc<Index> {
        &self.index
    }

    /// Asks the providers (or the cache) and stores the results. When every
    /// provider answered and none found anything, the queries of [`retries`] are
    /// tried in turn, at most [`MAX_RETRIES`] of them; the first that finds
    /// something is the answer. Each retry counts against the per-user limit
    /// like any other search, and a retry that fails ends the retries with the
    /// first, empty, answer.
    pub async fn search(
        &self,
        user: &identity::User,
        query: &str,
        kinds: &[String],
        year: i64,
    ) -> OnlineAnswer {
        let answer = self.search_once(user, query, kinds, year).await;
        let every_provider_answered = answer
            .providers
            .iter()
            .all(|p| p.ok || p.error == NOT_CONFIGURED);
        if answer.error.is_some() || !answer.ids.is_empty() || !every_provider_answered {
            return answer;
        }
        for retry in retries(query, year, (self.now)())
            .into_iter()
            .take(MAX_RETRIES)
        {
            let mut retried = self
                .search_once(user, &retry.query, kinds, retry.year)
                .await;
            if retried.error.is_some() {
                break;
            }
            if !retried.ids.is_empty() {
                retried.retried_query = (!retry.as_asked).then_some(retry.query);
                return retried;
            }
        }
        answer
    }

    /// One search for `query`, from the providers or the cache.
    async fn search_once(
        &self,
        user: &identity::User,
        query: &str,
        kinds: &[String],
        year: i64,
    ) -> OnlineAnswer {
        let policy = match self.policy_for(user) {
            Ok(policy) => policy,
            Err(error) => {
                return OnlineAnswer {
                    error: Some(error),
                    ..OnlineAnswer::default()
                }
            }
        };
        let folded = fold(query);
        let mut asks: Vec<Ask<'_>> = Vec::new();
        for provider in self.providers.iter().map(Arc::as_ref) {
            let mixed = if year == 0
                && kinds.len() == 2
                && kinds.iter().all(|kind| provider.serves(kind))
            {
                provider.as_mixed()
            } else {
                None
            };
            if let Some(mixed) = mixed {
                asks.push(Ask {
                    provider,
                    batch: SearchBatch::Mixed(mixed),
                    key: format!("{}|mixed|{folded}|0", provider.name()),
                    cached: None,
                });
                continue;
            }
            for kind in kinds.iter().filter(|kind| provider.serves(kind)) {
                asks.push(Ask {
                    provider,
                    batch: SearchBatch::Single(kind),
                    key: format!("{}|{kind}|{folded}|{year}", provider.name()),
                    cached: None,
                });
            }
        }
        if let Err(error) = self.fill_from_cache(&mut asks).await {
            tracing::warn!(%error, "search: read the rows of cached online answers");
            return OnlineAnswer {
                error: Some(OnlineError::AllFailed),
                ..OnlineAnswer::default()
            };
        }
        if asks.iter().any(|ask| ask.cached.is_none()) {
            if let Err(error) = take(&self.sent, user, policy.per_minute) {
                return OnlineAnswer {
                    error: Some(error),
                    ..OnlineAnswer::default()
                };
            }
        }

        // The providers are queried concurrently, as Go's one goroutine per
        // (provider, kind) did; results stay in that same order (handoff O19).
        let futures = asks.iter().map(|ask| async move {
            let Ask {
                provider,
                batch,
                key,
                cached,
            } = ask;
            let mut outcome: (Vec<String>, bool, bool, Option<ProviderError>) =
                (Vec::new(), false, false, None);
            if let Some(ids) = cached {
                return (ids.clone(), true, false, None);
            }
            let results = match batch {
                SearchBatch::Mixed(mixed) => mixed.search_mixed(query).await,
                SearchBatch::Single(kind) => {
                    provider.search(kind, query, year).await.map(|mut results| {
                        results.sort_by(|a, b| {
                            b.popularity
                                .partial_cmp(&a.popularity)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        });
                        results.into_iter().map(|result| (*kind, result)).collect()
                    })
                }
            };
            match results {
                Err(ProviderError::NotConfigured) => {
                    outcome = (Vec::new(), false, true, None);
                }
                Err(e) => outcome.3 = Some(e),
                Ok(results) => {
                    let stored =
                        store_results(&*self.store, (self.now)(), provider.name(), results).await;
                    match stored {
                        Ok(ids) => {
                            if let Ok(mut state) = self.state.lock() {
                                state.cache.insert(
                                    key.clone(),
                                    Cached {
                                        ids: ids.clone(),
                                        at: (self.now)(),
                                    },
                                );
                            }
                            outcome = (ids, false, false, None);
                        }
                        Err(e) => outcome.3 = Some(ProviderError::Failed(e.to_string())),
                    }
                }
            }
            outcome
        });
        let outcomes: Vec<(Vec<String>, bool, bool, Option<ProviderError>)> =
            futures_util::future::join_all(futures).await;

        let mut answer = OnlineAnswer::default();
        let mut status: HashMap<String, ProviderStatus> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let (mut failed, mut answered) = (0i64, 0i64);
        let mut seen: HashSet<String> = HashSet::new();
        for (i, (ids, was_cached, skipped, error)) in outcomes.into_iter().enumerate() {
            let name = asks[i].provider.name().to_string();
            let st = status.entry(name.clone()).or_insert_with(|| {
                order.push(name.clone());
                ProviderStatus {
                    name: name.clone(),
                    ok: true,
                    cached: true,
                    results: 0,
                    error: String::new(),
                }
            });
            if skipped {
                st.ok = false;
                st.cached = false;
                st.error = NOT_CONFIGURED.to_string();
                continue;
            }
            if let Some(error) = error {
                failed += 1;
                st.ok = false;
                st.cached = false;
                st.error = error.to_string();
                continue;
            }
            answered += 1;
            st.cached = st.cached && was_cached;
            st.results += ids.len() as i64;
            for id in ids {
                if seen.insert(id.clone()) {
                    answer.ids.push(id);
                }
            }
        }
        for name in order {
            if let Some(st) = status.remove(&name) {
                answer.providers.push(st);
            }
        }
        if answered == 0 && failed == 0 {
            answer.error = Some(OnlineError::NoProviders);
        } else if answered == 0 {
            answer.error = Some(OnlineError::AllFailed);
        }
        answer
    }

    /// Sets the cached answer of each ask that has a usable one. An answer is
    /// not usable when one of its titles has no `titles_metadata` row any more
    /// (the title was deleted, or the metadata sweep removed it): the provider
    /// must be asked again, which stores the row again. The rows are read in one
    /// query, after the state lock is released.
    async fn fill_from_cache(&self, asks: &mut [Ask<'_>]) -> moss_catalog::Result<()> {
        if let Ok(mut state) = self.state.lock() {
            let now = (self.now)();
            state
                .cache
                .retain(|_, c| now.0 - c.at.0 <= ONLINE_CACHE_TTL);
            for ask in asks.iter_mut() {
                ask.cached = state.cache.get(&ask.key).map(|c| c.ids.clone());
            }
        }
        let ids: Vec<String> = asks
            .iter()
            .flat_map(|ask| ask.cached.iter().flatten().cloned())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let present = self.store.title_metadata_present(&ids).await?;
        for ask in asks {
            if ask.cached.iter().flatten().any(|id| !present.contains(id)) {
                ask.cached = None;
            }
        }
        Ok(())
    }

    /// The policy now, when it lets `user` ask the providers.
    pub(super) fn policy_for(&self, user: &identity::User) -> Result<OnlinePolicy, OnlineError> {
        let policy = (self.policy)();
        if !user.is_admin && !policy.users_allowed {
            return Err(OnlineError::Forbidden);
        }
        Ok(policy)
    }

    /// Counts a details request of `user` against `policy`'s limit.
    pub(super) fn take_details(
        &self,
        user: &identity::User,
        policy: &OnlinePolicy,
    ) -> Result<(), OnlineError> {
        take(&self.details_sent, user, policy.per_minute)
    }

    /// Counts a request of `user` for a part of a title that they opened: a
    /// season, or the titles like it. An open title asks for one of each, so as
    /// many titles can be opened as [`Online::details`] lets, and the rest is
    /// for looking through seasons.
    pub(super) fn take_shelf(
        &self,
        user: &identity::User,
        policy: &OnlinePolicy,
    ) -> Result<(), OnlineError> {
        let limit = policy.per_minute.saturating_mul(SHELVES_PER_TITLE);
        take(&self.shelves_sent, user, limit)
    }
}

/// Upserts results as `titles_metadata` rows (search results never overwrite a
/// row filled from a details call) and returns their ids.
pub(crate) async fn store_results(
    store: &dyn OnlineStore,
    now: Timestamp,
    provider: &str,
    results: Vec<(&str, OnlineResult)>,
) -> moss_catalog::Result<Vec<String>> {
    let mut ids = Vec::with_capacity(results.len());
    for (kind, r) in results {
        if r.provider_id.is_empty() || r.title.trim().is_empty() {
            continue;
        }
        let mut t = TitleMetadata {
            kind: kind.to_string(),
            provider: provider.to_string(),
            provider_id: r.provider_id,
            title: r.title,
            original_title: r.original_title,
            original_language: r.original_language,
            year: r.year,
            date: r.date,
            overview: r.overview,
            poster_url: r.poster_url,
            popularity: r.popularity,
            fetched_at: now,
            ..TitleMetadata::default()
        };
        store.upsert_title_metadata(&mut t).await?;
        ids.push(t.id);
    }
    Ok(ids)
}

/// Counts one request of `user` in `sent` against `policy`'s limit.
fn take(
    sent: &SlidingWindow<String>,
    user: &identity::User,
    per_minute: i64,
) -> Result<(), OnlineError> {
    if per_minute <= 0 {
        return Ok(());
    }
    let limit = usize::try_from(per_minute).unwrap_or(usize::MAX);
    sent.take(&user.id, limit).map_err(|wait| {
        OnlineError::RateLimited(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX))
    })
}

/// How the API answers `error`.
pub(super) fn refusal(error: &OnlineError) -> api::Error {
    match error {
        OnlineError::RateLimited(wait) => api::error(
            api::codes::RATE_LIMITED,
            "too many online requests; try again later",
        )
        .with_retry_after(wait / 1000 + 1),
        OnlineError::Forbidden => api::error(
            crate::codes::ONLINE_SEARCH_DISABLED,
            "online search is turned off for users",
        ),
        OnlineError::NoProviders => api::error(
            crate::codes::NO_PROVIDERS,
            "no metadata provider is configured",
        ),
        OnlineError::AllFailed => api::error(
            crate::codes::PROVIDER_ERROR,
            "no metadata provider answered",
        ),
    }
}

impl Index {
    /// Turns `titles_metadata` ids into hits for the caller: the library's hit
    /// when a library the caller can see holds the title, a discovery hit
    /// otherwise. The order of `ids` is kept.
    pub async fn hits_for(
        &self,
        ids: &[String],
        scope: &super::Scope,
    ) -> super::Result<Vec<super::Hit>> {
        let hits = self.hits_by_title(ids, scope).await?;
        Ok(hits.into_iter().map(|(_, hit)| hit).collect())
    }

    /// As [`Index::hits_for`], each hit with the id it is for.
    pub(crate) async fn hits_by_title(
        &self,
        ids: &[String],
        scope: &super::Scope,
    ) -> super::Result<Vec<(String, super::Hit)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<moss_platform::db::Value> = Vec::new();
        let mut visible = String::new();
        if !scope.all {
            if scope.libraries.is_empty() {
                visible = " AND 1 = 0".to_string();
            } else {
                visible = format!(
                    " AND d.library_id IN ({})",
                    super::placeholders(scope.libraries.len())
                );
                args.extend(scope.libraries.iter().map(moss_platform::db::Value::from));
            }
        }
        let in_list = super::placeholders(ids.len());
        let query = format!(
            "SELECT d.kind, d.ref_id, d.library_id, l.name, d.title, d.year, d.discovery, d.metadata_id,
		d.provider, d.provider_id, d.poster_url
		FROM search_docs d LEFT JOIN libraries l ON l.id = d.library_id
		WHERE ((d.discovery = 0 AND d.searchable = 1{visible} AND d.metadata_id IN ({in_list}))
		   OR (d.discovery = 1 AND d.kind IN ('movie', 'series') AND d.ref_id IN ({in_list})))
		ORDER BY d.kind, d.ref_id"
        );
        args.extend(ids.iter().map(moss_platform::db::Value::from));
        args.extend(ids.iter().map(moss_platform::db::Value::from));
        let mut builder = self.db().query(&query);
        for value in &args {
            builder = builder.bind(value.clone());
        }
        let rows = builder
            .fetch_all(self.db())
            .await
            .map_err(|e| super::context("online hits", e))?;
        let mut local: HashMap<String, super::Hit> = HashMap::new();
        let mut discovery: HashMap<String, super::Hit> = HashMap::new();
        for row in &rows {
            let mut h = super::Hit {
                kind: row.get_index(0)?,
                id: row.get_index(1)?,
                library_id: row.get_index(2)?,
                title: row.get_index(4)?,
                ..super::Hit::default()
            };
            let library_name: Option<String> = row.get_index(3)?;
            let year: Option<i64> = row.get_index(5)?;
            let is_discovery: i64 = row.get_index(6)?;
            let metadata_id: Option<String> = row.get_index(7)?;
            let provider: Option<String> = row.get_index(8)?;
            let provider_id: Option<String> = row.get_index(9)?;
            let poster_url: Option<String> = row.get_index(10)?;
            h.library_name = library_name.unwrap_or_default();
            h.year = year.unwrap_or(0);
            h.tier = super::TIER_OTHER;
            h.matched = super::FIELD_TITLE.to_string();
            if is_discovery == 1 {
                h.discovery = true;
                h.provider = provider.unwrap_or_default();
                h.provider_id = provider_id.unwrap_or_default();
                h.poster_url = poster_url.unwrap_or_default();
                discovery.insert(h.id.clone(), h);
            } else {
                let id = metadata_id.unwrap_or_default();
                local.entry(id).or_insert(h);
            }
        }
        let (mut found, mut out) = (Vec::new(), Vec::new());
        for id in ids {
            if let Some(h) = local.get(id).or_else(|| discovery.get(id)) {
                found.push(id.clone());
                out.push(h.clone());
            }
        }
        self.mark_art(&mut out).await?;
        self.mark_namesakes(&mut out, scope).await?;
        Ok(found.into_iter().zip(out).collect())
    }
}

// --- GET /api/v1/search/online ------------------------------------------------

#[derive(Debug, Serialize)]
struct OnlineResponse {
    items: Vec<HitJson>,
    providers: Vec<ProviderStatus>,
    /// The query that found `items` when nothing matched the one asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    retried_query: Option<String>,
}

pub(super) async fn search_online(
    extract::State(h): extract::State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let Some(online) = &h.online else {
        return Err(api::no_endpoint().into());
    };
    let values = QueryString::parse(request.uri().query().unwrap_or_default())?;
    let text = values.get("q").unwrap_or_default().trim().to_string();
    if fold(&text).is_empty() {
        return Err(
            api::Invalid::new("q", api::Expected::String, api::Got::Missing)
                .error(api::codes::INVALID_QUERY, "q is required")
                .into(),
        );
    }
    if text.chars().count() > MAX_QUERY_LEN {
        return Err(
            api::Invalid::new("q", api::Expected::String, api::Got::TooLong)
                .max(MAX_QUERY_LEN)
                .error(
                    api::codes::INVALID_QUERY,
                    format!("q must be at most {MAX_QUERY_LEN} characters"),
                )
                .into(),
        );
    }
    let mut kinds = vec![KIND_MOVIE.to_string(), KIND_SERIES.to_string()];
    if values.has("kind") {
        kinds = Vec::new();
        for value in values.all("kind") {
            for k in value.split(',') {
                let k = k.trim();
                if k != KIND_MOVIE && k != KIND_SERIES {
                    return Err(
                        api::Invalid::new("kind", api::Expected::OneOf, api::Got::Unknown)
                            .allowed([KIND_MOVIE, KIND_SERIES])
                            .error(api::codes::INVALID_KIND, "kind must be movie or series")
                            .into(),
                    );
                }
                if !kinds.iter().any(|x| x == k) {
                    kinds.push(k.to_string());
                }
            }
        }
    }
    let mut year = 0i64;
    if let Some(raw) = values.get("year") {
        if !raw.is_empty() {
            match raw.parse::<i64>() {
                Ok(n) if (1800..=2200).contains(&n) => year = n,
                _ => {
                    return Err(api::Invalid::new(
                        "year",
                        api::Expected::Year,
                        api::Got::of_integer(raw),
                    )
                    .range(1800, 2200)
                    .error(
                        moss_catalog::codes::INVALID_YEAR,
                        "year must be a 4-digit year",
                    )
                    .into())
                }
            }
        }
    }

    let answer = online.search(&user, &text, &kinds, year).await;
    if let Some(error) = &answer.error {
        let mut refused = refusal(error);
        if *error == OnlineError::AllFailed {
            refused = refused.with_details(&answer.providers);
        }
        return Err(refused.into());
    }
    let (all, libraries) = identity::visible_libraries(Some(&user), h.access.as_deref())
        .await
        .map_err(Failure::Internal)?;
    let hits = online
        .index()
        .hits_for(&answer.ids, &super::Scope { all, libraries })
        .await
        .map_err(Failure::internal)?;
    let mut out = OnlineResponse {
        items: Vec::with_capacity(hits.len()),
        providers: answer.providers,
        retried_query: answer.retried_query,
    };
    for hit in &hits {
        out.items.push(to_hit_json(hit));
    }
    Ok(api::write_json(StatusCode::OK, &out))
}
