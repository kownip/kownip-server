//! The administration of a title: monitoring, settings, files, history, the
//! searches for it, and its removal.

use serde_json::{json, Value};

use super::market::Shop;
use super::world::World;
use super::{delete, get, patch, post, put, Gate, Report};

const SERIES_SETTINGS: &str = "/api/v1/admin/series/{id}/settings";
const MOVIE_SETTINGS: &str = "/api/v1/admin/movies/{id}/settings";

async fn no_profile(g: &Gate, requests: &[(&'static str, &str)]) {
    for (template, id) in requests {
        let mut request = post(template).p("id", id);
        if template.ends_with("release-search") {
            request = request.json(json!({}));
        }
        g.send(request, 409).await;
    }
}

pub(super) async fn searches() -> Report {
    let mut s = Shop::open().await;
    let w = &mut s.w;
    let g = &w.g;
    let mut market = post("/api/v1/admin/movies/{id}/release-search").p("id", &w.batman);
    let found = g
        .send(market.clone().json(json!({"refresh": true})), 200)
        .await;
    assert!(
        found.json["releases"]
            .as_array()
            .is_some_and(|r| !r.is_empty()),
        "{}",
        found.json
    );
    g.send(market.clone().json(json!({"nope": 1})), 400).await;
    market = post("/api/v1/admin/episodes/{id}/release-search").p("id", &w.episode);
    g.send(market.clone().json(json!({})), 200).await;
    g.send(market.json(json!({"nope": 1})), 400).await;
    // The guide's third episode has no file.
    let episodes = g
        .send(get("/api/v1/series/{id}/episodes").p("id", &w.series), 200)
        .await;
    let missing = episodes.json["items"]
        .as_array()
        .and_then(|items| items.iter().find(|e| e["number"] == 3))
        .and_then(|e| e["id"].as_str())
        .expect("an episode without a file")
        .to_string();
    let grabbed = g
        .send(
            post("/api/v1/admin/episodes/{id}/search").p("id", &missing),
            200,
        )
        .await;
    assert_eq!(grabbed.s("outcome"), "grabbed", "{}", grabbed.json);
    g.send(
        post("/api/v1/admin/episodes/{id}/search").p("id", &w.episode2),
        200,
    )
    .await;
    g.send(
        post("/api/v1/admin/series/{id}/search").p("id", &w.series),
        202,
    )
    .await;
    g.send(
        post("/api/v1/admin/movies/{id}/search").p("id", &w.batman),
        202,
    )
    .await;

    // The history of a search, and a download marked failed from it.
    let history = get("/api/v1/admin/series/{id}/history").p("id", &w.series);
    let rows = g
        .send(
            history.clone().q(&format!("episode_id={missing}&limit=10")),
            200,
        )
        .await;
    let of = |event: &str| -> String {
        let items = rows.json["items"].as_array().expect("items");
        let row = items.iter().find(|r| r["event"] == event);
        row.unwrap_or_else(|| panic!("no {event} in {items:?}"))["id"]
            .as_str()
            .expect("id")
            .to_string()
    };
    g.send(history.q("limit=0"), 400).await;
    let failed = post("/api/v1/admin/history/{id}/failed").p("id", of("grabbed"));
    g.send(failed.clone(), 204).await;
    g.send(failed, 409).await;

    g.send(
        delete("/api/v1/admin/quality-profiles/{id}").p("id", &s.profile),
        204,
    )
    .await;
    no_profile(
        g,
        &[
            ("/api/v1/admin/movies/{id}/search", &w.batman),
            ("/api/v1/admin/series/{id}/search", &w.series),
            ("/api/v1/admin/episodes/{id}/search", &w.episode),
            ("/api/v1/admin/movies/{id}/release-search", &w.batman),
            ("/api/v1/admin/episodes/{id}/release-search", &w.episode),
        ],
    )
    .await;
    s.w.g.report()
}

pub(super) async fn monitoring_and_files() -> Report {
    let w = World::build().await;
    let g = &w.g;
    let monitoring = "/api/v1/admin/series/{id}/monitoring";
    for preset in [
        "all",
        "future",
        "missing",
        "existing",
        "recent",
        "pilot",
        "first_season",
        "last_season",
        "monitor_specials",
        "unmonitor_specials",
        "none",
    ] {
        g.send(
            post(monitoring)
                .p("id", &w.series)
                .json(json!({"preset": preset})),
            200,
        )
        .await;
    }
    g.send(
        post(monitoring)
            .p("id", &w.series)
            .json(json!({"preset": "some"})),
        400,
    )
    .await;
    g.send(get(monitoring).p("id", &w.series), 200).await;
    for (template, id) in [
        ("/api/v1/admin/seasons/{id}", &w.season),
        ("/api/v1/admin/episodes/{id}", &w.episode),
    ] {
        g.send(
            patch(template).p("id", id).json(json!({"monitored": true})),
            200,
        )
        .await;
        g.send(
            patch(template)
                .p("id", id)
                .json(json!({"monitored": "yes"})),
            400,
        )
        .await;
    }
    let many = put("/api/v1/admin/episodes/monitored");
    g.send(
        many.clone()
            .json(json!({"ids": [w.episode, w.episode2], "monitored": false})),
        200,
    )
    .await;
    g.send(many.json(json!({"ids": [], "monitored": false})), 400)
        .await;

    for (template, id) in [(SERIES_SETTINGS, &w.series), (MOVIE_SETTINGS, &w.batman)] {
        g.send(get(template).p("id", id), 200).await;
        let change = patch(template).p("id", id);
        g.send(
            change
                .clone()
                .json(json!({"monitored": true, "tags": ["fast"], "profile_id": null})),
            200,
        )
        .await;
        g.send(change.clone().json(json!({"profile_id": "nope"})), 400)
            .await;
        g.send(get(template).p("id", id), 200).await;
    }
    g.send(get("/api/v1/admin/tags"), 200).await;

    g.send(
        get("/api/v1/admin/series/{id}/files").p("id", &w.series),
        200,
    )
    .await;
    g.send(
        get("/api/v1/admin/movies/{id}/files").p("id", &w.batman),
        200,
    )
    .await;
    let file = patch("/api/v1/admin/files/{id}").p("id", &w.batman_file);
    let facts =
        json!({"quality": "bluray-1080p", "languages": ["English"], "release_group": "GRP"});
    g.send(file.clone().json(facts), 200).await;
    g.send(file.json(json!({"quality": "vhs"})), 400).await;
    let check = "/api/v1/admin/files/{id}/health-check";
    g.send(post(check).p("id", &w.dune_file), 200).await;
    {
        let acquisition = g.env.app.acquisition.as_ref().expect("acquisition is on");
        let _held = acquisition.usenet_health.hold_for_test(&w.dune_file);
        g.send(post(check).p("id", &w.dune_file), 409).await;
    }
    // The stream file with its health and a custom format.
    let format = json!({"name": "Desert", "conditions": [{"type": "title", "pattern": "dune"}]});
    g.send(post("/api/v1/admin/custom-formats").json(format), 201)
        .await;
    let profile = post("/api/v1/admin/quality-profiles").json(super::quality::profile("HD"));
    let profile = g.send(profile, 201).await.s("id");
    let library = put("/api/v1/admin/libraries/{id}/quality-profile").p("id", &w.films);
    g.send(library.json(json!({"profile_id": profile})), 200)
        .await;
    let files = g
        .send(get("/api/v1/admin/movies/{id}/files").p("id", &w.dune), 200)
        .await;
    assert!(
        files.json["items"][0]["health"].is_object(),
        "{}",
        files.json
    );
    let remove = post("/api/v1/admin/files/delete");
    g.send(remove.clone().json(json!({"ids": ["nope"]})), 404)
        .await;
    g.send(remove.clone().json(json!({"ids": []})), 400).await;
    g.send(remove.clone().json(json!({"ids": [w.batman_file]})), 200)
        .await;
    // A folder has taken the place of the file.
    let path = w
        .shows_dir
        .join("Breaking Bad (2008)/Season 01/Breaking Bad - S01E01 - Pilot.mkv");
    std::fs::remove_file(&path).expect("remove");
    std::fs::create_dir(&path).expect("mkdir");
    std::fs::write(path.join("note.txt"), "x").expect("write");
    g.send(remove.clone().json(json!({"ids": [w.episode_file]})), 200)
        .await;
    // The file is gone already.
    let film = get("/api/v1/movies/{id}").p("id", &w.batman_returns);
    let film = g.send(film, 200).await.json["files"][0]["id"].clone();
    std::fs::remove_dir_all(w.films_dir.join("Batman Returns (1992)")).expect("remove");
    g.send(remove.json(json!({"ids": [film]})), 200).await;
    // A title without a file cannot be played.
    let play = post("/api/v1/items/{id}/playback").p("id", &w.batman);
    let body = json!({"profile": super::playback::profile()});
    g.send(play.json(body), 409).await;
    g.send(get("/api/v1/items/{id}/segments").p("id", &w.batman), 409)
        .await;
    let history = get("/api/v1/admin/movies/{id}/history").p("id", &w.batman);
    let rows = g.send(history.clone().q("limit=1"), 200).await;
    assert!(
        rows.json["items"].as_array().is_some_and(|i| !i.is_empty()),
        "{}",
        rows.json
    );
    g.send(history.q("limit=0"), 400).await;
    w.g.report()
}

pub(super) async fn moves_and_removal() -> Report {
    let w = World::build().await;
    let g = &w.g;
    // Into a folder with files of something else, then into a free one.
    let taken = w.films_dir.join("Taken");
    std::fs::create_dir_all(&taken).expect("mkdir");
    std::fs::write(taken.join("note.txt"), "x").expect("write");
    let to = |path: &str| json!({"path": path});
    g.send(
        patch(MOVIE_SETTINGS).p("id", &w.batman).json(to("Taken")),
        409,
    )
    .await;
    moved(
        g,
        patch(MOVIE_SETTINGS).p("id", &w.batman).json(to("Bat Man")),
    )
    .await;
    let taken = w.shows_dir.join("Taken");
    std::fs::create_dir_all(&taken).expect("mkdir");
    std::fs::write(taken.join("note.txt"), "x").expect("write");
    g.send(
        patch(SERIES_SETTINGS).p("id", &w.series).json(to("Taken")),
        409,
    )
    .await;
    moved(g, patch(SERIES_SETTINGS).p("id", &w.series).json(to("BB"))).await;

    for (template, id, query) in [
        ("/api/v1/admin/movies/{id}", &w.batman, "exclude=true"),
        ("/api/v1/admin/series/{id}", &w.series, "delete_files=true"),
    ] {
        g.send(delete(template).p("id", id).q("delete_files=maybe"), 400)
            .await;
        g.send(delete(template).p("id", id).q(query), 204).await;
    }
    let disabled = get("/api/v1/admin/libraries/{id}/disabled-titles");
    g.send(disabled.clone().p("id", "ghost"), 404).await;
    let list = g.send(disabled.clone().p("id", &w.films), 200).await;
    let paths = &list.json["items"][0]["paths"];
    assert_eq!(*paths, json!(["Bat Man"]));
    let enable = post("/api/v1/admin/libraries/{id}/disabled-titles/enable");
    g.send(
        enable
            .clone()
            .p("id", "ghost")
            .json(json!({"paths": ["x"]})),
        404,
    )
    .await;
    let enable = enable.p("id", &w.films);
    g.send(enable.clone().json(json!({"paths": []})), 400).await;
    g.send(enable.json(json!({"paths": paths})), 204).await;
    let list = g.send(disabled.p("id", &w.films), 200).await;
    assert_eq!(list.json["items"], json!([]));
    w.g.report()
}

/// Starts a move and waits for its job.
async fn moved(g: &Gate, change: super::Req) {
    let job = g.send(change, 202).await.s("id");
    for _ in 0..500 {
        let job: Value = g
            .send(get("/api/v1/jobs/{id}").p("id", &job), 200)
            .await
            .json;
        match job["state"].as_str() {
            Some("completed") => return,
            Some("failed") => panic!("the move failed: {job}"),
            _ => tokio::time::sleep(std::time::Duration::from_millis(10)).await,
        }
    }
    panic!("the move did not end");
}
