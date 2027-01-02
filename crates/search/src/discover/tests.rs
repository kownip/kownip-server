//! The Discover page over the TMDB stand-in: what a user's history makes of it,
//! and what each user may see.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use axum::body::Body;
use http_body_util::BodyExt as _;
use kownip_mocks::tmdb::{Server, Title};
use moss_catalog::{Library, TitleMetadata, KIND_MOVIES, KIND_SHOWS, OWNER_SERIES};
use moss_jobs::tasks::{self, JobState, Scheduler};
use moss_platform::timestamp::{Timestamp, DAY, HOUR};
use moss_platform::{api, identity};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

use crate::discover::Discover;
use crate::online::{Online, OnlinePolicy, OnlineStore};
use crate::tests::{new_env, Env};
use crate::{Handler, Titles};

/// The user sees the libraries named here; an administrator sees all.
struct Sees(Vec<String>);

#[async_trait::async_trait]
impl identity::Access for Sees {
    async fn libraries(&self, _user: &str) -> Result<Vec<String>, identity::Error> {
        Ok(self.0.clone())
    }
}

struct Setup {
    env: Env,
    stub: Server,
    shows: Library,
    films: Library,
    /// The scheduler of the last router.
    scheduler: tokio::sync::Mutex<Option<Arc<Scheduler>>>,
    /// Between two questions for pages that nobody waits for.
    pause: std::sync::Mutex<StdDuration>,
}

/// What the server lets a user look for.
#[derive(Clone, Copy, PartialEq)]
enum Lets {
    /// Titles that no library holds can be requested.
    Requests,
    /// As `Requests`, but only for administrators.
    RequestsForAdmins,
    /// Acquisition is off.
    LibrariesOnly,
}

fn listed(id: i64, kind: &str, title: &str, genres: &[&str], language: &str) -> Title {
    Title {
        id,
        kind: kind.to_string(),
        title: title.to_string(),
        original_title: title.to_string(),
        language: language.to_string(),
        date: "2026-10-01".to_string(),
        genres: genres.iter().map(|g| g.to_string()).collect(),
        popularity: 1000.0 - id as f64,
        ..Title::default()
    }
}

const ANIME: &[&str] = &["Animation", "Action & Adventure"];
const SPACE: &[&str] = &["Sci-Fi & Fantasy", "Mystery"];

/// TMDB has 30 adventure anime (1 to 30), 30 mysteries in space (101 to 130) and
/// 10 comedy films (201 to 210). MAPPA made the first 12 anime and Madhouse the
/// next 4, and HBO has the first 8 mysteries.
fn catalogue() -> Vec<Title> {
    let mut titles = Vec::new();
    for i in 1..=30 {
        let mut anime = listed(i, "tv", &format!("Anime {i}"), ANIME, "ja");
        anime.companies = match i {
            ..=12 => vec!["MAPPA".to_string()],
            13..=16 => vec!["Madhouse".to_string()],
            _ => Vec::new(),
        };
        let mut space = listed(100 + i, "tv", &format!("Space {i}"), SPACE, "en");
        if i <= 8 {
            space.networks = vec!["HBO".to_string()];
        }
        titles.extend([anime, space]);
    }
    for i in 1..=10 {
        titles.push(listed(
            200 + i,
            "movie",
            &format!("Comedy {i}"),
            &["Comedy"],
            "en",
        ));
    }
    titles
}

impl Setup {
    async fn new() -> Setup {
        Setup::with(Vec::new()).await
    }

    /// TMDB has `more` besides the catalogue.
    async fn with(more: Vec<Title>) -> Setup {
        let env = new_env().await;
        let shows = env.library("Shows", KIND_SHOWS).await;
        let films = env.library("Films", KIND_MOVIES).await;
        for user in ["ann", "bob", "admin"] {
            env.db
                .query(
                    "INSERT INTO users (id, username, display_name, is_admin, created_at, \
                     updated_at) VALUES (?, ?, ?, ?, 1, 1)",
                )
                .bind(user)
                .bind(user)
                .bind(user)
                .bind(user == "admin")
                .execute(env.db.db())
                .await
                .expect("user");
        }
        Setup {
            stub: Server::start([catalogue(), more].concat()).await,
            env,
            shows,
            films,
            scheduler: tokio::sync::Mutex::new(None),
            pause: std::sync::Mutex::new(StdDuration::ZERO),
        }
    }

    /// Puts a series of the catalogue in the library, and answers its id.
    async fn series(&self, id: i64) -> String {
        let title = catalogue()
            .into_iter()
            .find(|t| t.id == id)
            .expect("a title of the catalogue");
        let (series, _) = self
            .env
            .series(&self.shows, &title.title, 2026, &["One"])
            .await;
        let row = self.row(&title, "series").await;
        self.env.link(OWNER_SERIES, &series.id, &row).await;
        series.id
    }

    async fn row(&self, title: &Title, kind: &str) -> String {
        self.env
            .title_row(TitleMetadata {
                kind: kind.to_string(),
                provider: "tmdb".to_string(),
                provider_id: title.id.to_string(),
                title: title.title.clone(),
                original_language: title.language.clone(),
                genres: title.genres.clone(),
                detailed: true,
                fetched_at: Timestamp::now(),
                ..TitleMetadata::default()
            })
            .await
    }

    /// `user` played `minutes` of an episode, `days` ago.
    async fn played(&self, user: &str, series: &str, minutes: i64, days: i64) {
        let at = Timestamp::now().sub(days * DAY).0;
        self.env
            .db
            .query(
                "INSERT INTO playback_history (session_id, user_id, owner_kind, owner_id, \
                 series_id, library_id, file_id, client_name, mode, transcode_reason, \
                 video_codec, video_width, video_height, duration_ms, started_at, last_seen_at, \
                 start_position_ms, end_position_ms, watch_ms, bytes) \
                 VALUES (?, ?, 'episode', ?, ?, 'l', 'f', '', 'direct', '', '', 0, 0, 0, ?, ?, \
                 0, 0, ?, 0)",
            )
            .bind(format!("{user}-{series}-{days}-{minutes}"))
            .bind(user)
            .bind(format!("{series}-{days}"))
            .bind(series)
            .bind(at)
            .bind(at)
            .bind(minutes * 60_000)
            .execute(self.env.db.db())
            .await
            .expect("history");
    }

    /// Pages from `client`, made by a scheduler that replaces the last one, as
    /// after a restart of the server.
    async fn discover(&self, client: moss_metadata::tmdb::Client) -> Arc<Discover> {
        let mut running = self.scheduler.lock().await;
        if let Some(last) = running.take() {
            last.close().await;
        }
        let db = self.env.db.db().clone();
        let scheduler = Arc::new(Scheduler::new(
            Arc::new(tasks::Store::new(db.clone())),
            tasks::Options::default(),
        ));
        let store = Arc::clone(&self.env.store) as Arc<dyn OnlineStore>;
        let client = Arc::new(client);
        let mut discover = Discover::new(db, store, client, Arc::clone(&scheduler));
        discover.pause = *self.pause.lock().expect("pause");
        discover.patience = StdDuration::ZERO;
        let discover = Arc::new(discover);
        discover.register().expect("register");
        let runs = Arc::clone(&scheduler);
        tokio::spawn(async move { runs.run(CancellationToken::new()).await });
        *running = Some(scheduler);
        discover
    }

    async fn handler(&self, lets: Lets, sees: &[&Library]) -> Arc<Handler> {
        let client = moss_metadata::tmdb::new_client("stub", self.stub.url()).expect("client");
        self.handler_with(client, lets, sees).await
    }

    async fn handler_with(
        &self,
        client: moss_metadata::tmdb::Client,
        lets: Lets,
        sees: &[&Library],
    ) -> Arc<Handler> {
        let store = Arc::clone(&self.env.store) as Arc<dyn OnlineStore>;
        let sees = Sees(sees.iter().map(|library| library.id.clone()).collect());
        let mut handler = Handler::new(Arc::clone(&self.env.index))
            .with_access(Some(Arc::new(sees)))
            .with_titles(Arc::clone(&self.env.store) as Arc<dyn Titles>)
            .with_discover(self.discover(client).await);
        if lets != Lets::LibrariesOnly {
            let users_allowed = lets == Lets::Requests;
            handler = handler.with_online(Arc::new(Online::new(
                Arc::clone(&self.env.index),
                store,
                Vec::new(),
                Some(Box::new(move || OnlinePolicy {
                    users_allowed,
                    per_minute: 0,
                })),
            )));
        }
        Arc::new(handler)
    }

    async fn router(&self, lets: Lets, sees: &[&Library]) -> axum::routing::Router {
        routes(&self.handler(lets, sees).await)
    }
}

fn routes(handler: &Arc<Handler>) -> axum::routing::Router {
    let mut mux = api::Mux::new();
    handler.routes(&mut mux);
    moss_catalog::testing::with_users(mux.router())
}

async fn get(router: &axum::routing::Router, user: &str) -> Value {
    let (status, body) = ask(router, user, "").await;
    assert_eq!(status, 200, "{body}");
    body
}

async fn ask(router: &axum::routing::Router, user: &str, query: &str) -> (u16, Value) {
    ask_for(router, user, &format!("/api/v1/discover{query}")).await
}

async fn ask_for(router: &axum::routing::Router, user: &str, target: &str) -> (u16, Value) {
    let mut request = ::http::Request::builder()
        .uri(target)
        .header("X-User", user);
    if user == "admin" {
        request = request.header("X-Admin", "1");
    }
    let answer = router
        .clone()
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("answer");
    let status = answer.status().as_u16();
    let body = answer.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&body).expect("json"))
}

/// Asks until the page is made.
async fn page(router: &axum::routing::Router, user: &str) -> Value {
    page_of(router, user, "").await
}

async fn page_of(router: &axum::routing::Router, user: &str, query: &str) -> Value {
    for _ in 0..600 {
        let (status, answer) = ask(router, user, query).await;
        assert_eq!(status, 200, "{answer}");
        if answer["status"] != "building" {
            return answer;
        }
        tokio::time::sleep(StdDuration::from_millis(25)).await;
    }
    panic!("the page is never made");
}

fn row_titles(page: &Value, kind: &str) -> Vec<String> {
    let rows = page["rows"].as_array().expect("rows");
    rows.iter()
        .filter(|row| row["kind"] == kind)
        .map(|row| row["title"].as_str().expect("title").to_string())
        .collect()
}

fn items(page: &Value, row: &str) -> Vec<String> {
    let rows = page["rows"].as_array().expect("rows");
    let Some(row) = rows.iter().find(|r| r["title"] == row) else {
        panic!("no row {row} in {:?}", row_titles(page, "taste"));
    };
    row["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_string())
        .collect()
}

/// Ann watches much anime and a little science fiction: both get a row, each of
/// its own titles and none she has seen. Bob has watched nothing, and gets what
/// is popular.
#[tokio::test]
async fn each_taste_of_a_user_gets_a_row() {
    let s = Setup::new().await;
    for id in 1..=6 {
        let series = s.series(id).await;
        for day in 1..=5 {
            s.played("ann", &series, 20, day).await;
        }
    }
    for id in [101, 102] {
        let series = s.series(id).await;
        s.played("ann", &series, 40, 2).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;

    let first = get(&router, "ann").await;
    assert_eq!(first["status"], "building");
    assert_eq!(first["rows"], serde_json::json!([]));

    let ann = page(&router, "ann").await;
    assert_eq!(ann["status"], "ready");
    let tastes = row_titles(&ann, "taste");
    assert_eq!(tastes[0], "Adventure Anime");
    assert!(tastes.contains(&"Mystery Shows".to_string()), "{tastes:?}");

    let anime = items(&ann, "Adventure Anime");
    assert_eq!(anime.len(), 20);
    assert!(anime.iter().all(|title| title.starts_with("Anime ")));
    for seen in 1..=6 {
        assert!(!anime.contains(&format!("Anime {seen}")), "{anime:?}");
    }
    assert!(items(&ann, "Mystery Shows")
        .iter()
        .all(|title| title.starts_with("Space ")));
    let because = ann["rows"][0]["because"].as_array().expect("because");
    assert_eq!(because.len(), 3);

    let mut all: Vec<String> = tastes.iter().flat_map(|row| items(&ann, row)).collect();
    let shown = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), shown, "a title is in two rows of tastes");

    // A match names what Ann watched, and is the same in every row.
    let mut matches = std::collections::HashMap::new();
    for item in ann["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .flat_map(|row| {
            let items = row["items"].as_array().expect("items");
            items.iter().filter(|item| !item["match"].is_null())
        })
    {
        let (title, fit) = (item["title"].to_string(), &item["match"]);
        let percent = fit["percent"].as_i64().expect("percent");
        assert!((50..=99).contains(&percent), "{title}: {percent}");
        for name in fit["because"].as_array().expect("because") {
            let name = name.as_str().expect("name");
            let seen = (1..=6).map(|i| format!("Anime {i}"));
            let mut seen = seen.chain(["Space 1".to_string(), "Space 2".to_string()]);
            assert!(seen.any(|title| title == name), "{title}: {name}");
        }
        let known = matches.insert(title.clone(), percent);
        assert!(known.is_none_or(|known| known == percent), "{title}");
    }
    assert!(!matches.is_empty());

    let bob = page(&router, "bob").await;
    assert!(row_titles(&bob, "taste").is_empty());
    assert!(!bob.to_string().contains("\"match\""));
    assert_eq!(
        row_titles(&bob, "service"),
        ["Popular on Netflix", "Popular on Apple TV"],
        "a service without titles has no row"
    );
    // Series and films by turns.
    let netflix = items(&bob, "Popular on Netflix");
    assert_eq!(netflix[..2], ["Anime 1", "Comedy 1"]);
}

/// A page of a type has a row for each genre, those the user watches first, and
/// anime is one of them. A language and an era narrow it.
#[tokio::test]
async fn a_type_has_its_genres() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;
    let shows = page_of(&router, "ann", "?type=shows").await;
    let genres = row_titles(&shows, "genre");
    assert_eq!(genres[0], "Anime", "she watches it");
    assert!(genres.len() > 1);
    for genre in &genres {
        // An adventure anime is in the row of anime only.
        let of = if genre == "Anime" { "Anime " } else { "Space " };
        let titles = items(&shows, genre);
        assert!(titles.iter().all(|t| t.starts_with(of)), "{genre}");
    }
    let first = &shows["rows"][0];
    assert_eq!(first["because"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        first["topic"],
        serde_json::json!({"type": "shows", "genre": "anime"})
    );
    assert!(row_titles(&shows, "service").is_empty());
    let choices = shows["genres"].as_array().expect("genres");
    let names: Vec<_> = choices.iter().take(3).map(|g| &g["name"]).collect();
    assert_eq!(names, ["Action & Adventure", "Anime", "Cartoons"]);
    assert_eq!(choices[0]["id"], "action-adventure");

    let movies = page_of(&router, "ann", "?type=movies").await;
    assert_eq!(row_titles(&movies, "genre"), ["Comedy"]);

    // Anime is Japanese, so the page of English shows has none.
    let english = page_of(&router, "ann", "?type=shows&language=en").await;
    assert_eq!(row_titles(&english, "genre"), genres[1..]);
    for none in ["?type=shows&language=fr", "?type=movies&era=before-1980"] {
        let none = page_of(&router, "ann", none).await;
        assert_eq!(none["status"], "ready");
        assert_eq!(none["rows"], serde_json::json!([]));
    }
    // Each is a page of its own.
    let mine = page(&router, "ann").await;
    assert!(!row_titles(&mine, "taste").is_empty());
    assert_eq!(mine["genres"], serde_json::json!([]));
    assert_eq!(
        mine["rows"][0]["topic"],
        serde_json::json!({"type": "shows", "genre": "adventure-anime"})
    );

    for bad in [
        "?type=books",
        "?type=anime",
        "?language=fr",
        "?genre=noir",
        "?type=shows&genre=Noir",
        "?type=shows&genre=isekai",
        "?type=shows&genre=anime&language=ja",
        "?type=shows&studio=mappa",
        "?type=shows&genre=anime&studio=nobody",
        "?type=shows&genre=mystery&studio=mappa",
        "?type=movies&genre=anime&studio=trigger",
        "?type=movies&era=1800s",
        "?type=movies&rating=5",
        "?rating=8",
    ] {
        let (status, answer) = ask(&router, "ann", bad).await;
        assert_eq!(
            (status, &answer["error"]["code"]),
            (400, &"invalid_kind".into()),
            "{bad}"
        );
    }
}

/// The page of one genre has all of its titles in a few groups, and no title of
/// another genre.
#[tokio::test]
async fn a_genre_shows_only_its_own_titles() {
    let s = Setup::new().await;
    for id in [1, 2, 101, 102] {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;
    let mystery = page_of(&router, "ann", "?type=shows&genre=mystery").await;
    let groups = row_titles(&mystery, "group");
    assert_eq!(groups, ["Picked for You", "More to Explore"]);
    assert_eq!(
        mystery["rows"][0]["because"].as_array().map(Vec::len),
        Some(2),
        "only what she watched of it"
    );
    assert!(mystery["rows"][0]["topic"].is_null());
    let mut titles: Vec<String> = groups.iter().flat_map(|g| items(&mystery, g)).collect();
    assert!(titles.iter().all(|title| title.starts_with("Space ")));
    titles.sort();
    titles.dedup();
    assert_eq!(titles.len(), 28, "all that she has not seen, each one once");

    // Nothing watched: no title is picked for him.
    let bob = page_of(&router, "bob", "?type=shows&genre=mystery").await;
    assert_eq!(
        row_titles(&bob, "group"),
        ["Most Popular", "More to Explore"]
    );

    // Anime has genres of its own, and each has a page.
    let anime = page_of(&router, "ann", "?type=shows&genre=anime").await;
    assert_eq!(row_titles(&anime, "genre"), ["Action & Adventure"]);
    assert_eq!(anime["languages"], serde_json::json!([]));
    let inner = anime["rows"][0]["topic"].clone();
    assert_eq!(inner["genre"], "adventure-anime");
    let inner = page_of(&router, "ann", "?type=shows&genre=adventure-anime").await;
    assert!(items(&inner, "Picked for You")
        .iter()
        .all(|title| title.starts_with("Anime ")));
    let films = page_of(&router, "ann", "?type=movies&genre=anime").await;
    assert_eq!(films["rows"], serde_json::json!([]), "the anime are shows");
}

/// A genre has a row of each studio with enough titles of it, which takes none
/// from the other rows and opens a page of only that studio.
#[tokio::test]
async fn a_genre_has_rows_of_its_studios() {
    let s = Setup::new().await;
    for id in [1, 2, 101] {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;
    let anime = page_of(&router, "ann", "?type=shows&genre=anime").await;
    assert_eq!(items(&anime, "Action & Adventure").len(), 20);
    assert_eq!(row_titles(&anime, "studio"), ["MAPPA"], "Madhouse has 4");
    let sorted = |mut titles: Vec<String>| {
        titles.sort();
        titles
    };
    let of_mappa = sorted((3..=12).map(|i| format!("Anime {i}")).collect());
    assert_eq!(sorted(items(&anime, "MAPPA")), of_mappa);
    let rows = anime["rows"].as_array().expect("rows");
    let row = rows.iter().find(|row| row["kind"] == "studio");
    assert_eq!(
        row.expect("row")["topic"],
        serde_json::json!({"type": "shows", "genre": "anime", "studio": "mappa"})
    );
    let choices = anime["studios"].as_array().expect("studios");
    assert!(choices.contains(&serde_json::json!({"id": "mappa", "name": "MAPPA"})));

    let mappa = page_of(&router, "ann", "?type=shows&genre=anime&studio=mappa").await;
    assert_eq!(row_titles(&mappa, "group"), ["Picked for You"]);
    assert_eq!(sorted(items(&mappa, "Picked for You")), of_mappa);
    assert!(row_titles(&mappa, "studio").is_empty());
    assert_eq!(mappa["studios"], anime["studios"], "to choose another one");

    // A network is a studio too, and a genre of every world has them.
    let mystery = page_of(&router, "ann", "?type=shows&genre=mystery").await;
    assert_eq!(row_titles(&mystery, "studio"), ["HBO"]);
    assert_eq!(items(&mystery, "HBO").len(), 7);

    // Who sees only the libraries: TMDB says which of their titles are MAPPA's.
    for id in 9..=20 {
        s.series(id).await;
    }
    let router = s.router(Lets::LibrariesOnly, &[&s.shows]).await;
    let mappa = page_of(&router, "ann", "?type=shows&genre=anime&studio=mappa").await;
    let held = sorted((9..=12).map(|i| format!("Anime {i}")).collect());
    assert_eq!(sorted(items(&mappa, "Picked for You")), held);
    let anime = page_of(&router, "ann", "?type=shows&genre=anime").await;
    assert!(row_titles(&anime, "studio").is_empty(), "4 are too few");
}

/// Each tile has its pictures and its rating, and each row names its best rated
/// title. What TMDB says of a title is asked once for all users.
#[tokio::test]
async fn a_title_has_what_its_tile_shows() {
    let s = Setup::new().await;
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;
    let ann = page(&router, "ann").await;
    let row = &ann["rows"][0];
    assert_eq!(row["title"], "Popular on Netflix");
    let of = |title: &str| {
        let items = row["items"].as_array().expect("items");
        let item = items.iter().find(|item| item["title"] == title);
        item.expect("item").clone()
    };
    let (series, film) = (of("Anime 1"), of("Comedy 1"));
    // The stand-in gives every series 8.0 and every film 7.5.
    assert_eq!(
        series["showcase"]["rating"],
        serde_json::json!({"source": "tmdb", "value": 8.0, "votes": 200})
    );
    assert_eq!(film["showcase"]["rating"]["value"], 7.5);
    assert_eq!(row["best"], series["id"], "the first of the best rated");
    assert_eq!(film["showcase"]["runtime_s"], 7200);
    let url = |name: &str| film["showcase"][name].as_str().expect(name).to_string();
    assert!(url("backdrop_url").ends_with("/w780/backdrop-movie-201.png"));
    assert!(
        url("logo_url").ends_with("/logo-movie-201.png"),
        "an SVG is asked for as PNG"
    );

    let asked = s.stub.calls("/movie/201");
    assert_eq!(asked, 1);
    page(&router, "bob").await;
    assert_eq!(s.stub.calls("/movie/201"), asked);
}

/// Opening an episode is not watching it; neither is a history of someone else.
#[tokio::test]
async fn only_what_the_user_watched_counts() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 1, 1).await;
        s.played("bob", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows]).await;
    assert!(row_titles(&page(&router, "ann").await, "taste").is_empty());
    assert_eq!(
        row_titles(&page(&router, "bob").await, "taste"),
        ["Adventure Anime"]
    );
}

/// Without acquisition a title that no library holds cannot be had, so the page
/// shows only what the user's libraries hold. The same for a user who may not
/// look for other titles.
#[tokio::test]
async fn a_page_keeps_to_the_libraries_when_nothing_can_be_requested() {
    let s = Setup::new().await;
    for id in 1..=12 {
        let series = s.series(id).await;
        if id <= 3 {
            s.played("ann", &series, 20, 1).await;
            s.played("admin", &series, 20, 1).await;
        }
    }
    let all_held = |page: &Value| {
        let rows = page["rows"].as_array().expect("rows").clone();
        assert!(!rows.is_empty());
        rows.iter()
            .flat_map(|row| row["items"].as_array().expect("items").clone())
            .all(|item| item["library_id"] == s.shows.id.as_str())
    };
    let router = s.router(Lets::LibrariesOnly, &[&s.shows]).await;
    let ann = page(&router, "ann").await;
    assert_eq!(items(&ann, "Adventure Anime").len(), 9);
    assert!(all_held(&ann));

    // The same server with acquisition on: the stored page is made again.
    let router = s.router(Lets::RequestsForAdmins, &[&s.shows]).await;
    assert!(all_held(&page(&router, "ann").await));
    assert!(!all_held(&page(&router, "admin").await));
}

/// A library the user cannot see gives no title away as held, and losing access
/// to one changes a stored page at once.
#[tokio::test]
async fn a_page_follows_the_access_of_the_user() {
    let s = Setup::new().await;
    for id in 1..=12 {
        let series = s.series(id).await;
        if id <= 3 {
            s.played("ann", &series, 20, 1).await;
        }
    }
    let sees = s.router(Lets::LibrariesOnly, &[&s.shows]).await;
    assert_eq!(items(&page(&sees, "ann").await, "Adventure Anime").len(), 9);
    let blind = s.router(Lets::LibrariesOnly, &[&s.films]).await;
    assert_eq!(get(&blind, "ann").await["rows"], serde_json::json!([]));

    // Nor is she told what she watched there, where other titles still show.
    let sees = s.router(Lets::Requests, &[&s.shows]).await;
    assert!(page(&sees, "ann")
        .await
        .to_string()
        .contains("because\":[\"Anime"));
    let blind = s.router(Lets::Requests, &[&s.films]).await;
    let stored = get(&blind, "ann").await;
    assert!(!items(&stored, "Adventure Anime").is_empty());
    assert!(!stored.to_string().contains("because\":[\"Anime"));
}

/// A new user is not told to watch more when it is TMDB that does not answer.
#[tokio::test]
async fn an_empty_page_without_tmdb_has_failed() {
    let s = Setup::new().await;
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}", nobody.local_addr().expect("address"));
    drop(nobody);
    let client = moss_metadata::tmdb::new_client("stub", &url).expect("client");
    let handler = Handler::new(Arc::clone(&s.env.index)).with_discover(s.discover(client).await);
    let mut mux = api::Mux::new();
    Arc::new(handler).routes(&mut mux);
    let router = moss_catalog::testing::with_users(mux.router());
    let bob = page(&router, "bob").await;
    assert_eq!(bob["status"], "failed");
    assert_eq!(bob["rows"], serde_json::json!([]));
}

/// A page of two days has what came out between them, both included.
#[tokio::test]
async fn a_page_keeps_to_the_days_that_someone_sets() {
    let film = |(id, date): (i64, &str)| Title {
        date: date.to_string(),
        votes: Some(if id == 606 { 3 } else { 900 }),
        ..listed(id, "movie", &format!("Film {id}"), &["Horror"], "en")
    };
    let films = [
        (606, "2019-06-01"),
        (601, "2019-02-28"),
        (602, "2019-03-01"),
        (603, "2020-01-15"),
        (604, "2020-02-29"),
        (605, "2020-03-01"),
    ];
    let s = Setup::with(films.map(film).to_vec()).await;
    let router = s.router(Lets::Requests, &[&s.films]).await;
    let query = "?type=movies&genre=horror&era=2019-03-01..2020-02-29";
    let page = page_of(&router, "ann", query).await;
    let mut shown = items(&page, "Most Popular");
    shown.sort();
    assert_eq!(
        shown,
        ["Film 602", "Film 603", "Film 604"],
        "606 has 3 votes"
    );
    let (status, _) = ask(&router, "ann", "?type=movies&era=2020-03-01..2019-03-01").await;
    assert_eq!(status, 400, "the last day is before the first");
}

/// The lists are shared and kept, and a page is made again once it is old.
#[tokio::test]
async fn lists_are_asked_once_and_old_pages_made_again() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
        s.played("bob", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows]).await;
    page(&router, "ann").await;
    let calls = || s.stub.calls("/tv/1/recommendations") + s.stub.calls("/discover/*");
    let asked = calls();
    assert!(asked > 0);
    page(&router, "bob").await;
    assert_eq!(calls(), asked, "the second user needs no other lists");
    assert_eq!(get(&router, "ann").await["status"], "ready");

    let age = |hours: i64| {
        let at = Timestamp::now().sub(hours * HOUR).0;
        s.env
            .db
            .query("UPDATE discover_pages SET built_at = ?")
            .bind(at)
            .execute(s.env.db.db())
    };
    // Something played since does not make a page old: that takes a day.
    age(23).await.expect("age");
    let series = s.series(104).await;
    s.played("ann", &series, 20, 0).await;
    assert_eq!(get(&router, "ann").await["status"], "ready");
    // Then the old page is answered while a new one is made.
    age(25).await.expect("age");
    let old = get(&router, "ann").await;
    assert_eq!(old["status"], "building");
    assert!(!old["rows"].as_array().expect("rows").is_empty());
    assert_ne!(page(&router, "ann").await["built_at"], old["built_at"]);
}

/// A title marked watched without playing it here counts a little, and is not
/// suggested.
#[tokio::test]
async fn a_title_marked_watched_counts_and_is_left_out() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.env
            .db
            .query(
                "INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, \
                 duration_ms, watched, updated_at) \
                 SELECT 'ann', 'episode', id, 0, 0, TRUE, ? FROM episodes WHERE series_id = ?",
            )
            .bind(Timestamp::now().0)
            .bind(series)
            .execute(s.env.db.db())
            .await
            .expect("progress");
    }
    let router = s.router(Lets::Requests, &[&s.shows]).await;
    let anime = items(&page(&router, "ann").await, "Adventure Anime");
    assert!(!anime.iter().any(|t| t == "Anime 1" || t == "Anime 2"));
}

/// The rows of a title go some time after its files. The history then still
/// knows it.
#[tokio::test]
async fn a_title_that_was_watched_and_deleted_is_not_suggested_again() {
    let setup = Setup::new().await;
    for id in [1, 3, 4] {
        let kept = setup.series(id).await;
        for user in ["ann", "bob"] {
            setup.played(user, &kept, 30, 1).await;
        }
    }
    let gone = setup.series(2).await;
    setup.played("ann", &gone, 30, 2).await;
    let db = setup.env.db.db();
    db.query("UPDATE playback_history SET tmdb_id = '2' WHERE series_id = ?")
        .bind(gone.as_str())
        .execute(db)
        .await
        .expect("history");
    db.query("DELETE FROM series WHERE id = ?")
        .bind(gone.as_str())
        .execute(db)
        .await
        .expect("delete");
    let router = setup.router(Lets::Requests, &[&setup.shows]).await;
    // Who has not seen it still gets it.
    for (user, suggested) in [("ann", false), ("bob", true)] {
        let anime = items(&page(&router, user).await, "Adventure Anime");
        assert_eq!(anime.contains(&"Anime 2".to_string()), suggested, "{user}");
    }
}

/// Without TMDB the page is made of what the libraries hold.
#[tokio::test]
async fn a_server_without_tmdb_suggests_from_its_libraries() {
    let s = Setup::new().await;
    for id in 1..=12 {
        let series = s.series(id).await;
        if id <= 3 {
            s.played("ann", &series, 20, 1).await;
        }
    }
    let client = moss_metadata::tmdb::new_client("", s.stub.url()).expect("client");
    let handler = Handler::new(Arc::clone(&s.env.index)).with_discover(s.discover(client).await);
    let mut mux = api::Mux::new();
    Arc::new(handler).routes(&mut mux);
    let router = moss_catalog::testing::with_users(mux.router());
    let ann = page(&router, "ann").await;
    assert_eq!(items(&ann, "Adventure Anime").len(), 9);
    assert!(row_titles(&ann, "service").is_empty());
    assert_eq!(s.stub.calls("/*"), 0);
}

/// The page is made by a job of the scheduler, one for each user. A page that
/// is made leaves no job behind; one that cannot be made does, for the admin,
/// and is not tried again at once.
#[tokio::test]
async fn a_page_is_made_by_a_job() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows]).await;
    let scheduler = s.scheduler.lock().await.clone().expect("scheduler");
    let store = scheduler.store();

    get(&router, "ann").await;
    let job = store.active_job(super::JOB, "ann").await.expect("jobs");
    let job = job.expect("a job for the page");
    assert_eq!(job.priority, tasks::Priority::Requested, "she waits for it");
    assert_eq!(get(&router, "ann").await["status"], "building");
    let same = store.active_job(super::JOB, "ann").await.expect("jobs");
    assert_eq!(same.map(|job| job.id), Some(job.id.clone()));
    scheduler.until_job_done(&job.id).await;
    assert_eq!(get(&router, "ann").await["status"], "ready");
    assert!(store
        .latest_job(super::JOB, "ann")
        .await
        .expect("jobs")
        .is_none());

    // A user who is gone: their page cannot be stored.
    get(&router, "gone").await;
    let job = store.latest_job(super::JOB, "gone").await.expect("jobs");
    let job = job.expect("a job for the page");
    scheduler.until_job_done(&job.id).await;
    let failed = store
        .get_job(&job.id)
        .await
        .expect("the failed job is kept");
    assert!(failed.tasks_failed > 0 || failed.state == JobState::Failed);
    assert_eq!(get(&router, "gone").await["status"], "failed");
}

/// The timer makes the pages of every user who can sign in, as that user may see
/// them, one at each look: they are there when they first open them. A page that is
/// new is left alone.
#[tokio::test]
async fn pages_are_made_before_anyone_opens_them() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let off = "UPDATE users SET disabled = ? WHERE id = 'bob'";
    let db = s.env.db.db();
    db.query(off).bind(true).execute(db).await.expect("disable");
    // Ann may not look for titles that no library holds; the administrator may.
    let handler = s.handler(Lets::RequestsForAdmins, &[&s.shows]).await;
    let scheduler = s.scheduler.lock().await.clone().expect("scheduler");
    let store = scheduler.store();

    let count = || async {
        let rows = db.fetch_all("SELECT 1 FROM discover_pages").await;
        rows.expect("pages").len()
    };
    // For You, Movies and Shows of two users.
    for look in 1..=6 {
        handler.make_old_pages().await;
        for key in ["ann", "admin"]
            .map(|user| ["", "/movies", "/shows"].map(|of| format!("{user}{of}")))
            .concat()
        {
            let job = store.active_job(super::JOB, &key).await.expect("jobs");
            if let Some(job) = job {
                assert_eq!(job.priority, tasks::Priority::Normal, "nobody waits for it");
                scheduler.until_job_done(&job.id).await;
            }
        }
        assert_eq!(count().await, look, "one page at each look");
    }
    let router = routes(&handler);
    for user in ["ann", "admin"] {
        assert_eq!(get(&router, user).await["status"], "ready", "{user}");
    }
    let made = || async {
        let rows = db.query(
            "SELECT user_id, built_at FROM discover_pages WHERE topic = '' ORDER BY user_id",
        );
        let rows = rows.fetch_all(db).await.expect("pages");
        let page = |row: &moss_platform::db::Row| {
            let user: String = row.get("user_id").expect("user");
            (user, row.get::<i64>("built_at").expect("time"))
        };
        rows.iter().map(page).collect::<Vec<_>>()
    };
    let first = made().await;
    let users: Vec<&str> = first.iter().map(|(user, _)| user.as_str()).collect();
    assert_eq!(users, ["admin", "ann"], "none for a disabled user");

    handler.make_old_pages().await;
    for user in ["ann", "admin"] {
        let job = store.active_job(super::JOB, user).await.expect("jobs");
        assert!(job.is_none(), "the page of {user} is new");
    }
    assert_eq!(made().await, first);
}

/// A page that nobody waits for asks TMDB slowly, until its user opens it.
#[tokio::test]
async fn a_page_hurries_only_for_someone_who_waits() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    *s.pause.lock().expect("pause") = StdDuration::from_secs(3600);
    let handler = s.handler(Lets::Requests, &[&s.shows]).await;
    let off = "UPDATE users SET disabled = ? WHERE id <> 'ann'";
    let db = s.env.db.db();
    db.query(off).bind(true).execute(db).await.expect("disable");
    handler.make_old_pages().await;
    let scheduler = s.scheduler.lock().await.clone().expect("scheduler");
    let job = scheduler.store().active_job(super::JOB, "ann").await;
    let job = job.expect("jobs").expect("a job for the page");
    tokio::time::sleep(StdDuration::from_millis(300)).await;
    let calls = s.stub.calls("/tv/1/recommendations") + s.stub.calls("/discover/*");
    assert!(calls <= 1, "{calls} questions in the first pause");
    let store = scheduler.store();
    let same = store.active_job(super::JOB, "ann").await.expect("jobs");
    assert_eq!(same.map(|job| job.id), Some(job.id), "it still waits");
    assert_eq!(page(&routes(&handler), "ann").await["status"], "ready");
}

/// While something else asks TMDB, a page that nobody waits for is put off. That is
/// no failure, and its user still gets it when they open it.
#[tokio::test]
async fn a_page_gives_way_to_other_questions() {
    let s = Setup::new().await;
    for id in 1..=3 {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let limiter = Arc::new(moss_metadata::tmdb::Limiter::new(Default::default()));
    let client = moss_metadata::tmdb::Client::new(moss_metadata::tmdb::Config {
        api_key: moss_platform::secrets::Secret::new("stub"),
        base_url: s.stub.url().to_string(),
        limiter: Some(Arc::clone(&limiter)),
        ..Default::default()
    });
    let db = s.env.db.db();
    let off = "UPDATE users SET disabled = ? WHERE id <> 'ann'";
    db.query(off).bind(true).execute(db).await.expect("disable");
    let client = client.expect("client");
    let handler = s.handler_with(client, Lets::Requests, &[&s.shows]).await;
    limiter.wait(false).await.expect("a search");

    handler.make_old_pages().await;
    let scheduler = s.scheduler.lock().await.clone().expect("scheduler");
    let store = scheduler.store();
    if let Some(job) = store.active_job(super::JOB, "ann").await.expect("jobs") {
        scheduler.until_job_done(&job.id).await;
    }
    let pages = db.fetch_all("SELECT 1 FROM discover_pages").await;
    assert!(pages.expect("pages").is_empty(), "it is put off");
    assert_eq!(s.stub.calls("/discover/*"), 0);
    let failed = store.latest_job(super::JOB, "ann").await.expect("jobs");
    assert!(failed.is_none(), "and has not failed");
    assert_eq!(page(&routes(&handler), "ann").await["status"], "ready");
}

/// A page that an admin cancels is not started again by the next look at it.
#[tokio::test]
async fn a_cancelled_page_waits_before_it_is_tried_again() {
    let s = Setup::new().await;
    // It takes connections and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}", silent.local_addr().expect("address"));
    let client = moss_metadata::tmdb::new_client("stub", &url).expect("client");
    let handler = Handler::new(Arc::clone(&s.env.index)).with_discover(s.discover(client).await);
    let mut mux = api::Mux::new();
    Arc::new(handler).routes(&mut mux);
    let router = moss_catalog::testing::with_users(mux.router());
    assert_eq!(get(&router, "bob").await["status"], "building");
    let scheduler = s.scheduler.lock().await.clone().expect("scheduler");
    let job = scheduler.store().active_job(super::JOB, "bob").await;
    let job = job.expect("jobs").expect("a job for the page");
    while scheduler.running_tasks().is_empty() {
        tokio::time::sleep(StdDuration::from_millis(5)).await;
    }
    scheduler.cancel_job(&job.id).await.expect("cancel");
    scheduler.until_job_idle(&job.id).await;
    assert_eq!(get(&router, "bob").await["status"], "failed");
}

/// The titles that TMDB recommends beside one are hits with a poster, out of the
/// lists that Discover keeps.
#[tokio::test]
async fn similar_titles_are_hits_from_the_kept_lists() {
    let s = Setup::new().await;
    // In the library, which has no poster of it.
    s.series(2).await;
    let listed = catalogue();
    let row = s.row(&listed[0], "series").await;
    let film = listed.iter().find(|t| t.id == 201).expect("a film");
    let film = s.row(film, "movie").await;
    let router = s.router(Lets::Requests, &[&s.shows]).await;
    let target = |id: &str| format!("/api/v1/metadata/{id}/similar");

    let (status, body) = ask_for(&router, "ann", &target(&row)).await;
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().expect("items");
    let titles: Vec<&str> = items.iter().filter_map(|i| i["title"].as_str()).collect();
    // The list has the 20 most popular others: 2 to 21.
    assert_eq!(titles.len(), 19, "{titles:?}");
    assert_eq!((titles[0], titles[18]), ("Anime 3", "Anime 21"));
    let more = serde_json::json!({
        "title": "Adventure Anime",
        "topic": { "type": "shows", "genre": "adventure-anime" },
    });
    assert_eq!(body["more"], more);
    for item in items {
        assert_eq!(item["kind"], "series");
        assert_eq!(item["discovery"], true);
        assert!(item["poster_url"]
            .as_str()
            .is_some_and(|url| url.starts_with("http")));
    }
    let id = items[0]["id"].as_str().expect("id");
    assert_eq!(ask_for(&router, "ann", &target(id)).await.0, 200);

    ask_for(&router, "bob", &target(&row)).await;
    assert_eq!(s.stub.calls("/tv/1/recommendations"), 1);

    let (_, films) = ask_for(&router, "ann", &target(&film)).await;
    assert_eq!(films["items"].as_array().map(Vec::len), Some(9));
    assert_eq!(ask_for(&router, "ann", &target("missing")).await.0, 404);

    let router = s.router(Lets::RequestsForAdmins, &[&s.shows]).await;
    assert_eq!(ask_for(&router, "ann", &target(&row)).await.0, 403);
    assert_eq!(ask_for(&router, "admin", &target(&row)).await.0, 200);
}

/// Without a TMDB key, and while TMDB does not answer, there is no list.
#[tokio::test]
async fn similar_titles_need_tmdb() {
    let s = Setup::new().await;
    let row = s.row(&catalogue()[0], "series").await;
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let away = format!("http://{}", nobody.local_addr().expect("address"));
    drop(nobody);
    for (key, url, wanted) in [("", s.stub.url(), 503), ("stub", away.as_str(), 502)] {
        let client = moss_metadata::tmdb::new_client(key, url).expect("client");
        let router = routes(&s.handler_with(client, Lets::Requests, &[&s.shows]).await);
        let target = format!("/api/v1/metadata/{row}/similar");
        let (status, body) = ask_for(&router, "ann", &target).await;
        assert_eq!(status, wanted, "{body}");
    }
}

/// A season has what began in it, also when nobody has voted on it and when the
/// user knows it, and then the older series that go on in it. Another season has
/// none of these.
#[tokio::test]
async fn a_season_has_its_new_and_its_returning_shows() {
    let show = |id: i64, date: &str, votes: Option<i64>| Title {
        date: date.to_string(),
        votes,
        ..listed(id, "tv", &format!("Show {id}"), ANIME, "ja")
    };
    let goes_on = |id: i64, aired: &[&str]| {
        let mut old = show(id, "2019-04-01", None);
        let episode = |day: &&str| kownip_mocks::tmdb::Episode {
            air_date: day.to_string(),
            ..Default::default()
        };
        old.seasons.insert(1, aired.iter().map(episode).collect());
        old
    };
    // 300 is the more popular one, and never stops.
    let old = vec![
        goes_on(300, &["2026-08-01", "2026-10-03"]),
        goes_on(301, &["2026-10-04"]),
    ];
    let unrated = [(302, "2026-09-25"), (303, "2026-12-27")];
    let unrated = unrated.map(|(id, date)| show(id, date, Some(0)));
    let s = Setup::with([old, unrated.to_vec()].concat()).await;
    for id in [1, 2] {
        let series = s.series(id).await;
        s.played("ann", &series, 20, 1).await;
    }
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;

    let fall = page_of(&router, "ann", "?type=shows&genre=anime&era=fall-2026").await;
    assert_eq!(
        row_titles(&fall, "group"),
        ["New Shows", "More New Shows", "Returning Shows"]
    );
    assert_eq!(fall["rows"].as_array().map(Vec::len), Some(3));
    let new = items(&fall, "New Shows");
    assert_eq!(new[..3], ["Anime 1", "Anime 2", "Anime 3"]);
    assert_eq!(new.len(), 20);
    let more = items(&fall, "More New Shows");
    assert_eq!(more.len(), 11);
    assert_eq!(more.last().map(String::as_str), Some("Show 302"));
    assert_eq!(items(&fall, "Returning Shows"), ["Show 301", "Show 300"]);

    let winter = page_of(&router, "ann", "?type=shows&genre=anime&era=winter-2027").await;
    assert_eq!(row_titles(&winter, "group"), ["New Shows"]);
    assert_eq!(items(&winter, "New Shows"), ["Show 303"]);

    // Without a genre, a row for each.
    let all = page_of(&router, "ann", "?type=shows&era=fall-2026").await;
    let genres = row_titles(&all, "genre");
    assert_eq!(genres[0], "Anime", "{genres:?}");
    assert_eq!(items(&all, "Anime")[0], "Anime 1");
    let eras = all["eras"].as_array().expect("eras");
    assert_eq!(eras[0]["name"], "Latest Releases");
}

/// The latest have a row for each month, the newest first, and nothing that is
/// not out yet.
#[tokio::test]
async fn the_latest_releases_are_by_month() {
    let today = Timestamp::now();
    let on = |days: i64| today.sub(days * DAY).rfc3339()[..10].to_string();
    // The less popular one is the newer one.
    let films = [(401, 1), (402, 0), (403, -3), (404, 62), (405, 400)];
    let films = films.map(|(id, days)| Title {
        date: on(days),
        votes: Some(0),
        ..listed(id, "movie", &format!("Film {id}"), &["Horror"], "en")
    });
    let s = Setup::with(films.to_vec()).await;
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;
    let latest = page_of(&router, "ann", "?type=movies&genre=horror&era=latest").await;
    let rows = row_titles(&latest, "group");
    let shown: Vec<String> = rows.iter().flat_map(|row| items(&latest, row)).collect();
    assert_eq!(shown, ["Film 402", "Film 401", "Film 404"], "{rows:?}");
}

/// A rating leaves out what is rated lower, what few people voted on, and a
/// title of a library that no list says the rating of.
#[tokio::test]
async fn a_rating_narrows_every_page() {
    let film = |(id, rating, votes): (i64, f64, i64)| Title {
        rating: Some(rating),
        votes: Some(votes),
        ..listed(id, "movie", &format!("Film {id}"), &["Horror"], "en")
    };
    let films = [
        (501, 8.4, 900),
        (502, 8.0, 50),
        (503, 7.9, 900),
        (504, 9.5, 10),
    ];
    let s = Setup::with(films.map(film).to_vec()).await;
    let router = s.router(Lets::Requests, &[&s.shows, &s.films]).await;
    for era in ["", "&era=fall-2026", "&era=2026", "&era=2020s"] {
        let query = format!("?type=movies&genre=horror&rating=8{era}");
        let page = page_of(&router, "ann", &query).await;
        let mut shown = items(&page, "Most Popular");
        shown.sort();
        assert_eq!(shown, ["Film 501", "Film 502"], "{era}");
    }
    let all = page_of(&router, "ann", "?type=movies&rating=8").await;
    assert_eq!(all["rows"], serde_json::json!([]), "two are no row");
}
