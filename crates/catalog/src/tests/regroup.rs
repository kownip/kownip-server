//! Moving a series' episode rows when its episode order or its seasons
//! layout changes (`Store::regroup_episodes`).

use crate::*;

use super::{episode, episode_file, insert_watch_progress, season, series, show_library, store};

type Place = (i64, i64);

/// `n` episodes in one season (the folded listing, or absolute order).
fn flat(n: i64) -> Vec<Place> {
    (1..=n).map(|i| (1, i)).collect()
}

/// `n` episodes in seasons of `per` episodes.
fn split(n: i64, per: i64) -> Vec<Place> {
    (0..n).map(|i| (1 + i / per, 1 + i % per)).collect()
}

fn to_seasons(n: i64, per: i64) -> Regroup {
    Regroup {
        target: split(n, per),
        sources: vec![flat(n), split(n, per)],
        alternate: flat(n),
    }
}

fn to_absolute(n: i64, per: i64) -> Regroup {
    Regroup {
        target: flat(n),
        sources: vec![flat(n), split(n, per)],
        alternate: split(n, per),
    }
}

struct Row {
    season: i64,
    number: i64,
    absolute: Option<i64>,
    alt: (Option<i64>, Option<i64>),
    monitored: bool,
}

async fn row(db: &moss_platform::db::dbtest::TestDb, id: &str) -> Row {
    let r = db
        .query(
            "SELECT se.number AS season, e.number, e.absolute_number, e.alt_season, \
             e.alt_number, e.monitored, e.match_status FROM episodes e \
             JOIN seasons se ON se.id = e.season_id WHERE e.id = ?",
        )
        .bind(id)
        .fetch_one(db.db())
        .await
        .expect("row");
    Row {
        season: r.get("season").unwrap(),
        number: r.get("number").unwrap(),
        absolute: r.get("absolute_number").unwrap(),
        alt: (r.get("alt_season").unwrap(), r.get("alt_number").unwrap()),
        monitored: r.get("monitored").unwrap(),
    }
}

/// A row's season, number and match status (its absolute number may be
/// unset).
async fn row_place(db: &moss_platform::db::dbtest::TestDb, id: &str) -> (i64, i64, String) {
    let r = db
        .query(
            "SELECT se.number AS season, e.number, e.match_status FROM episodes e \
             JOIN seasons se ON se.id = e.season_id WHERE e.id = ?",
        )
        .bind(id)
        .fetch_one(db.db())
        .await
        .expect("row");
    (
        r.get("season").unwrap(),
        r.get("number").unwrap(),
        r.get("match_status").unwrap(),
    )
}

async fn season_shape(db: &moss_platform::db::dbtest::TestDb, series_id: &str) -> Vec<(i64, i64)> {
    db.query(
        "SELECT se.number, COUNT(e.id) AS n FROM seasons se \
         LEFT JOIN episodes e ON e.season_id = se.id WHERE se.series_id = ? \
         GROUP BY se.number ORDER BY se.number",
    )
    .bind(series_id)
    .fetch_all(db.db())
    .await
    .unwrap()
    .iter()
    .map(|r| (r.get("number").unwrap(), r.get("n").unwrap()))
    .collect()
}

async fn file_owner(db: &moss_platform::db::dbtest::TestDb, file_id: &str) -> String {
    db.query("SELECT owner_id FROM video_files WHERE id = ?")
        .bind(file_id)
        .fetch_one(db.db())
        .await
        .unwrap()
        .get("owner_id")
        .unwrap()
}

#[tokio::test]
async fn a_folded_season_splits_and_joins_again_keeping_every_row() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let show = series(&store, &lib, "Show", 2023).await;
    let specials = season(&store, &show, 0).await;
    let special = episode(&store, &specials, 1, "Special").await;
    // The listing folds 12 episodes into season 1; the aired seasons are
    // 6 + 6. No season 2 row or folder exists.
    let s1 = season(&store, &show, 1).await;
    db.query("UPDATE seasons SET monitored = TRUE WHERE id = ?")
        .bind(s1.id.as_str())
        .execute(db.db())
        .await
        .unwrap();
    let mut eps = Vec::new();
    for n in 1..=12 {
        eps.push(episode(&store, &s1, n, &format!("E{n}")).await);
    }
    // E7 (the aired S02E01) has a file and watch state, E8 is unmonitored.
    let file = episode_file(&store, &lib, &eps[6], "Show/Season 01/Show - S01E07.mkv").await;
    insert_watch_progress(&db, OWNER_EPISODE, &eps[6].id).await;
    db.query("UPDATE episodes SET monitored = FALSE WHERE id = ?")
        .bind(eps[7].id.as_str())
        .execute(db.db())
        .await
        .unwrap();

    // Seasons order: split into the aired seasons.
    let done = store
        .regroup_episodes(&show.id, &to_seasons(12, 6), None)
        .await
        .unwrap();
    assert!(done.moved());
    assert_eq!(
        season_shape(&db, &show.id).await,
        vec![(0, 1), (1, 6), (2, 6)]
    );
    let e7 = row(&db, &eps[6].id).await;
    assert_eq!((e7.season, e7.number), (2, 1));
    assert_eq!(e7.absolute, Some(7));
    assert_eq!(e7.alt, (Some(1), Some(7)));
    assert_eq!(
        file_owner(&db, &file.id).await,
        eps[6].id,
        "the file stays linked"
    );
    let watched = super::count(
        &db,
        "SELECT COUNT(*) AS n FROM watch_progress WHERE owner_id = ?",
        &[eps[6].id.clone().into()],
    )
    .await;
    assert_eq!(watched, 1, "the watch state stays");
    let e8 = row(&db, &eps[7].id).await;
    assert_eq!((e8.season, e8.number, e8.monitored), (2, 2, false));
    assert!(row(&db, &eps[0].id).await.monitored, "flags stay");
    let new_season_monitored: bool = db
        .query("SELECT monitored FROM seasons WHERE series_id = ? AND number = 2")
        .bind(show.id.as_str())
        .fetch_one(db.db())
        .await
        .unwrap()
        .get("monitored")
        .unwrap();
    assert!(
        new_season_monitored,
        "the new season takes its rows' monitoring"
    );
    let sp = row(&db, &special.id).await;
    assert_eq!((sp.season, sp.number), (0, 1), "specials stay");

    // Absolute order: join them in season 1 again; season 2 goes.
    let back = store
        .regroup_episodes(&show.id, &to_absolute(12, 6), None)
        .await
        .unwrap();
    assert!(back.moved());
    assert_eq!(season_shape(&db, &show.id).await, vec![(0, 1), (1, 12)]);
    for (i, e) in eps.iter().enumerate() {
        let r = row(&db, &e.id).await;
        let n = i as i64 + 1;
        assert_eq!((r.season, r.number, r.absolute), (1, n, Some(n)), "E{n}");
        assert_eq!(r.alt, (Some(1 + i as i64 / 6), Some(1 + i as i64 % 6)));
    }
    assert_eq!(file_owner(&db, &file.id).await, eps[6].id);
    assert!(!row(&db, &eps[7].id).await.monitored);

    // Again: nothing moves.
    let again = store
        .regroup_episodes(&show.id, &to_absolute(12, 6), None)
        .await
        .unwrap();
    assert!(!again.moved());
}

#[tokio::test]
async fn a_copy_whose_every_episode_is_held_moves_off_the_new_guide() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let show = series(&store, &lib, "Show", 2023).await;
    // Absolute order 1x1..1x4, with a file on 1x3, and a stray 2x1 a scan
    // made from a file named in seasons of 2.
    let s1 = season(&store, &show, 1).await;
    let s2 = season(&store, &show, 2).await;
    let mut eps = Vec::new();
    for n in 1..=4 {
        eps.push(episode(&store, &s1, n, &format!("E{n}")).await);
    }
    let copy = episode(&store, &s2, 1, "").await;
    episode_file(&store, &lib, &eps[2], "Show/Season 01/Show - S01E03.mkv").await;
    // The new guide is seasons of 3. 2x1 is episode 3 in seasons of 2 (the
    // filed 1x3 holds it) and episode 4 in seasons of 3 (1x4 holds it), so
    // it is a copy, and its place is episode 4's now.
    let plan = Regroup {
        target: split(4, 3),
        sources: vec![flat(4), split(4, 2), split(4, 3)],
        alternate: flat(4),
    };
    store.regroup_episodes(&show.id, &plan, None).await.unwrap();
    let e3 = row(&db, &eps[2].id).await;
    assert_eq!((e3.season, e3.number, e3.absolute), (1, 3, Some(3)));
    let e4 = row(&db, &eps[3].id).await;
    assert_eq!((e4.season, e4.number, e4.absolute), (2, 1, Some(4)));
    let c = row_place(&db, &copy.id).await;
    assert_eq!(c, (2, 2, MATCH_UNMATCHED.to_string()), "past episode 4");
    let absolute: Option<i64> = db
        .query("SELECT absolute_number FROM episodes WHERE id = ?")
        .bind(copy.id.as_str())
        .fetch_one(db.db())
        .await
        .unwrap()
        .get("absolute_number")
        .unwrap();
    assert_eq!(absolute, None);
}

/// Seasons of `per` from a listing of `n` episodes, in seasons order.
fn listed_seasons(n: i64, per: i64) -> Regroup {
    Regroup {
        target: split(n, per),
        sources: vec![split(n, per), flat(n)],
        alternate: flat(n),
    }
}

#[tokio::test]
async fn files_named_by_absolute_number_in_season_folders_move_to_their_episodes() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let show = series(&store, &lib, "Rin", 2022).await;
    // What a first scan makes of Sonarr's anime naming before any guide:
    // season 1 holds 001-004, season 2 holds 005-006 (rows 2x5, 2x6), and
    // 009, past the guide's last episode. 2x7 is named `S02E07`, and 3x6
    // is 006 in a season 3 folder: the guide's episode 6 airs in season 2.
    let s1 = season(&store, &show, 1).await;
    let s2 = season(&store, &show, 2).await;
    let s3 = season(&store, &show, 3).await;
    let mut first = Vec::new();
    for n in 1..=4 {
        let e = episode(&store, &s1, n, "").await;
        episode_file(&store, &lib, &e, &format!("Rin/Season 1/Rin - {n:03}.mkv")).await;
        first.push(e);
    }
    let mut second = Vec::new();
    for n in [5, 6] {
        let e = episode(&store, &s2, n, "").await;
        episode_file(&store, &lib, &e, &format!("Rin/Season 2/Rin - {n:03}.mkv")).await;
        second.push(e);
    }
    let named = episode(&store, &s2, 7, "").await;
    episode_file(&store, &lib, &named, "Rin/Season 2/Rin - S02E07.mkv").await;
    let past = episode(&store, &s2, 9, "").await;
    episode_file(&store, &lib, &past, "Rin/Season 2/Rin - 009.mkv").await;
    let elsewhere = episode(&store, &s3, 6, "").await;
    episode_file(&store, &lib, &elsewhere, "Rin/Season 3/Rin - 006.mkv").await;

    // The guide: two seasons of four.
    store
        .regroup_episodes(&show.id, &listed_seasons(8, 4), None)
        .await
        .unwrap();
    for (i, e) in first.iter().enumerate() {
        let r = row(&db, &e.id).await;
        let n = i as i64 + 1;
        assert_eq!((r.season, r.number, r.absolute), (1, n, Some(n)));
    }
    for (i, e) in second.iter().enumerate() {
        let r = row(&db, &e.id).await;
        let n = i as i64 + 1;
        assert_eq!(
            (r.season, r.number, r.absolute, r.alt),
            (2, n, Some(n + 4), (Some(1), Some(n + 4))),
            "{:03} is S02E{n:02}",
            n + 4
        );
    }
    // A name that gives its season is never read as an absolute number.
    let r = row(&db, &named.id).await;
    assert_eq!((r.season, r.number, r.absolute), (2, 7, None));
    // No episode 9; episode 6 does not air in season 3.
    let r = row(&db, &past.id).await;
    assert_eq!((r.season, r.number, r.absolute), (2, 9, None));
    let r = row(&db, &elsewhere.id).await;
    assert_eq!((r.season, r.number, r.absolute), (3, 6, None));

    // Again: nothing moves.
    let again = store
        .regroup_episodes(&show.id, &listed_seasons(8, 4), None)
        .await
        .unwrap();
    assert!(!again.moved());
}

#[tokio::test]
async fn a_bare_number_the_guide_has_in_its_season_stays_there() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let show = series(&store, &lib, "Show", 2022).await;
    // Seasons of 2 and 6: `Season 2/Show - 03.mkv` is S02E03 and also
    // absolute 3 (S02E01). The season and number the guide has win.
    let s2 = season(&store, &show, 2).await;
    let e = episode(&store, &s2, 3, "").await;
    episode_file(&store, &lib, &e, "Show/Season 2/Show - 03.mkv").await;
    let plan = Regroup {
        target: vec![
            (1, 1),
            (1, 2),
            (2, 1),
            (2, 2),
            (2, 3),
            (2, 4),
            (2, 5),
            (2, 6),
        ],
        sources: vec![
            vec![
                (1, 1),
                (1, 2),
                (2, 1),
                (2, 2),
                (2, 3),
                (2, 4),
                (2, 5),
                (2, 6),
            ],
            flat(8),
        ],
        alternate: flat(8),
    };
    store.regroup_episodes(&show.id, &plan, None).await.unwrap();
    let r = row(&db, &e.id).await;
    assert_eq!((r.season, r.number, r.absolute), (2, 3, Some(5)));
}

#[tokio::test]
async fn a_bare_number_at_the_show_root_is_its_absolute_place() {
    let (store, db) = store().await;
    let lib = show_library(&store).await;
    let show = series(&store, &lib, "Rin", 2022).await;
    // `Rin/Rin - 006.mkv` reads as 1x6: season 1 has four, so it is the
    // sixth episode of the absolute list, S02E02.
    let s1 = season(&store, &show, 1).await;
    let e = episode(&store, &s1, 6, "").await;
    episode_file(&store, &lib, &e, "Rin/Rin - 006.mkv").await;
    store
        .regroup_episodes(&show.id, &listed_seasons(8, 4), None)
        .await
        .unwrap();
    let r = row(&db, &e.id).await;
    assert_eq!((r.season, r.number, r.absolute), (2, 2, Some(6)));
}

#[test]
fn an_episode_airs_in_the_season_of_its_place_that_is_not_its_absolute_one() {
    // Seasons order: S02E01 is absolute 5, at (1, 5) in the other order.
    assert_eq!(aired_season((2, 1), Some((1, 5)), 5), 2);
    // Absolute order: (1, 5), aired as S02E01.
    assert_eq!(aired_season((1, 5), Some((2, 1)), 5), 2);
    // Season 1 is at (1, n) in both.
    assert_eq!(aired_season((1, 3), Some((1, 3)), 3), 1);
    assert_eq!(aired_season((1, 3), None, 3), 1);
}

#[test]
fn a_number_with_no_season_finds_the_episode_of_that_absolute_number_in_its_season() {
    let place = |id: &str, place, alternate, absolute| EpisodePlace {
        id: id.to_string(),
        place,
        alternate: Some(alternate),
        absolute: Some(absolute),
    };
    // Seasons of 4, in seasons order and in absolute order.
    for places in [
        vec![
            place("1x4", (1, 4), (1, 4), 4),
            place("2x1", (2, 1), (1, 5), 5),
            place("2x2", (2, 2), (1, 6), 6),
        ],
        vec![
            place("1x4", (1, 4), (1, 4), 4),
            place("2x1", (1, 5), (2, 1), 5),
            place("2x2", (1, 6), (2, 2), 6),
        ],
    ] {
        let found = |at| {
            at_absolute_in_season(&places, at, |p| p.absolute, EpisodePlace::aired_season)
                .map(|p| p.id.as_str())
        };
        assert_eq!(found((2, 5)), Some("2x1"));
        assert_eq!(found((2, 6)), Some("2x2"));
        // Absolute 5 airs in season 2, not 3; nothing is absolute 9.
        assert_eq!(found((3, 5)), None);
        assert_eq!(found((2, 9)), None);
    }
    // A row no guide placed has no absolute number.
    let unplaced = [EpisodePlace {
        id: "2x5".to_string(),
        place: (2, 5),
        alternate: None,
        absolute: None,
    }];
    assert_eq!(
        at_absolute_in_season(
            &unplaced,
            (2, 5),
            |p| p.absolute,
            EpisodePlace::aired_season
        )
        .map(|p| p.id.as_str()),
        None
    );
}
