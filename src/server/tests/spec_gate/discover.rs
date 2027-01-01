//! The Discover page of a user who watched two action films.

use kownip_mocks::tmdb::{default_catalogue, Title};
use serde_json::json;

use super::world::World;
use super::{get, put, Report};

pub(super) async fn run() -> Report {
    let mut titles = default_catalogue();
    titles.extend((1..=6).map(|n| Title {
        id: 50_000 + n,
        kind: "movie".into(),
        title: format!("Chase {n}"),
        date: "2020-01-01".into(),
        language: "en".into(),
        popularity: 20.0,
        genres: vec!["Action".into()],
        ..Title::default()
    }));
    let w = World::build_over(titles, |_| {}).await;
    let g = &w.g;
    for film in [&w.batman, &w.batman_returns] {
        let seen = json!({"position_ms": 600_000, "duration_ms": 600_000, "watched": true});
        let progress = put("/api/v1/items/{id}/progress").p("id", film);
        g.send(progress.json(seen), 200).await;
    }
    g.send(get("/api/v1/discover").anon(), 401).await;
    let unknown = get("/api/v1/discover").q("type=series&language=xx");
    g.send(unknown, 400).await;
    // A type offers the languages to narrow it by, also while its page is made.
    let series = g.send(get("/api/v1/discover").q("type=series"), 200).await;
    assert!(series.json["languages"]
        .as_array()
        .is_some_and(|all| !all.is_empty()));
    // The page is made behind the first answer.
    for _ in 0..200 {
        let page = g.send(get("/api/v1/discover"), 200).await;
        if page.json["status"] != "building" {
            let rows = page.json["rows"].as_array().cloned().unwrap_or_default();
            let taste = rows.iter().find(|row| row["kind"] == "taste");
            let taste = taste.unwrap_or_else(|| panic!("no row of a taste in {}", page.json));
            assert_eq!(taste["because"].as_array().map(Vec::len), Some(2));
            return w.g.report();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the page was not made");
}
