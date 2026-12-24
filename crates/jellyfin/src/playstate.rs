//! Watch state: the playback reports of the apps, played and unplayed, the
//! user data an app sets, and favorites, which moss does not have.
//!
//! A report saves the position through moss's progress service by the item
//! and the caller alone: no session needs to be known, because Infuse plays
//! files without `PlaybackInfo` and names sessions of its own. A report at
//! position 0 or without one keeps the bookmark, and a watched item stays
//! watched when a later report is below the watched threshold, as in
//! Jellyfin. A report always answers 204: a player does not stop for it.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::Json;
use http::{Method, StatusCode};
use moss_catalog::reads::Availability;
use moss_catalog::{OWNER_EPISODE, OWNER_MOVIE};
use moss_platform::identity;
use moss_platform::timestamp::Timestamp;
use moss_playback::progress::{Report, Save};
use serde_json::Value;

use crate::auth::Caller;
use crate::browse::{self, Found};
use crate::context::Context;
use crate::error::Error;
use crate::item::UserData;
use crate::media::TICKS_PER_MS;
use crate::playback::{duration_ms, json_body, playable};
use crate::profile::{field, int, text};
use crate::query::Query;
use crate::routes::Routes;

/// The routes of this area.
pub(crate) fn routes(routes: Routes) -> Routes {
    let both = [Method::POST, Method::DELETE];
    routes
        .route(&[Method::POST], "/Sessions/Playing", playing)
        .route(&[Method::POST], "/Sessions/Playing/Progress", playing)
        .route(&[Method::POST], "/Sessions/Playing/Stopped", stopped)
        .route(&[Method::POST], "/Sessions/Playing/Ping", ping)
        .route(&both, "/UserPlayedItems/{id}", played)
        .route(&both, "/Users/{id}/PlayedItems/{item}", user_played)
        .route(&[Method::POST], "/UserItems/{id}/UserData", set_user_data)
        .route(
            &[Method::POST],
            "/Users/{id}/Items/{item}/UserData",
            user_set_user_data,
        )
        .route(&both, "/UserFavoriteItems/{id}", favorite)
        .route(&both, "/Users/{id}/FavoriteItems/{item}", user_favorite)
}

// --- reports -----------------------------------------------------------------

/// `POST /Sessions/Playing` and `/Sessions/Playing/Progress`.
async fn playing(State(context): State<Context>, caller: Caller, body: Bytes) -> StatusCode {
    report(&context, &caller, &body, false).await;
    StatusCode::NO_CONTENT
}

/// `POST /Sessions/Playing/Stopped`: the last position, and the end of the
/// moss session the report names.
async fn stopped(State(context): State<Context>, caller: Caller, body: Bytes) -> StatusCode {
    report(&context, &caller, &body, true).await;
    StatusCode::NO_CONTENT
}

/// `POST /Sessions/Playing/Ping`: keeps the moss session listed.
async fn ping(State(context): State<Context>, caller: Caller, query: Query) -> StatusCode {
    if let Some(session) = query.get("PlaySessionId") {
        keep_listed(&context, &caller, session);
    }
    StatusCode::NO_CONTENT
}

/// Marks a moss session of the caller as in use.
fn keep_listed(context: &Context, caller: &Caller, session: &str) {
    let sessions = &context.playback.sessions;
    let now = Timestamp::now();
    if sessions.is_listed_for(session, &caller.user.id, now) {
        sessions.touch(session, now);
    }
}

/// Saves the position a report gives, and ends or touches the session it
/// names. Every failure goes to the log only.
async fn report(context: &Context, caller: &Caller, body: &Bytes, stop: bool) {
    let body = match json_body(body) {
        Ok(body) => body,
        Err(_) => {
            tracing::debug!("jellyfin: a playback report that is not JSON");
            return;
        }
    };
    let read = |name: &str| field(&body, name).and_then(text).filter(|v| !v.is_empty());
    let user = browse::identity(caller);
    let saved = match read("ItemId") {
        Some(item) => save_report(context, &user, &item, &body).await,
        None => None,
    };
    let mut ended = false;
    if let Some(session) = read("PlaySessionId") {
        if stop {
            ended = context.playback.stopper.stop(&user, &session).await;
        } else {
            keep_listed(context, caller, &session);
        }
    }
    // A play with no open session: only this report says that it ended.
    if let Some(item) = saved.filter(|_| stop && !ended) {
        context.media.progress.store().play_ended(&user.id, &item);
    }
}

/// Saves the position of a report. The movie or episode when it was saved.
async fn save_report(
    context: &Context,
    user: &identity::User,
    item: &str,
    body: &Value,
) -> Option<String> {
    let source = field(body, "MediaSourceId")
        .and_then(text)
        .filter(|v| !v.is_empty());
    let found = match playable(&context.media, user, item, source.as_deref()).await {
        Ok(found) => found,
        Err(e) => {
            tracing::debug!(item, error = ?e, "jellyfin: a report of an unknown item");
            return None;
        }
    };
    let file = found
        .named
        .as_ref()
        .and_then(|id| found.files.iter().find(|f| &f.file.id == id));
    let duration_ms = found.duration_ms(file);
    if duration_ms <= 0 {
        tracing::debug!(item, "jellyfin: a report of an item with no duration");
        return None;
    }
    let position_ms = field(body, "PositionTicks")
        .and_then(int)
        .map(|ticks| ticks / TICKS_PER_MS);
    let saved = context
        .media
        .progress
        .report(
            user,
            &found.item_id,
            Report {
                position_ms: position_ms.filter(|p| *p >= 0),
                duration_ms,
                file_id: found.named.clone().unwrap_or_default(),
                keep_watched: true,
            },
        )
        .await;
    if let Err(e) = saved {
        tracing::warn!(item = %found.item_id, error = %e, "jellyfin: save a playback report");
        return None;
    }
    Some(found.item_id)
}

// --- played and user data ------------------------------------------------------

/// The movies and episodes an item stands for, with their durations: itself,
/// or the episodes with a file of a series or season.
async fn titles_of(
    context: &Context,
    user: &identity::User,
    found: &Found,
) -> Result<Vec<(String, i64)>, Error> {
    let (series_id, season) = match found {
        Found::Movie(d) => {
            let duration = duration_ms(&d.files, d.movie.runtime_s).max(1);
            return Ok(vec![(d.movie.id.clone(), duration)]);
        }
        Found::Episode(d) => {
            let duration = duration_ms(&d.files, d.episode.runtime_s).max(1);
            return Ok(vec![(d.episode.id.clone(), duration)]);
        }
        Found::Series(d) => (d.series.id.clone(), None),
        Found::Season(d) => (d.series.id.clone(), Some(d.season.season.number)),
        Found::Library(_) => return Err(Error::NotFound),
    };
    let listed = context
        .media
        .reads
        .series_episodes(Some(user), &series_id, season)
        .await?;
    Ok(listed
        .episodes
        .into_iter()
        .filter(|e| e.availability == Availability::Available)
        .filter_map(|e| {
            let duration = duration_ms(&e.files, e.runtime_s).max(1);
            Some((e.id?, duration))
        })
        .collect())
}

/// Marks `id` (a movie or episode, or every episode of a series or season)
/// watched or not, as the watched toggle of the web app does: watched is a
/// save at the end with the mark set, not watched clears the progress.
async fn mark(
    context: &Context,
    caller: &Caller,
    id: &str,
    watched: bool,
) -> Result<UserData, Error> {
    let user = browse::identity(caller);
    let found = browse::find(&context.media, &user, id).await?;
    for (item, duration_ms) in titles_of(context, &user, &found).await? {
        set_watched(context, &user, &item, watched, duration_ms).await?;
    }
    browse::user_data(&context.media, &user, &found).await
}

async fn set_watched(
    context: &Context,
    user: &identity::User,
    item: &str,
    watched: bool,
    duration_ms: i64,
) -> Result<(), Error> {
    let progress = &context.media.progress;
    if watched {
        progress
            .save(
                user,
                item,
                Save {
                    position_ms: duration_ms,
                    duration_ms,
                    watched: Some(true),
                    ..Save::default()
                },
            )
            .await?;
    } else {
        progress.clear(user, item).await?;
    }
    Ok(())
}

/// `POST|DELETE /UserPlayedItems/{id}`: played, or not.
async fn played(
    State(context): State<Context>,
    caller: Caller,
    method: Method,
    Path(id): Path<String>,
) -> Result<Json<UserData>, Error> {
    Ok(Json(
        mark(&context, &caller, &id, method == Method::POST).await?,
    ))
}

/// `POST|DELETE /Users/{user}/PlayedItems/{id}`.
async fn user_played(
    State(context): State<Context>,
    caller: Caller,
    method: Method,
    Path((user, id)): Path<(String, String)>,
) -> Result<Json<UserData>, Error> {
    browse::same_user(&caller, &user)?;
    Ok(Json(
        mark(&context, &caller, &id, method == Method::POST).await?,
    ))
}

/// Sets what the body of a user data update gives: `Played`, and for a
/// movie or episode `PlaybackPositionTicks`. Other fields are not kept.
async fn update(
    context: &Context,
    caller: &Caller,
    id: &str,
    body: &Bytes,
) -> Result<UserData, Error> {
    let body = json_body(body)?;
    let played = field(&body, "Played").and_then(Value::as_bool);
    let ticks = field(&body, "PlaybackPositionTicks").and_then(int);
    let user = browse::identity(caller);
    let found = browse::find(&context.media, &user, id).await?;
    let (item, kind, duration_ms) = match &found {
        Found::Movie(d) => (
            d.movie.id.clone(),
            OWNER_MOVIE,
            duration_ms(&d.files, d.movie.runtime_s),
        ),
        Found::Episode(d) => (
            d.episode.id.clone(),
            OWNER_EPISODE,
            duration_ms(&d.files, d.episode.runtime_s),
        ),
        _ => {
            if let Some(played) = played {
                return mark(context, caller, id, played).await;
            }
            return browse::user_data(&context.media, &user, &found).await;
        }
    };
    if played.is_none() && ticks.is_none() {
        return browse::user_data(&context.media, &user, &found).await;
    }
    let stored = match context
        .media
        .progress
        .store()
        .get(&user.id, kind, &item)
        .await
    {
        Ok(entry) => Some(entry),
        Err(moss_playback::progress::Error::NotFound) => None,
        Err(e) => return Err(e.into()),
    };
    let watched = played.unwrap_or_else(|| stored.as_ref().is_some_and(|e| e.watched));
    let duration_ms = duration_ms.max(1);
    let position_ms = match ticks {
        Some(ticks) => (ticks / TICKS_PER_MS).clamp(0, duration_ms),
        None => stored
            .as_ref()
            .map_or(0, |e| e.position_ms.min(duration_ms)),
    };
    let progress = &context.media.progress;
    if watched || position_ms > 0 {
        progress
            .save(
                &user,
                &item,
                Save {
                    position_ms: if watched && ticks.is_none() {
                        duration_ms
                    } else {
                        position_ms
                    },
                    duration_ms,
                    watched: Some(watched),
                    ..Save::default()
                },
            )
            .await?;
    } else {
        progress.clear(&user, &item).await?;
    }
    browse::user_data(&context.media, &user, &found).await
}

/// `POST /UserItems/{id}/UserData`.
async fn set_user_data(
    State(context): State<Context>,
    caller: Caller,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<UserData>, Error> {
    Ok(Json(update(&context, &caller, &id, &body).await?))
}

/// `POST /Users/{user}/Items/{id}/UserData`.
async fn user_set_user_data(
    State(context): State<Context>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    body: Bytes,
) -> Result<Json<UserData>, Error> {
    browse::same_user(&caller, &user)?;
    Ok(Json(update(&context, &caller, &id, &body).await?))
}

// --- favorites -----------------------------------------------------------------

/// The user data of `id`, unchanged: moss has no favorites, so an item never
/// becomes one.
async fn unchanged(context: &Context, caller: &Caller, id: &str) -> Result<UserData, Error> {
    let user = browse::identity(caller);
    let found = browse::find(&context.media, &user, id).await?;
    browse::user_data(&context.media, &user, &found).await
}

/// `POST|DELETE /UserFavoriteItems/{id}`.
async fn favorite(
    State(context): State<Context>,
    caller: Caller,
    Path(id): Path<String>,
) -> Result<Json<UserData>, Error> {
    Ok(Json(unchanged(&context, &caller, &id).await?))
}

/// `POST|DELETE /Users/{user}/FavoriteItems/{id}`.
async fn user_favorite(
    State(context): State<Context>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> Result<Json<UserData>, Error> {
    browse::same_user(&caller, &user)?;
    Ok(Json(unchanged(&context, &caller, &id).await?))
}
