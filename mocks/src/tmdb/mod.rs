#![allow(dead_code)]

//! A small stand-in for the TMDB API, for the tests: the endpoints the client
//! calls, with the same JSON shapes, from an in-memory catalogue. Port of
//! `internal/catalog/metadata/tmdb/tmdbstub`; also served by the `kownip-mocks`
//! binary for offline development. The TVDB v4 API is under `/tvdb/v4` (see
//! `tvdb.rs`).
//!
//! The catalogue is a few built-in titles ([`default_catalogue`]) and any seed
//! layers loaded over them ([`Catalogue`], `--catalogue <dir>` on the binary;
//! the format is in `seed/base/README.md`). A built-in title gets made-up art
//! (a 1x1 PNG at any image path), the IMDb id `tt<id>` and fixed runtimes; a
//! catalogue title is served as its record says: its images (a file, an error
//! status, or a plain or huge image the stub makes), its TVDB and IMDb ids
//! (none when it has none) and its runtimes.
//!
//! Control routes, for tests and `./dev`:
//!
//! - `PUT /3/__stub/poster/{kind}/{id}` with `{"variant": "a" | "b"}`: the
//!   made-up poster of a built-in title moves to another path.
//! - `PUT /3/__stub/titles/{kind}/{id}/change`: a title with `changes_to`
//!   answers with those fields from now on (`DELETE` on the same path goes
//!   back to the first version). 204, or 400 when the title has no
//!   `changes_to`, 404 when there is no such title.
//! - `GET /3/__stub/titles/{kind}/{id}`: `{"kind", "id", "title", "case",
//!   "changed"}`, which version is served now.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

mod catalogue;
#[cfg(test)]
mod catalogue_tests;
mod lists;
mod pictures;
mod tvdb;

pub use catalogue::{Catalogue, CatalogueError};

/// An alternative title of a title.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alias {
    /// ISO 3166-1.
    pub country: String,
    /// The title text.
    pub title: String,
    /// The provider's type tag.
    pub r#type: String,
}

/// One episode of a stub series.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Episode {
    /// The number within the season.
    pub number: i64,
    /// The title.
    pub name: String,
    /// The overview.
    pub overview: String,
    /// The air date.
    pub air_date: String,
    /// Minutes; `None` answers 45 on TMDB and 24 on TVDB.
    pub runtime: Option<i64>,
    /// The still of a catalogue title's episode; `None` is no still. A
    /// built-in title's episodes get a made-up still.
    pub still: Option<Slot>,
    /// The absolute (anime-style) number, sent by TVDB.
    pub absolute: Option<i64>,
    /// The edge case the episode is there for, if any.
    pub case: String,
}

/// The bytes of an image file a catalogue names, read at load.
#[derive(Clone, Default)]
pub struct ImageBytes(pub Option<Arc<[u8]>>);

impl std::fmt::Debug for ImageBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Some(bytes) => write!(f, "{} bytes", bytes.len()),
            None => f.write_str("not read"),
        }
    }
}

/// What an image the stub makes looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Generate {
    /// One colour: a few hundred bytes.
    Plain,
    /// Random grey pixels that do not compress.
    Huge,
}

impl Generate {
    fn name(self) -> &'static str {
        match self {
            Generate::Plain => "plain",
            Generate::Huge => "huge",
        }
    }
}

/// One image of a catalogue title.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Slot {
    /// `{"file": "x.webp"}`: a file in the layer's `images/`.
    File {
        /// The file name.
        file: String,
        /// Its bytes, read at load.
        #[serde(skip)]
        bytes: ImageBytes,
    },
    /// `{"status": 404}`: the image URL answers with this status.
    Status {
        /// The HTTP status, 400 to 599.
        status: u16,
    },
    /// `{"generate": "plain" | "huge", "width": W, "height": H}`: a PNG the
    /// stub makes on request, the same for the same title each time.
    Generate {
        /// Which kind.
        generate: Generate,
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
    },
}

/// The poster and backdrop of a catalogue title; `None` is no image.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Images {
    /// The poster.
    pub poster: Option<Slot>,
    /// The backdrop.
    pub backdrop: Option<Slot>,
}

/// One movie or series in the stub catalogue. A seed catalogue's records
/// (`titles.json`) use these field names.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Title {
    /// The provider id.
    pub id: i64,
    /// `movie` or `tv`.
    pub kind: String,
    /// The title.
    pub title: String,
    /// The original title.
    pub original_title: String,
    /// ISO 639-1.
    pub language: String,
    /// The release or first air date.
    pub date: String,
    /// The overview.
    pub overview: String,
    /// The tagline.
    pub tagline: String,
    /// The genres.
    pub genres: Vec<String>,
    /// The keywords.
    pub keywords: Vec<String>,
    /// The production companies.
    pub companies: Vec<String>,
    /// The networks.
    pub networks: Vec<String>,
    /// The collection name.
    pub collection: String,
    /// The popularity score.
    pub popularity: f64,
    /// How many people voted, as the lists say it; `None` answers 1000.
    pub votes: Option<i64>,
    /// Their mean vote, as the lists say it; `None` answers 7.5.
    pub rating: Option<f64>,
    /// The alternative titles.
    pub aliases: Vec<Alias>,
    /// The seasons, for a series.
    pub seasons: BTreeMap<i64, Vec<Episode>>,
    /// The names of the actors, for a series.
    pub cast: Vec<String>,
    /// The names of the directors, for a series.
    pub directors: Vec<String>,
    /// The TVDB id; `None` is the TMDB id.
    pub tvdb_id: Option<i64>,
    /// The IMDb id; `None` is `tt<id>` for a built-in title and none for a
    /// catalogue title.
    pub imdb_id: Option<String>,
    /// Minutes; `None` answers 120 on TMDB and 100 on TVDB.
    pub runtime: Option<i64>,
    /// The poster and backdrop of a catalogue title. A built-in title gets
    /// made-up ones.
    pub images: Images,
    /// The edge case the title is there for, if any (`no-poster`).
    pub case: String,
    /// Fields that replace the record's own after the change control call.
    pub changes_to: Option<serde_json::Map<String, Value>>,
    /// The record with `changes_to` applied, made at load.
    #[serde(skip)]
    pub changed: Option<Box<Title>>,
    /// Loaded from a catalogue: its images, ids and stills are served as
    /// written. False for built-in and hand-made titles.
    #[serde(skip)]
    pub from_catalogue: bool,
}

impl Title {
    /// The TVDB id: `tvdb_id`, or the TMDB id when the record has none.
    pub fn tvdb(&self) -> i64 {
        self.tvdb_id.unwrap_or(self.id)
    }

    /// The IMDb id TMDB sends, or `null`.
    fn imdb(&self) -> Value {
        match &self.imdb_id {
            Some(id) => json!(id),
            None if self.from_catalogue => Value::Null,
            None => json!(format!("tt{:07}", self.id)),
        }
    }

    /// The id of episode `number` of `season`. Catalogue titles leave room
    /// for 100 seasons of 1000 episodes, so neighbouring made-up ids do not
    /// share episode ids.
    fn episode_id(&self, season: i64, number: i64) -> i64 {
        if self.from_catalogue {
            self.id * 100_000 + season * 1000 + number
        } else {
            self.id * 1000 + season * 100 + number
        }
    }

    /// The id of season `number`.
    fn season_id(&self, number: i64) -> i64 {
        if self.from_catalogue {
            self.id * 1000 + number
        } else {
            self.id * 10 + number
        }
    }
}

#[derive(Default)]
struct State_ {
    base: String,
    titles: Vec<Title>,
    calls: BTreeMap<String, i64>,
    variants: BTreeMap<String, String>,
    /// The image slots of catalogue titles (both versions of a changing
    /// one), by served path, with the seed of a generated image.
    pictures: BTreeMap<String, (Slot, u64)>,
    /// The first version of each title that the change call changed.
    originals: BTreeMap<String, Title>,
}

/// A running stub.
pub struct Server {
    state: Arc<Mutex<State_>>,
    url: String,
    shutdown: tokio::sync::oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("tmdbstub::Server")
            .field("url", &self.url)
            .finish()
    }
}

impl Server {
    /// Serves `catalogue` on a loopback port until [`Server::close`].
    pub async fn with_catalogue(catalogue: Catalogue) -> Server {
        Server::start(catalogue.into_titles()).await
    }

    /// Serves `titles` (the default catalogue when empty) on a loopback port
    /// until [`Server::close`].
    pub async fn start(titles: Vec<Title>) -> Server {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind tmdb stub");
        let address = listener.local_addr().expect("stub address");
        let (state, app) = build(titles, address);
        let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await;
        });
        Server {
            state,
            url: format!("http://{address}/3"),
            shutdown,
            handle,
        }
    }

    /// The base URL of the TVDB side, for `tvdb::Config::base_url`.
    pub fn tvdb_url(&self) -> String {
        self.url.trim_end_matches("/3").to_string() + "/tvdb/v4"
    }

    /// The base URL to give the client.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// How many requests `path` received; a path ending in `*` sums every path
    /// that starts with the prefix.
    pub fn calls(&self, path: &str) -> i64 {
        let state = self.state.lock().expect("stub state");
        match path.strip_suffix('*') {
            Some(prefix) => state
                .calls
                .iter()
                .filter(|(p, _)| p.starts_with(prefix))
                .map(|(_, count)| *count)
                .sum(),
            None => *state.calls.get(path).unwrap_or(&0),
        }
    }

    /// How many requests every path that contains `part` received, image
    /// paths included (`/t/p/<size>/<file>`).
    pub fn calls_containing(&self, part: &str) -> i64 {
        let state = self.state.lock().expect("stub state");
        state
            .calls
            .iter()
            .filter(|(p, _)| p.contains(part))
            .map(|(_, count)| *count)
            .sum()
    }

    /// The title of `kind` with TMDB id `id`, as it is served now.
    pub fn title(&self, kind: &str, id: i64) -> Option<Title> {
        find(&self.state, kind, id)
    }

    /// The first title whose record names `case`, as it is served now.
    pub fn title_by_case(&self, case: &str) -> Option<Title> {
        let state = self.state.lock().expect("stub state");
        state.titles.iter().find(|t| t.case == case).cloned()
    }

    /// Serves the `changes_to` version of a title from now on, as
    /// `PUT /3/__stub/titles/{kind}/{id}/change` does.
    pub fn change(&self, kind: &str, id: i64) -> Result<(), String> {
        change(&self.state, kind, id, true)
    }

    /// Serves the first version of a changed title again.
    pub fn unchange(&self, kind: &str, id: i64) -> Result<(), String> {
        change(&self.state, kind, id, false)
    }

    /// Stops serving.
    pub fn close(self) {
        let _ = self.shutdown.send(());
        self.handle.abort();
    }
}

/// The stub's shared state and router for a stub reachable at `address`
/// (the configuration answer points the client's image URLs back at it).
fn build(titles: Vec<Title>, address: std::net::SocketAddr) -> (Arc<Mutex<State_>>, Router) {
    let titles = if titles.is_empty() {
        default_catalogue()
    } else {
        titles
    };
    let pictures = titles
        .iter()
        .flat_map(pictures::slots_of)
        .map(|(path, slot, seed)| (path, (slot, seed)))
        .collect();
    let state = Arc::new(Mutex::new(State_ {
        base: format!("http://{address}/t/p/"),
        titles,
        calls: BTreeMap::new(),
        variants: BTreeMap::new(),
        pictures,
        originals: BTreeMap::new(),
    }));
    let app = Router::new()
        .route("/3/configuration", get(configuration))
        .route("/3/search/multi", get(search_multi))
        .route("/3/search/movie", get(search_movie))
        .route("/3/search/tv", get(search_tv))
        .route("/3/discover/{kind}", get(lists::discover))
        .route("/3/genre/{kind}/list", get(lists::genres))
        .route("/3/movie/{id}/recommendations", get(lists::like_movie))
        .route("/3/tv/{id}/recommendations", get(lists::like_tv))
        .route("/3/movie/{id}", get(movie_details))
        .route("/3/collection/{id}", get(collection))
        .route("/3/tv/{id}", get(tv_details))
        .route("/3/tv/{id}/season/{season}", get(season))
        .route(
            "/3/tv/{id}/season/{season}/episode/{episode}/credits",
            get(episode_credits),
        )
        .route("/3/movie/changes", get(movie_changes))
        .route("/3/tv/changes", get(tv_changes))
        .route("/3/__stub/poster/{kind}/{id}", put(control_poster))
        .route("/3/__stub/titles/{kind}/{id}", get(control_title))
        .route(
            "/3/__stub/titles/{kind}/{id}/change",
            put(control_change).delete(control_unchange),
        )
        .route("/t/p/{*path}", get(image))
        .merge(tvdb::routes())
        .with_state(Arc::clone(&state));
    (state, app)
}

/// Serves `titles` (the default catalogue when empty) on `listener` until the
/// future is dropped or the listener fails. This is what the `kownip-mocks`
/// binary runs.
pub async fn serve(listener: tokio::net::TcpListener, titles: Vec<Title>) -> std::io::Result<()> {
    let address = listener.local_addr()?;
    let (_state, app) = build(titles, address);
    axum::serve(listener, app).await
}

fn record(state: &Arc<Mutex<State_>>, path: &str) {
    if let Ok(mut state) = state.lock() {
        *state.calls.entry(path.to_string()).or_insert(0) += 1;
    }
}

async fn configuration(State(state): State<Arc<Mutex<State_>>>) -> Response {
    record(&state, "/configuration");
    // The base URL has to be absolute and point back at this stub.
    let base = state.lock().expect("stub state").base.clone();
    Json(json!({"images": {
        "base_url": base,
        "secure_base_url": base,
        "backdrop_sizes": ["w300", "w780", "w1280", "original"],
        "poster_sizes": ["w92", "w154", "w185", "w342", "w500", "w780", "original"],
        "still_sizes": ["w92", "w185", "w300", "original"],
        "profile_sizes": ["w45", "w185", "h632", "original"],
    }}))
    .into_response()
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                out.push(lower);
            }
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The poster's `file_path`, or `null` for a catalogue title without one.
fn poster_path(state: &Arc<Mutex<State_>>, title: &Title) -> Value {
    if title.from_catalogue {
        return match &title.images.poster {
            Some(slot) => json!(pictures::path(title, "poster", slot)),
            None => Value::Null,
        };
    }
    json!(made_up_poster(state, title))
}

/// The made-up poster of a built-in title.
fn made_up_poster(state: &Arc<Mutex<State_>>, title: &Title) -> String {
    let state = state.lock().expect("stub state");
    let key = format!("{}/{}", title.kind, title.id);
    let variant = state
        .variants
        .get(&key)
        .cloned()
        .unwrap_or_else(|| "a".to_string());
    format!("/poster-{}-{}-{variant}.png", title.kind, title.id)
}

fn year_of(date: &str) -> &str {
    if date.len() >= 4 {
        &date[..4]
    } else {
        ""
    }
}

async fn search_multi(
    State(state): State<Arc<Mutex<State_>>>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    record(&state, "/search/multi");
    search(state, &params, None)
}

async fn search_movie(
    State(state): State<Arc<Mutex<State_>>>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    record(&state, "/search/movie");
    search(state, &params, Some("movie"))
}

async fn search_tv(
    State(state): State<Arc<Mutex<State_>>>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    record(&state, "/search/tv");
    search(state, &params, Some("tv"))
}

fn search(
    state: Arc<Mutex<State_>>,
    params: &BTreeMap<String, String>,
    kind: Option<&str>,
) -> Response {
    let words: Vec<String> = fold(params.get("query").map(|q| q.as_str()).unwrap_or(""))
        .split_whitespace()
        .map(|w| w.to_string())
        .collect();
    let year = params
        .get("year")
        .or_else(|| params.get("first_air_date_year"))
        .cloned()
        .unwrap_or_default();
    let titles = state.lock().expect("stub state").titles.clone();
    let mut hits: Vec<Title> = Vec::new();
    for title in titles {
        if kind.is_some_and(|kind| title.kind != kind) || words.is_empty() {
            continue;
        }
        if !year.is_empty() && year_of(&title.date) != year {
            continue;
        }
        let mut hay = vec![fold(&title.title), fold(&title.original_title)];
        for alias in &title.aliases {
            hay.push(fold(&alias.title));
        }
        let text = format!(" {} ", hay.join(" "));
        if words.iter().all(|word| text.contains(&format!(" {word}"))) {
            hits.push(title);
        }
    }
    hits.sort_by(|a, b| {
        b.popularity
            .partial_cmp(&a.popularity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let results: Vec<Value> = hits
        .iter()
        .map(|title| {
            let mut item = list_item(&state, title);
            if kind.is_none() {
                item["media_type"] = json!(title.kind);
            }
            item
        })
        .collect();
    result_page(results)
}

/// What a list says about a title.
fn list_item(state: &Arc<Mutex<State_>>, title: &Title) -> Value {
    let mut item = json!({
        "id": title.id,
        "popularity": title.popularity,
        "overview": title.overview,
        "original_language": title.language,
        "poster_path": poster_path(state, title),
    });
    if title.kind == "movie" {
        item["title"] = json!(title.title);
        item["original_title"] = json!(title.original_title);
        item["release_date"] = json!(title.date);
    } else {
        item["name"] = json!(title.title);
        item["original_name"] = json!(title.original_title);
        item["first_air_date"] = json!(title.date);
    }
    item
}

fn result_page(results: Vec<Value>) -> Response {
    Json(json!({"page": 1, "results": results, "total_pages": 1, "total_results": results.len()}))
        .into_response()
}

fn not_found() -> Response {
    (
        axum::http::StatusCode::NOT_FOUND,
        Json(json!({"success": false, "status_code": 34,
            "status_message": "The resource you requested could not be found."})),
    )
        .into_response()
}

fn find(state: &Arc<Mutex<State_>>, kind: &str, id: i64) -> Option<Title> {
    let state = state.lock().expect("stub state");
    state
        .titles
        .iter()
        .find(|title| title.kind == kind && title.id == id)
        .cloned()
}

fn named(names: &[String]) -> Vec<Value> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"id": i + 1, "name": name}))
        .collect()
}

async fn movie_details(State(state): State<Arc<Mutex<State_>>>, Path(id): Path<i64>) -> Response {
    record(&state, &format!("/movie/{id}"));
    let Some(title) = find(&state, "movie", id) else {
        return not_found();
    };
    let aliases: Vec<Value> = title
        .aliases
        .iter()
        .map(|a| json!({"iso_3166_1": a.country, "title": a.title, "type": a.r#type}))
        .collect();
    let body = json!({
        "id": title.id,
        "title": title.title,
        "popularity": title.popularity,
        "original_title": title.original_title,
        "original_language": title.language,
        "release_date": title.date,
        "runtime": title.runtime.unwrap_or(120),
        "status": "Released",
        "overview": title.overview,
        "tagline": title.tagline,
        "homepage": "",
        "adult": false,
        "vote_average": 7.5,
        "vote_count": 100,
        "genres": named(&title.genres),
        "production_companies": named(&title.companies),
        "production_countries": [],
        "spoken_languages": [],
        "images": art(&state, &title),
        "videos": {"results": [{"iso_639_1": "en", "key": format!("trailer-{}", title.id),
            "name": "Official Trailer", "site": "YouTube", "type": "Trailer", "official": true}]},
        "external_ids": {"imdb_id": title.imdb()},
        "keywords": {"keywords": named(&title.keywords)},
        "release_dates": {"results": []},
        "alternative_titles": {"titles": aliases},
    });
    let mut body = body;
    if !title.collection.is_empty() {
        body["belongs_to_collection"] = json!({"id": 1, "name": title.collection});
    }
    Json(body).into_response()
}

/// The `images` block of a movie or series: the made-up poster and backdrop
/// of a built-in title, or a catalogue title's own (none, one or both).
fn art(state: &Arc<Mutex<State_>>, title: &Title) -> Value {
    if !title.from_catalogue {
        return json!({
            "posters": [{"file_path": made_up_poster(state, title), "width": 500, "height": 750,
                "iso_639_1": "en", "vote_average": 5}],
            "backdrops": [{"file_path": format!("/backdrop-{}-{}.png", title.kind, title.id),
                "width": 1280, "height": 720, "iso_639_1": null, "vote_average": 5}],
            "logos": [{"file_path": format!("/logo-{}-{}.svg", title.kind, title.id),
                "width": 500, "height": 200, "iso_639_1": "en", "vote_average": 5}],
        });
    }
    let language = if title.language.is_empty() {
        Value::Null
    } else {
        json!(title.language)
    };
    let entry = |name: &str, slot: &Slot, size: (u32, u32), language: Value| {
        let (width, height) = match slot {
            Slot::Generate { width, height, .. } => (*width, *height),
            _ => size,
        };
        json!({"file_path": pictures::path(title, name, slot), "width": width,
            "height": height, "iso_639_1": language, "vote_average": 5})
    };
    let posters: Vec<Value> = title
        .images
        .poster
        .iter()
        .map(|slot| entry("poster", slot, (500, 750), language.clone()))
        .collect();
    let backdrops: Vec<Value> = title
        .images
        .backdrop
        .iter()
        .map(|slot| entry("backdrop", slot, (1280, 720), Value::Null))
        .collect();
    json!({"posters": posters, "backdrops": backdrops})
}

async fn collection(State(state): State<Arc<Mutex<State_>>>, Path(id): Path<i64>) -> Response {
    record(&state, &format!("/collection/{id}"));
    Json(json!({"id": id, "name": "Collection", "overview": "A collection overview."}))
        .into_response()
}

async fn tv_details(State(state): State<Arc<Mutex<State_>>>, Path(id): Path<i64>) -> Response {
    record(&state, &format!("/tv/{id}"));
    let Some(title) = find(&state, "tv", id) else {
        return not_found();
    };
    let aliases: Vec<Value> = title
        .aliases
        .iter()
        .map(|a| json!({"iso_3166_1": a.country, "title": a.title, "type": a.r#type}))
        .collect();
    let mut external_ids = json!({"imdb_id": title.imdb()});
    if title.from_catalogue {
        external_ids["tvdb_id"] = json!(title.tvdb_id);
    }
    let seasons: Vec<Value> = title
        .seasons
        .iter()
        .map(|(number, episodes)| {
            json!({"season_number": number, "episode_count": episodes.len(),
                "name": format!("Season {number}"), "air_date": title.date})
        })
        .collect();
    let body = json!({
        "id": title.id,
        "name": title.title,
        "popularity": title.popularity,
        "original_name": title.original_title,
        "original_language": title.language,
        "first_air_date": title.date,
        "status": "Ended",
        "overview": title.overview,
        "tagline": title.tagline,
        "homepage": "",
        "adult": false,
        "vote_average": 8.0,
        "vote_count": 200,
        "genres": named(&title.genres),
        "networks": named(&title.networks),
        "production_companies": named(&title.companies),
        "production_countries": [],
        "spoken_languages": [],
        "images": art(&state, &title),
        "videos": {"results": [{"iso_639_1": "en", "key": format!("trailer-{}", title.id),
            "name": "Official Trailer", "site": "YouTube", "type": "Trailer", "official": true}]},
        "external_ids": external_ids,
        "keywords": {"results": named(&title.keywords)},
        "content_ratings": {"results": []},
        "alternative_titles": {"results": aliases},
        "seasons": seasons,
    });
    let mut body = body;
    if !title.cast.is_empty() || !title.directors.is_empty() {
        let cast: Vec<Value> = (1i64..)
            .zip(&title.cast)
            .map(|(n, name)| {
                json!({"id": title.id * 100 + n, "name": name, "order": n - 1,
                    "roles": [{"credit_id": format!("cast{n}"), "character": format!("Character {n}"),
                        "episode_count": 1}]})
            })
            .collect();
        let crew: Vec<Value> = (51i64..)
            .zip(&title.directors)
            .map(|(n, name)| {
                json!({"id": title.id * 100 + n, "name": name, "department": "Directing",
                    "jobs": [{"credit_id": format!("crew{n}"), "job": "Director", "episode_count": 1}]})
            })
            .collect();
        body["aggregate_credits"] = json!({"cast": cast, "crew": crew});
    }
    Json(body).into_response()
}

async fn season(
    State(state): State<Arc<Mutex<State_>>>,
    Path((id, number)): Path<(i64, i64)>,
) -> Response {
    record(&state, &format!("/tv/{id}/season/{number}"));
    let Some(title) = find(&state, "tv", id) else {
        return not_found();
    };
    let Some(episodes) = title.seasons.get(&number).cloned() else {
        return not_found();
    };
    let eps: Vec<Value> = episodes
        .iter()
        .map(|episode| {
            let still = if title.from_catalogue {
                match &episode.still {
                    Some(slot) => json!(pictures::path(
                        &title,
                        &pictures::still_slot(number, episode.number),
                        slot
                    )),
                    None => Value::Null,
                }
            } else {
                json!(format!(
                    "/still-{}-{}-{}.png",
                    title.id, number, episode.number
                ))
            };
            json!({"id": title.episode_id(number, episode.number),
                "name": episode.name, "overview": episode.overview,
                "air_date": episode.air_date, "episode_number": episode.number,
                "season_number": number, "runtime": episode.runtime.unwrap_or(45),
                "still_path": still})
        })
        .collect();
    Json(
        json!({"id": title.season_id(number), "name": format!("Season {number}"),
        "season_number": number, "air_date": title.date, "episodes": eps}),
    )
    .into_response()
}

async fn episode_credits(
    State(state): State<Arc<Mutex<State_>>>,
    Path((id, number, episode)): Path<(i64, i64, i64)>,
) -> Response {
    record(
        &state,
        &format!("/tv/{id}/season/{number}/episode/{episode}/credits"),
    );
    let Some(title) = find(&state, "tv", id) else {
        return not_found();
    };
    match title.seasons.get(&number) {
        Some(episodes) if episodes.iter().any(|e| e.number == episode) => {
            Json(json!({"cast": [], "crew": [], "guest_stars": []})).into_response()
        }
        _ => not_found(),
    }
}

async fn movie_changes(State(state): State<Arc<Mutex<State_>>>) -> Response {
    record(&state, "/movie/changes");
    changes(&state, "movie")
}

async fn tv_changes(State(state): State<Arc<Mutex<State_>>>) -> Response {
    record(&state, "/tv/changes");
    changes(&state, "tv")
}

fn changes(state: &Arc<Mutex<State_>>, kind: &str) -> Response {
    let titles = state.lock().expect("stub state").titles.clone();
    let results: Vec<Value> = titles
        .iter()
        .filter(|title| title.kind == kind)
        .map(|title| json!({"id": title.id, "adult": false}))
        .collect();
    Json(json!({"page": 1, "results": results, "total_pages": 1, "total_results": results.len()}))
        .into_response()
}

async fn control_poster(
    State(state): State<Arc<Mutex<State_>>>,
    Path((kind, id)): Path<(String, i64)>,
    body: axum::body::Bytes,
) -> Response {
    record(&state, &format!("/__stub/poster/{kind}/{id}"));
    // Go decoded the body whatever its content type; so does the port.
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if kind != "movie" && kind != "tv" {
        return not_found();
    }
    let Some(_title) = find(&state, &kind, id) else {
        return not_found();
    };
    let variant = body.get("variant").and_then(|v| v.as_str()).unwrap_or("");
    if variant != "a" && variant != "b" {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            "variant must be a or b",
        )
            .into_response();
    }
    if let Ok(mut state) = state.lock() {
        state
            .variants
            .insert(format!("{kind}/{id}"), variant.to_string());
    }
    axum::http::StatusCode::NO_CONTENT.into_response()
}

/// Serves or takes back the `changes_to` version of a title.
fn change(state: &Arc<Mutex<State_>>, kind: &str, id: i64, on: bool) -> Result<(), String> {
    let mut state = state.lock().expect("stub state");
    let key = format!("{kind}/{id}");
    let Some(index) = state
        .titles
        .iter()
        .position(|t| t.kind == kind && t.id == id)
    else {
        return Err(format!("no {kind} {id}"));
    };
    if on {
        if state.originals.contains_key(&key) {
            return Ok(());
        }
        let first = state.titles[index].clone();
        let Some(changed) = first.changed.clone() else {
            return Err(format!("{kind} {id} has no changes_to"));
        };
        state.titles[index] = *changed;
        state.originals.insert(key, first);
    } else if let Some(first) = state.originals.remove(&key) {
        state.titles[index] = first;
    }
    Ok(())
}

async fn control_change(
    State(state): State<Arc<Mutex<State_>>>,
    Path((kind, id)): Path<(String, i64)>,
) -> Response {
    record(&state, &format!("/__stub/titles/{kind}/{id}/change"));
    control_answer(&state, &kind, id, true)
}

async fn control_unchange(
    State(state): State<Arc<Mutex<State_>>>,
    Path((kind, id)): Path<(String, i64)>,
) -> Response {
    record(&state, &format!("/__stub/titles/{kind}/{id}/change"));
    control_answer(&state, &kind, id, false)
}

fn control_answer(state: &Arc<Mutex<State_>>, kind: &str, id: i64, on: bool) -> Response {
    if find(state, kind, id).is_none() {
        return not_found();
    }
    match change(state, kind, id, on) {
        Ok(()) => axum::http::StatusCode::NO_CONTENT.into_response(),
        Err(message) => (axum::http::StatusCode::BAD_REQUEST, message).into_response(),
    }
}

async fn control_title(
    State(state): State<Arc<Mutex<State_>>>,
    Path((kind, id)): Path<(String, i64)>,
) -> Response {
    let Some(title) = find(&state, &kind, id) else {
        return not_found();
    };
    let changed = state
        .lock()
        .expect("stub state")
        .originals
        .contains_key(&format!("{kind}/{id}"));
    Json(
        json!({"kind": title.kind, "id": title.id, "title": title.title,
        "case": title.case, "changed": changed}),
    )
    .into_response()
}

/// Answers a catalogue title's image path as its slot says, and any other
/// image path with a small PNG whose bytes follow the path. `path` starts
/// with the size (`w500/...`).
async fn image(State(state): State<Arc<Mutex<State_>>>, Path(path): Path<String>) -> Response {
    record(&state, &format!("/t/p/{path}"));
    let file = format!("/{}", path.split_once('/').map_or("", |(_, rest)| rest));
    let slot = state
        .lock()
        .expect("stub state")
        .pictures
        .get(&file)
        .cloned();
    if let Some((slot, seed)) = slot {
        return pictures::serve(slot, seed, &file).await;
    }
    let hash = {
        let mut value: u32 = 2_166_136_261;
        for byte in path.bytes() {
            value ^= u32::from(byte);
            value = value.wrapping_mul(16_777_619);
        }
        value
    };
    let png = png_bytes(hash);
    ([(axum::http::header::CONTENT_TYPE, "image/png")], png).into_response()
}

/// A 1x1 PNG with `hash` in a tEXt chunk, so two paths hash to different bytes
/// without an encoder dependency.
fn png_bytes(hash: u32) -> Vec<u8> {
    let mut text = b"moss-stub\0".to_vec();
    text.extend_from_slice(&hash.to_be_bytes());
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&(text.len() as u32).to_be_bytes());
    chunk.extend_from_slice(b"tEXt");
    chunk.extend_from_slice(&text);
    let mut crc = 0xffff_ffffu32;
    for byte in b"tEXt".iter().chain(text.iter()) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    chunk.extend_from_slice(&(crc ^ 0xffff_ffff).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    // IHDR: 1x1, 8-bit, truecolour.
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    out.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&ihdr);
    out.extend_from_slice(&crc32(b"IHDR", &ihdr).to_be_bytes());
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&crc32(b"IEND", &[]).to_be_bytes());
    out
}

fn crc32(kind: &[u8], body: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in kind.iter().chain(body.iter()) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    crc ^ 0xffff_ffff
}

/// A small catalogue that covers the search tests: accents, hyphens, aliases,
/// two titles of the same name and a series.
pub fn default_catalogue() -> Vec<Title> {
    vec![
        Title {
            id: 268,
            kind: "movie".into(),
            title: "Batman".into(),
            date: "1989-06-23".into(),
            language: "en".into(),
            popularity: 40.0,
            overview: "The Dark Knight of Gotham City begins his war on crime.".into(),
            genres: vec!["Fantasy".into(), "Action".into()],
            keywords: vec!["superhero".into(), "dc comics".into()],
            companies: vec!["Warner Bros.".into()],
            collection: "Batman Collection".into(),
            ..Title::default()
        },
        Title {
            id: 194,
            kind: "movie".into(),
            title: "Amélie".into(),
            original_title: "Le Fabuleux Destin d'Amélie Poulain".into(),
            date: "2001-04-25".into(),
            language: "fr".into(),
            popularity: 25.0,
            overview: "A shy waitress decides to change the lives of those around her.".into(),
            genres: vec!["Comedy".into(), "Romance".into()],
            aliases: vec![Alias {
                country: "US".into(),
                title: "Amelie from Montmartre".into(),
                r#type: String::new(),
            }],
            ..Title::default()
        },
        Title {
            id: 364,
            kind: "movie".into(),
            title: "Batman Returns".into(),
            date: "1992-06-19".into(),
            language: "en".into(),
            popularity: 30.0,
            overview: "The Penguin and Catwoman haunt Gotham.".into(),
            genres: vec!["Action".into()],
            collection: "Batman Collection".into(),
            ..Title::default()
        },
        Title {
            id: 1001,
            kind: "movie".into(),
            title: "The Bat Whisperer".into(),
            date: "2001-03-01".into(),
            language: "en".into(),
            popularity: 2.0,
            overview: "A naturalist learns the language of bats.".into(),
            ..Title::default()
        },
        Title {
            id: 429617,
            kind: "movie".into(),
            title: "Spider-Man: Far From Home".into(),
            date: "2019-06-28".into(),
            language: "en".into(),
            popularity: 50.0,
            overview: "Peter Parker goes on a school trip to Europe.".into(),
            genres: vec!["Action".into(), "Adventure".into()],
            ..Title::default()
        },
        Title {
            id: 161,
            kind: "movie".into(),
            title: "Ocean's Eleven".into(),
            date: "2001-12-07".into(),
            language: "en".into(),
            popularity: 28.0,
            overview: "Danny Ocean plans the heist of three casinos.".into(),
            genres: vec!["Thriller".into(), "Crime".into()],
            ..Title::default()
        },
        Title {
            id: 841,
            kind: "movie".into(),
            title: "Dune".into(),
            date: "1984-12-14".into(),
            language: "en".into(),
            popularity: 15.0,
            ..Title::default()
        },
        Title {
            id: 438631,
            kind: "movie".into(),
            title: "Dune".into(),
            date: "2021-09-15".into(),
            language: "en".into(),
            popularity: 60.0,
            overview: "Paul Atreides travels to the most dangerous planet in the universe.".into(),
            genres: vec!["Science Fiction".into()],
            aliases: vec![Alias {
                country: "US".into(),
                title: "Dune: Part One".into(),
                r#type: String::new(),
            }],
            ..Title::default()
        },
        Title {
            id: 693134,
            kind: "movie".into(),
            title: "Dune: Part Two".into(),
            date: "2024-02-27".into(),
            language: "en".into(),
            popularity: 70.0,
            overview: "Paul Atreides unites with the Fremen.".into(),
            genres: vec!["Science Fiction".into()],
            ..Title::default()
        },
        Title {
            id: 1396,
            kind: "tv".into(),
            title: "Breaking Bad".into(),
            date: "2008-01-20".into(),
            language: "en".into(),
            popularity: 80.0,
            overview: "A chemistry teacher turns to making methamphetamine.".into(),
            genres: vec!["Drama".into(), "Crime".into()],
            networks: vec!["AMC".into()],
            seasons: BTreeMap::from([(
                1,
                vec![
                    Episode {
                        number: 1,
                        name: "Pilot".into(),
                        overview: "Walter White learns he has cancer.".into(),
                        air_date: "2008-01-20".into(),
                        ..Episode::default()
                    },
                    Episode {
                        number: 2,
                        name: "Cat's in the Bag...".into(),
                        overview: "Walt and Jesse clean up.".into(),
                        air_date: "2008-01-27".into(),
                        ..Episode::default()
                    },
                    Episode {
                        number: 3,
                        name: "...And the Bag's in the River".into(),
                        overview: "Walt faces a choice.".into(),
                        air_date: "2008-02-10".into(),
                        ..Episode::default()
                    },
                ],
            )]),
            ..Title::default()
        },
        Title {
            id: 1399,
            kind: "tv".into(),
            title: "Game of Thrones".into(),
            date: "2011-04-17".into(),
            language: "en".into(),
            popularity: 90.0,
            overview: "Nine noble families fight for the Iron Throne.".into(),
            genres: vec!["Drama".into(), "Fantasy".into()],
            networks: vec!["HBO".into()],
            seasons: BTreeMap::from([(
                1,
                vec![Episode {
                    number: 1,
                    name: "Winter Is Coming".into(),
                    overview: String::new(),
                    air_date: "2011-04-17".into(),
                    ..Episode::default()
                }],
            )]),
            cast: vec!["Sean Bean".into(), "Lena Headey".into()],
            directors: vec!["Tim Van Patten".into()],
            ..Title::default()
        },
        // A long title that is easy to misremember ("was" for "got"): online
        // search finds it only through a retry with fewer words.
        Title {
            id: 82684,
            kind: "tv".into(),
            title: "That Time I Got Reincarnated as a Slime".into(),
            original_title: "転生したらスライムだった件".into(),
            date: "2018-10-02".into(),
            language: "ja".into(),
            popularity: 70.0,
            overview: "A man stabbed by a robber wakes up in another world as a slime.".into(),
            genres: vec!["Animation".into(), "Action & Adventure".into()],
            aliases: vec![Alias {
                country: "JP".into(),
                title: "Tensei Shitara Slime Datta Ken".into(),
                r#type: String::new(),
            }],
            ..Title::default()
        },
    ]
}
