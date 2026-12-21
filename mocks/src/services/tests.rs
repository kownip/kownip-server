//! The mocks on one server: scenario switches, the control routes, a run
//! that repeats, and an NZB from the indexer downloaded by SABnzbd. Downloads
//! run on a manual clock (see `sabnzbd::clock`); router-only tests use
//! paused tokio time, so the indexer's latency costs nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Body;
use http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use super::*;
use crate::sabnzbd::{JobState, MediaFile};

/// Newest release date of every test indexer, so dates repeat too.
const ANCHOR: i64 = 1_766_000_000;
const SINTEL: u32 = 45745;
const PIONEER_TVDB: u32 = 266_268;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/media/two-audio.mp4")
}

fn titles() -> Vec<IndexerTitle> {
    vec![
        IndexerTitle::movie("Sintel", 2010, SINTEL).with_runtime(15),
        IndexerTitle::show("Pioneer One", 2010, PIONEER_TVDB, &[(1, 3)]).with_runtime(30),
    ]
}

/// Mocks on `scenario` with a manual clock, writing into `dir/complete`;
/// Sintel is a file of its own, everything else gets the fixture.
fn setup(dir: &Path, scenario: Scenario, seed: u64) -> Setup {
    let sintel = dir.join("sintel.mp4");
    std::fs::copy(fixture(), &sintel).unwrap();
    let media = MediaSource::new(fixture()).with(MediaFile::film("Sintel", Some(2010), sintel));
    let mut setup = Setup::new(dir.join("complete"), media);
    setup.titles = titles();
    setup.seed = seed;
    setup.anchor = Some(ANCHOR);
    setup.clock = Clock::manual();
    setup.scenario = scenario;
    setup
}

/// Sends one request through the router; the status, the body and the
/// `Retry-After` header.
async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: &str,
) -> (StatusCode, String, Option<String>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("host", "mocks.test")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let retry_after = response
        .headers()
        .get(http::header::RETRY_AFTER)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        String::from_utf8(bytes.to_vec()).unwrap(),
        retry_after,
    )
}

fn search_uri() -> String {
    format!("/newznab/api?t=movie&tmdbid={SINTEL}&apikey={DEFAULT_API_KEY}")
}

/// The links of a search answer's items, in order.
fn links(xml: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
    doc.descendants()
        .filter(|n| n.has_tag_name("item"))
        .filter_map(|item| {
            item.children()
                .find(|c| c.has_tag_name("link"))
                .and_then(|l| l.text())
                .map(str::to_string)
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn switching_to_rate_limited_makes_the_indexer_answer_429() {
    let dir = tempfile::tempdir().unwrap();
    let mocks = Mocks::new(setup(dir.path(), Scenario::happy(), 1));
    let app = mocks.router();
    for _ in 0..4 {
        let (status, body, _) = send(&app, "GET", &search_uri(), "").await;
        assert_eq!(status, StatusCode::OK);
        assert!(!links(&body).is_empty(), "{body}");
    }

    let (status, body, _) = send(&app, "PUT", "/__mocks/scenario", "rate-limited").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(state["scenario"]["name"], "rate-limited");
    assert_eq!(state["indexer"]["behaviour"]["rate_limit"]["calls"], 3);

    // The windows start again at the switch: three calls pass, the fourth
    // in the same minute is refused.
    for _ in 0..3 {
        let (status, _, _) = send(&app, "GET", &search_uri(), "").await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, _, retry_after) = send(&app, "GET", &search_uri(), "").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(retry_after.as_deref(), Some("60"));
    assert_eq!(mocks.indexer().counters().rate_limited, 1);

    // Back to happy: the very next search is answered.
    let (status, _, _) = send(&app, "PUT", "/__mocks/scenario", "happy").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&app, "GET", &search_uri(), "").await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test(start_paused = true)]
async fn switching_to_empty_empties_the_next_search() {
    let dir = tempfile::tempdir().unwrap();
    let mocks = Mocks::new(setup(dir.path(), Scenario::happy(), 1));
    let app = mocks.router();
    let (_, body, _) = send(&app, "GET", &search_uri(), "").await;
    assert!(!links(&body).is_empty());
    let (status, _, _) = send(&app, "PUT", "/__mocks/scenario", "empty").await;
    assert_eq!(status, StatusCode::OK);
    let (_, body, _) = send(&app, "GET", &search_uri(), "").await;
    assert!(links(&body).is_empty(), "{body}");
}

#[tokio::test(start_paused = true)]
async fn a_bad_scenario_is_refused_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mocks = Mocks::new(setup(dir.path(), Scenario::happy(), 1));
    let app = mocks.router();

    let (status, body, _) = send(&app, "PUT", "/__mocks/scenario", "sunny").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("sunny") && body.contains("rate-limited"),
        "{body}"
    );

    let (status, body, _) = send(
        &app,
        "PUT",
        "/__mocks/scenario",
        "[indexer]\nlatency_ms = 5\nsurprise = true\n",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("surprise"), "{body}");
    assert_eq!(mocks.scenario().name, "happy");
    assert_eq!(mocks.indexer().behaviour(), IndexerBehaviour::default());

    let (status, body, _) = send(
        &app,
        "PUT",
        "/__mocks/scenario",
        "description = \"mine\"\n[indexer]\nlatency_ms = 5\n",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mocks.scenario().name, "custom");
    assert_eq!(mocks.indexer().behaviour().latency_ms, 5);
}

#[tokio::test(start_paused = true)]
async fn scripted_outcomes_queue_through_the_control_route() {
    let dir = tempfile::tempdir().unwrap();
    let mocks = Mocks::new(setup(dir.path(), Scenario::happy(), 1));
    let app = mocks.router();
    for (body, want) in [
        (
            r#"{"outcome": "corrupt", "kind": "wrong_extension"}"#,
            Outcome::Corrupt(CorruptKind::WrongExtension),
        ),
        (
            r#"{"outcome": "fail", "failure": "not_on_server"}"#,
            Outcome::Fail(Failure::NotOnServer),
        ),
        (
            r#"{"outcome": "stall", "at": 0.25, "lasts_secs": 30}"#,
            Outcome::Stall(Stall {
                at: 0.25,
                lasts: Some(Duration::from_secs(30)),
            }),
        ),
        (
            r#"{"outcome": "stall"}"#,
            Outcome::Stall(Stall {
                at: 0.5,
                lasts: None,
            }),
        ),
        (r#"{"outcome": "ok"}"#, Outcome::Ok),
    ] {
        let (status, answer, _) = send(&app, "POST", "/__mocks/downloads/next", body).await;
        assert_eq!(status, StatusCode::OK, "{body}: {answer}");
        assert_eq!(
            mocks.sabnzbd().scripted().await.last(),
            Some(&want),
            "{body}"
        );
    }
    assert_eq!(mocks.sabnzbd().scripted().await.len(), 5);
    for bad in [
        r#"{"outcome": "explode"}"#,
        r#"{"outcome": "corrupt", "kind": "Truncated"}"#,
        "not json",
    ] {
        let (status, _, _) = send(&app, "POST", "/__mocks/downloads/next", bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(mocks.sabnzbd().scripted().await.len(), 5);
    let (_, state, _) = send(&app, "GET", "/__mocks/state", "").await;
    let state: Value = serde_json::from_str(&state).unwrap();
    assert_eq!(state["downloads"]["scripted"].as_array().unwrap().len(), 5);
    assert_eq!(state["seed"], 1);
}

/// A client of the running mocks.
struct Client {
    http: reqwest::Client,
    url: String,
}

impl Client {
    fn new(running: &RunningMocks) -> Client {
        Client {
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            url: running.url().to_string(),
        }
    }

    async fn get(&self, path_and_query: &str) -> String {
        let r = self
            .http
            .get(format!("{}{path_and_query}", self.url))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success(), "{path_and_query}: {}", r.status());
        r.text().await.unwrap()
    }

    async fn sab(&self, params: &[(&str, &str)]) -> Value {
        let mut query = vec![("apikey", DEFAULT_API_KEY), ("output", "json")];
        query.extend_from_slice(params);
        let r = self
            .http
            .get(format!("{}/sabnzbd/api", self.url))
            .query(&query)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    /// Adds `link` by URL; the job's id.
    async fn add(&self, link: &str) -> String {
        let answer = self
            .sab(&[("mode", "addurl"), ("name", link), ("cat", "movies")])
            .await;
        assert_eq!(answer["status"], true, "{answer}");
        answer["nzo_ids"][0].as_str().unwrap().to_string()
    }

    async fn put_scenario(&self, body: &str) -> Value {
        let r = self
            .http
            .put(format!("{}/__mocks/scenario", self.url))
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn state(&self) -> Value {
        serde_json::from_str(&self.get("/__mocks/state").await).unwrap()
    }
}

#[tokio::test]
async fn an_nzb_from_the_indexer_downloads_into_the_complete_folder() {
    let dir = tempfile::tempdir().unwrap();
    let running = Mocks::new(setup(dir.path(), Scenario::happy(), 1))
        .start()
        .await;
    let client = Client::new(&running);

    let caps = client.get("/newznab/api?t=caps").await;
    assert!(caps.contains("<caps>"), "{caps}");
    let found = links(&client.get(&search_uri()).await);
    // The plain 1080p BluRay release: not a fake or a sample.
    let release = running
        .indexer()
        .releases()
        .iter()
        .find(|r| r.name.starts_with("Sintel.2010.1080p.BluRay") && r.edge.is_none())
        .unwrap()
        .clone();
    let link = found
        .iter()
        .find(|l| l.contains(&format!("/{}.nzb", release.guid)))
        .unwrap();
    assert!(
        link.starts_with(&format!("{}/newznab/getnzb/", running.url())),
        "the link points back at the mocks: {link}"
    );

    let id = client.add(link).await;
    let queue = client.sab(&[("mode", "queue")]).await;
    assert_eq!(
        queue["queue"]["slots"][0]["filename"],
        release.name.as_str(),
        "{queue}"
    );

    // 1 s of verify and unpack each after the download at 500 MiB/s.
    running.sabnzbd().clock().advance(Duration::from_secs(60));
    let history = client.sab(&[("mode", "history")]).await;
    let slot = &history["history"]["slots"][0];
    assert_eq!(slot["nzo_id"], id.as_str());
    assert_eq!(slot["status"], "Completed", "{slot}");
    let storage = PathBuf::from(slot["storage"].as_str().unwrap());
    assert_eq!(
        storage,
        dir.path().join("complete/movies").join(&release.name)
    );
    let file = storage.join(format!("{}.mp4", release.name));
    assert_eq!(
        std::fs::read(&file).unwrap(),
        std::fs::read(fixture()).unwrap(),
        "Sintel's own file, under the release's name"
    );
    let state = client.state().await;
    assert_eq!(state["downloads"]["counts"]["completed"], 1);
    assert_eq!(state["indexer"]["counters"]["downloads"], 1);
    assert_eq!(
        state["downloads"]["jobs"][0]["files"][0],
        format!("movies/{0}/{0}.mp4", release.name)
    );
}

#[tokio::test]
async fn switching_to_broken_downloads_makes_the_next_job_go_wrong() {
    let dir = tempfile::tempdir().unwrap();
    let running = Mocks::new(setup(dir.path(), Scenario::happy(), 1))
        .start()
        .await;
    let client = Client::new(&running);
    let found = links(&client.get(&search_uri()).await);

    let first = client.add(&found[0]).await;
    client.put_scenario("broken-downloads").await;
    // Every job added after the switch goes wrong; the one before does not.
    let mut after = Vec::new();
    for link in &found[1..6] {
        after.push(client.add(link).await);
    }
    running.sabnzbd().clock().advance(Duration::from_secs(3600));
    let sab = running.sabnzbd();
    let job = sab.job(&first).await.unwrap();
    assert_eq!((job.outcome, job.state), (Outcome::Ok, JobState::Completed));
    for id in after {
        let job = sab.job(&id).await.unwrap();
        match job.outcome {
            Outcome::Fail(_) => assert_eq!(job.state, JobState::Failed, "{job:?}"),
            Outcome::Corrupt(_) => assert_eq!(job.state, JobState::Completed, "{job:?}"),
            other => panic!("{id} ended {other:?} after the switch"),
        }
    }
}

/// One scripted run: searches, adds, a scripted stall, a scenario switch
/// and clock steps; the job histories seen at each step.
async fn scripted_run(seed: u64) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let mut scenario = Scenario::named("broken-downloads").unwrap();
    scenario.downloads.shares.ok = 3.0;
    scenario.downloads.shares.stall = 2.0;
    scenario.downloads.speed_jitter = 0.5;
    let running = Mocks::new(setup(dir.path(), scenario, seed)).start().await;
    let client = Client::new(&running);
    let mut movie = links(&client.get(&search_uri()).await);
    let shows = links(
        &client
            .get(&format!(
                "/newznab/api?t=tvsearch&tvdbid={PIONEER_TVDB}&apikey={DEFAULT_API_KEY}"
            ))
            .await,
    );
    movie.truncate(5);
    let mut seen = Vec::new();
    let next = client
        .http
        .post(format!("{}/__mocks/downloads/next", client.url))
        .body(r#"{"outcome": "stall", "at": 0.3, "lasts_secs": 120}"#)
        .header("content-type", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(next.status(), 200);
    for link in movie.iter().chain(shows.iter().take(5)) {
        client.add(link).await;
        running.sabnzbd().clock().advance(Duration::from_secs(7));
        seen.push(client.state().await["downloads"]["jobs"].clone());
    }
    client.put_scenario("broken-downloads").await;
    for link in shows.iter().skip(5).take(3) {
        client.add(link).await;
    }
    for _ in 0..10 {
        running.sabnzbd().clock().advance(Duration::from_secs(45));
        seen.push(client.state().await["downloads"]["jobs"].clone());
    }
    seen
}

#[tokio::test]
async fn the_same_seed_gives_the_same_run() {
    let one = scripted_run(7).await;
    let two = scripted_run(7).await;
    assert_eq!(one, two);
    let last = one.last().unwrap().as_array().unwrap();
    assert_eq!(last.len(), 13);
    let outcomes: std::collections::BTreeSet<String> = last
        .iter()
        .map(|j| j["outcome"].to_string().chars().take(8).collect())
        .collect();
    assert!(outcomes.len() > 2, "a varied run: {outcomes:?}");
    assert_ne!(one, scripted_run(8).await, "another seed, another run");
}
