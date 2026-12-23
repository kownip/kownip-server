//! `internal/catalog`'s store tests, ported one for one.

use super::*;

// --- helpers from the Go test files ------------------------------------

/// Follows the movie keyset cursor until no rows come back.
async fn collect_pages(store: &Store, mut query: MovieQuery) -> Vec<MovieListing> {
    let mut all = Vec::new();
    for _ in 0..500 {
        let page = store.list_movies_page(&query).await.expect("page");
        if page.is_empty() {
            return all;
        }
        let last = page.last().expect("row");
        query.after = Some(MovieCursor {
            sort_title: last.movie.sort_title.clone(),
            id: last.movie.id.clone(),
        });
        all.extend(page);
    }
    panic!("pagination did not terminate");
}

// --- store -------------------------------------------------------------

#[tokio::test]
async fn find_movie() {
    // "Dune" of any year is the older row: the clock must move between the
    // two inserts, or both get the same added_at and the id decides.
    let (store, _db) = clock_store().await;
    let library = library(&store).await;
    let dune = movie(&store, &library, "Dune", 2021).await;
    movie(&store, &library, "Dune", 1984).await;
    let untitled = movie(&store, &library, "Home Video", 0).await;

    let cases = [
        ("Dune", 2021, Some(dune.id.clone())),
        ("dune", 2021, Some(dune.id.clone())),
        ("Home Video", 0, Some(untitled.id.clone())),
        // A year-less folder finds the title of any year.
        ("Dune", 0, Some(dune.id.clone())),
        ("Dune", 1999, None),
        ("Arrival", 2016, None),
    ];
    for (title, year, want) in cases {
        let got = store.find_movie(&library.id, title, year).await;
        match want {
            None => assert!(
                matches!(got, Err(Error::NotFound)),
                "FindMovie({title:?}, {year}) = {got:?}, want ErrNotFound"
            ),
            Some(id) => assert_eq!(got.expect("found").id, id, "FindMovie({title:?}, {year})"),
        }
    }

    let got = store.get_movie(&dune.id).await.expect("get");
    assert_eq!(got.title, "Dune");
    assert_eq!(got.year, 2021);
    assert_eq!(got.match_status, "unmatched");
}

#[test]
fn title_key_ignores_case_and_punctuation() {
    assert_eq!(
        title_key("Magic Repo Man: Dumped by My Party!"),
        title_key("Magic Repo Man - Dumped by My Party!")
    );
    assert_eq!(title_key("Star Wars: Episode IV"), "starwarsepisodeiv");
    assert_eq!(title_key("Amélie"), "amélie");
    assert_eq!(title_key("ÉCOLE 2"), "école2");
    assert_eq!(title_key("進撃の巨人"), "進撃の巨人");
    assert_eq!(title_key("?!"), "");
    assert!(title_matches("?!", "?!"), "the same title matches");
    assert!(!title_matches("?!", "..."), "an empty key names nothing");
}

/// A folder title finds a title whose title or original title differs only
/// in case and punctuation (what the naming engine changes).
#[tokio::test]
async fn find_by_title_key() {
    let (store, _db) = clock_store().await;
    let library = library(&store).await;
    let star = movie(&store, &library, "Star Wars: Episode IV", 1977).await;
    let mut amelie = Movie {
        library_id: library.id.clone(),
        title: "Amelie".into(),
        sort_title: "Amelie".into(),
        original_title: "Le Fabuleux Destin d'Amélie Poulain".into(),
        year: 2001,
        ..Movie::default()
    };
    store.create_movie(&mut amelie).await.expect("movie");
    let repo = series(&store, &library, "Magic Repo Man: Dumped by My Party", 0).await;
    let later = series(&store, &library, "Magic Repo Man - Dumped by My Party", 0).await;

    for (title, year, want) in [
        ("Star Wars - Episode IV", 1977, Some(&star.id)),
        ("star wars episode iv", 0, Some(&star.id)),
        ("Star Wars - Episode IV", 1980, None),
        ("Le Fabuleux Destin dAmélie Poulain", 2001, Some(&amelie.id)),
        ("Star Wars", 1977, None),
    ] {
        let got = store.find_movie(&library.id, title, year).await;
        match want {
            None => assert!(matches!(got, Err(Error::NotFound)), "{title:?}: {got:?}"),
            Some(id) => assert_eq!(&got.expect("found").id, id, "{title:?}"),
        }
    }
    // Several rows with the same key: the oldest, as with the same title.
    assert_eq!(
        store
            .find_series(&library.id, "Magic Repo Man - Dumped by My Party", 0)
            .await
            .expect("series")
            .id,
        repo.id
    );
    assert_ne!(repo.id, later.id);
}

// --- counts ------------------------------------------------------------

// --- library update and delete ------------------------------------------

// --- shortcuts ---------------------------------------------------------

// --- collections -------------------------------------------------------

// --- movies ------------------------------------------------------------

#[tokio::test]
async fn list_movies_page_search() {
    let (store, _db) = store().await;
    let library = library(&store).await;
    for title in [
        "The Dark Knight",
        "dark City",
        "100% Wolf",
        "1000 Places",
        "foo_bar",
        "fooXbar",
        r"back\slash",
        "100%",
    ] {
        let movie = movie(&store, &library, title, 0).await;
        file(&store, &library, &movie, &format!("{}.mkv", movie.id)).await;
    }

    let cases: [(&str, Vec<&str>); 7] = [
        ("dark", vec!["The Dark Knight", "dark City"]),
        ("DARK", vec!["The Dark Knight", "dark City"]),
        ("100%", vec!["100% Wolf", "100%"]),
        ("foo_bar", vec!["foo_bar"]),
        (r"\", vec![r"back\slash"]),
        ("slash", vec![r"back\slash"]),
        ("nothing", vec![]),
    ];
    for (search, want) in cases {
        let got = collect_pages(
            &store,
            MovieQuery {
                library_id: library.id.clone(),
                search: search.to_string(),
                limit: 2,
                ..MovieQuery::default()
            },
        )
        .await;
        let mut got: Vec<String> = got.into_iter().map(|l| l.movie.title).collect();
        got.sort();
        let mut want: Vec<String> = want.into_iter().map(str::to_string).collect();
        want.sort();
        assert_eq!(got, want, "search {search:?}");
    }
}

// --- shows -------------------------------------------------------------

#[tokio::test]
async fn series_round_trip() {
    let (store, _db) = store().await;
    let library = show_library(&store).await;

    let mut series = Series {
        library_id: library.id.clone(),
        title: "The Wire".to_string(),
        sort_title: "wire".to_string(),
        year: 2002,
        original_title: "The Wire".to_string(),
        original_language: "en".to_string(),
        first_air_date: "2002-06-02".to_string(),
        status: "Ended".to_string(),
        overview: "Baltimore.".to_string(),
        tagline: "Listen carefully.".to_string(),
        homepage: "https://example.com".to_string(),
        content_rating: "TV-MA".to_string(),
        adult: false,
        ratings: r#"[{"source":"tmdb","value":8.6}]"#.to_string(),
        genres: vec!["Drama".to_string()],
        keywords: vec!["police".to_string()],
        networks: vec!["HBO".to_string()],
        locked_fields: vec!["title".to_string()],
        ..Series::default()
    };
    store.create_series(&mut series).await.expect("create");
    assert!(!series.id.is_empty() && !series.added_at.is_zero());
    assert_eq!(series.match_status, MATCH_UNMATCHED);

    let got = store.get_series(&series.id).await.expect("get");
    assert_eq!(got.title, "The Wire");
    assert_eq!(got.sort_title, "wire");
    assert_eq!(got.year, 2002);
    assert_eq!(got.first_air_date, "2002-06-02");
    assert_eq!(got.genres, vec!["Drama".to_string()]);
    assert_eq!(got.networks, vec!["HBO".to_string()]);
    assert_eq!(got.locked_fields, vec!["title".to_string()]);
    assert_eq!(got.ratings, r#"[{"source":"tmdb","value":8.6}]"#);
    assert!(matches!(
        store.get_series("nope").await,
        Err(Error::NotFound)
    ));

    // FindSeries is case-insensitive and distinguishes an unknown year.
    let other = super::series(&store, &library, "The Wire", 0).await;
    assert_eq!(
        store
            .find_series(&library.id, "the wire", 0)
            .await
            .expect("no year")
            .id,
        other.id
    );
    assert_eq!(
        store
            .find_series(&library.id, "THE WIRE", 2002)
            .await
            .expect("year")
            .id,
        series.id
    );
    assert!(matches!(
        store.find_series(&library.id, "The Wire", 1999).await,
        Err(Error::NotFound)
    ));
    assert_eq!(store.list_series(&library.id).await.expect("list").len(), 2);

    // A folder with no year finds a series of any year, a year-less one first.
    let dated = super::series(&store, &library, "Show", 2020).await;
    assert_eq!(
        store
            .find_series(&library.id, "show", 0)
            .await
            .expect("any year")
            .id,
        dated.id
    );
    let undated = super::series(&store, &library, "Show", 0).await;
    assert_eq!(
        store
            .find_series(&library.id, "show", 0)
            .await
            .expect("no year first")
            .id,
        undated.id
    );
}

#[tokio::test]
async fn seasons_and_episodes() {
    let (store, _db) = store().await;
    let library = show_library(&store).await;
    let series = series(&store, &library, "The Wire", 2002).await;

    let second = season(&store, &series, 2).await;
    let first = season(&store, &series, 1).await;
    assert!(
        !second.id.is_empty() && !second.added_at.is_zero(),
        "defaults"
    );
    let mut duplicate = Season {
        series_id: series.id.clone(),
        number: 1,
        ..Season::default()
    };
    assert!(
        store.create_season(&mut duplicate).await.is_err(),
        "created two seasons with the same number"
    );

    let seasons = store.list_seasons(&series.id).await.expect("seasons");
    assert_eq!(
        seasons.iter().map(|s| s.number).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(store.get_season(&first.id).await.expect("get").number, 1);
    assert_eq!(
        store.find_season(&series.id, 2).await.expect("find").id,
        second.id
    );
    assert!(matches!(
        store.find_season(&series.id, 9).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        store.get_season("nope").await,
        Err(Error::NotFound)
    ));

    // Episodes may arrive out of order; absolute numbers and the provider
    // fields round-trip, and an empty absolute number reads back as 0.
    episode(&store, &first, 2, "The Detail").await;
    let mut episode = Episode {
        season_id: first.id.clone(),
        series_id: series.id.clone(),
        number: 1,
        absolute_number: 11,
        title: "The Target".to_string(),
        overview: "Pilot.".to_string(),
        air_date: "2002-06-02".to_string(),
        runtime_s: 3540,
        locked_fields: vec!["title".to_string()],
        ..Episode::default()
    };
    store.save_episode(&mut episode).await.expect("save");
    assert!(!episode.id.is_empty() && !episode.added_at.is_zero());
    assert_eq!(episode.match_status, MATCH_UNMATCHED);
    let mut duplicate = Episode {
        season_id: first.id.clone(),
        series_id: series.id.clone(),
        number: 1,
        title: "Dup".to_string(),
        ..Episode::default()
    };
    assert!(
        store.save_episode(&mut duplicate).await.is_err(),
        "created two episodes with the same number in a season"
    );

    let got = store.get_episode(&episode.id).await.expect("get");
    assert_eq!(got.title, "The Target");
    assert_eq!(got.absolute_number, 11);
    assert_eq!(got.runtime_s, 3540);
    assert_eq!(got.air_date, "2002-06-02");
    assert_eq!(got.locked_fields, vec!["title".to_string()]);
    let zero = store.find_episode(&first.id, 2).await.expect("find");
    assert_eq!(zero.absolute_number, 0);
    let episodes = store.list_episodes(&first.id).await.expect("episodes");
    assert_eq!(
        episodes.iter().map(|e| e.number).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(matches!(
        store.find_episode(&first.id, 9).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        store.get_episode("nope").await,
        Err(Error::NotFound)
    ));

    // Updating keeps the id and the added timestamp.
    episode.title = "The Target (updated)".to_string();
    episode.match_status = MATCH_MATCHED.to_string();
    store.save_episode(&mut episode).await.expect("update");
    let updated = store.get_episode(&episode.id).await.expect("get");
    assert_eq!(updated.title, "The Target (updated)");
    assert_eq!(updated.match_status, MATCH_MATCHED);

    let mut ghost = Episode {
        id: "nope".to_string(),
        season_id: first.id.clone(),
        series_id: series.id.clone(),
        number: 7,
        title: "Ghost".to_string(),
        ..Episode::default()
    };
    assert!(matches!(
        store.save_episode(&mut ghost).await,
        Err(Error::NotFound)
    ));
    let mut bad = Episode {
        season_id: "nope".to_string(),
        series_id: series.id.clone(),
        number: 1,
        title: "Bad".to_string(),
        ..Episode::default()
    };
    assert!(
        store.save_episode(&mut bad).await.is_err(),
        "saved an episode in an unknown season"
    );
}

// --- title lists -------------------------------------------------------

/// The fixture of the title list tests: two movie libraries and a shows
/// library, three movies and one series, all with a live file. Movies are
/// created in the order Alpha, Bravo, Charlie; the series last, as Delta.
pub(crate) async fn title_world(store: &Store, db: &dbtest::TestDb) {
    let films = library_named(store, "Films", KIND_MOVIES).await;
    let films2 = library_named(store, "Films two", KIND_MOVIES).await;
    let shows = library_named(store, "Shows", KIND_SHOWS).await;
    let alpha = movie(store, &films, "Alpha", 2001).await;
    let bravo = movie(store, &films, "Bravo", 2005).await;
    let charlie = movie(store, &films2, "Charlie", 2005).await;
    let delta = series(store, &shows, "Delta", 2003).await;
    probed_file(store, &films, &alpha, "alpha.mkv").await;
    probed_file(store, &films, &bravo, "bravo.mkv").await;
    probed_file(store, &films2, &charlie, "charlie.mkv").await;
    let delta_season = season(store, &delta, 1).await;
    let delta_episode = episode(store, &delta_season, 1, "Pilot").await;
    file_of(
        store,
        OWNER_EPISODE,
        &delta_episode.id,
        &shows,
        "s01e01.mkv",
        true,
    )
    .await;

    set_movie_fields(
        db,
        &alpha.id,
        "2001-05-01",
        Some(7.5),
        &["Anime", "Drama"],
        true,
    )
    .await;
    set_movie_fields(db, &bravo.id, "2005-06-01", Some(9.1), &["Drama"], true).await;
    set_movie_fields(db, &charlie.id, "", None, &["Anime"], true).await;
    set_series_fields(db, &delta.id, "2003-03-03", Some(9.5), &["Anime"], true).await;
}

pub(crate) fn title_names(rows: &[TitleListing]) -> Vec<String> {
    rows.iter()
        .map(|listing| {
            if listing.kind == TITLE_SERIES {
                listing.series.series.title.clone()
            } else {
                listing.movie.movie.title.clone()
            }
        })
        .collect()
}

pub(crate) fn all_scope() -> TitleScope {
    TitleScope {
        all: true,
        ..TitleScope::default()
    }
}

#[tokio::test]
async fn title_list_pages_by_key_without_repeats() {
    let (store, db) = clock_store().await;
    title_world(&store, &db).await;

    for sort in [
        "added_desc",
        "release_desc",
        "rating_desc",
        "episode_added_desc",
        "episode_aired_desc",
        "title",
    ] {
        let full = store
            .list_titles(&TitleQuery {
                scope: all_scope(),
                sort: sort.to_string(),
                limit: Some(10),
                ..TitleQuery::default()
            })
            .await
            .expect("full");
        let mut got = Vec::new();
        let mut after = None;
        for _ in 0..10 {
            let page = store
                .list_titles(&TitleQuery {
                    scope: all_scope(),
                    sort: sort.to_string(),
                    after: after.clone(),
                    limit: Some(1),
                    ..TitleQuery::default()
                })
                .await
                .expect("page");
            if page.is_empty() {
                break;
            }
            got.extend(title_names(&page));
            let last = page.last().expect("row");
            after = Some(TitleCursor {
                sort: sort.to_string(),
                key: last.key.clone(),
                id: last.id().to_string(),
            });
        }
        assert_eq!(got, title_names(&full), "{sort} paged");
    }
}

#[tokio::test]
async fn title_list_pages_by_offset() {
    let (store, db) = clock_store().await;
    title_world(&store, &db).await;
    let page = |kind: &str, offset: i64, limit: Option<i64>| TitleQuery {
        scope: all_scope(),
        filter: TitleFilter {
            kind: kind.to_string(),
            ..TitleFilter::default()
        },
        sort: "title".to_string(),
        offset,
        limit,
        ..TitleQuery::default()
    };
    let names = |q: TitleQuery| {
        let store = std::sync::Arc::clone(&store);
        async move { title_names(&store.list_titles(&q).await.expect("page")) }
    };

    assert_eq!(
        names(page("", 0, None)).await,
        ["Alpha", "Bravo", "Charlie", "Delta"],
        "no limit: every row"
    );
    // Movies and series merge, so the offset counts across both.
    assert_eq!(names(page("", 1, Some(2))).await, ["Bravo", "Charlie"]);
    assert_eq!(names(page("", 3, Some(5))).await, ["Delta"]);
    assert_eq!(names(page("", 2, None)).await, ["Charlie", "Delta"]);
    // One kind is one query, paged in SQL.
    assert_eq!(names(page(TITLE_MOVIE, 1, Some(1))).await, ["Bravo"]);
    assert_eq!(names(page(TITLE_MOVIE, 2, None)).await, ["Charlie"]);
    // Past the end, and limit 0.
    assert!(names(page("", 4, Some(2))).await.is_empty());
    assert!(names(page(TITLE_MOVIE, 9, Some(2))).await.is_empty());
    assert!(names(page("", 0, Some(0))).await.is_empty());

    // An offset counts from the cursor.
    let first = store
        .list_titles(&page("", 0, Some(1)))
        .await
        .expect("first");
    let after = TitleCursor {
        sort: "title".to_string(),
        key: first[0].key.clone(),
        id: first[0].id().to_string(),
    };
    let mut q = page("", 1, Some(1));
    q.after = Some(after);
    assert_eq!(names(q).await, ["Charlie"]);
}

#[tokio::test]
async fn title_count_follows_the_filters_not_the_page() {
    let (store, db) = clock_store().await;
    title_world(&store, &db).await;
    let count = |filter: TitleFilter, scope: TitleScope| {
        let store = std::sync::Arc::clone(&store);
        async move {
            store
                .count_titles(&TitleQuery {
                    scope,
                    filter,
                    sort: "title".to_string(),
                    // The page does not change the total.
                    offset: 2,
                    limit: Some(1),
                    ..TitleQuery::default()
                })
                .await
                .expect("count")
        }
    };
    assert_eq!(count(TitleFilter::default(), all_scope()).await, 4);
    let anime = TitleFilter {
        genre: "Anime".to_string(),
        ..TitleFilter::default()
    };
    assert_eq!(count(anime.clone(), all_scope()).await, 3);
    assert_eq!(
        count(
            TitleFilter {
                kind: TITLE_MOVIE.to_string(),
                ..anime
            },
            all_scope()
        )
        .await,
        2
    );
    assert_eq!(
        count(
            TitleFilter {
                year: 2005,
                ..TitleFilter::default()
            },
            all_scope()
        )
        .await,
        2
    );
    // Only the libraries in scope count.
    let films = store
        .list_libraries()
        .await
        .expect("libraries")
        .into_iter()
        .find(|l| l.name == "Films")
        .expect("films");
    let scope = TitleScope {
        all: false,
        libraries: vec![films.id.clone()],
    };
    assert_eq!(count(TitleFilter::default(), scope.clone()).await, 2);
    let hidden = TitleFilter {
        library_ids: vec!["not-in-scope".to_string()],
        ..TitleFilter::default()
    };
    assert_eq!(count(hidden, scope).await, 0);
}

// --- benchmark ---------------------------------------------------------

/// The Go benchmark `BenchmarkStampFiles500k`: 500,000 file rows stamped 500 at
/// a time on a file-backed SQLite database. Run with
/// `cargo test -p moss --lib stamp_files_500k -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark: builds 500k rows"]
async fn stamp_files_500k() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bench.db");
    let db = moss_platform::db::open_sqlite(&path.to_string_lossy())
        .await
        .expect("open");
    db.migrate().await.expect("migrate");
    let store = Store::new(db.clone());
    let mut library = Library {
        name: "Big".to_string(),
        kind: KIND_MOVIES.to_string(),
        root_path: "/big".to_string(),
        ..Library::default()
    };
    store.create_library(&mut library).await.expect("library");
    const ROWS: usize = 500_000;
    let mut tx = db.begin().await.expect("begin");
    for i in 0..ROWS {
        tx.execute(
            tx.query(
                "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) \
                 VALUES (?, 'movie', ?, ?, ?, 1, 1, 'v', 1)",
            )
            .bind(format!("file-{i:07}"))
            .bind(format!("movie-{i:07}"))
            .bind(library.id.clone())
            .bind(format!("Movies/Film {i:07} (2000)/Film {i:07} (2000).mkv")),
        )
        .await
        .expect("insert");
    }
    tx.commit().await.expect("commit");
    let ids: Vec<String> = (0..ROWS).map(|i| format!("file-{i:07}")).collect();
    let start = std::time::Instant::now();
    let scan_id = "scan-0";
    for chunk in ids.chunks(500) {
        store.stamp_files(chunk, scan_id).await.expect("stamp");
    }
    let elapsed = start.elapsed();
    let left = store
        .unstamped_files(&library.id, scan_id)
        .await
        .expect("unstamped");
    assert!(
        left.is_empty(),
        "unstamped after a full stamp: {}",
        left.len()
    );
    println!(
        "stamp_files_500k: {:.3}s total, {:.1} µs/row",
        elapsed.as_secs_f64(),
        elapsed.as_micros() as f64 / ROWS as f64
    );
}

/// The probe is stored apart from the file row: a file reads back with it, a
/// stamp leaves it alone, a save without it removes it, and it goes with the
/// file.
#[tokio::test]
async fn media_info_lives_in_its_own_table() {
    let (store, db) = clock_store().await;
    let library = library(&store).await;
    let dune = movie(&store, &library, "Dune", 2021).await;
    let mut file = file(&store, &library, &dune, "Dune (2021)/Dune.mkv").await;

    let file_id = file.id.clone();
    let count = || async {
        let row = db
            .query("SELECT COUNT(*) AS n FROM video_file_media WHERE file_id = ?")
            .bind(file_id.clone())
            .fetch_one(&db)
            .await
            .expect("count");
        row.get::<i64>("n").expect("n")
    };
    assert_eq!(count().await, 0, "an unprobed file has no probe row");

    file.media_info = r#"{"container":"matroska"}"#.to_string();
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("save");
    let got = store.get_video_file(&file.id).await.expect("get");
    assert_eq!(got.media_info, file.media_info);
    assert_eq!(count().await, 1);

    store
        .stamp_files(&[file.id.clone()], "scan-1")
        .await
        .expect("stamp");
    let got = store.get_video_file(&file.id).await.expect("get");
    assert_eq!(got.media_info, file.media_info, "a stamp keeps the probe");

    file.media_info.clear();
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("save");
    let got = store.get_video_file(&file.id).await.expect("get");
    assert!(got.media_info.is_empty());
    assert_eq!(count().await, 0);

    file.media_info = "{}".to_string();
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("save");
    db.query("DELETE FROM video_files WHERE id = ?")
        .bind(file.id.clone())
        .execute(&db)
        .await
        .expect("delete");
    assert_eq!(count().await, 0, "the probe goes with its file");
}

/// A library row with nothing to play is not `playable`, and a season counts
/// only the episodes that have a live file.
#[tokio::test]
async fn a_title_and_its_seasons_count_only_live_files() {
    let (store, _db) = store().await;
    let shows = show_library(&store).await;
    let series = super::series(&store, &shows, "Fawlty Towers", 1975).await;
    let season = super::season(&store, &series, 1).await;
    let first = episode(&store, &season, 1, "A Touch of Class").await;
    episode(&store, &season, 2, "The Builders").await;
    let mut title = TitleMetadata {
        kind: TITLE_SERIES.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "1".to_string(),
        title: "Fawlty Towers".to_string(),
        ..TitleMetadata::default()
    };
    store
        .upsert_title_metadata(&mut title)
        .await
        .expect("title");
    store
        .link_metadata(OWNER_SERIES, &series.id, &title.id, &[])
        .await
        .expect("link");

    let playable = || async {
        let links = store.title_links(&title.id).await.expect("links");
        links.iter().map(|l| l.playable).collect::<Vec<_>>()
    };
    let available = || async {
        let seasons = store
            .library_seasons(&title.id, &shows.id)
            .await
            .expect("seasons")
            .expect("in the library");
        (seasons[0].2, seasons[0].4)
    };
    assert_eq!(playable().await, [false]);
    assert_eq!(available().await, (2, 0));

    let file = episode_file(&store, &shows, &first, "e1.mkv").await;
    assert_eq!(playable().await, [true]);
    assert_eq!(available().await, (2, 1));

    store
        .mark_file_removed(&file.id, Timestamp(5_000))
        .await
        .expect("remove");
    assert_eq!(playable().await, [false]);
    assert_eq!(available().await, (2, 0));
}
