//! The stub's TVDB v4 side, served under `/tvdb/v4` from the same catalogue as
//! the TMDB side: a title's id is also its TVDB id. Login accepts any key.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::{fold, year_of, State_, Title};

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
        .find(|t| t.id == id && t.kind == kind)
        .cloned()
}

/// An image URL that points back at the stub.
fn image(state: &Shared, name: &str) -> String {
    format!("{}original/{name}", state.lock().expect("stub state").base)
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
            "tvdb_id": t.id.to_string(),
            "name": t.title,
            "year": year_of(&t.date),
            "first_air_time": t.date,
            "overview": t.overview,
            "overviews": {"eng": t.overview},
            "translations": {"eng": t.title},
            "aliases": t.aliases.iter().map(|a| a.title.clone()).collect::<Vec<_>>(),
            "primary_language": lang3(&t.language),
            "image_url": image(&state, &format!("tvdb-{}.png", t.id)),
        }));
    }
    Json(json!({"status": "success", "data": hits})).into_response()
}

/// The fields a movie and a series share.
fn extended(state: &Shared, t: &Title, artwork: (i64, i64)) -> Value {
    json!({
        "id": t.id,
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
        "artworks": [
            {"image": image(state, &format!("tvdb-{}.png", t.id)), "type": artwork.0, "language": "eng", "score": 100, "width": 680, "height": 1000},
            {"image": image(state, &format!("tvdb-{}-bg.png", t.id)), "type": artwork.1, "language": null, "score": 100, "width": 1920, "height": 1080},
        ],
        "characters": [],
        "remoteIds": [],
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
    body["runtime"] = json!(100);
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
            list.push(json!({
                "id": t.id * 1000 + season * 100 + e.number,
                "name": e.name,
                "overview": e.overview,
                "aired": e.air_date,
                "runtime": 24,
                "seasonNumber": season,
                "number": e.number,
                "image": format!("/banners/stub/{}-{season}-{}.jpg", t.id, e.number),
            }));
        }
    }
    Json(json!({"status": "success", "data": {"id": t.id, "name": t.title, "episodes": list}, "links": {"next": null}})).into_response()
}
