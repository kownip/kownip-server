//! The catalog as a signed-in user reads it: titles, rows, collections, search,
//! movies, series and episodes.

use super::world::World;
use super::{get, post, Report};

pub(super) async fn run() -> Report {
    let w = World::build().await;
    let g = &w.g;
    let page = g.send(get("/api/v1/titles").viewer(), 200).await;
    let etag = page.header("etag");
    assert!(!etag.is_empty(), "titles carry an ETag");
    g.send(
        get("/api/v1/titles")
            .viewer()
            .header("if-none-match", &etag),
        304,
    )
    .await;
    for query in [
        "kind=movie&sort=title&limit=2",
        "kind=series&sort=release_desc",
        "sort=rating_desc&genre=Action",
        "sort=episode_added_desc&year=1989",
        "sort=episode_aired_desc&requested=true",
        "collection_id=none",
    ] {
        g.send(get("/api/v1/titles").q(query), 200).await;
    }
    let first = g.send(get("/api/v1/titles").q("limit=1"), 200).await;
    let cursor = first.s("next_cursor");
    assert!(
        !cursor.is_empty(),
        "limit 1 leaves a next page: {}",
        first.json
    );
    g.send(
        get("/api/v1/titles").q(&format!("limit=1&cursor={cursor}")),
        200,
    )
    .await;
    let counted = g
        .send(get("/api/v1/titles").q("offset=1&limit=1&total=true"), 200)
        .await;
    assert!(
        counted.json["total"].as_i64().is_some(),
        "total=true answers a total: {}",
        counted.json
    );
    g.send(
        get("/api/v1/titles").q(&format!("cursor={cursor}&offset=1")),
        400,
    )
    .await;
    g.send(get("/api/v1/titles").q("offset=-1"), 400).await;
    g.send(get("/api/v1/titles").q("limit=0"), 400).await;
    g.send(get("/api/v1/titles").q("sort=sideways"), 400).await;
    g.send(get("/api/v1/titles").anon(), 401).await;

    let rows = g.send(get("/api/v1/rows"), 200).await;
    let row = rows.json["items"][0]["id"]
        .as_str()
        .expect("a row")
        .to_string();
    let row_page = g.send(get("/api/v1/rows/{id}").p("id", &row), 200).await;
    g.send(
        get("/api/v1/rows/{id}")
            .p("id", &row)
            .header("if-none-match", &row_page.header("etag")),
        304,
    )
    .await;
    g.send(get("/api/v1/rows/{id}").p("id", &row).q("limit=0"), 400)
        .await;

    for query in ["limit=1", "sort=title&search=bat"] {
        g.send(
            get("/api/v1/libraries/{id}/titles")
                .p("id", &w.films)
                .q(query),
            200,
        )
        .await;
    }
    g.send(
        get("/api/v1/libraries/{id}/titles")
            .p("id", &w.films)
            .q("limit=0"),
        400,
    )
    .await;
    g.send(
        get("/api/v1/libraries/{id}/collections")
            .p("id", &w.films)
            .q("min_items=1"),
        200,
    )
    .await;
    let genres = g
        .send(
            get("/api/v1/libraries/{id}/genres")
                .p("id", &w.films)
                .q("requested=true"),
            200,
        )
        .await;
    assert_ne!(genres.json["items"], serde_json::json!([]));
    g.send(
        get("/api/v1/libraries/{id}/genres")
            .p("id", &w.films)
            .q("requested=perhaps"),
        400,
    )
    .await;
    let years = g
        .send(
            get("/api/v1/libraries/{id}/years")
                .p("id", &w.films)
                .q("requested=true"),
            200,
        )
        .await;
    assert_ne!(years.json["items"], serde_json::json!([]));
    g.send(
        get("/api/v1/libraries/{id}/years")
            .p("id", &w.films)
            .q("requested=perhaps"),
        400,
    )
    .await;
    g.send(
        get("/api/v1/libraries/{id}/collections")
            .p("id", &w.films)
            .q("limit=0"),
        400,
    )
    .await;
    g.send(get("/api/v1/collections").q("min_items=1"), 200)
        .await;
    g.send(get("/api/v1/collections").q("limit=0"), 400).await;
    g.send(get("/api/v1/collections/{id}").p("id", &w.collection), 200)
        .await;
    g.send(get("/api/v1/continue-watching").q("limit=5"), 200)
        .await;
    g.send(get("/api/v1/continue-watching").q("limit=0"), 400)
        .await;

    let hits = g
        .send(get("/api/v1/search").q("q=batman&limit=5"), 200)
        .await;
    assert!(!hits.json["items"].as_array().expect("items").is_empty());
    g.send(
        get("/api/v1/search").q("q=bad&kind=series&library_id=x"),
        200,
    )
    .await;
    // A word of the description, and an episode.
    for q in ["q=chemistry", "q=pilot&kind=episode"] {
        g.send(get("/api/v1/search").q(q), 200).await;
    }
    g.send(get("/api/v1/search"), 400).await;
    g.send(get("/api/v1/search/areas"), 200).await;

    for (id, kind) in [
        (&w.batman, "movie"),
        (&w.series, "series"),
        (&w.episode, "episode"),
    ] {
        let item = g.send(get("/api/v1/items/{id}").p("id", id), 200).await;
        assert_eq!(item.json["kind"], kind);
        assert_eq!(item.json[kind]["id"], **id);
    }
    g.send(get("/api/v1/items/{id}").p("id", "nope"), 404).await;
    g.send(get("/api/v1/movies/{id}").p("id", &w.batman), 200)
        .await;
    g.send(get("/api/v1/series/{id}").p("id", &w.series), 200)
        .await;
    g.send(get("/api/v1/series/{id}/episodes").p("id", &w.series), 200)
        .await;
    g.send(
        get("/api/v1/series/{id}/episodes")
            .p("id", &w.series)
            .q("season=0"),
        200,
    )
    .await;
    g.send(
        get("/api/v1/series/{id}/episodes")
            .p("id", &w.series)
            .q("season=one"),
        400,
    )
    .await;
    g.send(get("/api/v1/series/{id}/languages").p("id", &w.series), 200)
        .await;
    let season = get("/api/v1/series/{id}/seasons/{number}").p("id", &w.series);
    g.send(season.clone().p("number", "1"), 200).await;
    g.send(season.clone().p("number", "99"), 404).await;
    g.send(season.p("number", "one"), 400).await;
    g.send(get("/api/v1/series/{id}/progress").p("id", &w.series), 200)
        .await;
    g.send(get("/api/v1/episodes/{id}").p("id", &w.episode), 200)
        .await;
    let all = g.send(get("/api/v1/titles"), 200).await;
    let mut guide = "";
    for title in all.json["items"].as_array().expect("items") {
        guide = title["metadata_id"].as_str().expect("a matched title");
        g.send(get("/api/v1/metadata/{id}").p("id", guide), 200)
            .await;
    }
    g.send(post("/api/v1/metadata/{id}/refresh").p("id", guide), 202)
        .await;
    g.send(
        get("/api/v1/titles/{id}/acquisition").p("id", &w.batman),
        200,
    )
    .await;
    w.g.report()
}
