//! `GET /api/v1/series/{id}/progress`: the signed-in user's progress for every
//! episode of a series, in season and episode order, and the episode to watch
//! next. Port of `internal/playback/progress/series.go`.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;

use super::http::Handler;
use super::items::Items;
use super::row;
use super::{Store, Thresholds, KIND_EPISODE};
use crate::SkippedEpisode;
use moss_platform::api::{self, Failure, Revalidate};
use moss_platform::identity::{self, CurrentUser};

/// The progress of one episode of a series. Episodes with no progress are left
/// out of the list.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SeriesProgressItem {
    episode_id: String,
    position_ms: i64,
    duration_ms: i64,
    watched: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    replay: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SeriesProgressResponse {
    items: Vec<SeriesProgressItem>,
    /// Absent when the series has no episodes or every episode is watched.
    #[serde(skip_serializing_if = "String::is_empty")]
    next_episode_id: String,
    /// Episodes without a file that lie before `next_episode_id`. When there is
    /// no `next_episode_id` it holds the first episode without a file after the
    /// last watched one, if any.
    skipped: Vec<SkippedEpisode>,
}

/// A failure the series route reports only through the log.
#[derive(Debug, thiserror::Error)]
#[error("progress: series progress: {0}")]
struct SeriesError(String);

fn failure(context: &str, error: impl std::fmt::Display) -> Failure {
    Failure::internal(SeriesError(format!("{context}: {error}")))
}

impl Handler {
    /// Answers not found for a series in a library the user may not see.
    async fn guard_series(&self, user: &identity::User, id: &str) -> Result<(), Failure> {
        if self.service.access.is_none() {
            return Ok(());
        }
        let visible = identity::visible(Some(user), self.service.access.as_deref())
            .await
            .map_err(|e| Failure::internal(SeriesError(e.to_string())))?;
        if !self
            .can_see_item(&visible, moss_catalog::OWNER_SERIES, id)
            .await?
        {
            return Err(api::not_found("series", id, format!("series {id:?} not found")).into());
        }
        Ok(())
    }
}

/// Answers `GET /api/v1/series/{id}/progress`.
pub(super) async fn series_progress(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let (episodes, ok) = h
        .service
        .items
        .series_episodes(&id)
        .await
        .map_err(|e| failure("episodes", e))?;
    if !ok {
        return Err(api::not_found("series", &id, format!("series {id:?} not found")).into());
    }
    h.guard_series(&user, &id).await?;
    let missing = h
        .service
        .items
        .series_missing(&id)
        .await
        .map_err(|e| failure("missing episodes", e))?;
    // One connection for the two reads (handoff O34).
    let mut conn = h
        .service
        .store
        .db()
        .acquire()
        .await
        .map_err(|e| failure("acquire", e))?;
    let mut db = moss_platform::db::DbRef::Conn(&mut conn);
    let revision = h
        .service
        .store
        .revision_on(&mut db, &user.id)
        .await
        .map_err(|e| failure("revision", e))?;
    // The ordered episode ids are also a dependency: catalog changes can
    // alter the next episode without changing this user's progress.
    #[derive(Serialize)]
    struct Version<'a> {
        format: &'static str,
        user: &'a str,
        revision: i64,
        episodes: &'a [String],
        missing: Vec<&'a str>,
    }
    let version = Version {
        format: "series-progress-v2",
        user: &user.id,
        revision,
        episodes: &episodes,
        missing: missing.iter().map(|m| m.id.as_str()).collect(),
    };
    let headers = match api::revalidate_version(&request, &version)? {
        Revalidate::NotModified(response) => return Ok(response),
        Revalidate::Proceed(headers) => headers,
    };
    let entries = h
        .service
        .store
        .list_for_owners_on(&mut db, &user.id, KIND_EPISODE, &episodes)
        .await
        .map_err(|e| failure("stored progress", e))?;
    let mut by_episode = std::collections::HashMap::new();
    for entry in entries {
        by_episode.insert(entry.owner_id.clone(), entry);
    }

    let mut items = Vec::with_capacity(by_episode.len());
    for episode_id in &episodes {
        let Some(entry) = by_episode.get(episode_id) else {
            continue;
        };
        items.push(SeriesProgressItem {
            episode_id: entry.owner_id.clone(),
            position_ms: entry.position_ms,
            duration_ms: entry.duration_ms,
            watched: entry.watched,
            replay: entry.replay,
        });
    }
    let (next, skipped) = pick_next_episode(
        &episodes,
        |episode_id: &str| {
            by_episode
                .get(episode_id)
                .map(|entry| entry.watched)
                .unwrap_or(false)
        },
        |episode_id: &str| !missing.iter().any(|m| m.id == episode_id),
    );
    let skipped = skipped
        .iter()
        .filter_map(|id| missing.iter().find(|m| &m.id == id).cloned())
        .collect();
    let mut response = api::write_json(
        StatusCode::OK,
        &SeriesProgressResponse {
            items,
            next_episode_id: next,
            skipped,
        },
    );
    response.headers_mut().extend(headers);
    Ok(response)
}

/// The episode Play starts on series `series_id` for `user_id`: its
/// Continue Watching episode (not one that is played again: that does not move
/// the place in the series), else the episode to watch next (as
/// `next_episode_id`), else the first one with a file. `None`: the series
/// is missing or no episode has a file.
pub async fn play_episode(
    items: &dyn Items,
    store: &Store,
    thresholds: &Thresholds,
    user_id: &str,
    series_id: &str,
) -> Result<Option<String>, String> {
    let (episodes, ok) = items
        .series_episodes(series_id)
        .await
        .map_err(|e| e.to_string())?;
    if !ok {
        return Ok(None);
    }
    let mut entries = store
        .list_for_owners(user_id, KIND_EPISODE, &episodes)
        .await
        .map_err(|e| e.to_string())?;
    // Newest first, as the row reads them.
    entries.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.owner_id.cmp(&b.owner_id))
    });
    let missing = items
        .series_missing(series_id)
        .await
        .map_err(|e| e.to_string())?;
    let has_file = |id: &str| !missing.iter().any(|m| m.id == id);
    if let Some(entry) = entries
        .iter()
        .find(|e| !e.watched && row::listed(e, thresholds) && has_file(&e.owner_id))
    {
        return Ok(Some(entry.owner_id.clone()));
    }
    let watched: std::collections::HashSet<&str> = entries
        .iter()
        .filter(|e| e.watched)
        .map(|e| e.owner_id.as_str())
        .collect();
    let (next, _) = pick_next_episode(&episodes, |id| watched.contains(id), has_file);
    if !next.is_empty() {
        return Ok(Some(next));
    }
    Ok(episodes.iter().find(|id| has_file(id)).cloned())
}

/// As [`next_episode_id`], but only an episode with a file can be picked. The
/// second value is the ids of the episodes without a file that were passed over
/// before the pick; with no pick it is the first such episode after the last
/// watched one.
pub(crate) fn pick_next_episode<F, H>(
    episodes: &[String],
    watched: F,
    has_file: H,
) -> (String, Vec<String>)
where
    F: Fn(&str) -> bool,
    H: Fn(&str) -> bool,
{
    let mut last: i64 = -1;
    for (index, id) in episodes.iter().enumerate() {
        if watched(id) {
            last = index as i64;
        }
    }
    let start = (last + 1) as usize;
    let mut skipped = Vec::new();
    for id in &episodes[start..] {
        if watched(id) {
            continue;
        }
        if has_file(id) {
            return (id.clone(), skipped);
        }
        skipped.push(id.clone());
    }
    let after_last_watched: Vec<String> = skipped.iter().take(1).cloned().collect();
    let mut skipped = Vec::new();
    for id in episodes {
        if watched(id) {
            continue;
        }
        if has_file(id) {
            return (id.clone(), skipped);
        }
        skipped.push(id.clone());
    }
    (String::new(), after_last_watched)
}

#[cfg(test)]
#[path = "series_tests.rs"]
mod series_tests;
