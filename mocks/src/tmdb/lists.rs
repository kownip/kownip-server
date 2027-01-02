//! TMDB's lists over the stub's catalogue. The stub has no votes, keywords ids
//! or streaming services of its own, so it makes them up: every title has 1000
//! votes of 7.5 unless it says otherwise, Netflix has every title, Apple TV those with an even id, and
//! no other service has any.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse as _, Response};
use axum::Json;
use serde_json::{json, Value};

use super::{find, list_item, not_found, record, result_page, State_, Title};

/// TMDB's genre ids, for films and series.
const GENRES: &[(&str, i64)] = &[
    ("Action & Adventure", 10759),
    ("Sci-Fi & Fantasy", 10765),
    ("War & Politics", 10768),
    ("Kids", 10762),
    ("Reality", 10764),
    ("Action", 28),
    ("Adventure", 12),
    ("Animation", 16),
    ("Comedy", 35),
    ("Crime", 80),
    ("Documentary", 99),
    ("Drama", 18),
    ("Family", 10751),
    ("Fantasy", 14),
    ("History", 36),
    ("Horror", 27),
    ("Music", 10402),
    ("Mystery", 9648),
    ("Romance", 10749),
    ("Science Fiction", 878),
    ("Thriller", 53),
    ("War", 10752),
    ("Western", 37),
];

/// The TMDB keywords the stub knows by id.
const KEYWORDS: &[(&str, i64)] = &[
    ("isekai", 237_451),
    ("romance", 9840),
    ("slice of life", 9914),
    ("dystopia", 4565),
    ("sports", 6075),
];

/// The companies and the networks that the stub knows by id.
const COMPANIES: &[(&str, i64)] = &[("MAPPA", 21444), ("Madhouse", 3464)];
const NETWORKS: &[(&str, i64)] = &[("HBO", 49)];

const NETFLIX: &str = "8";
const APPLE_TV: &str = "350";

fn ids(names: &[String], known: &[(&str, i64)]) -> Vec<i64> {
    names
        .iter()
        .filter_map(|name| known.iter().find(|(n, _)| n == name).map(|(_, id)| *id))
        .collect()
}

fn votes(title: &Title) -> i64 {
    title.votes.unwrap_or(1000)
}

fn rating(title: &Title) -> f64 {
    title.rating.unwrap_or(7.5)
}

/// Whether `day` is not outside the days that `params` asks for.
fn within(params: &BTreeMap<String, String>, field: &str, day: &str) -> bool {
    let asked = |end: &str| params.get(&format!("{field}.{end}"));
    asked("gte").is_none_or(|from| day >= from.as_str())
        && asked("lte").is_none_or(|until| day <= until.as_str())
}

/// One page, from 1, of `titles`, the most popular first.
fn answer(state: &Arc<Mutex<State_>>, mut titles: Vec<Title>, page: usize) -> Response {
    titles.sort_by(|a, b| b.popularity.total_cmp(&a.popularity).then(a.id.cmp(&b.id)));
    let items: Vec<Value> = titles
        .iter()
        .skip(page.saturating_sub(1) * 20)
        .take(20)
        .map(|title| {
            let mut item = list_item(state, title);
            item["genre_ids"] = json!(ids(&title.genres, GENRES));
            item["vote_average"] = json!(rating(title));
            item["vote_count"] = json!(votes(title));
            item
        })
        .collect();
    result_page(items)
}

/// `/discover/{movie|tv}`: genres, keywords, companies, networks, language,
/// votes, dates, service and page. An `air_date.gte` without an `air_date.lte`
/// is left alone: the dates of the catalogue stand still, and what is new on a
/// service would run out.
pub(super) async fn discover(
    State(state): State<Arc<Mutex<State_>>>,
    Path(kind): Path<String>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    record(&state, &format!("/discover/{kind}"));
    let page = params.get("page").and_then(|page| page.parse().ok());
    let wanted = |name: &str, separator: char| -> Vec<i64> {
        params
            .get(name)
            .map(|list| {
                list.split(separator)
                    .filter_map(|id| id.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    };
    let (all, none) = (wanted("with_genres", ','), wanted("without_genres", ','));
    let any = wanted("with_keywords", '|');
    let (companies, networks) = (wanted("with_companies", '|'), wanted("with_networks", '|'));
    let one_of = |wanted: &[i64], has: Vec<i64>| {
        wanted.is_empty() || wanted.iter().any(|id| has.contains(id))
    };
    let titles = state.lock().expect("stub state").titles.clone();
    let hits = titles
        .into_iter()
        .filter(|title| {
            let genres = ids(&title.genres, GENRES);
            title.kind == kind
                && all.iter().all(|id| genres.contains(id))
                && !none.iter().any(|id| genres.contains(id))
                && params
                    .get("vote_count.gte")
                    .and_then(|least| least.parse().ok())
                    .is_none_or(|least: i64| votes(title) >= least)
                && params
                    .get("vote_average.gte")
                    .and_then(|least| least.parse().ok())
                    .is_none_or(|least: f64| rating(title) >= least)
                && within(&params, "first_air_date", &title.date)
                && within(&params, "primary_release_date", &title.date)
                && (!params.contains_key("air_date.lte")
                    || title
                        .seasons
                        .values()
                        .flatten()
                        .any(|episode| within(&params, "air_date", &episode.air_date)))
                && one_of(&any, ids(&title.keywords, KEYWORDS))
                && one_of(&companies, ids(&title.companies, COMPANIES))
                && one_of(&networks, ids(&title.networks, NETWORKS))
                && params
                    .get("with_original_language")
                    .is_none_or(|language| *language == title.language)
                && match params.get("with_watch_providers").map(String::as_str) {
                    None | Some(NETFLIX) => true,
                    Some(APPLE_TV) => title.id % 2 == 0,
                    Some(_) => false,
                }
        })
        .collect();
    answer(&state, hits, page.unwrap_or(1))
}

/// `/genre/{movie|tv}/list`.
pub(super) async fn genres(
    State(state): State<Arc<Mutex<State_>>>,
    Path(kind): Path<String>,
) -> Response {
    record(&state, &format!("/genre/{kind}/list"));
    let list: Vec<Value> = GENRES
        .iter()
        .map(|(name, id)| json!({"id": id, "name": name}))
        .collect();
    Json(json!({ "genres": list })).into_response()
}

pub(super) async fn like_movie(state: State<Arc<Mutex<State_>>>, Path(id): Path<i64>) -> Response {
    like(state.0, "movie", id)
}

pub(super) async fn like_tv(state: State<Arc<Mutex<State_>>>, Path(id): Path<i64>) -> Response {
    like(state.0, "tv", id)
}

/// The other titles of the kind that share a genre with the title.
fn like(state: Arc<Mutex<State_>>, kind: &str, id: i64) -> Response {
    record(&state, &format!("/{kind}/{id}/recommendations"));
    let Some(title) = find(&state, kind, id) else {
        return not_found();
    };
    let titles = state.lock().expect("stub state").titles.clone();
    let hits = titles
        .into_iter()
        .filter(|other| {
            other.kind == kind
                && other.id != id
                && other
                    .genres
                    .iter()
                    .any(|genre| title.genres.contains(genre))
        })
        .collect();
    answer(&state, hits, 1)
}
