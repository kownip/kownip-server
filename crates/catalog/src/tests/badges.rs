//! The badges of the titles in a list: what the files say, what a series with
//! mixed files says, what belongs to one user, and that a page reads them at
//! once.

use serde_json::{json, Value};

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::badges::{TitleBadges, UserState, NEW_FOR_MS};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn video(width: i64, height: i64, hdr: &str) -> Track {
    Track {
        r#type: "video".to_string(),
        codec: "h265".to_string(),
        width,
        height,
        hdr_format: hdr.to_string(),
        ..Track::default()
    }
}

fn audio(codec: &str, channels: i64, language: &str) -> Track {
    Track {
        r#type: "audio".to_string(),
        codec: codec.to_string(),
        channels,
        language: language.to_string(),
        ..Track::default()
    }
}

/// A read file of an owner with these tracks.
async fn read_file(
    store: &Store,
    owner: (&str, &str),
    library: &Library,
    rel: &str,
    tracks: &[Track],
) -> VideoFile {
    let mut file = file_of(store, owner.0, owner.1, library, rel, true).await;
    let mut tracks = tracks.to_vec();
    let mut numbers = HashMap::new();
    for track in &mut tracks {
        let number = numbers.entry(track.r#type.clone()).or_insert(0);
        *number += 1;
        track.number = *number;
    }
    store
        .save_video_file(&mut file, &mut tracks)
        .await
        .expect("tracks");
    file
}

async fn film(store: &Store, library: &Library, title: &str, tracks: &[Track]) -> Movie {
    film_named(store, library, title, &format!("{title}.mkv"), tracks).await
}

async fn film_named(
    store: &Store,
    library: &Library,
    title: &str,
    rel: &str,
    tracks: &[Track],
) -> Movie {
    let movie = movie(store, library, title, 0).await;
    read_file(store, (OWNER_MOVIE, &movie.id), library, rel, tracks).await;
    movie
}

/// A series with one season `number` whose episodes hold these pictures.
async fn add_season(
    store: &Store,
    library: &Library,
    series: &Series,
    number: i64,
    pictures: &[(i64, i64, &str)],
) -> Vec<Episode> {
    let season = season(store, series, number).await;
    let mut out = Vec::new();
    for (i, (width, height, hdr)) in pictures.iter().enumerate() {
        let episode = episode(store, &season, i as i64 + 1, "Episode").await;
        let rel = format!("{}/s{number}e{i}.mkv", series.id);
        let tracks = [video(*width, *height, hdr), audio("aac", 2, "en")];
        read_file(store, (OWNER_EPISODE, &episode.id), library, &rel, &tracks).await;
        out.push(episode);
    }
    out
}

async fn one(store: &Store, user: &str, id: &str) -> TitleBadges {
    store
        .title_badges(Some(user), &[id], &[id])
        .await
        .expect("badges")
        .remove(id)
        .expect("the title")
}

async fn watch(db: &dbtest::TestDb, user: &str, kind: &str, id: &str, watched: bool) {
    db.query(
        "INSERT INTO watch_progress \
         (user_id, owner_kind, owner_id, position_ms, duration_ms, watched, updated_at) \
         VALUES (?, ?, ?, 1000, 5000, ?, 1)",
    )
    .bind(user)
    .bind(kind)
    .bind(id)
    .bind(watched)
    .execute(db.db())
    .await
    .expect("progress");
    db.query(
        "INSERT INTO progress_revisions (user_id, revision) VALUES (?, 1) \
         ON CONFLICT (user_id) DO UPDATE SET revision = progress_revisions.revision + 1",
    )
    .bind(user)
    .execute(db.db())
    .await
    .expect("revision");
}

/// Moves a library back in time, so its titles did not come with its first
/// scan.
async fn age_library(db: &dbtest::TestDb, library: &Library, days: i64) {
    db.query("UPDATE libraries SET created_at = created_at - ? WHERE id = ?")
        .bind(days * DAY)
        .bind(library.id.clone())
        .execute(db.db())
        .await
        .expect("library age");
}

#[tokio::test]
async fn a_film_says_what_its_file_holds() {
    let (store, _db) = clock_store().await;
    let library = library(&store).await;
    for (title, rel, tracks, resolution, hdr, sound) in [
        (
            "Scope",
            "Scope (2020)/Scope.2160p.TrueHD.Atmos.7.1.mkv",
            vec![
                video(3840, 1600, "dolby_vision_hdr10"),
                audio("truehd", 8, "en"),
            ],
            Some("2160p"),
            Some("dolby_vision"),
            Some("atmos"),
        ),
        (
            "Plus",
            "Plus/Plus [Remux-2160p][HDR10Plus][EAC3 5.1].mkv",
            vec![video(3840, 2160, "hdr10"), audio("eac3", 6, "en")],
            Some("2160p"),
            Some("hdr10plus"),
            Some("5.1"),
        ),
        (
            // The name says more than the file holds: the file is right.
            "Liar",
            "Liar/Liar.2160p.HDR10+.Atmos.mkv",
            vec![video(1920, 800, ""), audio("aac", 2, "en")],
            Some("1080p"),
            None,
            None,
        ),
        (
            // A word that only starts with "atmos" is not the format.
            "Atmosphere",
            "Atmosphere/Atmosphere.720p.mkv",
            vec![video(1280, 720, "hlg"), audio("eac3", 8, "en")],
            Some("720p"),
            Some("hlg"),
            Some("7.1"),
        ),
        (
            "Old",
            "Old/Old.mkv",
            vec![video(720, 576, ""), audio("ac3", 2, "en")],
            Some("sd"),
            None,
            None,
        ),
    ] {
        let movie = film_named(&store, &library, title, rel, &tracks).await;
        let got = one(&store, "ann", &movie.id).await;
        assert_eq!(
            (got.resolution, got.hdr, got.audio),
            (resolution, hdr, sound),
            "{title}"
        );
        assert_eq!((got.unwatched, got.status), (None, None), "{title}");
    }
}

#[tokio::test]
async fn a_file_that_is_not_read_or_is_gone_says_nothing() {
    let (store, _db) = clock_store().await;
    let library = library(&store).await;
    let waiting = movie(&store, &library, "Waiting", 0).await;
    file(&store, &library, &waiting, "Waiting.2160p.Atmos.mkv").await;
    assert_eq!(one(&store, "ann", &waiting.id).await.resolution, None);

    let gone = movie(&store, &library, "Gone", 0).await;
    let tracks = [video(3840, 2160, ""), audio("aac", 6, "en")];
    let file = read_file(
        &store,
        (OWNER_MOVIE, &gone.id),
        &library,
        "Gone.mkv",
        &tracks,
    )
    .await;
    store
        .mark_file_removed(&file.id, Timestamp(5))
        .await
        .expect("removed");
    let got = one(&store, "ann", &gone.id).await;
    assert_eq!((got.resolution, got.audio), (None, None));
}

/// The best file gives every value, so a title never says "4K" of one file
/// and "Dolby Vision" of another.
#[tokio::test]
async fn a_film_with_two_files_says_what_the_best_one_holds() {
    let (store, _db) = clock_store().await;
    let library = library(&store).await;
    let movie = film_named(
        &store,
        &library,
        "Two",
        "Two/Two.1080p.mkv",
        &[
            video(1920, 1080, "dolby_vision"),
            audio("aac", 8, "en"),
            audio("aac", 2, "fr"),
        ],
    )
    .await;
    read_file(
        &store,
        (OWNER_MOVIE, &movie.id),
        &library,
        "Two/Two.2160p.mkv",
        &[
            video(3840, 2160, "hdr10"),
            audio("aac", 6, "en"),
            audio("aac", 2, "en"),
            audio("aac", 2, "und"),
        ],
    )
    .await;
    let got = one(&store, "ann", &movie.id).await;
    assert_eq!(
        (got.resolution, got.hdr, got.audio, got.multi_audio),
        (Some("2160p"), Some("hdr10"), Some("5.1"), false)
    );
}

#[tokio::test]
async fn several_audio_languages_are_told_apart_from_several_tracks() {
    let (store, _db) = clock_store().await;
    let library = library(&store).await;
    let both = film(
        &store,
        &library,
        "Both",
        &[
            video(1920, 1080, ""),
            audio("aac", 2, "ja"),
            audio("aac", 2, "en"),
        ],
    )
    .await;
    assert!(one(&store, "ann", &both.id).await.multi_audio);
}

/// A series says what more than half of its episodes reach.
#[tokio::test]
async fn a_series_says_what_most_of_its_episodes_hold() {
    let (store, _db) = clock_store().await;
    let library = show_library(&store).await;
    const FHD: (i64, i64, &str) = (1920, 1080, "");
    const UHD: (i64, i64, &str) = (3840, 2160, "hdr10");
    const HD: (i64, i64, &str) = (1280, 720, "");
    for (title, pictures, want) in [
        ("One 4K", vec![UHD, FHD, FHD], (Some("1080p"), None)),
        ("Half 4K", vec![UHD, UHD, FHD, FHD], (Some("1080p"), None)),
        (
            "Most 4K",
            vec![UHD, UHD, FHD],
            (Some("2160p"), Some("hdr10")),
        ),
        // No class holds most, but most reach 1080p.
        ("Spread", vec![UHD, UHD, FHD, HD, HD], (Some("1080p"), None)),
    ] {
        let series = series(&store, &library, title, 0).await;
        add_season(&store, &library, &series, 1, &pictures).await;
        let got = one(&store, "ann", &series.id).await;
        assert_eq!((got.resolution, got.hdr), want, "{title}");
    }

    // An episode that is not read yet counts: one read 4K file of three says
    // nothing about the series.
    let series1 = series(&store, &library, "Unread", 0).await;
    add_season(&store, &library, &series1, 1, &[UHD]).await;
    let season2 = season(&store, &series1, 2).await;
    for number in 1..=2 {
        let episode = episode(&store, &season2, number, "Later").await;
        episode_file(&store, &library, &episode, &format!("later{number}.mkv")).await;
    }
    assert_eq!(one(&store, "ann", &series1.id).await.resolution, None);

    // Specials do not count, unless there is nothing else.
    let series2 = series(&store, &library, "Specials", 0).await;
    add_season(&store, &library, &series2, 0, &[UHD, UHD, UHD]).await;
    assert_eq!(
        one(&store, "ann", &series2.id).await.resolution,
        Some("2160p")
    );
    add_season(&store, &library, &series2, 1, &[HD]).await;
    assert_eq!(
        one(&store, "ann", &series2.id).await.resolution,
        Some("720p")
    );
}

#[tokio::test]
async fn the_rating_status_and_age_rating_are_the_stored_ones() {
    let (store, db) = clock_store().await;
    let library = show_library(&store).await;
    for (status, ratings, want_status, want_rating) in [
        (
            "Returning Series",
            r#"[{"source":"imdb","value":9.1,"votes":3},{"source":"tmdb","value":8.4,"votes":12}]"#,
            Some("returning"),
            Some(("tmdb", 8.4)),
        ),
        (
            "Ended",
            r#"[{"source":"imdb","value":9.1,"votes":3}]"#,
            Some("ended"),
            Some(("imdb", 9.1)),
        ),
        // Nobody voted: no star.
        (
            "Canceled",
            r#"[{"source":"tmdb","value":0,"votes":0}]"#,
            Some("canceled"),
            None,
        ),
        ("Planned", "", None, None),
    ] {
        let series = playable_series(&store, &library, status).await;
        db.query(
            "UPDATE series SET status = ?, ratings = ?, content_rating = 'TV-MA' WHERE id = ?",
        )
        .bind(status)
        .bind(ratings)
        .bind(series.id.clone())
        .execute(db.db())
        .await
        .expect("fields");
        let got = one(&store, "ann", &series.id).await;
        assert_eq!(got.status, want_status, "{status}");
        assert_eq!(
            got.rating.as_ref().map(|r| (r.source.as_str(), r.value)),
            want_rating,
            "{status}"
        );
        assert_eq!(got.content_rating, "TV-MA");
    }
}

/// The unwatched count and "new" belong to one user.
#[tokio::test]
async fn unwatched_and_new_are_the_users_own() {
    let (store, db) = clock_store().await;
    let library = show_library(&store).await;
    age_library(&db, &library, 2).await;
    let series = series(&store, &library, "Dark", 0).await;
    let hd = (1920, 1080, "");
    let episodes = add_season(&store, &library, &series, 1, &[hd, hd, hd]).await;
    // An episode without a file is not one to watch.
    let guide = season(&store, &series, 2).await;
    episode(&store, &guide, 1, "Not here").await;

    let until = Timestamp(
        store
            .get_series(&series.id)
            .await
            .expect("series")
            .added_at
            .0
            + NEW_FOR_MS,
    );
    let ann = one(&store, "ann", &series.id).await;
    assert_eq!((ann.unwatched, ann.new_until), (Some(3), Some(until)));

    watch(&db, "ann", OWNER_EPISODE, &episodes[0].id, true).await;
    watch(&db, "ann", OWNER_EPISODE, &episodes[1].id, false).await;
    let ann = one(&store, "ann", &series.id).await;
    assert_eq!((ann.unwatched, ann.new_until), (Some(2), None));
    let ben = one(&store, "ben", &series.id).await;
    assert_eq!((ben.unwatched, ben.new_until), (Some(3), Some(until)));

    // Without a user nothing is said about one.
    let nobody = store
        .title_badges(None, &[], &[&series.id])
        .await
        .expect("badges");
    let nobody = &nobody[&series.id];
    assert_eq!((nobody.unwatched, nobody.new_until), (None, None));
}

#[tokio::test]
async fn a_film_is_new_for_two_weeks_until_the_user_starts_it() {
    let (store, db) = clock_store().await;
    let library = library(&store).await;
    let tracks = [video(1920, 1080, "")];
    // It came with the first scan of its library.
    let first = film(&store, &library, "First", &tracks).await;
    assert_eq!(one(&store, "ann", &first.id).await.new_until, None);

    age_library(&db, &library, 30).await;
    let fresh = film(&store, &library, "Fresh", &tracks).await;
    assert!(one(&store, "ann", &fresh.id).await.new_until.is_some());
    // Monitored, no file yet: nothing to watch.
    let wanted = movie(&store, &library, "Wanted", 0).await;
    assert_eq!(one(&store, "ann", &wanted.id).await.new_until, None);

    watch(&db, "ann", OWNER_MOVIE, &fresh.id, false).await;
    assert_eq!(one(&store, "ann", &fresh.id).await.new_until, None);
    assert!(one(&store, "ben", &fresh.id).await.new_until.is_some());

    db.query("UPDATE movies SET added_at = added_at - ? WHERE id = ?")
        .bind(15 * DAY)
        .bind(fresh.id.clone())
        .execute(db.db())
        .await
        .expect("age");
    assert_eq!(one(&store, "ben", &fresh.id).await.new_until, None);
}

/// A film says how far the user is, on the duration of its file as the film's
/// own progress says it. A series is watched when no episode with a file is
/// left. Both are the user's own.
#[tokio::test]
async fn a_title_says_what_the_user_watched_of_it() {
    let (store, db) = clock_store().await;
    let films = library(&store).await;
    let tracks = [video(1920, 1080, "")];
    let film = film(&store, &films, "Started", &tracks).await;
    let state = async |user: &str, id: &str| one(&store, user, id).await.user_state;
    let nothing = Some(UserState::default());
    assert_eq!(state("ann", &film.id).await, nothing);

    // No file has a duration yet: the times are the stored ones.
    watch(&db, "ann", OWNER_MOVIE, &film.id, false).await;
    let started = |position, duration| {
        Some(UserState {
            watched: false,
            replay: false,
            progress: Some((position, duration)),
        })
    };
    assert_eq!(state("ann", &film.id).await, started(1000, 5000));
    db.query("UPDATE video_files SET duration_ms = 7000")
        .execute(db.db())
        .await
        .expect("duration");
    assert_eq!(state("ann", &film.id).await, started(1000, 7000));
    assert_eq!(state("ben", &film.id).await, nothing);
    db.query("UPDATE watch_progress SET watched = TRUE, position_ms = 5000")
        .execute(db.db())
        .await
        .expect("watched");
    let watched = |progress| {
        Some(UserState {
            watched: true,
            replay: false,
            progress,
        })
    };
    assert_eq!(state("ann", &film.id).await, watched(Some((7000, 7000))));
    // Watched, and played again: the place to go on from. A place that the
    // file does not have is no place, and not the end.
    for (position, place) in [(3000, 3000), (90_000, 0)] {
        db.query("UPDATE watch_progress SET replay = TRUE, position_ms = ?, duration_ms = 100000")
            .bind(position)
            .execute(db.db())
            .await
            .expect("replay");
        let again = UserState {
            watched: true,
            replay: true,
            progress: Some((place, 7000)),
        };
        assert_eq!(state("ann", &film.id).await, Some(again));
    }

    let shows = show_library(&store).await;
    let series = series(&store, &shows, "Dark", 0).await;
    // Nothing to watch is not watched.
    assert_eq!(state("ann", &series.id).await, nothing);
    let hd = (1920, 1080, "");
    let episodes = add_season(&store, &shows, &series, 1, &[hd, hd]).await;
    let guide = season(&store, &series, 2).await;
    episode(&store, &guide, 1, "Not here").await;
    watch(&db, "ann", OWNER_EPISODE, &episodes[0].id, true).await;
    assert_eq!(state("ann", &series.id).await, nothing);
    watch(&db, "ann", OWNER_EPISODE, &episodes[1].id, true).await;
    assert_eq!(state("ann", &series.id).await, watched(None));
    assert_eq!(state("ben", &series.id).await, nothing);

    let nobody = store.title_badges(None, &[&film.id], &[&series.id]).await;
    let nobody = nobody.expect("badges");
    assert!(nobody.values().all(|title| title.user_state.is_none()));
}

fn badges_of<'a>(body: &'a Value, id: &str) -> &'a Value {
    let items = body["items"].as_array().expect("items");
    let item = items.iter().find(|item| item["id"] == id).expect("item");
    &item["badges"]
}

/// Every list answers with the badges, and a cached page is never another
/// user's nor older than what the user watched.
#[tokio::test]
async fn the_lists_carry_the_badges_of_the_user_who_asks() {
    let env = env().await;
    let library = show_library(&env.store).await;
    let series = series(&env.store, &library, "Dark", 0).await;
    let uhd = (3840, 2160, "hdr10");
    let episodes = add_season(&env.store, &library, &series, 1, &[uhd, uhd]).await;

    for target in [
        "/api/v1/titles".to_string(),
        "/api/v1/rows/just_added".to_string(),
        format!("/api/v1/libraries/{}/titles", library.id),
    ] {
        let etag_of = |reply: &Reply| reply.header(http::header::ETAG);
        let ann = env.get_as("ann", &target).await;
        assert_eq!(ann.status, 200, "{}", ann.text());
        let unwatched = ann.json();
        let unwatched = badges_of(&unwatched, &series.id)["unwatched"].clone();
        assert_eq!(
            *badges_of(&ann.json(), &series.id),
            json!({ "resolution": "2160p", "hdr": "hdr10", "unwatched": unwatched }),
            "{target}"
        );
        assert_eq!(
            ann.json()["items"][0]["user_state"],
            json!({ "watched": false }),
            "{target}"
        );
        let ben = env.get_as("ben", &target).await;
        assert_ne!(etag_of(&ann), etag_of(&ben), "{target}: one tag per user");

        watch(&env.db, "ann", OWNER_EPISODE, &episodes[0].id, true).await;
        let after = env.get_as("ann", &target).await;
        assert_ne!(etag_of(&ann), etag_of(&after), "{target}: watched");
        assert_eq!(badges_of(&after.json(), &series.id)["unwatched"], 1);
        let same = env.get_as("ben", &target).await;
        assert_eq!(etag_of(&ben), etag_of(&same), "{target}: ben's page stays");
        assert_eq!(badges_of(&same.json(), &series.id)["unwatched"], 2);

        env.db
            .query("DELETE FROM watch_progress")
            .execute(env.db.db())
            .await
            .expect("forget");
    }
}

/// The release name of an import is written after the file, and it can be the
/// only one that says Atmos: a list that was read in between is old.
#[tokio::test]
async fn a_release_name_that_arrives_after_its_file_changes_the_list() {
    let env = env().await;
    let library = library(&env.store).await;
    let movie = movie(&env.store, &library, "Arrival", 0).await;
    let rel = "Arrival (2016)/Arrival WEBDL-2160p.mkv";
    let tracks = [video(3840, 2160, "hdr10"), audio("eac3", 6, "en")];
    let owner = (OWNER_MOVIE, movie.id.as_str());
    let file = read_file(&env.store, owner, &library, rel, &tracks).await;
    let before = env.get_as("ann", "/api/v1/titles").await;
    assert_eq!(badges_of(&before.json(), &movie.id)["audio"], "5.1");

    env.db
        .query(
            "INSERT INTO import_marks (library_id, rel_path, release_title, created_at) \
             VALUES (?, ?, 'Arrival.2016.2160p.WEB-DL.DDP5.1.Atmos.H.265-GRP', 1)",
        )
        .bind(library.id.clone())
        .bind(rel)
        .execute(env.db.db())
        .await
        .expect("mark");
    env.store
        .apply_file_quality(&file.id, &library.id, rel)
        .await;
    let after = env.get_as("ann", "/api/v1/titles").await;
    assert_ne!(
        before.header(http::header::ETAG),
        after.header(http::header::ETAG)
    );
    assert_eq!(badges_of(&after.json(), &movie.id)["audio"], "atmos");
}

/// The badges of a page read each table through an index: a list never scans
/// all episodes, files, tracks or progress rows.
#[tokio::test]
async fn the_badge_queries_use_the_indexes() {
    let (store, db) = clock_store().await;
    if db.db().is_postgres() {
        return;
    }
    for sql in [store.movie_badges_sql(3), store.series_badges_sql(3)] {
        let mut query = db.query(&format!("EXPLAIN QUERY PLAN {sql}"));
        for _ in 0..4 {
            query = query.bind("x");
        }
        let rows = query.fetch_all(db.db()).await.expect("plan");
        let plan: Vec<String> = rows
            .iter()
            .map(|row| row.get::<String>("detail").expect("detail"))
            .collect();
        let scans: Vec<&String> = plan
            .iter()
            .filter(|step| step.starts_with("SCAN") && *step != "SCAN q")
            .collect();
        assert!(scans.is_empty(), "{plan:#?}");
    }
}

/// A page of titles is read from the index of its order, the first one and a
/// deep one, on both databases: no sort, and no row before the page.
#[tokio::test]
async fn a_page_of_titles_is_read_in_the_order_of_an_index() {
    let (store, db) = clock_store().await;
    let postgres = db.db().is_postgres();
    let library = library(&store).await;
    let mut tx = db.db().begin().await.expect("begin");
    for i in 0..3_000 {
        tx.query(
            "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) \
             VALUES (?, ?, ?, ?, 1, 1)",
        )
        .bind(format!("m{i:04}"))
        .bind(library.id.clone())
        .bind(format!("Film {i:04}"))
        .bind(format!("film {i:04}"))
        .execute_tx(&mut tx)
        .await
        .expect("movie");
        tx.query(
            "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, \
             mtime_ms, version, added_at) VALUES (?, 'movie', ?, ?, ?, 1, 1, '1', 1)",
        )
        .bind(format!("f{i:04}"))
        .bind(format!("m{i:04}"))
        .bind(library.id.clone())
        .bind(format!("{i:04}.mkv"))
        .execute_tx(&mut tx)
        .await
        .expect("file");
    }
    tx.commit().await.expect("commit");
    db.db().execute("ANALYZE").await.expect("analyze");
    for after in [None, Some("film 2500")] {
        let query = TitleQuery {
            sort: TitleSort::Title.as_str().to_string(),
            after: after.map(|key| TitleCursor {
                sort: TitleSort::Title.as_str().to_string(),
                key: key.to_string(),
                id: "m2500".to_string(),
            }),
            ..TitleQuery::default()
        };
        for branch_library in ["", library.id.as_str()] {
            let (sql, args) = store.film_page_sql(&query, branch_library).expect("sql");
            let explain = if postgres {
                "EXPLAIN"
            } else {
                "EXPLAIN QUERY PLAN"
            };
            let mut plan = db.query(&format!("{explain} {sql}"));
            for arg in args {
                plan = plan.bind(arg);
            }
            let rows = plan.fetch_all(db.db()).await.expect("plan");
            let column = if postgres { "QUERY PLAN" } else { "detail" };
            let plan: Vec<String> = rows
                .iter()
                .map(|row| row.get::<String>(column).expect("step"))
                .collect();
            let text = plan.join("\n");
            let indexes = ["movies_title", "movies_library_title"];
            assert!(indexes.iter().any(|name| text.contains(name)), "{text}");
            assert!(!text.contains("Sort Key: movies.sort_title"), "{text}");
            // A deep page starts at its cursor.
            let seeks = |step: &String| {
                step.contains("SEARCH movies")
                    || (step.contains("Index Cond") && step.contains("ROW("))
            };
            assert!(after.is_none() || plan.iter().any(seeks), "{text}");
        }
    }
}

// --- benchmark ---------------------------------------------------------

/// What the badges add to a page of titles, on a file-backed SQLite database
/// with 10,000 titles: 6,000 films and 4,000 series of 30 episodes, each file
/// with a picture and two sound tracks, and a user who watched a third. Run with
/// `cargo test --release -p moss-catalog --lib badge_pages_10k -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark: builds 10,000 titles"]
async fn badge_pages_10k() {
    use crate::reads::{Reads, TitleRequest, TitleStart};

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bench.db");
    let db = db::open_sqlite(&path.to_string_lossy())
        .await
        .expect("open");
    db.migrate().await.expect("migrate");
    let store = Arc::new(Store::new(db.clone()));
    let films = library(&store).await;
    let shows = show_library(&store).await;
    let mut tx = db.begin().await.expect("begin");
    let ratings = r#"[{"source":"tmdb","value":7.4,"votes":900}]"#;
    let mut owners: Vec<(&str, String, String)> = Vec::new();
    for i in 0..6_000 {
        let id = format!("movie-{i:05}");
        tx.execute(
            tx.query(
                "INSERT INTO movies (id, library_id, title, sort_title, ratings, rating, added_at, updated_at) \
                 VALUES (?, ?, ?, ?, ?, 7.4, ?, 1)",
            )
            .bind(id.clone())
            .bind(films.id.clone())
            .bind(format!("Film {i:05}"))
            .bind(format!("film {i:05}"))
            .bind(ratings)
            .bind(i as i64),
        )
        .await
        .expect("movie");
        owners.push((OWNER_MOVIE, id, films.id.clone()));
    }
    for i in 0..4_000 {
        let id = format!("series-{i:05}");
        tx.execute(
            tx.query(
                "INSERT INTO series (id, library_id, title, sort_title, ratings, rating, added_at, updated_at) \
                 VALUES (?, ?, ?, ?, ?, 7.4, ?, 1)",
            )
            .bind(id.clone())
            .bind(shows.id.clone())
            .bind(format!("Show {i:05}"))
            .bind(format!("show {i:05}"))
            .bind(ratings)
            .bind(i as i64),
        )
        .await
        .expect("series");
        for number in 1..=3 {
            let season = format!("{id}-s{number}");
            tx.execute(
                tx.query(
                    "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES (?, ?, ?, 1, 1)",
                )
                .bind(season.clone())
                .bind(id.clone())
                .bind(number as i64),
            )
            .await
            .expect("season");
            for e in 1..=10 {
                let episode = format!("{season}-e{e:02}");
                tx.execute(
                    tx.query(
                        "INSERT INTO episodes (id, series_id, season_id, number, title, has_file, added_at, updated_at) \
                         VALUES (?, ?, ?, ?, 'Episode', TRUE, 1, 1)",
                    )
                    .bind(episode.clone())
                    .bind(id.clone())
                    .bind(season.clone())
                    .bind(e as i64),
                )
                .await
                .expect("episode");
                owners.push((OWNER_EPISODE, episode, shows.id.clone()));
            }
        }
    }
    for (i, (kind, owner, library)) in owners.iter().enumerate() {
        let file = format!("file-{i:06}");
        tx.execute(
            tx.query(
                "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at, probed_at) \
                 VALUES (?, ?, ?, ?, ?, 1, 1, 'v', 1, 1)",
            )
            .bind(file.clone())
            .bind(*kind)
            .bind(owner.clone())
            .bind(library.clone())
            .bind(format!("Folder {i:06}/Name.{i:06}.2160p.WEB-DL.DDP5.1.Atmos.HDR.H.265-GRP.mkv")),
        )
        .await
        .expect("file");
        for (number, kind) in [(1, "video"), (1, "audio"), (2, "audio")] {
            tx.execute(
                tx.query(
                    "INSERT INTO tracks (id, video_file_id, type, number, codec, language, channels, width, height, hdr_format) \
                     VALUES (?, ?, ?, ?, 'eac3', ?, 6, 3840, 2160, 'hdr10')",
                )
                .bind(format!("{file}-{kind}{number}"))
                .bind(file.clone())
                .bind(kind)
                .bind(number as i64)
                .bind(if number == 1 { "en" } else { "fr" }),
            )
            .await
            .expect("track");
        }
        if i % 3 == 0 {
            tx.execute(
                tx.query(
                    "INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, watched, updated_at) \
                     VALUES ('ann', ?, ?, 1, 1, TRUE, 1)",
                )
                .bind(*kind)
                .bind(owner.clone()),
            )
            .await
            .expect("progress");
        }
    }
    tx.commit().await.expect("commit");
    db.execute("ANALYZE").await.expect("analyze");

    let reads = Reads::new(Arc::clone(&store), None);
    let ann = moss_platform::identity::User {
        id: "ann".to_string(),
        username: "ann".to_string(),
        display_name: "Ann".to_string(),
        is_admin: true,
    };
    for (name, kind, limit) in [
        ("films, 50", TITLE_MOVIE, 50),
        ("films, 200", TITLE_MOVIE, 200),
        ("series, 50", TITLE_SERIES, 50),
        ("series, 200", TITLE_SERIES, 200),
    ] {
        let mut conn = db.acquire().await.expect("connection");
        let mut held = db::DbRef::Conn(&mut conn);
        let set = reads
            .visible_titles_on(&mut held, Some(&ann))
            .await
            .expect("set");
        let (mut list, mut badges) = (Vec::new(), Vec::new());
        for _ in 0..21 {
            let request = TitleRequest {
                filter: TitleFilter {
                    kind: kind.to_string(),
                    ..TitleFilter::default()
                },
                sort: TitleSort::Title,
                search: String::new(),
                start: TitleStart::Offset(1_000),
                limit: Some(limit),
                total: false,
            };
            let start = std::time::Instant::now();
            let page = reads
                .titles_on(&mut held, &set, request)
                .await
                .expect("page");
            list.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = std::time::Instant::now();
            let found = reads
                .badges_on(&mut held, Some(&ann), &page.items)
                .await
                .expect("badges");
            badges.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(found.len() as i64, limit);
        }
        let median = |times: &mut Vec<f64>| {
            times.sort_by(f64::total_cmp);
            times[times.len() / 2]
        };
        println!(
            "badge_pages_10k: {name}: titles {:.2} ms, badges {:.2} ms",
            median(&mut list),
            median(&mut badges)
        );
    }
}
