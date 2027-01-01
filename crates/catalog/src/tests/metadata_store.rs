//! The catalog writes a metadata refresh and a scan perform. Ports of the
//! write half of `internal/catalog/metadata_test.go`, `credits_test.go` and
//! `titles_test.go`.

use crate::*;

use super::{episode, library, movie, season, series, store};

#[tokio::test]
async fn match_status_and_lock_helpers() {
    let (store, _db) = store().await;
    let lib = library(&store).await;
    let m = movie(&store, &lib, "H", 0).await;
    for status in [MATCH_MATCHED, MATCH_MANUAL, MATCH_UNMATCHED] {
        store.set_match_status(&m.id, status).await.expect("status");
        let got = store.get_movie(&m.id).await.expect("movie");
        assert_eq!(got.match_status, status);
    }
    assert!(store.set_match_status(&m.id, "weird").await.is_err());
    assert!(matches!(
        store.set_match_status("nope", MATCH_MANUAL).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        store
            .set_locked_fields("nope", &["title".to_string()])
            .await,
        Err(Error::NotFound)
    ));
    store
        .set_locked_fields(&m.id, &["title".to_string()])
        .await
        .expect("lock");
    let got = store.get_movie(&m.id).await.expect("movie");
    assert_eq!(got.locked_fields, vec!["title".to_string()]);
}

#[tokio::test]
async fn apply_series_and_episode_metadata() {
    let (store, _db) = store().await;
    let lib = library(&store).await;
    let ser = series(&store, &lib, "Show", 2011).await;
    let sn = season(&store, &ser, 1).await;
    let ep = episode(&store, &sn, 1, "").await;
    store
        .apply_series_metadata(
            &ser.id,
            &SeriesUpdate {
                title: "Game of Thrones".to_string(),
                sort_title: "game of thrones".to_string(),
                year: 2011,
                first_air_date: "2011-04-17".to_string(),
                networks: vec!["HBO".to_string()],
                ratings: r#"[{"source":"tmdb","value":9.0,"votes":5}]"#.to_string(),
                ..SeriesUpdate::default()
            },
        )
        .await
        .expect("series");
    let got = store.get_series(&ser.id).await.expect("series");
    assert_eq!(got.title, "Game of Thrones");
    assert_eq!(got.networks, vec!["HBO"]);
    assert_eq!(got.match_status, MATCH_MATCHED);
    assert!(!got.metadata_updated_at.is_zero());
    store
        .apply_episode_metadata(
            &ep.id,
            &EpisodeUpdate {
                absolute_number: 1,
                title: "Winter Is Coming".to_string(),
                overview: "Ned Stark is asked to serve the king.".to_string(),
                air_date: "2011-04-17".to_string(),
                runtime_s: 62 * 60,
                ..EpisodeUpdate::default()
            },
        )
        .await
        .expect("episode");
    let got = store.get_episode(&ep.id).await.expect("episode");
    assert_eq!(got.title, "Winter Is Coming");
    assert_eq!(got.runtime_s, 62 * 60);
    assert_eq!(got.match_status, MATCH_MATCHED);
    // A locked field is left alone.
    store
        .set_series_locked_fields(&ser.id, &["title".to_string()])
        .await
        .expect("lock");
    store
        .apply_series_metadata(
            &ser.id,
            &SeriesUpdate {
                title: "Other".to_string(),
                sort_title: "other".to_string(),
                ..SeriesUpdate::default()
            },
        )
        .await
        .expect("series");
    let got = store.get_series(&ser.id).await.expect("series");
    assert_eq!(got.title, "Game of Thrones");
    assert_eq!(got.sort_title, "other");
}

#[tokio::test]
async fn title_metadata_upsert_keeps_detailed_rows() {
    let (store, _db) = store().await;
    let mut title = TitleMetadata {
        kind: TITLE_MOVIE.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "603".to_string(),
        title: "The Matrix".to_string(),
        detailed: true,
        ..TitleMetadata::default()
    };
    store
        .upsert_title_metadata(&mut title)
        .await
        .expect("upsert");
    assert!(!title.id.is_empty());
    // A search result does not overwrite the detailed row, only its poster.
    let mut search = TitleMetadata {
        kind: TITLE_MOVIE.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "603".to_string(),
        title: "Not The Matrix".to_string(),
        poster_url: "https://example/poster.jpg".to_string(),
        popularity: 9.0,
        detailed: false,
        ..TitleMetadata::default()
    };
    store
        .upsert_title_metadata(&mut search)
        .await
        .expect("upsert search");
    assert_eq!(search.id, title.id);
    let got = store.get_title_metadata(&title.id).await.expect("title");
    assert_eq!(got.title, "The Matrix");
    assert_eq!(got.poster_url, "https://example/poster.jpg");
    // A detailed row replaces the fields.
    let mut detail = TitleMetadata {
        kind: TITLE_MOVIE.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "603".to_string(),
        title: "The Matrix".to_string(),
        overview: "A hacker learns the truth.".to_string(),
        detailed: true,
        aliases: vec![TitleAlias {
            language: "de".to_string(),
            text: "Matrix".to_string(),
            ..TitleAlias::default()
        }],
        ..TitleMetadata::default()
    };
    store
        .upsert_title_metadata(&mut detail)
        .await
        .expect("upsert");
    let got = store.get_title_metadata(&title.id).await.expect("title");
    assert_eq!(got.overview, "A hacker learns the truth.");
    assert_eq!(got.aliases.len(), 1);
    assert_eq!(got.aliases[0].language, "de");
}

/// Two searches, or two Discover pages, can store the same new title at the
/// same time: both get its one row.
#[tokio::test]
async fn a_title_stored_twice_at_once_has_one_row() {
    let (store, _db) = store().await;
    for n in 0..20 {
        let title = || TitleMetadata {
            kind: "movie".to_string(),
            provider: "tmdb".to_string(),
            provider_id: n.to_string(),
            title: format!("Film {n}"),
            ..TitleMetadata::default()
        };
        let (mut a, mut b, mut c) = (title(), title(), title());
        let (x, y, z) = tokio::join!(
            store.upsert_title_metadata(&mut a),
            store.upsert_title_metadata(&mut b),
            store.upsert_title_metadata(&mut c),
        );
        x.and(y).and(z).expect("stored");
        assert!(a.id == b.id && b.id == c.id, "{} {} {}", a.id, b.id, c.id);
    }
}
