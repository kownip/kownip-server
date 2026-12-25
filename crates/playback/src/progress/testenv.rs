//! The shared fixture for the progress handler tests: a real store over a test
//! database, a fake catalog and an in-process router.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use http::HeaderMap;
use serde_json::Value;
use tower::ServiceExt as _;

use super::http::Handler;
use super::items::{CardArt, Items, SeriesEpisodes, Summary};
use super::{Entry, Store, KIND_EPISODE, KIND_MOVIE};
use crate::{NextEpisode, NextLookup, SkippedEpisode};
use moss_platform::api;
use moss_platform::db::{dbtest, Db};
use moss_platform::identity;
use moss_platform::timestamp::{Duration, Timestamp, SECOND};

/// The time at which the fixture's clock starts: 2027-01-15T08:00:00Z.
pub const START: Timestamp = Timestamp(1_800_000_000_000);

/// The catalog answers the handler needs, hand-built so the tests need no
/// database for their items.
#[derive(Default)]
pub struct FakeItems {
    pub movies: Mutex<BTreeMap<String, Summary>>,
    pub episodes: Mutex<BTreeMap<String, Summary>>,
    /// item id -> file ids.
    files: Mutex<BTreeMap<String, Vec<String>>>,
    /// The items that have no file to play.
    pub gone: Mutex<std::collections::BTreeSet<String>>,
    next: Mutex<BTreeMap<String, NextEpisode>>,
    /// series id -> its episode ids.
    pub series: Mutex<BTreeMap<String, SeriesEpisodes>>,
    /// item id -> its card art.
    pub art: Mutex<BTreeMap<String, CardArt>>,
    /// The item ids of each `card_art` call, to show which items had art read.
    pub art_reads: Mutex<Vec<Vec<String>>>,
}

impl FakeItems {
    pub fn fixture() -> FakeItems {
        let items = FakeItems::default();
        for (id, title, year) in [
            ("m1", "First", 2001),
            ("m2", "Second", 2002),
            ("m3", "Third", 2003),
        ] {
            items.movies.lock().expect("movies").insert(
                id.to_string(),
                Summary {
                    id: id.to_string(),
                    title: title.to_string(),
                    year,
                    ..Summary::default()
                },
            );
        }
        for (number, id) in (1..).zip(["e1", "e2", "e3"]) {
            items.episodes.lock().expect("episodes").insert(
                id.to_string(),
                Summary {
                    id: id.to_string(),
                    series_id: "s1".to_string(),
                    title: "The Show".to_string(),
                    year: 2010,
                    season_number: 1,
                    episode_number: number,
                    ..Summary::default()
                },
            );
        }
        items
            .files
            .lock()
            .expect("files")
            .insert("m1".to_string(), vec!["f1".to_string()]);
        items
            .files
            .lock()
            .expect("files")
            .insert("e1".to_string(), vec!["ef1".to_string()]);
        items.next.lock().expect("next").insert(
            "e1".to_string(),
            NextEpisode {
                id: "e2".to_string(),
                series_id: "s1".to_string(),
                season_id: "se1".to_string(),
                season_number: 1,
                number: 2,
                title: "Second".to_string(),
                skipped: Vec::new(),
            },
        );
        items
    }

    pub fn remove_movie(&self, id: &str) {
        self.movies.lock().expect("movies").remove(id);
    }

    pub fn remove_episode(&self, id: &str) {
        self.episodes.lock().expect("episodes").remove(id);
    }

    fn add_episode(&self, summary: Summary) {
        let id = summary.id.clone();
        self.episodes.lock().expect("episodes").insert(id, summary);
    }

    pub fn set_series(&self, id: &str, episodes: Vec<&str>) {
        self.set_series_with_specials(id, Vec::new(), episodes);
    }

    pub fn set_series_with_specials(&self, id: &str, specials: Vec<&str>, numbered: Vec<&str>) {
        let ids = |ids: Vec<&str>| ids.into_iter().map(str::to_string).collect();
        self.series.lock().expect("series").insert(
            id.to_string(),
            SeriesEpisodes {
                specials: ids(specials),
                numbered: ids(numbered),
            },
        );
    }
}

#[async_trait]
impl Items for FakeItems {
    async fn item_kind(&self, id: &str) -> moss_catalog::Result<(String, bool)> {
        if self.movies.lock().expect("movies").contains_key(id) {
            return Ok((KIND_MOVIE.to_string(), true));
        }
        if self.episodes.lock().expect("episodes").contains_key(id) {
            return Ok((KIND_EPISODE.to_string(), true));
        }
        Ok((String::new(), false))
    }

    async fn file_exists(
        &self,
        _kind: &str,
        item_id: &str,
        file_id: &str,
    ) -> moss_catalog::Result<bool> {
        Ok(self
            .files
            .lock()
            .expect("files")
            .get(item_id)
            .is_some_and(|files| files.iter().any(|id| id == file_id)))
    }

    async fn has_file(&self, _kind: &str, id: &str) -> moss_catalog::Result<bool> {
        Ok(!self.gone.lock().expect("gone").contains(id))
    }

    async fn summary(&self, kind: &str, id: &str) -> moss_catalog::Result<Summary> {
        if kind == KIND_EPISODE {
            return self
                .episodes
                .lock()
                .expect("episodes")
                .get(id)
                .cloned()
                .ok_or(moss_catalog::Error::NotFound);
        }
        self.movies
            .lock()
            .expect("movies")
            .get(id)
            .cloned()
            .ok_or(moss_catalog::Error::NotFound)
    }

    async fn card_art(&self, cards: &[&Summary]) -> moss_catalog::Result<Vec<CardArt>> {
        self.art_reads
            .lock()
            .expect("art reads")
            .push(cards.iter().map(|c| c.id.clone()).collect());
        let art = self.art.lock().expect("art");
        Ok(cards
            .iter()
            .map(|c| art.get(&c.id).cloned().unwrap_or_default())
            .collect())
    }

    async fn next_episode(&self, episode_id: &str) -> moss_catalog::Result<NextLookup> {
        Ok(self
            .next
            .lock()
            .expect("next")
            .get(episode_id)
            .cloned()
            .into())
    }

    async fn series_episodes(
        &self,
        series_id: &str,
    ) -> moss_catalog::Result<Option<SeriesEpisodes>> {
        Ok(self.series.lock().expect("series").get(series_id).cloned())
    }

    async fn series_missing(&self, series_id: &str) -> moss_catalog::Result<Vec<SkippedEpisode>> {
        let ids = self.series_episodes(series_id).await?.unwrap_or_default();
        let gone = self.gone.lock().expect("gone");
        Ok(ids
            .all()
            .into_iter()
            .filter(|id| gone.contains(id))
            .map(|id| SkippedEpisode {
                id,
                season_number: 1,
                number: 1,
                title: String::new(),
            })
            .collect())
    }
}

/// A store over a fresh database, the fake catalog and a router over the
/// handler.
pub struct Env {
    pub store: Arc<Store>,
    pub now: Arc<Mutex<Timestamp>>,
    pub router: axum::routing::Router,
    pub items: Arc<FakeItems>,
    pub _db: dbtest::TestDb,
}

impl Env {
    pub async fn new() -> Env {
        let database = dbtest::open_test_db().await;
        for sql in [
            "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('local', 'local', 'local', 1, 1)",
            "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('env-films', 'Films', 'movies', '/env/films', 1)",
            "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('env-shows', 'Shows', 'shows', '/env/shows', 1)",
        ] {
            database.execute(sql).await.expect("seed");
        }
        let now = Arc::new(Mutex::new(START));
        let handle = Arc::clone(&now);
        let store = Arc::new(Store::new(
            (*database).clone(),
            Some(Arc::new(move || *handle.lock().expect("clock"))),
        ));
        let items = Arc::new(FakeItems::fixture());
        for id in ["m1", "m2", "m3"] {
            database
                .query("INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES (?, 'env-films', '', '', 1, 1)")
                .bind(id)
                .execute(&database)
                .await
                .expect("movie");
        }
        for id in ["e1", "e2", "e3"] {
            seed_episode(&database, "s1", id).await;
        }
        let handler = Arc::new(Handler::new(
            Arc::clone(&store),
            Arc::clone(&items) as Arc<dyn Items>,
        ));
        Env {
            store,
            now,
            router: router_for(handler),
            items,
            _db: database,
        }
    }

    /// Adds an episode to the fake catalog and to the database.
    pub async fn add_episode(&self, summary: Summary) {
        seed_episode(self.store.db(), &summary.series_id, &summary.id).await;
        self.items.add_episode(summary);
    }

    /// Lets `d` pass on the fixture's clock.
    pub fn advance(&self, d: Duration) {
        let mut now = self.now.lock().expect("clock");
        *now = now.add(d);
    }

    /// The fixture's time now.
    pub fn time(&self) -> Timestamp {
        *self.now.lock().expect("clock")
    }

    pub async fn upsert(&self, entry: Entry) {
        self.store.upsert(entry).await.expect("upsert");
        self.advance(SECOND);
    }

    /// Serves `method target` as the signed-in user "local", as the server's
    /// auth middleware would.
    pub async fn do_request(&self, method: &str, target: &str, body: &str) -> (u16, Vec<u8>) {
        request(&self.router, method, target, body, &HeaderMap::new()).await
    }
}

/// The rows of episode `id`, which has a file, with its season and series.
async fn seed_episode(db: &Db, series: &str, id: &str) {
    let number: i64 = db
        .query("SELECT COUNT(*) AS n FROM episodes WHERE series_id = ?")
        .bind(series.to_string())
        .fetch_one(db)
        .await
        .expect("count")
        .get("n")
        .expect("count");
    for (sql, values) in [
        (
            "INSERT INTO series (id, library_id, title, sort_title, added_at, updated_at) VALUES (?, 'env-shows', '', '', 1, 1) ON CONFLICT (id) DO NOTHING",
            vec![series.to_string()],
        ),
        (
            "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES (?, ?, 1, 1, 1) ON CONFLICT (id) DO NOTHING",
            vec![format!("{series}-1"), series.to_string()],
        ),
    ] {
        let mut query = db.query(sql);
        for value in values {
            query = query.bind(value);
        }
        query.execute(db).await.expect("seed");
    }
    db.query("INSERT INTO episodes (id, season_id, series_id, number, title, has_file, added_at, updated_at) VALUES (?, ?, ?, ?, '', TRUE, 1, 1)")
        .bind(id.to_string())
        .bind(format!("{series}-1"))
        .bind(series.to_string())
        .bind(number + 1)
        .execute(db)
        .await
        .expect("episode");
}

/// Builds a router over `handler`.
pub fn router_for(handler: Arc<Handler>) -> axum::routing::Router {
    let mut mux = api::Mux::new();
    handler.routes(&mut mux);
    mux.router()
}

/// Serves one request as user `user` (empty means anonymous).
pub async fn request(
    router: &axum::routing::Router,
    method: &str,
    target: &str,
    body: &str,
    headers: &HeaderMap,
) -> (u16, Vec<u8>) {
    request_as(router, method, target, body, headers, "local").await
}

/// Serves one request as the given user.
pub async fn request_as(
    router: &axum::routing::Router,
    method: &str,
    target: &str,
    body: &str,
    headers: &HeaderMap,
    user: &str,
) -> (u16, Vec<u8>) {
    let (status, _, body) = request_full(router, method, target, body, headers, user).await;
    (status, body)
}

/// Serves one request and keeps the response headers.
pub async fn request_full(
    router: &axum::routing::Router,
    method: &str,
    target: &str,
    body: &str,
    headers: &HeaderMap,
    user: &str,
) -> (u16, HeaderMap, Vec<u8>) {
    let mut request = Request::builder()
        .method(method)
        .uri(target)
        .body(Body::from(body.to_string()))
        .expect("request");
    *request.headers_mut() = headers.clone();
    request
        .headers_mut()
        .entry(http::header::CONTENT_TYPE)
        .or_insert(http::HeaderValue::from_static("application/json"));
    if !user.is_empty() {
        identity::with_user(
            request.extensions_mut(),
            identity::User {
                id: user.to_string(),
                ..identity::User::default()
            },
        );
    }
    let response: Response = router.clone().oneshot(request).await.expect("response");
    let status = response.status().as_u16();
    let response_headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body")
        .to_vec();
    (status, response_headers, body)
}

/// Decodes a JSON response.
pub fn decode(raw: &[u8]) -> Value {
    serde_json::from_slice(raw).unwrap_or_else(|e| panic!("decode {raw:?}: {e}"))
}

/// The `error.code` of a response.
pub fn error_code(raw: &[u8]) -> String {
    decode(raw)["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}
