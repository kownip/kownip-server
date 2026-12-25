use std::sync::Arc;

use super::*;
use crate::progress::testenv::Env;
use crate::progress::{KIND_EPISODE, KIND_MOVIE};
use crate::sessions::{Registry, Session};
use moss_platform::changes::Change;
use moss_platform::timestamp::{Duration, SECOND};

fn service(env: &Env) -> Service {
    Service::new(
        Arc::clone(&env.store),
        Arc::clone(&env.items) as Arc<dyn Items>,
    )
}

fn user() -> identity::User {
    identity::User {
        id: "local".to_string(),
        ..identity::User::default()
    }
}

fn save(position_ms: i64) -> Save {
    Save {
        position_ms,
        duration_ms: 10_000,
        ..Save::default()
    }
}

fn report(position_ms: Option<i64>) -> Report {
    Report {
        position_ms,
        duration_ms: 10_000,
        ..Report::default()
    }
}

#[tokio::test]
async fn a_save_is_watched_from_the_threshold_on() {
    let env = Env::new().await;
    let service = service(&env);
    // (position, watched) with the built-in 90 %.
    for (position, watched) in [(8_999, false), (9_000, true), (9_500, true), (10_000, true)] {
        let stored = service
            .save(&user(), "m1", save(position))
            .await
            .expect("save");
        assert_eq!(stored.position_ms, position);
        assert_eq!(stored.watched, watched, "save at {position}");
    }
}

#[tokio::test]
async fn a_report_is_watched_from_the_threshold_on() {
    let env = Env::new().await;
    let service = service(&env);
    for (position, watched) in [(8_999, false), (9_000, true), (9_500, true)] {
        let stored = service
            .report(&user(), "m1", report(Some(position)))
            .await
            .expect("report")
            .expect("stored");
        assert_eq!(stored.position_ms, position);
        assert_eq!(stored.watched, watched, "report at {position}");
    }
}

#[tokio::test]
async fn the_threshold_follows_the_settings() {
    let env = Env::new().await;
    let service = service(&env).with_thresholds(Some(Thresholds::new(5, 80)));
    let stored = service
        .report(&user(), "m1", report(Some(8_000)))
        .await
        .expect("report")
        .expect("stored");
    assert!(stored.watched);
    let stored = service
        .save(&user(), "m2", save(7_999))
        .await
        .expect("save");
    assert!(!stored.watched);
}

#[tokio::test]
async fn an_explicit_watched_wins_over_the_threshold() {
    let env = Env::new().await;
    let service = service(&env);
    let mut early = save(1_000);
    early.watched = Some(true);
    assert!(
        service
            .save(&user(), "m1", early)
            .await
            .expect("save")
            .watched
    );
    let mut late = save(9_500);
    late.watched = Some(false);
    assert!(
        !service
            .save(&user(), "m1", late)
            .await
            .expect("save")
            .watched
    );
}

#[tokio::test]
async fn a_report_without_a_position_keeps_the_bookmark() {
    let env = Env::new().await;
    let service = service(&env);
    service
        .save(&user(), "m1", save(4_000))
        .await
        .expect("save");
    env.advance(1_000);

    for position in [Some(0), None] {
        let stored = service
            .report(&user(), "m1", report(position))
            .await
            .expect("report")
            .expect("stored");
        assert_eq!(stored.position_ms, 4_000, "{position:?}");
        assert_eq!(stored.updated_at.0, 1_000, "{position:?}: nothing written");
    }
    let kept = env
        .store
        .get("local", KIND_MOVIE, "m1")
        .await
        .expect("stored");
    assert_eq!(kept.position_ms, 4_000);
}

#[tokio::test]
async fn a_report_without_a_position_keeps_watched() {
    let env = Env::new().await;
    let service = service(&env);
    service
        .save(&user(), "m1", save(10_000))
        .await
        .expect("save");
    let stored = service
        .report(&user(), "m1", report(Some(0)))
        .await
        .expect("report")
        .expect("stored");
    assert!(stored.watched);
    assert_eq!(stored.position_ms, 10_000);
}

/// The one rule of every client: a replay moves the place and keeps the mark.
#[tokio::test]
async fn a_replay_keeps_the_mark_until_the_person_takes_it_away() {
    let env = Env::new().await;
    let service = service(&env);
    let user = user();
    let stored = |watched, replay, position_ms| (watched, replay, position_ms);
    let of = |e: &Entry| (e.watched, e.replay, e.position_ms);

    let first = service.save(&user, "m1", save(9_500)).await.expect("save");
    assert_eq!(of(&first), stored(true, false, 9_500));
    let web = service.save(&user, "m1", save(20)).await.expect("save");
    assert_eq!(of(&web), stored(true, true, 20));
    let app = service
        .report(&user, "m1", report(Some(3_000)))
        .await
        .expect("report")
        .expect("stored");
    assert_eq!(of(&app), stored(true, true, 3_000));
    // The replay reaches the end.
    let end = service.save(&user, "m1", save(9_900)).await.expect("save");
    assert_eq!(of(&end), stored(true, false, 9_900));

    service.save(&user, "m1", save(2_000)).await.expect("save");
    let mut unwatched = save(2_000);
    unwatched.watched = Some(false);
    let mark = service.save(&user, "m1", unwatched).await.expect("save");
    assert_eq!(of(&mark), stored(false, false, 2_000));

    // The person clears a mark while the player still saves: it stays away.
    service.save(&user, "m1", save(9_500)).await.expect("save");
    service.clear(&user, "m1").await.expect("clear");
    let late = service.save(&user, "m1", save(2_500)).await.expect("save");
    assert_eq!(of(&late), stored(false, false, 2_500));
}

/// A short second look is resumable and not in Continue Watching.
#[tokio::test]
async fn a_replay_joins_continue_watching_once_it_really_started() {
    let env = Env::new().await;
    let user = user();
    // (resume minimum, position of 10 000, in the row, resumes)
    for (min, position, listed, resumes) in [
        (0, 499, false, true),
        (0, 500, true, true),
        (2, 199, false, false),
        (2, 200, true, true),
        (10, 999, false, false),
        (10, 1_000, true, true),
    ] {
        let thresholds = Some(Thresholds::new(min, 90));
        let service = service(&env).with_thresholds(thresholds.clone());
        service.save(&user, "m1", save(10_000)).await.expect("save");
        assert!(service
            .continue_row(&user, 5)
            .await
            .expect("row")
            .is_empty());
        let entry = service
            .save(&user, "m1", save(position))
            .await
            .expect("save");
        let row = service.continue_row(&user, 5).await.expect("row");
        assert_eq!(row.len(), usize::from(listed), "min {min}, at {position}");
        assert_eq!(service.done(&entry), !listed, "min {min}, at {position}");
        let resume = crate::progress::resume::ResumeLookup::new(Arc::clone(&env.store))
            .with_thresholds(thresholds);
        let (_, found) =
            crate::start::Progress::resume_position(&resume, "local", KIND_MOVIE, "m1").await;
        assert_eq!(found, resumes, "min {min}, at {position}");
    }
}

/// An old episode that is played again moves nothing in the series.
#[tokio::test]
async fn a_replayed_episode_does_not_change_next_up() {
    let env = Env::new().await;
    env.items.set_series("s1", vec!["e1", "e2", "e3"]);
    let service = service(&env);
    let user = user();
    for id in ["e1", "e2"] {
        service.save(&user, id, save(10_000)).await.expect("save");
        env.advance(1_000);
    }
    let next = || async { service.next_up(&user, None, 10).await.expect("next up") };
    let watched = || async {
        let ids = ["e1", "e2", "e3"].map(String::from);
        let entries = env
            .store
            .list_for_owners("local", KIND_EPISODE, &ids)
            .await
            .expect("entries");
        entries.iter().filter(|e| e.watched).count()
    };
    assert_eq!((next().await, watched().await), (vec!["e3".to_string()], 2));
    service.save(&user, "e1", save(4_000)).await.expect("save");
    assert_eq!((next().await, watched().await), (vec!["e3".to_string()], 2));
    let row = service.continue_row(&user, 5).await.expect("row");
    assert_eq!(row[0].entry.owner_id, "e1", "the episode being replayed");
}

#[tokio::test]
async fn clear_removes_the_bookmark_and_the_mark() {
    let env = Env::new().await;
    let service = service(&env);
    service
        .save(&user(), "m1", save(10_000))
        .await
        .expect("save");
    service.clear(&user(), "m1").await.expect("clear");
    assert!(matches!(
        env.store.get("local", KIND_MOVIE, "m1").await,
        Err(super::super::Error::NotFound)
    ));
    // Clearing nothing is fine; an unknown item is not found.
    service.clear(&user(), "m1").await.expect("clear again");
    assert!(matches!(
        service.clear(&user(), "nope").await,
        Err(ServiceError::ItemNotFound(_))
    ));
}

#[tokio::test]
async fn a_report_without_a_position_and_no_bookmark_stores_nothing() {
    let env = Env::new().await;
    let service = service(&env);
    let stored = service
        .report(&user(), "m1", report(Some(0)))
        .await
        .expect("report");
    assert!(stored.is_none());
    assert!(matches!(
        env.store.get("local", KIND_MOVIE, "m1").await,
        Err(super::super::Error::NotFound)
    ));
}

#[tokio::test]
async fn a_report_past_the_duration_is_the_end() {
    let env = Env::new().await;
    let service = service(&env);
    let stored = service
        .report(&user(), "m1", report(Some(10_400)))
        .await
        .expect("report")
        .expect("stored");
    assert_eq!(stored.position_ms, 10_000);
    assert!(stored.watched);
}

#[tokio::test]
async fn writes_check_the_request_the_item_and_the_file() {
    let env = Env::new().await;
    let service = service(&env);
    let refused = |result: Result<Entry, ServiceError>| result.expect_err("refused");

    let mut no_duration = save(0);
    no_duration.duration_ms = 0;
    assert!(matches!(
        refused(service.save(&user(), "m1", no_duration).await),
        ServiceError::InvalidDuration
    ));
    assert!(matches!(
        refused(service.save(&user(), "m1", save(10_001)).await),
        ServiceError::InvalidPosition
    ));
    assert!(matches!(
        service.report(&user(), "m1", report(Some(-1))).await,
        Err(ServiceError::InvalidPosition)
    ));
    assert!(matches!(
        service.report(&user(), "nope", report(Some(1_000))).await,
        Err(ServiceError::ItemNotFound(id)) if id == "nope"
    ));
    let mut other_file = report(Some(1_000));
    other_file.file_id = "ef1".to_string();
    assert!(matches!(
        service.report(&user(), "m1", other_file).await,
        Err(ServiceError::FileNotFound { .. })
    ));
    let mut own_file = report(Some(1_000));
    own_file.file_id = "f1".to_string();
    let stored = service
        .report(&user(), "m1", own_file)
        .await
        .expect("report")
        .expect("stored");
    assert_eq!(stored.video_file_id, "f1");
}

/// Files of movie "m1" with these ids and durations.
async fn add_files(env: &Env, files: &[(&str, i64)]) {
    let db = env.store.db();
    db.query(
        "INSERT INTO libraries (id, name, kind, root_path, created_at)
		VALUES ('lib', 'Films', 'movies', '/films', 0)",
    )
    .execute(db)
    .await
    .expect("library");
    for (id, duration) in files {
        db.query(
            "INSERT INTO video_files
			(id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, duration_ms, added_at)
			VALUES (?, 'movie', 'm1', 'lib', ?, 1, 0, 'v', ?, 0)",
        )
        .bind(id.to_string())
        .bind(id.to_string())
        .bind(*duration)
        .execute(db)
        .await
        .expect("file");
    }
}

/// 147 minutes, and the 13 hours a browser once found for such a film.
const FILM_MS: i64 = 8_820_000;
const WRONG_MS: i64 = 47_789_000;

#[tokio::test]
async fn a_save_takes_the_duration_of_the_file_not_the_players() {
    let env = Env::new().await;
    let service = service(&env);
    add_files(&env, &[("f1", FILM_MS)]).await;
    let at = |position_ms, duration_ms| Save {
        position_ms,
        duration_ms,
        ..Save::default()
    };
    // (the client's position and duration, the stored position and mark)
    for (position, duration, stored_position, watched) in [
        (600_000, WRONG_MS, 600_000, false),
        (8_100_000, WRONG_MS, 8_100_000, true),
        (FILM_MS + 400, FILM_MS + 500, FILM_MS, true),
        // "Mark watched" sends the end by the catalog's runtime, or 1 of 1.
        (8_880_000, 8_880_000, FILM_MS, true),
        (1, 1, FILM_MS, true),
    ] {
        let stored = service
            .save(&user(), "m1", at(position, duration))
            .await
            .expect("save");
        assert_eq!(
            (stored.position_ms, stored.duration_ms, stored.watched),
            (stored_position, FILM_MS, watched),
            "{position} of {duration}"
        );
    }
    let kept = service.save(&user(), "m1", at(600_000, FILM_MS)).await;
    let kept = kept.expect("save");
    assert!(matches!(
        service
            .save(&user(), "m1", at(WRONG_MS - 50_000, WRONG_MS))
            .await,
        Err(ServiceError::PastTheEnd {
            duration_ms: FILM_MS
        })
    ));
    let stored = env.store.get("local", KIND_MOVIE, "m1").await;
    assert_eq!(stored.expect("stored"), kept);
    // A report has no refusal for a late position: it is the end.
    let mut late = report(Some(FILM_MS + 60_000));
    late.duration_ms = WRONG_MS;
    let stored = service.report(&user(), "m1", late).await.expect("report");
    let stored = stored.expect("stored");
    assert_eq!((stored.position_ms, stored.duration_ms), (FILM_MS, FILM_MS));
}

#[tokio::test]
async fn a_row_with_a_wrong_duration_reads_right() {
    let env = Env::new().await;
    // Two cuts: the wrong duration is nearer to neither, so the longer one.
    add_files(&env, &[("f1", FILM_MS), ("f2", FILM_MS - 1_200_000)]).await;
    let row = |position_ms, duration_ms, watched, file: &str| Entry {
        user_id: "local".to_string(),
        owner_kind: KIND_MOVIE.to_string(),
        owner_id: "m1".to_string(),
        video_file_id: file.to_string(),
        position_ms,
        duration_ms,
        watched,
        replay: false,
        updated_at: Timestamp::ZERO,
    };
    for (stored, position, duration) in [
        (row(13_000, WRONG_MS, false, ""), 13_000, FILM_MS),
        (
            row(13_000, WRONG_MS, false, "f2"),
            13_000,
            FILM_MS - 1_200_000,
        ),
        (
            row(13_000, FILM_MS - 1_200_100, false, ""),
            13_000,
            FILM_MS - 1_200_000,
        ),
        // A position the film does not have: nothing to resume.
        (row(WRONG_MS - 50_000, WRONG_MS, false, ""), 0, FILM_MS),
        (row(WRONG_MS - 50_000, WRONG_MS, true, ""), FILM_MS, FILM_MS),
    ] {
        let what = format!("{stored:?}");
        env.upsert(stored).await;
        let one = env.store.get("local", KIND_MOVIE, "m1").await.expect("get");
        assert_eq!(
            (one.position_ms, one.duration_ms),
            (position, duration),
            "{what}"
        );
        let ids = ["m1".to_string()];
        let listed = env.store.list_for_owners("local", KIND_MOVIE, &ids).await;
        assert_eq!(listed.expect("list"), std::slice::from_ref(&one), "{what}");
        assert_eq!(
            env.store.list_recent(5).await.expect("recent"),
            [one],
            "{what}"
        );
    }
}

/// Lets user "local" see no library at all.
struct SeesNothing;

#[async_trait::async_trait]
impl identity::Access for SeesNothing {
    async fn libraries(&self, _: &str) -> Result<Vec<String>, identity::Error> {
        Ok(Vec::new())
    }
}

/// Puts every item in the library `lib`.
struct OneLibrary;

#[async_trait::async_trait]
impl OwnerLibraries for OneLibrary {
    async fn owner_library_id(&self, _: &str, _: &str) -> moss_catalog::Result<String> {
        Ok("lib".to_string())
    }
}

#[tokio::test]
async fn an_item_in_a_library_the_user_may_not_see_is_not_found() {
    let env = Env::new().await;
    let service = service(&env).with_access(Arc::new(SeesNothing), Arc::new(OneLibrary));
    assert!(matches!(
        service.report(&user(), "m1", report(Some(1_000))).await,
        Err(ServiceError::ItemNotFound(_))
    ));
    assert!(matches!(
        service.save(&user(), "m1", save(1_000)).await,
        Err(ServiceError::ItemNotFound(_))
    ));
}

#[tokio::test]
async fn next_up_is_an_episode_with_a_file() {
    let env = Env::new().await;
    env.items.set_series("s1", vec!["e1", "e2", "e3"]);
    let service = service(&env);
    service
        .save(&user(), "e2", save(5_000))
        .await
        .expect("save");
    // (episodes without a file, what is next)
    for (gone, want) in [
        (vec![], vec!["e2"]),
        // The started episode has no file: the first one that plays.
        (vec!["e2"], vec!["e1"]),
        (vec!["e1", "e2"], vec!["e3"]),
        (vec!["e1", "e2", "e3"], vec![]),
        (vec![], vec!["e2"]),
    ] {
        *env.items.gone.lock().expect("gone") = gone.iter().map(|id| id.to_string()).collect();
        let next = service.next_up(&user(), None, 10).await.expect("next up");
        assert_eq!(next, want, "without a file: {gone:?}");
    }
}

/// The items announced to the user since the last call.
fn told(changes: &mut tokio::sync::broadcast::Receiver<moss_platform::changes::Batch>) -> usize {
    let mut told = 0;
    while let Ok(batch) = changes.try_recv() {
        for change in batch.iter() {
            assert_eq!(*change, Change::progress("local", "m1"));
            told += 1;
        }
    }
    told
}

/// Opens a play of `m1` by the test user at the fixture's time.
fn play(env: &Env, sessions: &Registry) -> String {
    let mut session = Session::default();
    session.user.id = "local".to_string();
    session.item.id = "m1".to_string();
    session.expires_at = Timestamp(i64::MAX);
    sessions.start(session, env.time())
}

/// The user's other devices hear of the first progress, of `watched` and of a
/// clear, and not of each save in between.
#[tokio::test]
async fn a_save_is_announced_when_it_changes_more_than_the_position() {
    let env = Env::new().await;
    let service = service(&env);
    let mut changes = env.store.db().changes().subscribe();

    for (position, news, what) in [
        (1_000, 1, "the first progress"),
        (2_000, 0, "a position that moves on"),
        (9_500, 1, "watched"),
        (9_600, 0, "still watched"),
        (3_000, 1, "played again"),
    ] {
        service
            .save(&user(), "m1", save(position))
            .await
            .expect("save");
        assert_eq!(told(&mut changes), news, "{what}");
        env.advance(1_000);
    }
    service.clear(&user(), "m1").await.expect("clear");
    assert_eq!(told(&mut changes), 1, "a clear");
    service.clear(&user(), "m1").await.expect("clear");
    assert_eq!(told(&mut changes), 0, "nothing to clear");
}

/// A replay keeps the watched mark, and each of its saves says "not watched":
/// only its start and its end are news.
#[tokio::test]
async fn a_replay_is_announced_when_it_begins_and_ends() {
    let env = Env::new().await;
    let service = service(&env);
    let mut changes = env.store.db().changes().subscribe();
    // (position, whether it is announced, watched, replay)
    for (position, news, watched, replay) in [
        (9_500, 1, true, false),
        (1_000, 1, true, true),
        (2_000, 0, true, true),
        (3_000, 0, true, true),
        (9_500, 1, true, false),
        (9_600, 0, true, false),
    ] {
        let saved = service
            .save(&user(), "m1", save(position))
            .await
            .expect("save");
        let entry = env.store.get("local", KIND_MOVIE, "m1").await.expect("row");
        assert_eq!(
            (entry.watched, entry.replay),
            (watched, replay),
            "{saved:?}"
        );
        assert_eq!(told(&mut changes), news, "at {position}");
        env.advance(1_000);
    }
}

/// A play is announced with its first save and with its stop. The player's last
/// save can arrive after its stop, and the place it ended at is then new.
#[tokio::test]
async fn a_play_is_announced_when_it_starts_and_ends() {
    let env = Env::new().await;
    let bus = env.store.db().changes().clone();
    let mut changes = bus.subscribe();
    let sessions = Arc::new(
        Registry::new(Duration(30 * SECOND.0), Duration(300 * SECOND.0)).with_changes(bus),
    );
    let clock = Arc::clone(&env.now);
    let store = Store::new(
        env.store.db().clone(),
        Some(Arc::new(move || *clock.lock().expect("clock"))),
    )
    .with_sessions(Arc::clone(&sessions));
    let service = Service::new(Arc::new(store), Arc::clone(&env.items) as Arc<dyn Items>);
    let put = async |position: i64| {
        env.advance(1_000);
        service
            .save(&user(), "m1", save(position))
            .await
            .expect("save");
    };
    put(1_000).await;
    assert_eq!(told(&mut changes), 1, "the first progress");

    env.advance(1_000);
    let id = play(&env, &sessions);
    assert_eq!(told(&mut changes), 0, "nothing is stored yet");
    put(2_000).await;
    assert_eq!(told(&mut changes), 1, "the first save of a play");
    put(3_000).await;
    assert_eq!(told(&mut changes), 0, "a position that moves on");
    assert!(sessions.stop(&id, "local", env.time()).is_some());
    assert_eq!(told(&mut changes), 1, "the stop");
    put(4_000).await;
    assert_eq!(told(&mut changes), 1, "the last save, after the stop");

    // The next play of the item is the one that counts.
    env.advance(1_000);
    play(&env, &sessions);
    put(5_000).await;
    assert_eq!(told(&mut changes), 1, "the first save of the next play");
    put(6_000).await;
    assert_eq!(told(&mut changes), 0, "a position that moves on");
}
