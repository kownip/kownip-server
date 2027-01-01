//! Metadata providers as online search providers (TMDB and TVDB answer the
//! search page's online results). Moved from moss's app, which wires them.

use std::sync::Arc;

use moss_metadata::tmdb;

/// Adapts a metadata provider to online search, as Go's `onlineProvider` did.
pub struct OnlineProviderAdapter {
    pub provider: Arc<dyn moss_metadata::Provider>,
    pub routing: Arc<moss_metadata::Routing>,
    pub tmdb: Option<Arc<tmdb::Client>>,
}

#[async_trait::async_trait]
impl crate::online::OnlineProvider for OnlineProviderAdapter {
    fn name(&self) -> &str {
        self.provider.name()
    }

    fn serves(&self, kind: &str) -> bool {
        let kind = if kind == crate::KIND_SERIES {
            moss_metadata::Kind::Series
        } else {
            moss_metadata::Kind::Movie
        };
        self.routing.serves(self.provider.name(), kind)
    }

    fn as_mixed(&self) -> Option<&dyn crate::online::MixedOnlineProvider> {
        self.tmdb.as_deref().map(|client| client as _)
    }

    async fn search(
        &self,
        kind: &str,
        query: &str,
        year: i64,
    ) -> std::result::Result<Vec<crate::online::OnlineResult>, crate::online::ProviderError> {
        let q = moss_metadata::Query {
            title: query.to_string(),
            year,
        };
        let candidates = match kind {
            crate::KIND_MOVIE => self.provider.search_movie(&q).await,
            crate::KIND_SERIES => match self.provider.as_series() {
                Some(series) => series.search_series(&q).await,
                None => return Ok(Vec::new()),
            },
            _ => Ok(Vec::new()),
        };
        let candidates = candidates.map_err(online_provider_error)?;
        let mut results = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            results.push(online_result(candidate, self.provider.as_poster_resolver()).await);
        }
        Ok(results)
    }
}

#[async_trait::async_trait]
impl crate::online::MixedOnlineProvider for tmdb::Client {
    async fn search_mixed(
        &self,
        query: &str,
    ) -> std::result::Result<
        Vec<(&'static str, crate::online::OnlineResult)>,
        crate::online::ProviderError,
    > {
        let candidates = tmdb::Client::search_mixed(self, query)
            .await
            .map_err(online_provider_error)?;
        let mut results = Vec::with_capacity(candidates.len());
        for (kind, candidate) in candidates {
            let kind = match kind {
                moss_metadata::Kind::Movie => crate::KIND_MOVIE,
                moss_metadata::Kind::Series => crate::KIND_SERIES,
            };
            results.push((kind, online_result(candidate, Some(self)).await));
        }
        Ok(results)
    }
}

fn online_provider_error(error: moss_metadata::Error) -> crate::online::ProviderError {
    match error {
        moss_metadata::Error::NotConfigured => crate::online::ProviderError::NotConfigured,
        error => crate::online::ProviderError::Failed(error.to_string()),
    }
}

pub(crate) async fn online_result(
    candidate: moss_metadata::Candidate,
    resolver: Option<&dyn moss_metadata::PosterResolver>,
) -> crate::online::OnlineResult {
    let poster_url = match resolver {
        Some(resolver) if !candidate.poster_path.is_empty() => resolver
            .poster_url(&candidate.poster_path)
            .await
            .unwrap_or_default(),
        _ => String::new(),
    };
    crate::online::OnlineResult {
        provider_id: candidate.external_id,
        title: candidate.title,
        original_title: candidate.original_title,
        original_language: candidate.original_language,
        year: candidate.year,
        date: candidate.date,
        overview: candidate.overview,
        poster_url,
        popularity: candidate.popularity,
    }
}
