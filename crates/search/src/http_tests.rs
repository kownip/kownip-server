//! `internal/catalog/search/http_test.go` and `online_test.go`, ported: the
//! search endpoints driven in process, online search over a fake provider, and
//! the title sweep over the TMDB stand-in.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ::http::Method;
use ::http::StatusCode;
use async_trait::async_trait;
use axum::body::Body;
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use super::http::Titles;
use super::online::{
    MixedOnlineProvider, Online, OnlinePolicy, OnlineProvider, OnlineResult, ProviderError,
    DEFAULT_ONLINE_POLICY,
};
use super::tests::{new_env, Env};
use super::*;
use moss_catalog::{
    Library, MovieUpdate, Store, TitleMetadata, KIND_MOVIES, KIND_SHOWS, OWNER_MOVIE, OWNER_SERIES,
};
use moss_platform::api;
use moss_platform::identity;
use moss_platform::timestamp::{Duration, Timestamp, DAY, HOUR};
use std::result::Result as StdResult;

/// An [`identity::Access`] that maps user ids to library ids, as Go's `grants`.
#[derive(Default)]
struct Grants {
    map: Mutex<HashMap<String, Vec<String>>>,
}

impl Grants {
    fn set(&self, user: &str, libraries: Option<Vec<String>>) {
        let mut map = self.map.lock().expect("grants");
        match libraries {
            Some(libraries) => map.insert(user.to_string(), libraries),
            None => map.remove(user),
        };
    }
}

#[async_trait]
impl identity::Access for Grants {
    async fn libraries(&self, user_id: &str) -> StdResult<Vec<String>, identity::Error> {
        Ok(self
            .map
            .lock()
            .expect("grants")
            .get(user_id)
            .cloned()
            .unwrap_or_default())
    }
}

/// The HTTP surface the search routes offer, driven in process.
struct HttpEnv {
    env: Env,
    grants: Arc<Grants>,
    router: axum::routing::Router,
}

async fn new_http_env(grants: Arc<Grants>) -> HttpEnv {
    let env = new_env().await;
    let mut out = HttpEnv {
        router: axum::routing::Router::new(),
        env,
        grants,
    };
    out.rebuild(None);
    out
}

impl HttpEnv {
    /// Builds the router over the environment's index, with online search from
    /// `online` when it is set and stored titles from the environment's store.
    fn rebuild(&mut self, online: Option<Arc<Online>>) {
        let mut handler = Handler::new(Arc::clone(&self.env.index))
            .with_access(Some(Arc::clone(&self.grants) as Arc<dyn identity::Access>))
            .with_titles(Arc::clone(&self.env.store) as Arc<dyn Titles>);
        if let Some(online) = online {
            handler = handler.with_online(online);
        }
        let handler = Arc::new(handler);
        let mut mux = api::Mux::new();
        handler.routes(&mut mux);
        // The title lists search through the same index.
        moss_catalog::routes(
            &mut mux,
            Arc::clone(&self.env.store),
            Some(Arc::clone(&self.grants) as Arc<dyn identity::Access>),
            "",
        );
        self.router = moss_catalog::testing::with_users(mux.router());
    }

    async fn library(&self, name: &str, kind: &str) -> Library {
        self.env.library(name, kind).await
    }

    async fn movie(
        &self,
        library: &Library,
        title: &str,
        year: i64,
        update: MovieUpdate,
    ) -> moss_catalog::Movie {
        self.env.movie(library, title, year, update).await
    }

    async fn series(
        &self,
        library: &Library,
        title: &str,
        year: i64,
        titles: &[&str],
    ) -> (moss_catalog::Series, Vec<moss_catalog::Episode>) {
        self.env.series(library, title, year, titles).await
    }

    async fn title_row(&self, t: TitleMetadata) -> String {
        self.env.title_row(t).await
    }

    async fn link(&self, owner_kind: &str, owner_id: &str, metadata_id: &str) {
        self.env.link(owner_kind, owner_id, metadata_id).await;
    }

    async fn do_request(&self, method: Method, target: &str, user: Option<(&str, bool)>) -> Reply {
        let mut builder = ::http::Request::builder().method(method).uri(target);
        if let Some((name, admin)) = user {
            builder = builder.header("X-User", name);
            if admin {
                builder = builder.header("X-Admin", "1");
            }
        }
        let request = builder.body(Body::empty()).expect("request");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes()
            .to_vec();
        Reply {
            status,
            headers,
            body,
        }
    }

    /// A GET that must answer 200 with an `items` array, as Go's `get`.
    async fn get(&self, target: &str, user: Option<(&str, bool)>) -> SearchBody {
        let reply = self.do_request(Method::GET, target, user).await;
        assert_eq!(
            reply.status,
            200,
            "GET {target} = {} {}",
            reply.status,
            reply.text()
        );
        let body = reply.json();
        assert!(
            body.get("items").is_some_and(|items| items.is_array()),
            "GET {target}: items is null"
        );
        SearchBody { body }
    }
}

struct SearchBody {
    body: serde_json::Value,
}

impl SearchBody {
    fn items(&self) -> &Vec<serde_json::Value> {
        self.body["items"].as_array().expect("items")
    }

    fn next_cursor(&self) -> Option<String> {
        self.body["next_cursor"].as_str().map(str::to_string)
    }

    fn len(&self) -> usize {
        self.items().len()
    }
}

struct Reply {
    status: u16,
    headers: ::http::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }

    fn error_code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    }
}

const ADMIN: Option<(&str, bool)> = Some(("admin", true));

fn s(value: &str) -> String {
    value.to_string()
}

#[tokio::test]
async fn http_shape() {
    let h = new_http_env(Arc::new(Grants::default())).await;
    let films = h.library("Films", KIND_MOVIES).await;
    let shows = h.library("Shows", KIND_SHOWS).await;
    let movie = h
        .movie(
            &films,
            "Night Watch",
            2004,
            MovieUpdate {
                overview: "A vampire hunter in Moscow.".to_string(),
                ..MovieUpdate::default()
            },
        )
        .await;
    h.env
        .store
        .replace_images(
            OWNER_MOVIE,
            &movie.id,
            moss_catalog::IMAGE_POSTER,
            &[moss_catalog::Image {
                file_path: "p.jpg".to_string(),
                ..moss_catalog::Image::default()
            }],
        )
        .await
        .expect("poster");
    let (series, episodes) = h.series(&shows, "The Wire", 2002, &["The Target"]).await;
    h.env
        .store
        .apply_episode_metadata(
            &episodes[0].id,
            &moss_catalog::EpisodeUpdate {
                title: "The Target".to_string(),
                overview: "A courtroom hearing introduces the detectives.".to_string(),
                ..moss_catalog::EpisodeUpdate::default()
            },
        )
        .await
        .expect("episode metadata");
    h.env
        .store
        .replace_images(
            OWNER_SERIES,
            &series.id,
            moss_catalog::IMAGE_POSTER,
            &[moss_catalog::Image {
                file_path: "s.jpg".to_string(),
                ..moss_catalog::Image::default()
            }],
        )
        .await
        .expect("poster");

    let b = h.get("/api/v1/search?q=night", ADMIN).await;
    assert_eq!(b.len(), 1, "night = {}", b.body);
    assert!(b.next_cursor().is_none(), "night = {}", b.body);
    let got = &b.items()[0];
    assert_eq!(got["kind"], "movie");
    assert_eq!(got["id"], movie.id);
    assert_eq!(got["title"], "Night Watch");
    assert_eq!(got["year"], 2004);
    assert_eq!(got["library_id"], films.id);
    assert_eq!(got["library_name"], "Films");
    assert_eq!(got["subtitle"], "2004 · Films");
    assert_eq!(
        got["poster_url"],
        format!("/images/movies/{}/poster", movie.id)
    );
    assert_eq!(got["tier"], "title_prefix");
    assert_eq!(got["matched"], "title");
    assert!(got.get("snippet").is_none(), "movie hit = {got}");
    assert!(got.get("parent").is_none(), "movie hit = {got}");

    let b = h.get("/api/v1/search?q=vampire", ADMIN).await;
    assert_eq!(b.len(), 1, "vampire = {}", b.body);
    assert_eq!(b.items()[0]["tier"], "other");
    assert_eq!(b.items()[0]["matched"], "overview");
    assert!(!b.items()[0]["snippet"]
        .as_array()
        .unwrap_or(&vec![])
        .is_empty());

    let b = h.get("/api/v1/search?q=courtroom", ADMIN).await;
    assert_eq!(b.len(), 0, "courtroom = {}", b.body);

    let b = h.get("/api/v1/search?q=the%20target", ADMIN).await;
    assert_eq!(b.len(), 1, "the target = {}", b.body);
    let got = &b.items()[0];
    assert_eq!(got["kind"], "episode");
    assert_eq!(got["id"], episodes[0].id);
    assert_eq!(got["parent"]["id"], series.id);
    assert_eq!(got["parent"]["title"], "The Wire");
    assert_eq!(got["season_number"], 1);
    assert_eq!(got["episode_number"], 1);
    assert_eq!(got["subtitle"], "The Wire · S01E01");
    assert_eq!(got["tier"], "exact");
    assert_eq!(
        got["poster_url"],
        format!("/images/series/{}/poster", series.id)
    );

    let b = h.get("/api/v1/search?q=shows", ADMIN).await;
    assert_eq!(b.len(), 1, "shows = {}", b.body);
    assert_eq!(b.items()[0]["kind"], "library");
    assert_eq!(b.items()[0]["id"], shows.id);
    assert_eq!(b.items()[0]["subtitle"], "Library");

    // Kind filters: repeated, comma separated, unknown.
    let cases: Vec<(String, usize)> = vec![
        ("/api/v1/search?q=t&kind=episode".to_string(), 1),
        ("/api/v1/search?q=t&kind=movie,series".to_string(), 1), // The Wire
        ("/api/v1/search?q=t&kind=movie&kind=series".to_string(), 1),
        ("/api/v1/search?q=t&kind=setting".to_string(), 0),
        (
            "/api/v1/search?q=t&kind=setting&kind=episode".to_string(),
            1,
        ),
        (format!("/api/v1/search?q=t&library_id={}", films.id), 0),
        (format!("/api/v1/search?q=night&library_id={}", films.id), 1),
        (format!("/api/v1/search?q=night&library_id={}", shows.id), 0),
        ("/api/v1/search?q=night&library_id=missing".to_string(), 0),
        ("/api/v1/search?q=%22*".to_string(), 0),
        ("/api/v1/search?q=s01e01".to_string(), 1),
        ("/api/v1/search?q=WIRE%20s1e1".to_string(), 1),
    ];
    for (target, want) in cases {
        let got = h.get(&target, ADMIN).await.len();
        assert_eq!(got, want, "GET {target} = {got} hits");
    }
}

#[tokio::test]
async fn http_errors() {
    let h = new_http_env(Arc::new(Grants::default())).await;
    let cases: Vec<(String, &str)> = vec![
        ("/api/v1/search".to_string(), "invalid_query"),
        ("/api/v1/search?q=".to_string(), "invalid_query"),
        ("/api/v1/search?q=%20%20".to_string(), "invalid_query"),
        (
            format!("/api/v1/search?q={}", "a".repeat(201)),
            "invalid_query",
        ),
        ("/api/v1/search?q=a&limit=0".to_string(), "invalid_limit"),
        ("/api/v1/search?q=a&limit=51".to_string(), "invalid_limit"),
        ("/api/v1/search?q=a&limit=x".to_string(), "invalid_limit"),
        (
            "/api/v1/search?q=a&cursor=%%%".to_string(),
            "invalid_query_string",
        ),
        (
            "/api/v1/search?q=a&cursor=bm90LWpzb24".to_string(),
            "invalid_cursor",
        ),
        (
            "/api/v1/search?q=a&cursor=e30".to_string(),
            "invalid_cursor",
        ),
    ];
    for (target, code) in cases {
        let reply = h.do_request(Method::GET, &target, ADMIN).await;
        assert_eq!(reply.status, 400, "GET {target} = {}", reply.text());
        assert_eq!(reply.error_code(), code, "GET {target}");
    }

    // `details` names the field and the rule, never the value.
    let long = format!("/api/v1/search?q={}", "a".repeat(201));
    let detail_cases: Vec<(&str, serde_json::Value)> = vec![
        (
            "/api/v1/search?q=%20",
            serde_json::json!({"field": "q", "expected": "string", "got_kind": "missing"}),
        ),
        (
            &long,
            serde_json::json!({"field": "q", "expected": "string", "got_kind": "too_long", "max": 200}),
        ),
        (
            "/api/v1/search?q=a&limit=0",
            serde_json::json!({"field": "limit", "expected": "integer", "got_kind": "out_of_range", "min": 1, "max": 50}),
        ),
        (
            "/api/v1/search?q=a&limit=x",
            serde_json::json!({"field": "limit", "expected": "integer", "got_kind": "not_a_number", "min": 1, "max": 50}),
        ),
        (
            "/api/v1/search?q=a&cursor=e30",
            serde_json::json!({"field": "cursor", "expected": "cursor", "got_kind": "malformed"}),
        ),
    ];
    for (target, want) in detail_cases {
        let reply = h.do_request(Method::GET, target, ADMIN).await;
        assert_eq!(reply.json()["error"]["details"], want, "GET {target}");
    }
    let target = format!("/api/v1/search?q={}", "é".repeat(200));
    assert_eq!(
        h.do_request(Method::GET, &target, ADMIN).await.status,
        200,
        "200-rune query"
    );
}

// --- online search -----------------------------------------------------------

/// Answers online searches from a fixed list and counts calls.
struct FakeProvider {
    calls: Mutex<i64>,
    error: Mutex<Option<ProviderError>>,
    results: HashMap<String, Vec<OnlineResult>>,
    mixed_results: Option<Vec<(&'static str, OnlineResult)>>,
    /// A kind the provider is not chosen for.
    not_serving: Mutex<Option<String>>,
    /// When set, the provider answers only a query whose every word is in it,
    /// as TMDB does.
    vocabulary: Mutex<Option<Vec<String>>>,
    /// Answers only the results whose title has every word of the query and
    /// whose year is the one asked for, as TMDB does.
    match_titles: bool,
    /// Every query asked, in order.
    queries: Mutex<Vec<String>>,
}

impl FakeProvider {
    fn new(results: &[(&str, Vec<OnlineResult>)]) -> FakeProvider {
        FakeProvider {
            calls: Mutex::new(0),
            mixed_results: None,
            error: Mutex::new(None),
            not_serving: Mutex::new(None),
            vocabulary: Mutex::new(None),
            match_titles: false,
            queries: Mutex::new(Vec::new()),
            results: results
                .iter()
                .map(|(kind, list)| ((*kind).to_string(), list.clone()))
                .collect(),
        }
    }

    fn calls(&self) -> i64 {
        *self.calls.lock().expect("calls")
    }

    fn fail(&self, error: Option<ProviderError>) {
        *self.error.lock().expect("error") = error;
    }

    fn answer_only_words_of(&self, title: &str) {
        *self.vocabulary.lock().expect("vocabulary") =
            Some(title.split_whitespace().map(fold).collect());
    }

    fn queries(&self) -> Vec<String> {
        self.queries.lock().expect("queries").clone()
    }
}

#[async_trait]
impl OnlineProvider for FakeProvider {
    fn name(&self) -> &str {
        "tmdb"
    }

    fn serves(&self, kind: &str) -> bool {
        self.not_serving.lock().expect("kind").as_deref() != Some(kind)
    }

    fn as_mixed(&self) -> Option<&dyn MixedOnlineProvider> {
        self.mixed_results.as_ref().map(|_| self as _)
    }

    async fn search(
        &self,
        kind: &str,
        query: &str,
        year: i64,
    ) -> StdResult<Vec<OnlineResult>, ProviderError> {
        *self.calls.lock().expect("calls") += 1;
        self.queries
            .lock()
            .expect("queries")
            .push(query.to_string());
        if let Some(error) = self.error.lock().expect("error").clone() {
            return Err(error);
        }
        if let Some(words) = self.vocabulary.lock().expect("vocabulary").as_ref() {
            if !query.split_whitespace().all(|w| words.contains(&fold(w))) {
                return Ok(Vec::new());
            }
        }
        let mut results = self.results.get(kind).cloned().unwrap_or_default();
        if self.match_titles {
            let query = fold(query);
            results.retain(|r| {
                let title = fold(&r.title);
                let words: Vec<&str> = title.split(' ').collect();
                query.split(' ').all(|w| words.contains(&w)) && (year == 0 || r.year == year)
            });
        }
        Ok(results)
    }
}

#[async_trait]
impl MixedOnlineProvider for FakeProvider {
    async fn search_mixed(
        &self,
        _query: &str,
    ) -> StdResult<Vec<(&'static str, OnlineResult)>, ProviderError> {
        *self.calls.lock().expect("calls") += 1;
        Ok(self.mixed_results.clone().expect("mixed results"))
    }
}

fn online_result(provider_id: &str, title: &str, year: i64, popularity: f64) -> OnlineResult {
    OnlineResult {
        provider_id: s(provider_id),
        title: s(title),
        year,
        popularity,
        ..OnlineResult::default()
    }
}

/// Online search over the real index on both drivers: results are stored as
/// discovery rows, a title a visible library holds comes back as that
/// library's hit, answers are cached, and the policy is enforced.
#[tokio::test]
async fn online_search_store() {
    let grants = Arc::new(Grants::default());
    grants.set("bob", Some(Vec::new()));
    let mut h = new_http_env(Arc::clone(&grants)).await;
    let adults = h.library("Adults", KIND_MOVIES).await;
    let owned = h.movie(&adults, "Dune", 2021, MovieUpdate::default()).await;
    let row = h
        .title_row(TitleMetadata {
            provider_id: s("438631"),
            title: s("Dune"),
            year: 2021,
            ..TitleMetadata::default()
        })
        .await;
    h.link(OWNER_MOVIE, &owned.id, &row).await;
    let part_two = h.env.unmatched_movie(&adults, "Dune Part Two", 2024).await;

    let fake = Arc::new(FakeProvider::new(&[
        (
            KIND_MOVIE,
            vec![
                online_result("438631", "Dune", 2021, 60.0),
                OnlineResult {
                    provider_id: s("693134"),
                    title: s("Dune: Part Two"),
                    year: 2024,
                    popularity: 70.0,
                    poster_url: s("https://img.example/2.jpg"),
                    ..OnlineResult::default()
                },
            ],
        ),
        (
            KIND_SERIES,
            vec![online_result("90228", "Dune: Prophecy", 2024, 20.0)],
        ),
    ]));
    let policy = Arc::new(Mutex::new(DEFAULT_ONLINE_POLICY));
    let policy_read = Arc::clone(&policy);
    let online = Arc::new(Online::new(
        Arc::clone(&h.env.index),
        Arc::clone(&h.env.store) as Arc<dyn OnlineStore>,
        vec![Arc::clone(&fake) as Arc<dyn OnlineProvider>],
        Some(Box::new(move || {
            policy_read.lock().expect("policy").clone()
        })),
    ));
    h.rebuild(Some(online));

    let admin = ("admin", true);
    let bob = ("bob", false);

    // The admin sees the owned Dune as the library's hit.
    let reply = h
        .do_request(Method::GET, "/api/v1/search/online?q=dune", Some(admin))
        .await;
    let body = reply.json();
    assert_eq!(reply.status, 200, "admin online = {}", reply.text());
    let items = body["items"].as_array().expect("items").clone();
    assert_eq!(items.len(), 3, "admin online = {body}");
    assert_eq!(items[0]["title"], "Dune: Part Two");
    assert_eq!(items[0]["discovery"], true);
    assert_eq!(items[0]["poster_url"], "https://img.example/2.jpg");
    assert_eq!(
        items[0]["library_namesake"],
        serde_json::json!({"id": part_two.id, "library_id": adults.id, "library_name": "Adults"})
    );
    assert_eq!(items[1]["id"], owned.id);
    assert!(items[1].get("discovery").is_none(), "owned = {}", items[1]);
    assert_eq!(items[1]["library_id"], adults.id);
    assert_eq!(fake.calls(), 2, "provider calls (movie and series)");

    // Bob cannot see Adults: the same row is a plain discovery hit, answered
    // from the cache, and nothing names Adults or what it holds.
    let reply = h
        .do_request(Method::GET, "/api/v1/search/online?q=DUNE", Some(bob))
        .await;
    let body = reply.json();
    let items = body["items"].as_array().expect("items").clone();
    assert_eq!(reply.status, 200, "bob online = {}", reply.text());
    assert_eq!(items.len(), 3, "bob online = {body}");
    for secret in ["library_namesake", "Adults", &adults.id, &part_two.id] {
        assert!(!reply.text().contains(secret), "bob sees {secret}: {body}");
    }
    assert_eq!(items[1]["id"], row);
    assert_eq!(items[1]["discovery"], true);
    assert!(items[1].get("library_id").is_none(), "bob = {}", items[1]);
    assert_eq!(fake.calls(), 2, "cache missed");
    assert_eq!(body["providers"][0]["cached"], true, "providers = {body}");

    // Type-ahead now finds the stored rows.
    let page = h
        .env
        .index
        .search(&Query {
            text: s("prophecy"),
            scope: Scope {
                all: false,
                libraries: Vec::new(),
            },
            limit: 5,
            ..Query::default()
        })
        .await
        .expect("search");
    assert_eq!(
        page.hits.len(),
        1,
        "type-ahead after online = {:?}",
        page.hits
    );
    assert!(page.hits[0].discovery);

    // Policy: a per-user limit of provider requests, then users switched off.
    *policy.lock().expect("policy") = OnlinePolicy {
        users_allowed: true,
        per_minute: 1,
    };
    let first = h
        .do_request(Method::GET, "/api/v1/search/online?q=heat", Some(bob))
        .await;
    assert_eq!(first.status, 200, "bob first new query = {}", first.text());
    let limited = h
        .do_request(Method::GET, "/api/v1/search/online?q=alien", Some(bob))
        .await;
    assert_eq!(limited.status, 429, "bob over the limit");
    assert!(
        !limited.header("Retry-After").is_empty(),
        "bob over the limit"
    );
    let cached = h
        .do_request(Method::GET, "/api/v1/search/online?q=heat", Some(bob))
        .await;
    assert_eq!(cached.status, 200, "cached query over the limit");
    *policy.lock().expect("policy") = OnlinePolicy {
        users_allowed: false,
        per_minute: 0,
    };
    let disabled = h
        .do_request(Method::GET, "/api/v1/search/online?q=dune", Some(bob))
        .await;
    assert_eq!(disabled.status, 403, "disabled for users");
    let admin_allowed = h
        .do_request(Method::GET, "/api/v1/search/online?q=dune", Some(admin))
        .await;
    assert_eq!(admin_allowed.status, 200, "admin while disabled");

    // Provider failures.
    *policy.lock().expect("policy") = DEFAULT_ONLINE_POLICY;
    fake.fail(Some(ProviderError::Failed("boom".to_string())));
    let failed = h
        .do_request(Method::GET, "/api/v1/search/online?q=fresh", Some(admin))
        .await;
    assert_eq!(failed.status, 502, "provider error");
    fake.fail(Some(ProviderError::NotConfigured));
    let missing = h
        .do_request(Method::GET, "/api/v1/search/online?q=other", Some(admin))
        .await;
    assert_eq!(missing.status, 503, "not configured");
}

const SLIME: &str = "That Time I Got Reincarnated as a Slime";

/// An online search with a fake that answers like TMDB; series only, so each
/// query is one provider call.
async fn slime_env(
    grants: Arc<Grants>,
    policy: Arc<Mutex<OnlinePolicy>>,
) -> (HttpEnv, Arc<FakeProvider>) {
    let mut h = new_http_env(grants).await;
    let fake = Arc::new(FakeProvider::new(&[(
        KIND_SERIES,
        vec![online_result("82684", SLIME, 2018, 70.0)],
    )]));
    fake.answer_only_words_of(SLIME);
    let online = Arc::new(Online::new(
        Arc::clone(&h.env.index),
        Arc::clone(&h.env.store) as Arc<dyn OnlineStore>,
        vec![Arc::clone(&fake) as Arc<dyn OnlineProvider>],
        Some(Box::new(move || policy.lock().expect("policy").clone())),
    ));
    h.rebuild(Some(online));
    (h, fake)
}

fn online_url(q: &str) -> String {
    format!(
        "/api/v1/search/online?kind=series&q={}",
        q.replace(' ', "%20")
    )
}

/// One wrong word finds nothing; the retry without filler words finds the
/// title and names the query it used. A query that finds something is not
/// retried and has no `retried_query`.
#[tokio::test]
async fn online_search_retries_a_query_that_finds_nothing() {
    let policy = Arc::new(Mutex::new(DEFAULT_ONLINE_POLICY));
    let (h, fake) = slime_env(Arc::new(Grants::default()), policy).await;
    let admin = Some(("admin", true));

    let reply = h
        .do_request(
            Method::GET,
            &online_url("That Time I Was Reincarnated as a Slime"),
            admin,
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let body = reply.json();
    assert_eq!(body["items"][0]["title"], SLIME, "{body}");
    assert_eq!(
        body["retried_query"], "Time Reincarnated as Slime",
        "{body}"
    );
    assert_eq!(
        fake.queries(),
        [
            "That Time I Was Reincarnated as a Slime",
            "Time Reincarnated as Slime"
        ]
    );

    let reply = h
        .do_request(Method::GET, &online_url("reincarnated slime"), admin)
        .await;
    let body = reply.json();
    assert_eq!(body["items"][0]["title"], SLIME, "{body}");
    assert!(body.get("retried_query").is_none(), "{body}");
    assert_eq!(fake.calls(), 3, "no retry after a hit");
}

fn film(id: &str, title: &str, year: i64) -> OnlineResult {
    online_result(id, title, year, 1.0)
}

/// Films whose title or neighbours hold a number, behind a provider that
/// answers like TMDB: every word must be in the title, and a year filters.
async fn films_env(policy: OnlinePolicy) -> (HttpEnv, Arc<FakeProvider>) {
    let mut h = new_http_env(Arc::new(Grants::default())).await;
    let mut fake = FakeProvider::new(&[(
        KIND_MOVIE,
        vec![
            film("771", "Home Alone", 1990),
            film("772", "Home Alone 2: Lost in New York", 1992),
            film("9001", "Home Movies 1990", 1991),
            film("662", "La Jetée", 1962),
            film("335984", "Blade Runner 2049", 2017),
            film("14161", "2012", 2009),
            film("530915", "1917", 2019),
            film("464052", "Wonder Woman 1984", 2020),
        ],
    )]);
    fake.match_titles = true;
    let fake = Arc::new(fake);
    h.rebuild(Some(Arc::new(Online::new(
        Arc::clone(&h.env.index),
        Arc::clone(&h.env.store) as Arc<dyn OnlineStore>,
        vec![Arc::clone(&fake) as Arc<dyn OnlineProvider>],
        Some(Box::new(move || policy.clone())),
    ))));
    (h, fake)
}

/// The titles found for the film search `q` (with `&year=` when wanted), and
/// `retried_query`.
async fn films_found(h: &HttpEnv, q: &str) -> (Vec<String>, Option<String>) {
    let target = format!(
        "/api/v1/search/online?kind=movie&q={}",
        q.replace(' ', "%20").replace('é', "%C3%A9")
    );
    let reply = h
        .do_request(Method::GET, &target, Some(("admin", true)))
        .await;
    assert_eq!(reply.status, 200, "{q}: {}", reply.text());
    let body = reply.json();
    let items = body["items"].as_array().expect("items");
    (
        items
            .iter()
            .map(|item| s(item["title"].as_str().expect("title")))
            .collect(),
        body["retried_query"].as_str().map(s),
    )
}

/// The query as typed goes first, so a number in a title stays a word of it.
/// Only when that finds nothing is a year at the end read as the year.
#[tokio::test]
async fn online_search_reads_a_year_after_a_title() {
    let (h, _) = films_env(OnlinePolicy {
        users_allowed: true,
        per_minute: 0,
    })
    .await;
    for (q, want, retried) in [
        ("home alone 1990", "Home Alone", None),
        ("home alone (1990)", "Home Alone", None),
        ("home alone 1992", "Home Alone 2: Lost in New York", None),
        ("la jetée 1962", "La Jetée", None),
        ("blade runner 2049", "Blade Runner 2049", None),
        ("blade runner 2049 2017", "Blade Runner 2049", None),
        ("2012", "2012", None),
        ("1917", "1917", None),
        ("1917 2019", "1917", None),
        ("wonder woman 1984", "Wonder Woman 1984", None),
        // The wrong year: the title of any year, and the page says so.
        ("la jetée 1963", "La Jetée", Some("la jetée")),
        // A wrong word too.
        (
            "blade runners 2049 2017",
            "Blade Runner 2049",
            Some("blade 2049"),
        ),
        // The year filter wins over the year in the text.
        (
            "home alone 1990&year=1992",
            "Home Alone 2: Lost in New York",
            Some("home alone"),
        ),
        ("home alone 1990&year=1990", "Home Alone", None),
    ] {
        let (found, said) = films_found(&h, q).await;
        assert_eq!(
            (found, said.as_deref()),
            (vec![s(want)], retried),
            "search {q:?}"
        );
    }
}

/// A title and the same title with a year are cached apart.
#[tokio::test]
async fn online_search_caches_a_title_and_its_year_apart() {
    let (h, fake) = films_env(DEFAULT_ONLINE_POLICY).await;
    let both = vec![s("Home Alone"), s("Home Alone 2: Lost in New York")];
    let one = vec![s("Home Alone")];
    assert_eq!(films_found(&h, "home alone 1990").await.0, one);
    assert_eq!(films_found(&h, "home alone").await.0, both);
    let asked = fake.calls();
    assert_eq!(asked, 3, "as typed, with the year, without a year");
    assert_eq!(films_found(&h, "home alone 1990").await.0, one);
    assert_eq!(films_found(&h, "home alone").await.0, both);
    assert_eq!(fake.calls(), asked);
}

/// A year at the end does not add tries, and each one counts for the limit.
#[tokio::test]
async fn online_search_with_a_year_keeps_to_the_retry_limit() {
    let (h, fake) = films_env(DEFAULT_ONLINE_POLICY).await;
    let (found, _) = films_found(&h, "zeta eta theta iota kappa 1990").await;
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(fake.calls(), 1 + crate::online::MAX_RETRIES as i64);
    assert_eq!(
        fake.queries()[..3],
        [
            "zeta eta theta iota kappa 1990",
            "zeta eta theta iota kappa",
            "zeta eta theta iota kappa"
        ]
    );

    let one_a_minute = OnlinePolicy {
        users_allowed: true,
        per_minute: 1,
    };
    let (h, fake) = films_env(one_a_minute).await;
    let (found, _) = films_found(&h, "home alone 1990").await;
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(fake.calls(), 1);
}

#[test]
fn a_year_is_read_only_after_a_title() {
    let now = Timestamp::parse_rfc3339("2026-12-23T00:00:00Z").expect("time");
    for (query, want) in [
        ("home alone 1990", Some(("home alone", 1990))),
        ("Home Alone (1990) ", Some(("Home Alone", 1990))),
        ("Home Alone[1990]", Some(("Home Alone", 1990))),
        ("Home Alone, 1990", Some(("Home Alone", 1990))),
        ("1917 2019", Some(("1917", 2019))),
        ("roundhay 1870", Some(("roundhay", 1870))),
        ("roundhay 1869", None),
        ("next film 2027", Some(("next film", 2027))),
        ("next film 2028", None),
        ("blade runner 2049", None),
        ("2001 a space odyssey", None),
        ("1917", None),
        ("(1990)", None),
        ("home alone1990", None),
        ("apollo 13", None),
        ("", None),
    ] {
        assert_eq!(
            crate::normalize::trailing_year(query, now),
            want,
            "{query:?}"
        );
    }
}

/// A cached answer is used only while every title in it has its row. Without
/// one the provider is asked again, once, and that takes the user's quota; a
/// repeat of the search takes none.
#[tokio::test]
async fn a_cached_answer_whose_title_is_gone_asks_the_provider_again() {
    let policy = Arc::new(Mutex::new(OnlinePolicy {
        users_allowed: true,
        per_minute: 2,
    }));
    let (h, fake) = slime_env(Arc::new(Grants::default()), policy).await;
    let search = || async {
        let reply = h
            .do_request(Method::GET, &online_url(SLIME), Some(("bob", false)))
            .await;
        (reply.status, reply.json())
    };
    let gone = |id: String| async {
        let deleted = h.env.store.delete_title_metadata(&[id]).await;
        assert_eq!(deleted.expect("delete").deleted, 1);
    };
    let id_of = |body: &serde_json::Value| s(body["items"][0]["id"].as_str().expect("id"));

    let (_, first) = search().await;
    let (_, repeat) = search().await;
    assert_eq!(repeat["items"], first["items"]);
    assert_eq!(repeat["providers"][0]["cached"], true, "{repeat}");
    assert_eq!(fake.calls(), 1);

    gone(id_of(&first)).await;
    let (status, again) = search().await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["items"][0]["title"], SLIME, "{again}");
    assert_eq!(again["providers"][0]["cached"], false, "{again}");
    assert_eq!(fake.calls(), 2);
    let (status, _) = search().await;
    assert_eq!((status, fake.calls()), (200, 2), "a repeat is free");

    // Both requests of the minute are used, so no provider call goes out.
    gone(id_of(&again)).await;
    let (status, _) = search().await;
    assert_eq!((status, fake.calls()), (429, 2));
}

// --- the title sweep ---------------------------------------------------------

/// Provider data older than the max age is fetched again when a library holds
/// it and deleted otherwise (TMDB terms, section 1.C).
#[tokio::test]
async fn sweep_titles() {
    let e = new_env().await;
    let stub = kownip_mocks::tmdb::Server::start(Vec::new()).await;
    let client = moss_metadata::tmdb::new_client("stub", stub.url()).expect("client");
    let dir = tempfile::tempdir().expect("tempdir");
    let service = moss_metadata::Service::new(
        Arc::clone(&e.store) as Arc<dyn moss_metadata::Store>,
        vec![Arc::new(client) as Arc<dyn moss_metadata::Provider>],
        moss_metadata::ServiceConfig {
            data_dir: dir.path().to_string_lossy().into_owned(),
            ..moss_metadata::ServiceConfig::default()
        },
    )
    .expect("service");

    let films = e.library("Films", KIND_MOVIES).await;
    let movie = e.unmatched_movie(&films, "Amelie", 2001).await;
    let cancel = tokio_util::sync::CancellationToken::new();
    let (outcome, error) = service.refresh_movie(&movie.id, &cancel).await;
    assert_eq!(outcome, Some(moss_metadata::Outcome::Matched));
    assert!(
        error.is_none(),
        "refresh movie: {:?}",
        error.map(|e| e.to_string())
    );

    let disc = e
        .title_row(TitleMetadata {
            provider_id: s("693134"),
            title: s("Dune: Part Two"),
            year: 2024,
            ..TitleMetadata::default()
        })
        .await;
    let fresh = e
        .title_row(TitleMetadata {
            provider_id: s("841"),
            title: s("Dune"),
            year: 1984,
            ..TitleMetadata::default()
        })
        .await;
    let old = Timestamp::now().sub(200 * DAY).0;
    e.db.query("UPDATE titles_metadata SET fetched_at = ? WHERE id <> ?")
        .bind(old)
        .bind(fresh.clone())
        .execute(e.db.db())
        .await
        .expect("age rows");

    let result = service
        .sweep_titles(150 * DAY, &cancel)
        .await
        .expect("sweep");
    assert_eq!(
        (result.refreshed, result.deleted, result.failed),
        (1, 1, 0),
        "sweep = {result:?}"
    );
    assert!(
        matches!(
            e.store.get_title_metadata(&disc).await,
            Err(moss_catalog::Error::NotFound)
        ),
        "expired discovery row, want deleted"
    );
    e.store
        .get_title_metadata(&fresh)
        .await
        .expect("fresh discovery row");
    let row = e
        .store
        .title_metadata_by_provider("tmdb", "194")
        .await
        .expect("linked row");
    assert!(
        row.fetched_at >= Timestamp::now().sub(HOUR),
        "linked row after sweep = {row:?}; want fetched again"
    );
    // The deleted row has left the index too.
    let page = e.search(Query::text("part two")).await;
    assert!(
        page.hits.is_empty(),
        "deleted row still searchable: {:?}",
        page.hits
    );
    // A max age beyond TMDB's limit is capped.
    e.db.query("UPDATE titles_metadata SET fetched_at = ? WHERE id = ?")
        .bind(old)
        .bind(fresh.clone())
        .execute(e.db.db())
        .await
        .expect("age row");
    let result = service
        .sweep_titles(365 * DAY, &cancel)
        .await
        .expect("sweep");
    assert_eq!(
        result.deleted, 1,
        "sweep with a year's max age = {result:?}; want the 200-day-old row deleted"
    );
}

// --- metadata refresh --------------------------------------------------------

const _: () = {
    // The store's own helpers the tests above use, so a rename is caught here.
    let _ = StatusCode::OK;
    let _ = std::mem::size_of::<Store>();
};

/// The next page starts right after the last row only if its scores read back
/// bit for bit.
#[test]
fn a_cursor_keeps_its_scores_exactly() {
    for rank in [-3.5092435806613254, -14.463379272480811, -7.0, -1e-7, 0.0] {
        let cursor = Cursor {
            rank,
            popularity_rank: rank,
            kind: KIND_MOVIE.to_string(),
            ref_id: "m1".to_string(),
            ..Cursor::default()
        };
        let back = super::http::decode_cursor(&super::http::encode_cursor(&cursor));
        assert_eq!(back, Some(cursor));
    }
}

/// A cursor from before moss wrote plain `serde_json`: whole scores without a
/// fraction, and `&` as an escape.
#[test]
fn an_old_cursor_still_decodes() {
    use base64::Engine as _;
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        r#"{"g":0,"t":1,"d":0,"w":0,"y":0,"r":-7,"p":0,"s":"fast \u0026 furious","k":"movie","i":"m1"}"#,
    );
    let cursor = super::http::decode_cursor(&raw).expect("cursor");
    assert_eq!(cursor.rank, -7.0);
    assert_eq!(cursor.sort_title, "fast & furious");
}

// --- GET /api/v1/metadata/{id}/details ---------------------------------------

/// A provider that describes one series ("1396") and one film ("438631").
fn details_provider() -> moss_metadata::testing::FakeProvider {
    use moss_metadata::{EpisodeInfo, ImageRef, MovieInfo, SeasonInfo, SeriesInfo};
    let image = |url: &str, width: i64| ImageRef {
        url: s(url),
        width,
        ..ImageRef::default()
    };
    let credit =
        |kind: &str, name: &str, department: &str, order: Option<i64>| moss_catalog::Credit {
            provider: s("tmdb"),
            provider_id: s(name),
            name: s(name),
            kind: s(kind),
            department: s(department),
            order,
            profile_url: s("https://img.example/face.jpg"),
            ..moss_catalog::Credit::default()
        };
    let series = SeriesInfo {
        title: s("Breaking Bad"),
        overview: s("A chemistry teacher turns to crime."),
        genres: vec![s("Drama")],
        networks: vec![s("AMC")],
        other_ids: [(s("imdb"), s("tt0903747"))].into(),
        backdrops: vec![
            image("https://img.example/backdrop.jpg", 1920),
            image("https://img.example/desert.jpg", 1920),
        ],
        credits: Some(vec![
            credit("cast", "Aaron Paul", "Acting", Some(1)),
            credit("cast", "Bryan Cranston", "Acting", Some(0)),
            credit("crew", "Dave Porter", "Sound", None),
            credit("crew", "Vince Gilligan", "Directing", None),
        ]),
        seasons: vec![SeasonInfo {
            number: 1,
            title: s("Season 1"),
            air_date: s("2008-01-20"),
            episode_count: 7,
            ..SeasonInfo::default()
        }],
        ..SeriesInfo::default()
    };
    let film = MovieInfo {
        title: s("Dune"),
        runtime_s: 9360,
        ..MovieInfo::default()
    };
    let first_season = SeasonInfo {
        number: 1,
        title: s("Season 1"),
        episodes: vec![
            EpisodeInfo {
                number: 1,
                title: s("Pilot"),
                overview: s("Walter White learns that he is ill."),
                air_date: s("2008-01-20"),
                runtime_s: 3480,
                stills: vec![image("https://img.example/small.jpg", 300)],
                large_stills: vec![image("https://img.example/large.jpg", 1920)],
                ..EpisodeInfo::default()
            },
            EpisodeInfo {
                number: 2,
                ..EpisodeInfo::default()
            },
        ],
        ..SeasonInfo::default()
    };
    moss_metadata::testing::FakeProvider {
        name: s("tmdb"),
        series: [(s("1396"), series)].into(),
        movies: [(s("438631"), film)].into(),
        seasons: [((s("1396"), 1), first_season)].into(),
        ..moss_metadata::testing::FakeProvider::default()
    }
}

/// A row as a search stores it: not detailed.
async fn search_row(h: &HttpEnv, kind: &str, provider_id: &str, title: &str) -> String {
    let mut row = TitleMetadata {
        kind: s(kind),
        provider: s("tmdb"),
        provider_id: s(provider_id),
        title: s(title),
        ..TitleMetadata::default()
    };
    let store = &h.env.store;
    store.upsert_title_metadata(&mut row).await.expect("row");
    row.id
}

/// Serves details from `provider` through the real metadata service.
fn serve_details(
    h: &mut HttpEnv,
    provider: moss_metadata::testing::FakeProvider,
    policy: &Arc<Mutex<OnlinePolicy>>,
    now: &Arc<Mutex<Timestamp>>,
) {
    let service = moss_metadata::Service::new(
        Arc::clone(&h.env.store) as Arc<dyn moss_metadata::Store>,
        vec![Arc::new(provider) as Arc<dyn moss_metadata::Provider>],
        moss_metadata::ServiceConfig::default(),
    )
    .expect("service");
    let (policy, now) = (Arc::clone(policy), Arc::clone(now));
    let online = Online::new(
        Arc::clone(&h.env.index),
        Arc::clone(&h.env.store) as Arc<dyn OnlineStore>,
        vec![Arc::new(FakeProvider::new(&[])) as Arc<dyn OnlineProvider>],
        Some(Box::new(move || policy.lock().expect("policy").clone())),
    )
    .with_clock(Box::new(move || *now.lock().expect("now")))
    .with_details(Arc::new(service));
    h.rebuild(Some(Arc::new(online)));
}

async fn details(h: &HttpEnv, id: &str, user: (&str, bool)) -> Reply {
    let target = format!("/api/v1/metadata/{id}/details");
    h.do_request(Method::GET, &target, Some(user)).await
}

#[tokio::test]
async fn title_details_ask_the_provider_and_fill_the_row() {
    let mut h = new_http_env(Arc::new(Grants::default())).await;
    let policy = Arc::new(Mutex::new(DEFAULT_ONLINE_POLICY));
    let now = Arc::new(Mutex::new(Timestamp::now()));
    let provider = details_provider();
    let fetches = Arc::clone(&provider.fetches);
    serve_details(&mut h, provider, &policy, &now);
    let show = search_row(&h, KIND_SERIES, "1396", "Breaking Bad").await;
    let film = search_row(&h, KIND_MOVIE, "438631", "Dune").await;
    let admin = ("admin", true);

    let reply = details(&h, &show, admin).await;
    let body = reply.json();
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(body["id"], show);
    assert_eq!(body["detailed"], true);
    assert_eq!(body["overview"], "A chemistry teacher turns to crime.");
    assert_eq!(body["genres"], serde_json::json!(["Drama"]));
    assert_eq!(body["backdrop_url"], "https://img.example/backdrop.jpg");
    assert_eq!(
        body["scenes"],
        serde_json::json!([
            "https://img.example/backdrop.jpg",
            "https://img.example/desert.jpg"
        ])
    );
    assert_eq!(body["cast"][0]["name"], "Bryan Cranston");
    assert_eq!(
        body["cast"][0]["profile_url"],
        "https://img.example/face.jpg"
    );
    assert_eq!(body["cast"][1]["name"], "Aaron Paul");
    assert_eq!(body["crew"][0]["name"], "Vince Gilligan");
    assert_eq!(
        body["external_ids"],
        serde_json::json!({"imdb": "tt0903747", "tmdb": "1396"})
    );
    assert_eq!(
        body["seasons"],
        serde_json::json!([{"number": 1, "name": "Season 1", "air_date": "2008-01-20", "episode_count": 7}])
    );

    // The stored row is detailed now, so the plain read has it too.
    let target = format!("/api/v1/metadata/{show}");
    let stored = h.do_request(Method::GET, &target, Some(admin)).await.json();
    assert_eq!(stored["overview"], body["overview"]);
    assert_eq!(stored["detailed"], true);

    let reply = details(&h, &film, admin).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["runtime_s"], 9360);
    assert_eq!(reply.json()["cast"], serde_json::json!([]));
    assert!(reply.json().get("seasons").is_none(), "{}", reply.text());

    // The answer is reused for 10 minutes.
    assert_eq!(*fetches.lock().expect("fetches"), ["1396", "438631"]);
    let again = details(&h, &show, admin).await.json();
    assert_eq!(again["cast"], body["cast"]);
    assert_eq!(fetches.lock().expect("fetches").len(), 2);
    let later = now.lock().expect("now").add(Duration(11 * HOUR.0 / 60));
    *now.lock().expect("now") = later;
    assert_eq!(details(&h, &show, admin).await.status, 200);
    assert_eq!(fetches.lock().expect("fetches").len(), 3);
}

#[tokio::test]
async fn title_details_name_no_hidden_library() {
    let grants = Arc::new(Grants::default());
    grants.set("bob", Some(Vec::new()));
    let mut h = new_http_env(grants).await;
    let policy = Arc::new(Mutex::new(DEFAULT_ONLINE_POLICY));
    let now = Arc::new(Mutex::new(Timestamp::now()));
    serve_details(&mut h, details_provider(), &policy, &now);
    let hidden = h.library("Hidden", KIND_MOVIES).await;
    let owned = h.movie(&hidden, "Dune", 2021, MovieUpdate::default()).await;
    let film = search_row(&h, KIND_MOVIE, "438631", "Dune").await;
    h.link(OWNER_MOVIE, &owned.id, &film).await;

    // The administrator's answer is cached; what it links to is not.
    let seen = details(&h, &film, ("admin", true)).await;
    assert_eq!(seen.json()["library_items"][0]["library_id"], hidden.id);
    let reply = details(&h, &film, ("bob", false)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["library_items"], serde_json::json!([]));
    assert!(!reply.text().contains(&hidden.id), "{}", reply.text());
    assert!(!reply.text().contains(&owned.id), "{}", reply.text());
}

#[tokio::test]
async fn title_details_report_a_provider_failure() {
    let mut h = new_http_env(Arc::new(Grants::default())).await;
    let policy = Arc::new(Mutex::new(DEFAULT_ONLINE_POLICY));
    let now = Arc::new(Mutex::new(Timestamp::now()));
    let film = search_row(&h, KIND_MOVIE, "438631", "Dune").await;
    let season = search_row(&h, "season", "1396/s1", "Season 1").await;
    let admin = ("admin", true);

    let mut provider = details_provider();
    provider.unavailable = true;
    serve_details(&mut h, provider, &policy, &now);
    let reply = details(&h, &film, admin).await;
    assert_eq!(reply.status, 502, "{}", reply.text());
    assert_eq!(reply.error_code(), "provider_error");
    let target = format!("/api/v1/metadata/{film}");
    let stored = h.do_request(Method::GET, &target, Some(admin)).await;
    assert_eq!(stored.json()["detailed"], false, "{}", stored.text());

    let mut provider = details_provider();
    provider.not_configured = true;
    serve_details(&mut h, provider, &policy, &now);
    let reply = details(&h, &film, admin).await;
    assert_eq!(reply.status, 503, "{}", reply.text());
    assert_eq!(reply.error_code(), "no_providers");

    // A season has no details of its own, and the failures were not kept.
    let provider = details_provider();
    let fetches = Arc::clone(&provider.fetches);
    serve_details(&mut h, provider, &policy, &now);
    for id in [season.as_str(), "missing"] {
        assert_eq!(details(&h, id, admin).await.status, 404, "{id}");
    }
    assert!(fetches.lock().expect("fetches").is_empty());
    assert_eq!(details(&h, &film, admin).await.status, 200);
}

#[tokio::test]
async fn title_details_follow_the_online_search_policy() {
    let grants = Arc::new(Grants::default());
    grants.set("bob", Some(Vec::new()));
    let mut h = new_http_env(grants).await;
    let policy = Arc::new(Mutex::new(OnlinePolicy {
        users_allowed: true,
        per_minute: 1,
    }));
    let now = Arc::new(Mutex::new(Timestamp::now()));
    serve_details(&mut h, details_provider(), &policy, &now);
    let show = search_row(&h, KIND_SERIES, "1396", "Breaking Bad").await;
    let film = search_row(&h, KIND_MOVIE, "438631", "Dune").await;
    let bob = ("bob", false);

    assert_eq!(details(&h, &show, bob).await.status, 200);
    let limited = details(&h, &film, bob).await;
    assert_eq!(limited.status, 429, "{}", limited.text());
    assert_eq!(limited.error_code(), "rate_limited");
    assert!(!limited.header("Retry-After").is_empty());
    assert_eq!(details(&h, &show, bob).await.status, 200, "cached");
    // Details do not use up the searches.
    let search = "/api/v1/search/online?q=dune";
    let reply = h.do_request(Method::GET, search, Some(bob)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    policy.lock().expect("policy").users_allowed = false;
    let refused = details(&h, &show, bob).await;
    assert_eq!(refused.status, 403, "{}", refused.text());
    assert_eq!(refused.error_code(), "online_search_disabled");
    assert_eq!(details(&h, &show, ("admin", true)).await.status, 200);
}

async fn season(h: &HttpEnv, id: &str, number: &str, user: (&str, bool)) -> Reply {
    let target = format!("/api/v1/metadata/{id}/seasons/{number}");
    h.do_request(Method::GET, &target, Some(user)).await
}

#[tokio::test]
async fn a_season_of_a_title_lists_its_episodes() {
    let mut h = new_http_env(Arc::new(Grants::default())).await;
    let policy = Arc::new(Mutex::new(DEFAULT_ONLINE_POLICY));
    let now = Arc::new(Mutex::new(Timestamp::now()));
    serve_details(&mut h, details_provider(), &policy, &now);
    let show = search_row(&h, KIND_SERIES, "1396", "Breaking Bad").await;
    let film = search_row(&h, KIND_MOVIE, "438631", "Dune").await;
    let admin = ("admin", true);

    let reply = season(&h, &show, "1", admin).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json(),
        serde_json::json!({
            "number": 1,
            "name": "Season 1",
            "episode_count": 2,
            "episodes": [
                {
                    "number": 1,
                    "name": "Pilot",
                    "overview": "Walter White learns that he is ill.",
                    "air_date": "2008-01-20",
                    "runtime_s": 3480,
                    "still_url": "https://img.example/large.jpg",
                },
                {"number": 2},
            ],
        })
    );
    for (id, number) in [(&show, "9"), (&show, "-1"), (&show, "one"), (&film, "1")] {
        let reply = season(&h, id, number, admin).await;
        assert_eq!(reply.status, 404, "{number}: {}", reply.text());
    }

    for (status, not_configured) in [(503, true), (502, false)] {
        let mut provider = details_provider();
        provider.not_configured = not_configured;
        provider.unavailable = !not_configured;
        serve_details(&mut h, provider, &policy, &now);
        assert_eq!(season(&h, &show, "1", admin).await.status, status);
    }
}

/// Opening a title asks for its details and a season. Looking through the
/// seasons of one does not keep the person from the next title.
#[tokio::test]
async fn seasons_do_not_use_up_the_titles_a_user_may_open() {
    let mut h = new_http_env(Arc::new(Grants::default())).await;
    let policy = Arc::new(Mutex::new(OnlinePolicy {
        users_allowed: true,
        per_minute: 1,
    }));
    let now = Arc::new(Mutex::new(Timestamp::now()));
    let mut provider = details_provider();
    let first = provider.seasons[&(s("1396"), 1)].clone();
    for number in 2..=4 {
        provider.seasons.insert((s("1396"), number), first.clone());
    }
    serve_details(&mut h, provider, &policy, &now);
    let show = search_row(&h, KIND_SERIES, "1396", "Breaking Bad").await;
    let bob = ("bob", false);

    for number in ["1", "2", "3", "1"] {
        let reply = season(&h, &show, number, bob).await;
        assert_eq!(reply.status, 200, "{number}: {}", reply.text());
    }
    let limited = season(&h, &show, "4", bob).await;
    assert_eq!(limited.status, 429, "{}", limited.text());
    assert_eq!(details(&h, &show, bob).await.status, 200);

    policy.lock().expect("policy").users_allowed = false;
    let refused = season(&h, &show, "1", bob).await;
    assert_eq!(refused.error_code(), "online_search_disabled");
}

// --- the title list's `q` ----------------------------------------------------

/// The titles of `GET /api/v1/titles` for `user`, every page of it, and the
/// `total` each page carries.
async fn title_pages(e: &HttpEnv, user: &str, query: &str) -> (Vec<Vec<String>>, i64) {
    let mut pages = Vec::new();
    let mut cursor = String::new();
    loop {
        let body = e
            .get(
                &format!("/api/v1/titles?total=true&{query}{cursor}"),
                Some((user, false)),
            )
            .await;
        pages.push(
            body.items()
                .iter()
                .map(|t| t["title"].as_str().expect("title").to_string())
                .collect(),
        );
        match body.next_cursor() {
            Some(next) => cursor = format!("&cursor={next}"),
            None => return (pages, body.body["total"].as_i64().expect("total")),
        }
    }
}

/// `q` on the title list reads the whole library, not the page a client has:
/// it pages, counts and sorts the matches, and combines with the filters.
#[tokio::test]
async fn the_title_list_searches_a_whole_library() {
    let grants = Arc::new(Grants::default());
    let e = new_http_env(Arc::clone(&grants)).await;
    let films = e.library("Films", KIND_MOVIES).await;
    let hidden = e.library("Hidden", KIND_MOVIES).await;
    grants.set("viewer", Some(vec![films.id.clone()]));

    for n in 0..60 {
        e.movie(
            &films,
            &format!("Filler {n:02}"),
            2000,
            MovieUpdate::default(),
        )
        .await;
    }
    let drama = |release_date: &str| MovieUpdate {
        genres: vec!["Drama".to_string()],
        release_date: release_date.to_string(),
        ..MovieUpdate::default()
    };
    let one = e
        .movie(&films, "Zorro One", 2003, drama("2003-01-01"))
        .await;
    e.movie(&films, "Zorro Two", 2001, drama("2001-01-01"))
        .await;
    let three = e
        .movie(&films, "Zorro Three", 2002, MovieUpdate::default())
        .await;
    e.movie(&films, "Zoé 100%", 2005, MovieUpdate::default())
        .await;
    e.movie(&hidden, "Zorro Hidden", 2004, MovieUpdate::default())
        .await;
    let db = &e.env.db;
    moss_catalog::testing::insert_collection(db, "c1", &films.id, "1", "Zorro", "").await;
    for movie in [&one, &three] {
        moss_catalog::testing::link_collection(db, &movie.id, "c1").await;
    }
    let list = format!("library_id={}&sort=title", films.id);

    // The first page of the library holds no match.
    let first = e
        .get(
            &format!("/api/v1/titles?{list}&limit=50"),
            Some(("viewer", false)),
        )
        .await;
    assert!(first
        .items()
        .iter()
        .all(|t| t["title"].as_str().unwrap().starts_with("Filler")));

    // The pages and the total cover only the matches.
    let (pages, total) = title_pages(&e, "viewer", &format!("{list}&limit=2&q=zorro")).await;
    assert_eq!(pages, [vec!["Zorro One", "Zorro Three"], vec!["Zorro Two"]]);
    assert_eq!(total, 3);
    let offset = e
        .get(
            &format!("/api/v1/titles?{list}&offset=1&limit=1&q=zorro"),
            Some(("viewer", false)),
        )
        .await;
    assert_eq!(offset.items()[0]["title"], "Zorro Three");

    // With the other filters and another sort.
    for (query, want) in [
        ("q=zorro&genre=Drama", vec!["Zorro One", "Zorro Two"]),
        ("q=zorro&collection_id=c1", vec!["Zorro One", "Zorro Three"]),
        ("q=zorro&genre=Drama&collection_id=c1", vec!["Zorro One"]),
        ("q=zorro&year=2002", vec!["Zorro Three"]),
        ("q=zorro&kind=series", vec![]),
        ("q=ZORRO%20t", vec!["Zorro Three", "Zorro Two"]),
        ("q=zoe", vec!["Zoé 100%"]),
        ("q=ZO%C3%89", vec!["Zoé 100%"]),
        // Wildcards of LIKE, FTS5 and tsquery are not wildcards here.
        ("q=100%25", vec!["Zoé 100%"]),
        ("q=%25", vec![]),
        ("q=_orro", vec![]),
        ("q=z%25rro", vec![]),
        ("q=*", vec![]),
        ("q=%22zorro", vec!["Zorro One", "Zorro Three", "Zorro Two"]),
        ("q=zorro%20OR%20filler", vec![]),
    ] {
        let (pages, total) = title_pages(&e, "viewer", &format!("{list}&{query}")).await;
        assert_eq!(pages.concat(), want, "{query}");
        assert_eq!(total, want.len() as i64, "{query}");
    }
    let (newest, _) = title_pages(
        &e,
        "viewer",
        &format!(
            "library_id={}&sort=release_desc&genre=Drama&limit=1&q=zorro",
            films.id
        ),
    )
    .await;
    assert_eq!(newest, [["Zorro One"], ["Zorro Two"]]);

    // A library the user may not see matches nothing, and is not counted.
    let secret = format!("library_id={}&q=zorro", hidden.id);
    let (pages, total) = title_pages(&e, "viewer", &secret).await;
    assert_eq!((pages.concat().len(), total), (0, 0));
    grants.set("other", Some(vec![hidden.id.clone()]));
    let (pages, _) = title_pages(&e, "other", &secret).await;
    assert_eq!(pages.concat(), ["Zorro Hidden"]);

    // Each search has a tag of its own.
    let mut tags = Vec::new();
    for q in ["zorro", "zoe"] {
        let reply = e
            .do_request(
                Method::GET,
                &format!("/api/v1/titles?{list}&q={q}"),
                Some(("viewer", false)),
            )
            .await;
        tags.push(reply.header("etag"));
    }
    assert!(!tags[0].is_empty());
    assert_ne!(tags[0], tags[1]);
}

/// A movie or series that a library holds carries its badges, with what the
/// caller watched. A caller who may not see the library gets no hit, and an
/// episode has no badges.
#[tokio::test]
async fn search_hits_carry_the_badges_of_the_caller() {
    let grants = Arc::new(Grants::default());
    let h = new_http_env(Arc::clone(&grants)).await;
    let films = h.library("Films", KIND_MOVIES).await;
    let shows = h.library("Shows", KIND_SHOWS).await;
    let rated = MovieUpdate {
        content_rating: "PG-13".to_string(),
        ..MovieUpdate::default()
    };
    h.movie(&films, "Harbor Lights", 2020, rated).await;
    let (_, episodes) = h
        .series(
            &shows,
            "Harbor Watch",
            2021,
            &["Harbor One", "Harbor Two", "Three"],
        )
        .await;
    let db = h.env.store.db();
    db.query("UPDATE episodes SET has_file = TRUE")
        .execute(db)
        .await
        .expect("files");
    db.query(
        "INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, watched, updated_at) \
         VALUES ('ann', 'episode', ?, 1, 1, TRUE, 1)",
    )
    .bind(episodes[0].id.clone())
    .execute(db)
    .await
    .expect("watched");
    for user in ["ann", "bob"] {
        grants.set(user, Some(vec![films.id.clone(), shows.id.clone()]));
    }
    grants.set("cat", Some(vec![films.id.clone()]));

    for (user, unwatched) in [("ann", Some(2)), ("bob", Some(3)), ("cat", None)] {
        let found = h.get("/api/v1/search?q=harbor", Some((user, false))).await;
        let of = |kind: &str| found.items().iter().find(|item| item["kind"] == kind);
        let film = of("movie").expect("the film");
        assert_eq!(film["content_rating"], "PG-13");
        assert!(film["badges"].is_object(), "{film}");
        assert!(film["badges"].get("unwatched").is_none(), "{film}");
        assert_eq!(film["user_state"], serde_json::json!({"watched": false}));
        assert_eq!(
            of("series").map(|series| series["badges"]["unwatched"].as_i64()),
            unwatched.map(Some),
            "{user}"
        );
        assert_eq!(
            of("series").map(|series| series["user_state"]["watched"].as_bool()),
            unwatched.map(|_| Some(false)),
            "{user}"
        );
        assert!(of("episode").is_none_or(
            |episode| episode.get("badges").is_none() && episode.get("user_state").is_none()
        ));
    }
}
