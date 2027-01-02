//! The recorder over a real database and registry: open, update, close,
//! reopen, forget, and the start-up close.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use super::*;
use crate::history::store::Store;
use crate::sessions::{self, Registry};
use moss_platform::changes::Change;
use moss_platform::db::dbtest;
use moss_platform::timestamp::Duration;

const MIN: i64 = 60_000;
const T0: i64 = 1_800_000_000_000;

struct Env {
    _db: dbtest::TestDb,
    clock: Arc<AtomicI64>,
    registry: Arc<Registry>,
    progress: Arc<progress::Store>,
    store: Store,
    recorder: Recorder,
}

impl Env {
    async fn new() -> Env {
        let db = dbtest::open_test_db().await;
        let clock = Arc::new(AtomicI64::new(T0));
        let now = {
            let clock = Arc::clone(&clock);
            Arc::new(move || Timestamp(clock.load(Ordering::SeqCst)))
                as Arc<dyn Fn() -> Timestamp + Send + Sync>
        };
        let registry = Arc::new(Registry::new(
            Duration(30 * SECOND.0),
            Duration(300 * SECOND.0),
        ));
        let progress = Arc::new(progress::Store::new(
            db.db().clone(),
            Some(Arc::clone(&now)),
        ));
        let store = Store::new(db.db().clone());
        let recorder = Recorder::new(store.clone(), Arc::clone(&registry), Arc::clone(&progress))
            .with_now(now);
        Env {
            _db: db,
            clock,
            registry,
            progress,
            store,
            recorder,
        }
    }

    fn now(&self) -> Timestamp {
        Timestamp(self.clock.load(Ordering::SeqCst))
    }

    fn at(&self, ms: i64) {
        self.clock.store(T0 + ms, Ordering::SeqCst);
    }

    async fn save_position(&self, owner: &str, position: i64, watched: bool) {
        self.progress
            .upsert(progress::Entry {
                user_id: "u1".to_string(),
                owner_kind: "movie".to_string(),
                owner_id: owner.to_string(),
                position_ms: position,
                duration_ms: 100 * MIN,
                watched,
                ..progress::Entry::default()
            })
            .await
            .expect("save position");
    }

    /// Opens a session in the registry and tells the recorder.
    async fn open(&self, owner: &str) -> String {
        self.open_as(owner, "").await
    }

    /// As [`Env::open`], from the client `client`.
    async fn open_as(&self, owner: &str, client: &str) -> String {
        self.open_with(owner, client, logic::MODE_REMUX).await
    }

    /// As [`Env::open_as`], in the delivery mode `mode`.
    async fn open_with(&self, owner: &str, client: &str, mode: &str) -> String {
        let now = self.now();
        let mut session = sessions::Session::default();
        session.user.id = "u1".to_string();
        session.mode = mode.to_string();
        session.expires_at = now.add(Duration(60 * 60 * SECOND.0));
        let id = self.registry.start(session, now);
        self.recorder
            .opened(Row {
                session_id: id.clone(),
                user_id: "u1".to_string(),
                owner_kind: "movie".to_string(),
                owner_id: owner.to_string(),
                library_id: "l1".to_string(),
                file_id: "f1".to_string(),
                mode: mode.to_string(),
                client_name: client.to_string(),
                duration_ms: 100 * MIN,
                started_at: now,
                last_seen_at: now,
                ..Row::default()
            })
            .await;
        id
    }

    /// A media request for the session now.
    fn request(&self, id: &str, bytes: u64) {
        assert!(self.registry.touch(id, self.now()));
        self.registry.add_bytes(id, bytes, self.now());
    }

    async fn stored(&self, id: &str) -> Row {
        let rows = self
            .store
            .range(Timestamp(0), Timestamp(i64::MAX), None)
            .await
            .expect("range");
        rows.into_iter()
            .find(|row| row.session_id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    }
}

#[tokio::test]
async fn open_update_close_reopen_and_forget() {
    let env = Env::new().await;
    env.save_position("m1", 10 * MIN, false).await;
    let id = env.open("m1").await;

    // The row is there at once, with the saved position as its start.
    let row = env.stored(&id).await;
    assert_eq!(row.start_position_ms, 10 * MIN);
    assert_eq!(row.ended_at, None);
    assert_eq!(row.started_at, Timestamp(T0));

    // Requests for 20 minutes: a pass stores the newest values.
    env.at(20 * MIN);
    env.request(&id, 4_000);
    env.save_position("m1", 25 * MIN, false).await;
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.last_seen_at, Timestamp(T0 + 20 * MIN));
    assert_eq!(row.bytes, 4_000);
    assert_eq!(row.ended_at, None);
    // A session still playing already counts what it watched.
    assert_eq!(row.end_position_ms, 25 * MIN);
    assert_eq!(row.watch_ms, 15 * MIN);

    // Five quiet minutes: dropped, the pass closes the row.
    env.at(26 * MIN);
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.ended_at, Some(Timestamp(T0 + 20 * MIN)));
    assert_eq!(row.end_position_ms, 25 * MIN);
    assert_eq!(row.watch_ms, 15 * MIN);
    assert!(!row.completed);
    assert_eq!(row.end_reason, "idle");

    // The player comes back: reopened.
    env.at(30 * MIN);
    env.request(&id, 1_000);
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.ended_at, None);
    assert_eq!(row.end_reason, "");
    assert_eq!(row.bytes, 5_000);

    // It finishes the film and goes quiet: closed again, computed again.
    env.save_position("m1", 95 * MIN, true).await;
    env.at(40 * MIN);
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.ended_at, Some(Timestamp(T0 + 30 * MIN)));
    assert_eq!(row.end_position_ms, 95 * MIN);
    // Moved 85 minutes in 30 minutes of requests.
    assert_eq!(row.watch_ms, 30 * MIN);
    assert!(row.completed);

    // The link expires. The registry keeps the session for its grace, so a
    // pass reads it once more; the next pass finds it gone and lets the
    // final row go.
    assert_eq!(env.recorder.tracked(), 1);
    env.at(61 * MIN);
    env.recorder.tick().await;
    assert_eq!(env.recorder.tracked(), 1);
    env.at(2 * 60 * MIN);
    env.recorder.tick().await;
    assert_eq!(env.recorder.tracked(), 1);
    env.at(2 * 60 * MIN + 2_000);
    env.recorder.tick().await;
    assert_eq!(env.recorder.tracked(), 0);
    assert_eq!(
        env.stored(&id).await.ended_at,
        Some(Timestamp(T0 + 30 * MIN))
    );
}

/// A direct-play session is recorded like any other: its row is there at once
/// with its mode, and each pass writes the session's news.
/// The library row of a film goes some time after its files. The history keeps
/// what it was.
#[tokio::test]
async fn a_row_keeps_the_tmdb_id_of_a_deleted_film() {
    let env = Env::new().await;
    let db = env._db.db();
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at, updated_at) \
         VALUES ('l1', 'L', 'movies', '/l', 1, 1)",
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) \
         VALUES ('m1', 'l1', 'A', 'a', 1, 1)",
        "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) \
         VALUES ('movie', 'm1', 'tmdb', '603')",
    ] {
        db.execute(sql).await.expect("setup");
    }
    let id = env.open("m1").await;
    for sql in [
        "DELETE FROM external_ids",
        "DELETE FROM movies WHERE id = 'm1'",
    ] {
        db.execute(sql).await.expect("delete");
    }
    let mut row = env.stored(&id).await;
    row.bytes = 7;
    env.store.save(&row).await.expect("save");
    let kept: Option<String> = db
        .query("SELECT tmdb_id FROM playback_history WHERE session_id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .expect("row")
        .get("tmdb_id")
        .expect("id");
    assert_eq!(kept.as_deref(), Some("603"));
}

#[tokio::test]
async fn a_direct_play_session_is_recorded() {
    let env = Env::new().await;
    let id = env.open_with("m1", "tv", logic::MODE_DIRECT).await;
    let row = env.stored(&id).await;
    assert_eq!(row.mode, logic::MODE_DIRECT);
    assert_eq!(row.ended_at, None);

    env.at(MIN);
    env.request(&id, 2_000);
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.mode, logic::MODE_DIRECT);
    assert_eq!(row.bytes, 2_000);
    assert_eq!(row.last_seen_at, Timestamp(T0 + MIN));
}

#[tokio::test]
async fn a_watched_title_starts_over_and_a_stale_row_is_not_the_sessions() {
    let env = Env::new().await;
    env.save_position("m1", 95 * MIN, true).await;
    env.at(MIN);
    let id = env.open("m1").await;
    assert_eq!(env.stored(&id).await.start_position_ms, 0);
    // No save while it was open: the old watched row does not complete it.
    env.at(10 * MIN);
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.ended_at, Some(Timestamp(T0 + MIN)));
    assert_eq!(row.watch_ms, 0);
    assert!(!row.completed);
}

/// A replay keeps the watched mark, and its session is complete only at the end.
#[tokio::test]
async fn a_short_replay_is_not_a_completed_session() {
    let env = Env::new().await;
    env.save_position("m1", 100 * MIN, true).await;
    env.at(MIN);
    let session = env.open("m1").await;
    env.at(2 * MIN);
    let replay = progress::Entry {
        user_id: "u1".to_string(),
        owner_kind: "movie".to_string(),
        owner_id: "m1".to_string(),
        position_ms: MIN,
        duration_ms: 100 * MIN,
        ..progress::Entry::default()
    };
    env.progress
        .save_playback(replay, None, moss_platform::timestamp::Duration::ZERO)
        .await
        .expect("replay");
    env.at(10 * MIN);
    env.recorder.tick().await;
    let row = env.stored(&session).await;
    assert!(row.ended_at.is_some());
    assert_eq!((row.start_position_ms, row.end_position_ms), (0, MIN));
    assert!(!row.completed);
}

#[tokio::test]
async fn a_later_session_ends_the_earlier_ones_reading() {
    let env = Env::new().await;
    let first = env.open("m1").await;
    // Ten minutes in, the player switches quality: a second session opens
    // with the position saved by the first.
    env.at(10 * MIN);
    env.request(&first, 100);
    env.save_position("m1", 10 * MIN, false).await;
    let second = env.open("m1").await;
    // The second session finishes the film.
    env.at(14 * MIN);
    env.request(&second, 100);
    env.save_position("m1", 99 * MIN, true).await;
    env.at(16 * MIN);
    env.recorder.tick().await;
    let row = env.stored(&first).await;
    assert_eq!(row.ended_at, Some(Timestamp(T0 + 10 * MIN)));
    assert_eq!(row.end_position_ms, 10 * MIN);
    assert_eq!(row.watch_ms, 10 * MIN);
    assert!(
        !row.completed,
        "the second session completed, not the first"
    );
}

#[tokio::test]
async fn rows_a_crash_left_open_close_at_start() {
    let env = Env::new().await;
    env.save_position("m1", 5 * MIN, false).await;
    let id = env.open("m1").await;
    env.at(8 * MIN);
    env.request(&id, 10);
    env.save_position("m1", 12 * MIN, false).await;
    env.recorder.tick().await;
    // The process dies here; a new one starts later.
    env.at(3 * 60 * MIN);
    let restarted = Recorder::new(
        env.store.clone(),
        Arc::new(Registry::new(
            Duration(30 * SECOND.0),
            Duration(300 * SECOND.0),
        )),
        Arc::clone(&env.progress),
    );
    assert_eq!(restarted.close_left_open().await.expect("close"), 1);
    let row = env.stored(&id).await;
    assert_eq!(row.ended_at, Some(Timestamp(T0 + 8 * MIN)));
    assert_eq!(row.watch_ms, 7 * MIN);
    assert_eq!(row.end_reason, "crashed");
    assert_eq!(restarted.close_left_open().await.expect("again"), 0);
}

#[tokio::test]
async fn a_failed_write_of_a_left_open_row_is_retried() {
    let env = Env::new().await;
    let id = env.open("m1").await;
    env.at(MIN);
    let restarted = Recorder::new(
        env.store.clone(),
        Arc::new(Registry::new(
            Duration(30 * SECOND.0),
            Duration(300 * SECOND.0),
        )),
        Arc::clone(&env.progress),
    );
    // The listing works but the write inside the first pass fails.
    {
        let rows = env.store.open_rows().await.expect("rows");
        assert_eq!(rows.len(), 1);
    }
    let db = env._db.db();
    let (block, unblock) = if db.is_postgres() {
        db.execute(
            "CREATE FUNCTION block() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN RAISE EXCEPTION 'blocked'; END $$",
        )
        .await
        .expect("function");
        (
            "CREATE TRIGGER block BEFORE UPDATE ON playback_history \
             FOR EACH ROW EXECUTE FUNCTION block()",
            "DROP TRIGGER block ON playback_history",
        )
    } else {
        (
            "CREATE TRIGGER block BEFORE UPDATE ON playback_history \
             BEGIN SELECT RAISE(ABORT, 'blocked'); END",
            "DROP TRIGGER block",
        )
    };
    db.execute(block).await.expect("trigger");
    assert_eq!(restarted.close_left_open().await.expect("list"), 1);
    assert_eq!(env.stored(&id).await.ended_at, None);
    assert_eq!(restarted.tracked(), 1);
    db.execute(unblock).await.expect("drop");
    restarted.tick().await;
    assert_eq!(env.stored(&id).await.end_reason, "crashed");
    restarted.tick().await;
    assert_eq!(restarted.tracked(), 0);
}

/// A player that went away without a stop: the pass that closes its row tells
/// the user's other devices, once. A stop tells them itself.
#[tokio::test]
async fn a_play_that_ends_without_a_stop_is_announced() {
    let env = Env::new().await;
    let gone = env.open("m1").await;
    let stopped = env.open("m2").await;
    env.request(&gone, 10);
    env.request(&stopped, 10);
    let mut changes = env.progress.db().changes().subscribe();
    env.at(MIN);
    assert!(env.registry.stop(&stopped, "u1", env.now()).is_some());
    env.recorder.tick().await;
    assert!(changes.try_recv().is_err(), "one plays, one was stopped");

    env.at(6 * MIN);
    env.recorder.tick().await;
    env.at(7 * MIN);
    env.recorder.tick().await;
    assert_eq!(env.stored(&gone).await.end_reason, "idle");
    let batch = changes.try_recv().expect("announced");
    assert_eq!(*batch, [Change::progress("u1", "m1")]);
    assert!(changes.try_recv().is_err(), "once");
}

#[tokio::test]
async fn the_player_stopping_closes_the_row_with_that_reason() {
    let env = Env::new().await;
    let id = env.open("m1").await;
    env.at(MIN);
    env.request(&id, 10);
    assert!(env.registry.stop(&id, "u1", env.now()).is_some());
    env.at(MIN + 1_000);
    env.recorder.tick().await;
    let row = env.stored(&id).await;
    assert_eq!(row.end_reason, "stopped");
    assert_eq!(row.ended_at, Some(Timestamp(T0 + MIN)));
}

#[tokio::test]
async fn a_link_that_expires_closes_the_row_as_expired() {
    let env = Env::new().await;
    let id = env.open("m1").await;
    // Still being requested when the link expires at 60 minutes.
    env.at(59 * MIN);
    env.request(&id, 10);
    env.at(61 * MIN);
    env.recorder.tick().await;
    assert_eq!(env.stored(&id).await.end_reason, "expired");
}

#[tokio::test]
async fn opening_the_same_title_on_the_same_client_replaces_the_session() {
    let env = Env::new().await;
    let first = env.open_as("m1", "tv").await;
    env.at(MIN);
    let second = env.open_as("m1", "tv").await;
    let other = env.open_as("m2", "tv").await;
    env.at(20 * MIN);
    env.recorder.tick().await;
    assert_eq!(env.stored(&first).await.end_reason, "replaced");
    // The same title on another client, or another title, is not replaced.
    assert_eq!(env.stored(&other).await.end_reason, "idle");
    assert_eq!(env.stored(&second).await.end_reason, "idle");
    let third = env.open_as("m3", "tv").await;
    let fourth = env.open_as("m3", "phone").await;
    env.at(40 * MIN);
    env.recorder.tick().await;
    assert_eq!(env.stored(&third).await.end_reason, "idle");
    assert_eq!(env.stored(&fourth).await.end_reason, "idle");
}

#[tokio::test]
async fn refused_starts_older_than_ninety_days_are_pruned() {
    use crate::history::refusals::{Refusal, Store as Refusals};
    let env = Env::new().await;
    let refusals = Refusals::new(env._db.db().clone());
    let recorder = Recorder::new(
        env.store.clone(),
        Arc::clone(&env.registry),
        Arc::clone(&env.progress),
    )
    .with_refusals(refusals.clone())
    .with_now({
        let clock = Arc::clone(&env.clock);
        Arc::new(move || Timestamp(clock.load(Ordering::SeqCst)))
    });
    let day = 24 * 60 * MIN;
    for (age_days, title) in [(91, "old"), (89, "new")] {
        refusals
            .add(&Refusal {
                user_id: "u1".to_string(),
                title_id: title.to_string(),
                reason: "cannot_play".to_string(),
                client_name: "tv".to_string(),
                refused_at: Timestamp(T0 - age_days * day),
            })
            .await
            .expect("add");
    }
    recorder.tick().await;
    let left = refusals
        .range(Timestamp(0), Timestamp(i64::MAX))
        .await
        .expect("range");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].title_id, "new");
}

/// The open findings of `verify-playback-history`: each test states a promise the
/// recorder does not keep yet, and is ignored until the code keeps it.
mod findings;
