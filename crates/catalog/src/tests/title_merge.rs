//! CT1: a library holds one movie and one series per metadata title. A
//! link or a move that meets the title merges the rows into the oldest one.

use super::*;

/// A cached series title of provider `tmdb` id `provider_id`.
async fn series_title(store: &Store, provider_id: &str) -> TitleMetadata {
    title_of(store, TITLE_SERIES, provider_id).await
}

async fn title_of(store: &Store, kind: &str, provider_id: &str) -> TitleMetadata {
    let mut title = TitleMetadata {
        kind: kind.to_string(),
        provider: "tmdb".to_string(),
        provider_id: provider_id.to_string(),
        title: format!("Title {provider_id}"),
        detailed: true,
        ..TitleMetadata::default()
    };
    store
        .upsert_title_metadata(&mut title)
        .await
        .expect("title");
    title
}

/// An import made for a row that has since merged (its grab named that row)
/// lands on the kept row: the scan finds the title by its TMDB id.
#[tokio::test]
async fn an_import_for_a_merged_row_lands_on_the_kept_row() {
    let (store, _db) = clock_store().await;
    let lib = show_library(&store).await;
    let first = series(&store, &lib, "Jujutsu Kaisen", 2020).await;
    let second = series(&store, &lib, "Jujutsu Kaisen", 2023).await;
    let title = series_title(&store, "95479").await;
    for id in [&first.id, &second.id] {
        store
            .link_metadata(OWNER_SERIES, id, &title.id, &[("tmdb", "95479")])
            .await
            .expect("link");
    }
    let rel = "Jujutsu Kaisen (2023)/Season 01/Jujutsu Kaisen - S01E03.mkv";
    let target = serde_json::json!({
        "kind": "episode",
        "library_id": lib.id,
        "title": "Jujutsu Kaisen",
        "tmdb_id": 95479,
        "season": 1,
        "episodes": [{"number": 3}],
        "title_id": second.id,
    });
    store
        .db()
        .query(
            "INSERT INTO import_marks (library_id, rel_path, release_title, created_at, target) \
             VALUES (?, ?, 'Jujutsu.Kaisen.S01E03.1080p', 0, ?)",
        )
        .bind(lib.id.clone())
        .bind(rel.to_string())
        .bind(target.to_string())
        .execute(store.db())
        .await
        .expect("mark");
    assert_eq!(
        store.marked_title(&lib.id, rel).await.expect("marked"),
        Some(first.id.clone())
    );
}

#[tokio::test]
async fn moving_a_title_into_a_library_that_holds_it_merges_the_rows() {
    let (store, _db) = clock_store().await;
    let old_lib = library_named(&store, "Anime", KIND_SHOWS).await;
    let new_lib = show_library(&store).await;
    let held = series(&store, &new_lib, "Mushishi", 2005).await;
    let moved = series(&store, &old_lib, "Mushishi", 2005).await;
    let title = series_title(&store, "1520").await;
    for id in [&held.id, &moved.id] {
        store
            .link_metadata(OWNER_SERIES, id, &title.id, &[])
            .await
            .expect("link");
    }
    let s = season(&store, &moved, 1).await;
    let e = episode(&store, &s, 1, "The Green Seat").await;
    let holder = store
        .set_title_library(true, &moved.id, &new_lib.id)
        .await
        .expect("move");
    assert_eq!(holder, held.id);
    assert!(matches!(
        store.get_series(&moved.id).await,
        Err(Error::NotFound)
    ));
    assert_eq!(
        store.get_episode(&e.id).await.expect("episode").series_id,
        held.id
    );
}

/// A user took a duplicate of a title off Continue watching. The merged title
/// is off it too, unless they watched something of the kept row since.
#[tokio::test]
async fn a_merge_keeps_a_title_off_continue_watching() {
    for (watched_at, off) in [(10, true), (30, false)] {
        let (store, _db) = clock_store().await;
        let films = library_named(&store, "Films", KIND_MOVIES).await;
        let shows = show_library(&store).await;
        let film = [
            movie(&store, &films, "Film", 2000).await.id,
            movie(&store, &films, "Film", 2000).await.id,
        ];
        let kept = series(&store, &shows, "Show", 2000).await;
        let dropped = series(&store, &shows, "Show", 2000).await;
        let first = season(&store, &kept, 1).await;
        let episode = episode(&store, &first, 1, "Pilot").await;
        for sql in [
            "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('ann', 'ann', 'ann', 1, 1)".to_string(),
            format!("INSERT INTO continue_removals (user_id, movie_id, removed_at) VALUES ('ann', '{}', 20)", film[1]),
            format!("INSERT INTO continue_removals (user_id, series_id, removed_at) VALUES ('ann', '{}', 20)", dropped.id),
            format!("INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, updated_at) VALUES ('ann', 'movie', '{}', 1, 2, {watched_at})", film[0]),
            format!("INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, updated_at) VALUES ('ann', 'episode', '{}', 1, 2, {watched_at})", episode.id),
        ] {
            store.db().execute(&sql).await.expect("seed");
        }
        for (kind, owner, ids) in [
            (TITLE_MOVIE, OWNER_MOVIE, film.clone()),
            (
                TITLE_SERIES,
                OWNER_SERIES,
                [kept.id.clone(), dropped.id.clone()],
            ),
        ] {
            let title = title_of(&store, kind, "7").await;
            for id in &ids {
                store
                    .link_metadata(owner, id, &title.id, &[])
                    .await
                    .expect("link");
            }
        }
        let rows = store
            .db()
            .fetch_all("SELECT movie_id, series_id FROM continue_removals")
            .await
            .expect("rows");
        let mut got: Vec<String> = rows
            .iter()
            .map(|r| {
                let movie: Option<String> = r.get("movie_id").expect("movie");
                let series: Option<String> = r.get("series_id").expect("series");
                movie.or(series).expect("one of the two")
            })
            .collect();
        got.sort();
        let mut want = if off {
            vec![film[0].clone(), kept.id.clone()]
        } else {
            Vec::new()
        };
        want.sort();
        assert_eq!(got, want, "watched at {watched_at}");
    }
}

/// A file with two episodes stays the file of both when its show merges.
#[tokio::test]
async fn a_double_file_stays_with_both_episodes_of_a_merged_show() {
    let (store, _db) = clock_store().await;
    let lib = show_library(&store).await;
    let title = series_title(&store, "7").await;
    let mut shows = Vec::new();
    for year in [2001, 2002] {
        let show = series(&store, &lib, "Show", year).await;
        let s = season(&store, &show, 1).await;
        let one = episode(&store, &s, 1, "").await;
        let two = episode(&store, &s, 2, "").await;
        shows.push((show, one, two));
    }
    let (_, one, two) = &shows[1];
    let mut double = VideoFile {
        owner_kind: OWNER_EPISODE.to_string(),
        owner_id: one.id.clone(),
        library_id: lib.id.clone(),
        rel_path: "Show/Show - S01E01E02.mkv".to_string(),
        version: "v1".to_string(),
        later: Some(vec![two.id.clone()]),
        ..VideoFile::default()
    };
    store
        .save_video_file(&mut double, &mut [])
        .await
        .expect("file");
    for (show, ..) in &shows {
        store
            .link_metadata(OWNER_SERIES, &show.id, &title.id, &[])
            .await
            .expect("link");
    }
    let (_, one, two) = &shows[0];
    assert_eq!(
        store.file_episodes(&double.id).await.expect("episodes"),
        [one.id.clone(), two.id.clone()]
    );
    for id in [&one.id, &two.id] {
        assert!(store.get_episode(id).await.expect("episode").has_file);
    }
}

/// One show matched at TMDB in one folder and at TVDB in the other is one
/// row, when the providers name each other's id and agree on the rest.
#[tokio::test]
async fn a_show_of_two_providers_is_one_row() {
    // (the TVDB title's IMDb id, whether the rows merge)
    for (imdb, merges) in [(Some("tt1"), true), (None, true), (Some("tt2"), false)] {
        let (store, _db) = clock_store().await;
        let lib = show_library(&store).await;
        let first = series(&store, &lib, "Mushishi", 2005).await;
        let second = series(&store, &lib, "Mushi-Shi", 2005).await;
        let tmdb = series_title(&store, "1520").await;
        let mut tvdb = TitleMetadata {
            kind: TITLE_SERIES.to_string(),
            provider: "tvdb".to_string(),
            provider_id: "79525".to_string(),
            title: "Mushishi".to_string(),
            ..TitleMetadata::default()
        };
        store.upsert_title_metadata(&mut tvdb).await.expect("title");
        // Only TMDB names the other.
        for (title, provider, id) in [
            (&tmdb.id, "tvdb", Some("79525")),
            (&tmdb.id, "imdb", Some("tt1")),
            (&tvdb.id, "imdb", imdb),
        ] {
            if let Some(id) = id {
                store
                    .set_external_id(OWNER_SERIES, title, provider, id)
                    .await
                    .expect("id");
            }
        }
        store
            .link_metadata(OWNER_SERIES, &first.id, &tmdb.id, &[("tmdb", "1520")])
            .await
            .expect("link");
        let holder = store
            .link_metadata(OWNER_SERIES, &second.id, &tvdb.id, &[("tvdb", "79525")])
            .await
            .expect("link");
        let expected = if merges { &first.id } else { &second.id };
        assert_eq!(&holder, expected, "{imdb:?}");
        let ids = store
            .external_ids(OWNER_SERIES, &holder)
            .await
            .expect("ids");
        assert_eq!(ids.len(), if merges { 2 } else { 1 }, "{ids:?}");
    }
}
