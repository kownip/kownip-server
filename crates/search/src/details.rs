//! What a title's provider says beyond its stored row, for
//! `GET /api/v1/metadata/{id}/details` and `.../seasons/{number}`.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use moss_metadata::{SeasonInfo, TitleDetails};
use moss_platform::identity;
use moss_platform::timestamp::Timestamp;

use super::online::{Online, OnlineError, ONLINE_CACHE_TTL};

/// Asks the provider of a film or series row for its details, and stores the
/// row detailed.
#[async_trait]
pub trait DetailsProvider: Send + Sync {
    /// The details of the row `id`.
    async fn fetch_title_details(&self, id: &str) -> moss_metadata::Result<TitleDetails>;
    /// A season of the series row `id`, with its episodes.
    async fn fetch_title_season(&self, id: &str, number: i64) -> moss_metadata::Result<SeasonInfo>;
}

#[async_trait]
impl DetailsProvider for moss_metadata::Service {
    async fn fetch_title_details(&self, id: &str) -> moss_metadata::Result<TitleDetails> {
        moss_metadata::Service::fetch_title_details(self, id).await
    }

    async fn fetch_title_season(&self, id: &str, number: i64) -> moss_metadata::Result<SeasonInfo> {
        moss_metadata::Service::fetch_title_season(self, id, number).await
    }
}

/// Answers of a provider. They are reused as long as the answers to online
/// searches are.
pub(super) struct Cache<K, V>(Mutex<HashMap<K, (Arc<V>, Timestamp)>>);

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Cache(Mutex::default())
    }
}

impl<K: Eq + Hash, V> Cache<K, V> {
    fn get(&self, key: &K, now: Timestamp) -> Option<Arc<V>> {
        let mut entries = self.0.lock().ok()?;
        entries.retain(|_, (_, at)| now.0 - at.0 <= ONLINE_CACHE_TTL);
        entries.get(key).map(|(answer, _)| Arc::clone(answer))
    }

    fn put(&self, key: K, answer: &Arc<V>, now: Timestamp) {
        if let Ok(mut entries) = self.0.lock() {
            entries.insert(key, (Arc::clone(answer), now));
        }
    }
}

impl Online {
    /// The details of the film or series row `id`, from its provider or the
    /// cache. The online search policy applies; the per-user limit is counted
    /// apart from searches, so opening titles never blocks a search.
    pub async fn details(
        &self,
        user: &identity::User,
        id: &str,
    ) -> Result<Arc<TitleDetails>, OnlineError> {
        let policy = self.policy_for(user)?;
        let provider = self.details.as_ref().ok_or(OnlineError::NoProviders)?;
        let key = id.to_string();
        if let Some(details) = self.details_cache.get(&key, (self.now)()) {
            return Ok(details);
        }
        self.take_details(user, &policy)?;
        match provider.fetch_title_details(id).await {
            Ok(details) => {
                let details = Arc::new(details);
                self.details_cache.put(key, &details, (self.now)());
                Ok(details)
            }
            Err(e) if e.is_not_configured() => Err(OnlineError::NoProviders),
            Err(e) => {
                tracing::warn!(title = id, error = %e, "search: cannot fetch a title's details");
                Err(OnlineError::AllFailed)
            }
        }
    }

    /// Season `number` of the series row `id`, as [`Online::details`] answers
    /// the title; `None` when the provider lists no such season.
    pub async fn season(
        &self,
        user: &identity::User,
        id: &str,
        number: i64,
    ) -> Result<Option<Arc<SeasonInfo>>, OnlineError> {
        let policy = self.policy_for(user)?;
        let provider = self.details.as_ref().ok_or(OnlineError::NoProviders)?;
        let key = (id.to_string(), number);
        if let Some(season) = self.seasons_cache.get(&key, (self.now)()) {
            return Ok(Some(season));
        }
        self.take_shelf(user, &policy)?;
        match provider.fetch_title_season(id, number).await {
            Ok(season) => {
                let season = Arc::new(season);
                self.seasons_cache.put(key, &season, (self.now)());
                Ok(Some(season))
            }
            Err(moss_metadata::Error::NotFound(_)) => Ok(None),
            Err(e) if e.is_not_configured() => Err(OnlineError::NoProviders),
            Err(e) => {
                tracing::warn!(title = id, season = number, error = %e, "search: cannot fetch a season");
                Err(OnlineError::AllFailed)
            }
        }
    }
}
