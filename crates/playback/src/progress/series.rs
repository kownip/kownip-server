//! `GET /api/v1/series/{id}/progress`: the signed-in user's progress for every
//! episode of a series, in season and episode order, and the episode to watch
//! next. Port of `internal/playback/progress/series.go`.

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;

use super::http::Handler;
use super::items::{Items, SeriesEpisodes};
use super::row;
use super::thresholds;
use super::{Entry, Store, Thresholds, KIND_EPISODE};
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
    let episodes = h
        .service
        .items
        .series_episodes(&id)
        .await
        .map_err(|e| failure("episodes", e))?
        .ok_or_else(|| api::not_found("series", &id, format!("series {id:?} not found")))?;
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
        episodes: &'a SeriesEpisodes,
        missing: Vec<&'a str>,
        /// The place from which a started episode is the one to go on with.
        resume_percent: i64,
    }
    let thresholds = thresholds::or_default(h.service.thresholds.as_ref());
    let version = Version {
        format: "series-progress-v3",
        user: &user.id,
        revision,
        episodes: &episodes,
        missing: missing.iter().map(|m| m.id.as_str()).collect(),
        resume_percent: thresholds.min(),
    };
    let headers = match api::revalidate_version(&request, &version)? {
        Revalidate::NotModified(response) => return Ok(response),
        Revalidate::Proceed(headers) => headers,
    };
    let entries = h
        .service
        .store
        .list_for_owners_on(&mut db, &user.id, KIND_EPISODE, &episodes.all())
        .await
        .map_err(|e| failure("stored progress", e))?;
    let (next, skipped) = go_on_with(&episodes, &entries, &thresholds, |id| {
        !missing.iter().any(|m| m.id == id)
    });
    let by_episode: std::collections::HashMap<&str, &Entry> =
        entries.iter().map(|e| (e.owner_id.as_str(), e)).collect();
    let items = episodes
        .all()
        .iter()
        .filter_map(|id| by_episode.get(id.as_str()))
        .map(|entry| SeriesProgressItem {
            episode_id: entry.owner_id.clone(),
            position_ms: entry.position_ms,
            duration_ms: entry.duration_ms,
            watched: entry.watched,
            replay: entry.replay,
        })
        .collect();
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

/// A series as one user has watched it.
struct Watched {
    episodes: SeriesEpisodes,
    entries: Vec<Entry>,
    /// The episodes without a file.
    missing: HashSet<String>,
}

impl Watched {
    /// `None`: the series does not exist.
    async fn load(
        items: &dyn Items,
        store: &Store,
        user_id: &str,
        series_id: &str,
    ) -> Result<Option<Watched>, String> {
        let Some(episodes) = items
            .series_episodes(series_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let entries = store
            .list_for_owners(user_id, KIND_EPISODE, &episodes.all())
            .await
            .map_err(|e| e.to_string())?;
        let missing = items
            .series_missing(series_id)
            .await
            .map_err(|e| e.to_string())?;
        Ok(Some(Watched {
            episodes,
            entries,
            missing: missing.into_iter().map(|m| m.id).collect(),
        }))
    }

    fn has_file(&self, id: &str) -> bool {
        !self.missing.contains(id)
    }

    /// The episode to go on with; `None` when every one is watched.
    fn go_on_with(&self, thresholds: &Thresholds) -> Option<String> {
        let (next, _) = go_on_with(&self.episodes, &self.entries, thresholds, |id| {
            self.has_file(id)
        });
        (!next.is_empty()).then_some(next)
    }
}

/// The episode Play starts on series `series_id` for `user_id`: the one to go
/// on with (as `next_episode_id`), else the first one with a file. `None`: the
/// series is missing or no episode has a file.
pub async fn play_episode(
    items: &dyn Items,
    store: &Store,
    thresholds: &Thresholds,
    user_id: &str,
    series_id: &str,
) -> Result<Option<String>, String> {
    let Some(series) = Watched::load(items, store, user_id, series_id).await? else {
        return Ok(None);
    };
    if let Some(next) = series.go_on_with(thresholds) {
        return Ok(Some(next));
    }
    let mut in_order = series
        .episodes
        .numbered
        .iter()
        .chain(&series.episodes.specials);
    Ok(in_order.find(|id| series.has_file(id)).cloned())
}

/// The episode of series `series_id` on Continue watching, and its place: the
/// episode played last when it can go on, a replay too; else the one to go on
/// with, at 0 when it was not started; else an older replay. `None`: nothing is
/// left to watch.
pub(super) async fn card_episode(
    items: &dyn Items,
    store: &Store,
    thresholds: &Thresholds,
    user_id: &str,
    series_id: &str,
) -> Result<Option<(String, Option<Entry>)>, String> {
    let Some(mut series) = Watched::load(items, store, user_id, series_id).await? else {
        return Ok(None);
    };
    // Newest first, as the row of started titles reads them.
    series
        .entries
        .sort_by(|a, b| (b.updated_at, &a.owner_id).cmp(&(a.updated_at, &b.owner_id)));
    let started = |e: &&Entry| row::listed(e, thresholds) && series.has_file(&e.owner_id);
    let last = series.entries.first().filter(started);
    if last.is_none() {
        if let Some(next) = series.go_on_with(thresholds) {
            let entry = series.entries.iter().find(|e| e.owner_id == next);
            return Ok(Some((next, entry.filter(started).cloned())));
        }
    }
    let entry = last.or_else(|| series.entries.iter().find(started));
    Ok(entry.map(|e| (e.owner_id.clone(), Some(e.clone()))))
}

/// The episode to go on with, and the episodes without a file that it passes
/// over (see [`pick_next_episode`]): the series' episode in Continue Watching
/// (not one that is played again: that does not move the place in the series),
/// else the one to watch next. Specials come when no numbered season has one.
fn go_on_with(
    episodes: &SeriesEpisodes,
    entries: &[Entry],
    thresholds: &Thresholds,
    has_file: impl Fn(&str) -> bool,
) -> (String, Vec<String>) {
    let started = entries
        .iter()
        .filter(|e| !e.watched && row::listed(e, thresholds) && has_file(&e.owner_id))
        // Newest first, as the row reads them.
        .min_by_key(|e| (std::cmp::Reverse(e.updated_at), &e.owner_id));
    if let Some(entry) = started {
        return (entry.owner_id.clone(), Vec::new());
    }
    let watched: std::collections::HashSet<&str> = entries
        .iter()
        .filter(|e| e.watched)
        .map(|e| e.owner_id.as_str())
        .collect();
    let pick = |ids: &[String]| pick_next_episode(ids, |id| watched.contains(id), &has_file);
    let numbered = pick(&episodes.numbered);
    if !numbered.0.is_empty() {
        return numbered;
    }
    let special = pick(&episodes.specials);
    if special.0.is_empty() {
        numbered
    } else {
        special
    }
}

/// The first unwatched episode after the last watched one, else the first
/// unwatched one. Only an episode with a file can be picked. The second value
/// is the ids of the episodes without a file that were passed over before the
/// pick; with no pick it is the first such episode after the last watched one.
fn pick_next_episode<F, H>(episodes: &[String], watched: F, has_file: H) -> (String, Vec<String>)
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
