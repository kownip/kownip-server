//! The stub's TVDB v4 side, served under `/tvdb/v4` from the same catalogue as
//! the TMDB side. A title's TVDB id is its `tvdb_id`, or its TMDB id when it
//! has none (the built-in titles). Login accepts any key. A catalogue title
//! lists its IMDb and TMDB ids under `remoteIds` and its images as artworks
//! that point back at the stub.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::{fold, pictures, year_of, Slot, State_, Title};

type Shared = Arc<Mutex<State_>>;

/// The routes, to merge into the stub's router.
pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/tvdb/v4/login", post(login))
        .route("/tvdb/v4/search", get(search))
        .route("/tvdb/v4/movies/{id}/extended", get(movie))
        .route("/tvdb/v4/series/{id}/extended", get(series))
        .route(
            "/tvdb/v4/series/{id}/episodes/official/{lang}",
            get(episodes),
        )
}

/// TVDB's three-letter code for a stub title's language.
fn lang3(code: &str) -> &'static str {
    match code {
        "fr" => "fra",
        "ja" => "jpn",
        "he" => "heb",
        "de" => "deu",
        "es" => "spa",
        _ => "eng",
    }
}

async fn login() -> Response {
    Json(json!({"status": "success", "data": {"token": "stub-token"}})).into_response()
}

fn not_found() -> Response {
    (
        axum::http::StatusCode::NOT_FOUND,
        Json(json!({"status": "failure", "message": "Not Found"})),
    )
        .into_response()
}

fn find(state: &Shared, id: &str, kind: &str) -> Option<Title> {
    let id: i64 = id.parse().ok()?;
    state
        .lock()
        .expect("stub state")
        .titles
        .iter()
        .find(|t| t.tvdb() == id && t.kind == kind)
        .cloned()
}

/// An image URL that points back at the stub.
fn image(state: &Shared, name: &str) -> String {
    format!("{}original/{name}", state.lock().expect("stub state").base)
}

/// The URL of a catalogue title's image `slot`.
fn slot_url(state: &Shared, t: &Title, name: &str, slot: &Slot) -> String {
    image(state, pictures::path(t, name, slot).trim_start_matches('/'))
}

/// The poster URL a search hit carries: empty for a catalogue title without
/// one.
fn poster_url(state: &Shared, t: &Title) -> String {
    if !t.from_catalogue {
        return image(state, &format!("tvdb-{}.png", t.id));
    }
    t.images
        .poster
        .as_ref()
        .map(|slot| slot_url(state, t, "poster", slot))
        .unwrap_or_default()
}

async fn search(
    State(state): State<Shared>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    let words: Vec<String> = fold(params.get("query").map(String::as_str).unwrap_or(""))
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let kind = match params.get("type").map(String::as_str) {
        Some("series") => "tv",
        _ => "movie",
    };
    let titles = state.lock().expect("stub state").titles.clone();
    let mut hits = Vec::new();
    for t in titles
        .iter()
        .filter(|t| t.kind == kind && !words.is_empty())
    {
        let mut hay = vec![fold(&t.title), fold(&t.original_title)];
        hay.extend(t.aliases.iter().map(|a| fold(&a.title)));
        let text = format!(" {} ", hay.join(" "));
        if !words.iter().all(|w| text.contains(&format!(" {w}"))) {
            continue;
        }
        hits.push(json!({
            "tvdb_id": t.tvdb().to_string(),
            "name": t.title,
            "year": year_of(&t.date),
            "first_air_time": t.date,
            "overview": t.overview,
            "overviews": {"eng": t.overview},
            "translations": {"eng": t.title},
            "aliases": t.aliases.iter().map(|a| a.title.clone()).collect::<Vec<_>>(),
            "primary_language": lang3(&t.language),
            "image_url": poster_url(&state, t),
        }));
    }
    Json(json!({"status": "success", "data": hits})).into_response()
}

/// The fields a movie and a series share.
fn extended(state: &Shared, t: &Title, artwork: (i64, i64)) -> Value {
    let (artworks, remote_ids) = if t.from_catalogue {
        let mut artworks = Vec::new();
        for (name, slot, kind, size, language) in [
            (
                "poster",
                &t.images.poster,
                artwork.0,
                (680, 1000),
                json!(lang3(&t.language)),
            ),
            (
                "backdrop",
                &t.images.backdrop,
                artwork.1,
                (1920, 1080),
                Value::Null,
            ),
        ] {
            let Some(slot) = slot else { continue };
            let (width, height) = match slot {
                Slot::Generate { width, height, .. } => (*width, *height),
                _ => size,
            };
            artworks.push(
                json!({"image": slot_url(state, t, name, slot), "type": kind,
                "language": language, "score": 100, "width": width, "height": height}),
            );
        }
        let mut remote =
            vec![json!({"id": t.id.to_string(), "type": 10, "sourceName": "TheMovieDB.com"})];
        if let Some(imdb) = &t.imdb_id {
            remote.push(json!({"id": imdb, "type": 2, "sourceName": "IMDB"}));
        }
        (artworks, remote)
    } else {
        (
            vec![
                json!({"image": image(state, &format!("tvdb-{}.png", t.id)), "type": artwork.0, "language": "eng", "score": 100, "width": 680, "height": 1000}),
                json!({"image": image(state, &format!("tvdb-{}-bg.png", t.id)), "type": artwork.1, "language": null, "score": 100, "width": 1920, "height": 1080}),
            ],
            Vec::new(),
        )
    };
    json!({
        "id": t.tvdb(),
        "name": t.title,
        "year": year_of(&t.date),
        "originalLanguage": lang3(&t.language),
        "genres": t.genres.iter().map(|g| json!({"name": g})).collect::<Vec<_>>(),
        "aliases": t.aliases.iter().map(|a| json!({"language": "eng", "name": a.title})).collect::<Vec<_>>(),
        "tagOptions": t.keywords.iter().map(|k| json!({"name": k})).collect::<Vec<_>>(),
        "translations": {
            "nameTranslations": [{"language": "eng", "name": t.title}],
            "overviewTranslations": [{"language": "eng", "overview": t.overview}],
            "aliases": [],
        },
        "artworks": artworks,
        "characters": [],
        "remoteIds": remote_ids,
        "contentRatings": [],
        "status": {"name": "Released"},
    })
}

async fn movie(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(t) = find(&state, &id, "movie") else {
        return not_found();
    };
    let mut body = extended(&state, &t, (14, 15));
    body["first_release"] = json!({"date": t.date});
    body["runtime"] = json!(t.runtime.unwrap_or(100));
    body["companies"] =
        json!({"studio": t.companies.iter().map(|c| json!({"name": c})).collect::<Vec<_>>()});
    Json(json!({"status": "success", "data": body})).into_response()
}

async fn series(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(t) = find(&state, &id, "tv") else {
        return not_found();
    };
    let mut body = extended(&state, &t, (2, 3));
    body["firstAired"] = json!(t.date);
    body["status"] = json!({"name": "Continuing"});
    body["companies"] = json!(t
        .networks
        .iter()
        .map(|n| json!({"name": n, "companyType": {"companyTypeName": "Network"}}))
        .collect::<Vec<_>>());
    body["seasons"] = json!(t
        .seasons
        .keys()
        .map(|n| json!({"number": n, "type": {"type": "official"}, "image": null}))
        .collect::<Vec<_>>());
    Json(json!({"status": "success", "data": body})).into_response()
}

async fn episodes(
    State(state): State<Shared>,
    Path((id, _lang)): Path<(String, String)>,
) -> Response {
    let Some(t) = find(&state, &id, "tv") else {
        return not_found();
    };
    let mut list = Vec::new();
    for (season, eps) in &t.seasons {
        for e in eps {
            let still = if t.from_catalogue {
                e.still.as_ref().map(|slot| {
                    slot_url(&state, &t, &pictures::still_slot(*season, e.number), slot)
                })
            } else {
                Some(format!("/banners/stub/{}-{season}-{}.jpg", t.id, e.number))
            };
            let mut episode = json!({
                "id": t.episode_id(*season, e.number),
                "name": e.name,
                "overview": e.overview,
                "aired": e.air_date,
                "runtime": e.runtime.unwrap_or(24),
                "seasonNumber": season,
                "number": e.number,
                "image": still,
            });
            if let Some(absolute) = e.absolute {
                episode["absoluteNumber"] = json!(absolute);
            }
            list.push(episode);
        }
    }
    Json(json!({"status": "success", "data": {"id": t.tvdb(), "name": t.title, "episodes": list}, "links": {"next": null}})).into_response()
}
