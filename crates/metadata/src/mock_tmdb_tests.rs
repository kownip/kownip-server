//! The stub's own tests: ports of `stub_test.go` and `variant_test.go`.

use std::sync::Arc;

use crate::tmdb::{Client, Config};
use crate::{Provider, Query, SeriesProvider};
use moss_platform::secrets::Secret;

use kownip_mocks::tmdb::Server;

/// The stub must answer moss's own TMDB client the way TMDB does.
#[tokio::test]
async fn client_against_stub() {
    let stub = Server::start(Vec::new()).await;
    let client = Arc::new(
        Client::new(Config {
            api_key: Secret::new("stub-key"),
            base_url: stub.url().to_string(),
            ..Config::default()
        })
        .expect("client"),
    );

    let candidates = Provider::search_movie(
        &*client,
        &Query {
            title: "amelie".to_string(),
            year: 0,
        },
    )
    .await
    .expect("search amelie");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].external_id, "194");
    assert_eq!(candidates[0].year, 2001);

    let candidates = Provider::search_movie(
        &*client,
        &Query {
            title: "dune".to_string(),
            year: 2021,
        },
    )
    .await
    .expect("search dune");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].external_id, "438631");

    let info = Provider::movie(&*client, "194").await.expect("movie");
    assert_eq!(info.title, "Amélie");
    assert_eq!(info.original_title, "Le Fabuleux Destin d'Amélie Poulain");
    assert!(!info.posters.is_empty());
    assert_eq!(info.aliases.len(), 1);
    assert_eq!(info.aliases[0].country, "US");
    assert_eq!(info.aliases[0].title, "Amelie from Montmartre");

    let response = reqwest::get(&info.posters[0].url).await.expect("poster");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );

    let series = SeriesProvider::search_series(
        &*client,
        &Query {
            title: "breaking bad".to_string(),
            year: 0,
        },
    )
    .await
    .expect("search series");
    assert_eq!(series.len(), 1);
    assert_eq!(series[0].external_id, "1396");

    let season = SeriesProvider::season(&*client, "1396", 1)
        .await
        .expect("season");
    assert_eq!(season.episodes.len(), 3);
    assert_eq!(season.episodes[1].title, "Cat's in the Bag...");

    assert!(Provider::movie(&*client, "999999").await.is_err());
    assert_eq!(stub.calls("/search/movie"), 2);
    stub.close();
}

/// The stub's TVDB side must answer moss's own TVDB client: login, search,
/// details, and the episode list the guide and the seasons are cut from.
#[tokio::test]
async fn tvdb_client_against_stub() {
    use crate::tvdb;
    use crate::GuideProvider;

    let stub = Server::start(Vec::new()).await;
    let client = tvdb::Client::new(tvdb::Config {
        api_key: Secret::new("stub-key"),
        base_url: stub.tvdb_url(),
        ..tvdb::Config::default()
    })
    .expect("client");

    let found = Provider::search_movie(
        &client,
        &Query {
            title: "amelie".to_string(),
            year: 0,
        },
    )
    .await
    .expect("search movie");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].external_id, "194");
    assert_eq!(found[0].year, 2001);
    let movie = Provider::movie(&client, "194").await.expect("movie");
    assert_eq!(movie.title, "Amélie");
    assert_eq!(movie.provider, "tvdb");
    assert!(!movie.posters.is_empty() && !movie.backdrops.is_empty());
    let poster = reqwest::get(&movie.posters[0].url).await.expect("poster");
    assert_eq!(poster.status(), reqwest::StatusCode::OK);

    let found = SeriesProvider::search_series(
        &client,
        &Query {
            title: "breaking bad".to_string(),
            year: 0,
        },
    )
    .await
    .expect("search series");
    assert_eq!(found[0].external_id, "1396");
    let series = SeriesProvider::series(&client, "1396")
        .await
        .expect("series");
    assert_eq!(series.title, "Breaking Bad");
    assert!(!series.seasons.is_empty());
    let season = SeriesProvider::season(&client, "1396", series.seasons[0].number)
        .await
        .expect("season");
    assert!(!season.episodes.is_empty());
    assert!(season.episodes[0].stills[0].url.starts_with("https://"));
    let guide = GuideProvider::guide(&client, "1396").await.expect("guide");
    assert!(!guide.is_empty());

    assert!(Provider::movie(&client, "999999").await.is_err());
}
