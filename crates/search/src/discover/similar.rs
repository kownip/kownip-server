//! `GET /api/v1/metadata/{id}/similar`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::response::Response;
use http::StatusCode;
use moss_catalog::TitleMetadata;
use moss_metadata::tmdb::Listed;
use moss_metadata::Kind;
use moss_platform::api::{self, Failure};
use moss_platform::identity::{self, CurrentUser};
use moss_platform::timestamp::Timestamp;
use serde::Serialize;

use super::lists::Ask;
use super::taste::Traits;
use super::topic::{Topic, Type};
use super::Discover;
use crate::http::HitJson;
use crate::online::{refusal, store_results, OnlineError};
use crate::provider::online_result;
use crate::{Handler, Result, Scope, KIND_MOVIE, KIND_SERIES};

/// The most titles in an answer.
const MOST: usize = 20;

#[derive(Debug, Serialize)]
struct SimilarJson {
    items: Vec<HitJson>,
    more: MoreJson,
}

/// The Discover page that goes on where the titles end.
#[derive(Debug, Serialize)]
struct MoreJson {
    title: String,
    topic: Topic,
}

impl Discover {
    /// What TMDB recommends beside a title, from the lists that the rows of
    /// Discover are made of.
    async fn like(
        &self,
        kind: Kind,
        id: i64,
    ) -> Result<std::result::Result<Vec<Listed>, OnlineError>> {
        let ask = Ask::Like(kind, id);
        let key = ask.key();
        let (mut found, complete) = self.lists(vec![ask], Timestamp::now()).await?;
        Ok(match found.remove(&key) {
            Some(listed) => Ok(listed),
            None if complete => Err(OnlineError::NoProviders),
            None => Err(OnlineError::AllFailed),
        })
    }

    /// The page with more titles of the genre that says most about `row`.
    async fn more_like(&self, row: &TitleMetadata) -> MoreJson {
        let of = if row.kind == KIND_SERIES {
            Type::Shows
        } else {
            Type::Movies
        };
        let taste = Traits::of_names(
            of.is_series(),
            &row.genres,
            &row.keywords,
            &row.original_language,
            self.genre_ids().await,
        )
        .main_taste();
        let all = Topic::of(of);
        MoreJson {
            title: taste.title(),
            // All live-action shows, or films, are the page of the type.
            topic: all.clone().in_genre(&taste.genre_id()).unwrap_or(all),
        }
    }

    /// The `titles_metadata` ids of `listed`, which get a row as the results of
    /// an online search do.
    async fn rows_of(&self, listed: Vec<Listed>) -> Result<Vec<String>> {
        let mut results = Vec::with_capacity(listed.len());
        for item in listed {
            let kind = if item.series { KIND_SERIES } else { KIND_MOVIE };
            results.push((kind, online_result(item.into(), Some(&*self.tmdb)).await));
        }
        store_results(&*self.store, Timestamp::now(), "tmdb", results)
            .await
            .map_err(|e| crate::context("store similar titles", e))
    }
}

/// Answers the titles that TMDB recommends beside one, as search hits.
pub(crate) async fn similar(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> std::result::Result<Response, Failure> {
    let (Some(discover), Some(online)) = (&h.discover, &h.online) else {
        return Err(api::no_endpoint().into());
    };
    let row = h.film_or_series(&id).await?;
    let policy = online.policy_for(&user).map_err(|e| refusal(&e))?;
    online.take_shelf(&user, &policy).map_err(|e| refusal(&e))?;
    let tmdb_id = if row.provider == "tmdb" {
        Some(row.provider_id.clone())
    } else {
        let details = online.details(&user, &row.id).await;
        let details = details.map_err(|e| refusal(&e))?;
        details.external_ids.get("tmdb").cloned()
    };
    let kind = if row.kind == KIND_SERIES {
        Kind::Series
    } else {
        Kind::Movie
    };
    let mut listed = Vec::new();
    if let Some(tmdb_id) = tmdb_id.and_then(|id| id.parse().ok()) {
        let like = discover.like(kind, tmdb_id).await;
        listed = like.map_err(Failure::internal)?.map_err(|e| refusal(&e))?;
        listed.retain(|item| item.id != tmdb_id && !item.poster_path.is_empty());
        listed.truncate(MOST);
    }
    let ids = discover.rows_of(listed).await.map_err(Failure::internal)?;
    let (all, libraries) = identity::visible_libraries(Some(&user), h.access.as_deref())
        .await
        .map_err(Failure::Internal)?;
    let hits = h.index.hits_for(&ids, &Scope { all, libraries }).await;
    let mut items = h
        .hits_json(&user.id, &hits.map_err(Failure::internal)?)
        .await?;
    let more = discover.more_like(&row).await;
    // The copy of a library can lack the picture that TMDB has.
    items.retain(|hit| !hit.poster_url.is_empty());
    Ok(api::write_json(
        StatusCode::OK,
        &SimilarJson { items, more },
    ))
}
