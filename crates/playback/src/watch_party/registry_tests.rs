//! The room actor and registry tests. Time is paused; the test clock follows
//! tokio's clock.

use std::time::Duration;

use tokio::time::Instant;

use super::*;
use crate::watch_party::actor::{ConnectRequest, Connection, JoinError, JoinOutcome, ServerEvent};
use crate::watch_party::deps::fake::FakeDeps;
use crate::watch_party::deps::ItemFile;
use crate::watch_party::mem_store::MemStore;
use crate::watch_party::room::{Access, Caps, Command, Phase, SavedPhase, SettingsPatch};
use crate::watch_party::store::Store;
use moss_platform::changes::Batch;
use moss_platform::db::dbtest;

const T0: i64 = 1_793_275_200_000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

struct Fx {
    reg: Registry,
    store: Arc<MemStore>,
    deps: Arc<FakeDeps>,
    clock: Clock,
    bus: Bus,
}

fn test_clock() -> Clock {
    let base = Instant::now();
    Arc::new(move || Timestamp(T0 + base.elapsed().as_millis() as i64))
}

fn fixture() -> Fx {
    let store = Arc::new(MemStore::default());
    let deps = Arc::new(FakeDeps::default());
    let clock = test_clock();
    let bus = Bus::new();
    let reg = Registry::new(
        store.clone(),
        deps.clone(),
        clock.clone(),
        CancellationToken::new(),
        bus.clone(),
    );
    Fx {
        reg,
        store,
        deps,
        clock,
        bus,
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

async fn make(fx: &Fx, user: &str) -> RoomHandle {
    fx.reg
        .create(user.into(), user.into(), Some("item".into()), None, 0, None)
        .await
        .expect("create")
}

fn req(member: &str, user: &str) -> ConnectRequest {
    ConnectRequest {
        member_id: member.into(),
        user_id: user.into(),
        name: member.into(),
        caps: Caps { rate: true },
        has_code: false,
    }
}

/// The next event matching `pick`, skipping others.
async fn expect<T>(conn: &mut Connection, mut pick: impl FnMut(&ServerEvent) -> Option<T>) -> T {
    loop {
        let ev = tokio::time::timeout(Duration::from_secs(10), conn.events.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("connection closed");
        if let Some(v) = pick(&ev) {
            return v;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn create_makes_one_room_per_host() {
    let fx = fixture();
    let room = make(&fx, "u1").await;
    assert!(!room.snapshot().await.name.is_empty());
    assert_eq!(room.code().len(), 10);
    assert!(room.code().bytes().all(|b| CODE_ALPHABET.contains(&b)));
    let again = fx
        .reg
        .create("u1".into(), "u1".into(), Some("item".into()), None, 0, None)
        .await;
    assert!(matches!(again, Err(CreateError::UserInRoom)));
    let missing = fx
        .reg
        .create(
            "u2".into(),
            "u2".into(),
            Some("missing".into()),
            None,
            0,
            None,
        )
        .await;
    assert!(matches!(missing, Err(CreateError::NoFile)));
    let bad = fx
        .reg
        .create(
            "u2".into(),
            "u2".into(),
            Some("item".into()),
            None,
            0,
            Some("  ".into()),
        )
        .await;
    assert!(matches!(bad, Err(CreateError::BadName("empty"))));
    let lower = room.code().to_lowercase();
    let dashed = format!("{}-{}", &lower[..5], &lower[5..]);
    assert_eq!(fx.reg.by_code(&dashed).expect("by code").id(), room.id());
    assert_eq!(fx.reg.current("u1").await.expect("current").id(), room.id());
    assert!(fx.reg.current("u2").await.is_none());
}

#[tokio::test(start_paused = true)]
async fn the_end_of_an_item_moves_to_the_next() {
    let fx = fixture();
    fx.deps.set_file(
        "e1",
        ItemFile {
            item_id: "e1".into(),
            file_id: "f1".into(),
            duration_ms: 2000,
        },
    );
    fx.deps.set_next(
        "e1",
        ItemFile {
            item_id: "e2".into(),
            file_id: "f2".into(),
            duration_ms: 600_000,
        },
    );
    let room = fx
        .reg
        .create("u1".into(), "u1".into(), Some("e1".into()), None, 0, None)
        .await
        .expect("create");
    let a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    settle().await;
    let rev = room.snapshot().await.rev;
    a.send(Command::Ready {
        rev,
        position_ms: 0,
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let snap = room.snapshot().await;
    assert_eq!(snap.phase, Phase::Ended);
    let up = snap.up_next.expect("up next");
    assert_eq!(up.item_id, "e2");
    assert!(up.at.is_some());
    tokio::time::sleep(Duration::from_secs(11)).await;
    let snap = room.snapshot().await;
    assert_eq!(snap.item_id.as_deref(), Some("e2"));
    assert_eq!(snap.file_id.as_deref(), Some("f2"));
    assert!(matches!(snap.phase, Phase::Waiting { resume: true, .. }));
}

#[tokio::test(start_paused = true)]
async fn a_join_request_is_approved_by_the_host() {
    let fx = fixture();
    fx.deps.deny("u2", "item");
    let room = make(&fx, "u1").await;
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    assert_eq!(
        room.connect(req("b", "u2")).await.err(),
        Some(JoinError::NeedShare)
    );
    let asker = room.clone();
    let task = tokio::spawn(async move { asker.request_join("u2", "u2").await });
    let users = expect(&mut a, |e| match e {
        ServerEvent::SharePrompt { kind, users, .. } if *kind == "join" => Some(users.clone()),
        _ => None,
    })
    .await;
    assert_eq!(
        users,
        vec![crate::watch_party::room::NamedUser {
            user_id: "u2".into(),
            name: "u2".into()
        }]
    );
    a.send(Command::ShareDecision {
        user_id: "u2".into(),
        allow: true,
    })
    .await;
    assert_eq!(task.await.expect("join"), JoinOutcome::Approved);
    room.connect(req("b", "u2")).await.expect("now allowed");
}

#[tokio::test(start_paused = true)]
async fn the_idle_sweep_ends_a_room_idle_for_eight_days() {
    let fx = fixture();
    let room = make(&fx, "u1").await;
    let id = room.id().to_string();
    let old = Timestamp((fx.clock)().0 - 8 * DAY_MS);
    fx.store.touch(&id, old).await.expect("touch");
    fx.reg.sweep_once().await;
    settle().await;
    assert!(fx.store.load_all().await.expect("load").is_empty());
    assert!(fx.reg.by_id(&id).is_none());
    assert!(room.is_closed());
}

/// The room plays on for a while, but a server that starts again finds it
/// paused where the line was cut.
#[tokio::test(start_paused = true)]
async fn a_cut_line_is_saved_as_a_pause_and_goes_on_when_it_is_back() {
    let fx = fixture();
    let room = make(&fx, "u1").await;
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    let rev = a.snapshot.borrow().rev;
    a.send(Command::Ready {
        rev,
        position_ms: 0,
    })
    .await;
    a.snapshot.changed().await.expect("changed");
    let playing = a.snapshot.borrow().clone();
    assert_eq!(playing.phase, Phase::Playing);
    tokio::time::sleep(Duration::from_secs(10)).await;
    drop(a);
    settle().await;
    let saved = fx.store.load_all().await.expect("load").remove(0);
    assert_eq!(saved.phase, SavedPhase::Paused);
    assert!((9_900..=10_100).contains(&saved.position_ms), "{saved:?}");

    tokio::time::sleep(Duration::from_secs(8)).await;
    let a = room.connect(req("a", "u1")).await.expect("a");
    assert_eq!(*a.snapshot.borrow(), playing);
    a.send(Command::Here { auto: true }).await;
    let at = (fx.clock)();
    a.send(Command::Report {
        position_ms: at.0 - playing.anchor.0,
        at,
    })
    .await;
    settle().await;
    assert_eq!(*a.snapshot.borrow(), playing);
    let saved = fx.store.load_all().await.expect("load").remove(0);
    assert_eq!(saved.phase, SavedPhase::Playing);
}

/// Real time, real SQLite: create, connect, play, and the new rev is stored.
#[tokio::test]
async fn the_real_store_keeps_the_rev_after_a_play() {
    let db = dbtest::open_test_db().await;
    db.query(
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u1', 'u1', 'u1', 1, 1)",
    )
    .execute(db.db())
    .await
    .expect("user");
    let store = Arc::new(Store::new((*db).clone()));
    let reg = Registry::new(
        store.clone(),
        Arc::new(FakeDeps::default()),
        Arc::new(Timestamp::now),
        CancellationToken::new(),
        Bus::new(),
    );
    let room = reg
        .create("u1".into(), "u1".into(), Some("item".into()), None, 0, None)
        .await
        .expect("create");
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    let rev = a.snapshot.borrow().rev;
    a.send(Command::Ready {
        rev,
        position_ms: 0,
    })
    .await;
    a.snapshot.changed().await.expect("changed");
    let want = a.snapshot.borrow().rev;
    assert!(want > rev);
    let mut saved = 0;
    for _ in 0..100 {
        saved = store.load_all().await.expect("load")[0].rev;
        if saved == want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(saved, want);
    reg.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn the_minute_sweep_catches_an_access_change_that_sent_no_notice() {
    let fx = fixture();
    let reg = Registry::boot(
        fx.store.clone(),
        fx.deps.clone(),
        fx.clock.clone(),
        CancellationToken::new(),
        Bus::new(),
    )
    .await
    .expect("boot");
    let room = reg
        .create("u1".into(), "u1".into(), Some("item".into()), None, 0, None)
        .await
        .expect("create");
    let _a = room.connect(req("a", "u1")).await.expect("host");
    _a.send(Command::Here { auto: false }).await;
    let mut b = room.connect(req("b", "u2")).await.expect("member");
    b.send(Command::Here { auto: false }).await;
    // The access store changes and nobody tells the registry.
    fx.deps.deny("u2", "item");
    tokio::time::sleep(Duration::from_secs(30)).await;
    while let Ok(ev) = b.events.try_recv() {
        assert!(
            !matches!(ev, ServerEvent::Removed(_)),
            "not before the sweep"
        );
    }
    tokio::time::sleep(Duration::from_secs(31)).await;
    expect(&mut b, |e| {
        matches!(e, ServerEvent::Removed(_)).then_some(())
    })
    .await;
    reg.shutdown().await;
}

// ---- rooms without a title and set_item (L13) ----

async fn make_idle(fx: &Fx, user: &str) -> RoomHandle {
    fx.reg
        .create(user.into(), user.into(), None, None, 0, None)
        .await
        .expect("create idle")
}

fn set_item(item: &str) -> Command {
    Command::SetItem {
        item_id: item.into(),
        file_id: None,
        position_ms: None,
    }
}

#[tokio::test(start_paused = true)]
async fn set_item_asks_the_host_about_members_without_access() {
    let fx = fixture();
    fx.deps.deny("u2", "e1");
    let room = make_idle(&fx, "u1").await;
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    let _b = room.connect(req("b", "u2")).await.expect("b");
    _b.send(Command::Here { auto: false }).await;
    a.send(set_item("e1")).await;
    let (users, item, shareable) = expect(&mut a, |e| match e {
        ServerEvent::SharePrompt {
            kind: "item",
            users,
            item_id,
            shareable,
        } => Some((users.clone(), item_id.clone(), *shareable)),
        _ => None,
    })
    .await;
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].user_id, "u2");
    assert_eq!((item.as_str(), shareable), ("e1", true));
    assert_eq!(room.snapshot().await.item_id, None, "nothing changes yet");
    a.send(Command::NextDecision {
        choice: crate::watch_party::room::NextChoice::Share,
    })
    .await;
    settle().await;
    assert_eq!(room.snapshot().await.item_id.as_deref(), Some("e1"));
    let info = room.pass_info("u2").await.expect("info");
    assert!(info.holds_pass);
}

#[tokio::test(start_paused = true)]
async fn auto_next_asks_to_share_for_pass_only_guests_from_previous_episode() {
    let fx = fixture();
    fx.deps.set_file(
        "e1",
        ItemFile {
            item_id: "e1".into(),
            file_id: "f1".into(),
            duration_ms: 2000,
        },
    );
    fx.deps.set_next(
        "e1",
        ItemFile {
            item_id: "e2".into(),
            file_id: "f2".into(),
            duration_ms: 600_000,
        },
    );
    fx.deps.deny("u2", "e1");
    fx.deps.deny("u2", "e2");
    let room = fx
        .reg
        .create("u1".into(), "u1".into(), Some("e1".into()), None, 0, None)
        .await
        .expect("create");
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    a.send(Command::Share {
        user_ids: vec!["u2".into()],
    })
    .await;
    settle().await;
    let _b = room.connect(req("b", "u2")).await.expect("b");
    _b.send(Command::Here { auto: false }).await;
    settle().await;
    let rev = room.snapshot().await.rev;
    a.send(Command::Ready {
        rev,
        position_ms: 0,
    })
    .await;
    a.send(Command::ResumeNow).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    // u2 only had a pass for e1, so auto-next must prompt to share e2.
    let users = expect(&mut a, |e| match e {
        ServerEvent::SharePrompt {
            kind: "next",
            users,
            item_id,
            ..
        } if item_id == "e2" => Some(users.clone()),
        _ => None,
    })
    .await;
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].user_id, "u2");
    a.send(Command::NextDecision {
        choice: crate::watch_party::room::NextChoice::Share,
    })
    .await;
    settle().await;
    a.send(Command::NextNow).await;
    settle().await;
    assert_eq!(room.snapshot().await.item_id.as_deref(), Some("e2"));
    assert!(room.pass_info("u2").await.expect("pass").holds_pass);
}

#[tokio::test(start_paused = true)]
async fn joining_during_pending_set_item_rechecks_access_for_the_new_member() {
    let fx = fixture();
    fx.deps.set_file(
        "e1",
        ItemFile {
            item_id: "e1".into(),
            file_id: "f1".into(),
            duration_ms: 600_000,
        },
    );
    fx.deps.set_file(
        "e2",
        ItemFile {
            item_id: "e2".into(),
            file_id: "f2".into(),
            duration_ms: 600_000,
        },
    );
    fx.deps.deny("u2", "e2");
    fx.deps.deny("u3", "e1");
    fx.deps.deny("u3", "e2");
    let room = fx
        .reg
        .create("u1".into(), "u1".into(), Some("e1".into()), None, 0, None)
        .await
        .expect("create");
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    let _b = room.connect(req("b", "u2")).await.expect("b");
    _b.send(Command::Here { auto: false }).await;
    a.send(Command::Share {
        user_ids: vec!["u3".into()],
    })
    .await;
    settle().await;
    // Host picks e2 while only u1 and u2 are in the room.
    a.send(set_item("e2")).await;
    let first = expect(&mut a, |e| match e {
        ServerEvent::SharePrompt {
            kind: "item",
            users,
            ..
        } => Some(users.clone()),
        _ => None,
    })
    .await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].user_id, "u2");

    // u3 joins with its e1 pass before the host answers: the prompt refreshes with u3 included.
    let _c = room.connect(req("c", "u3")).await.expect("c");
    let refreshed = expect(&mut a, |e| match e {
        ServerEvent::SharePrompt {
            kind: "item",
            users,
            ..
        } => Some(users.clone()),
        _ => None,
    })
    .await;
    let ids: Vec<&str> = refreshed.iter().map(|u| u.user_id.as_str()).collect();
    assert_eq!(ids, vec!["u2", "u3"]);

    // Sharing now grants e2 passes to both u2 and u3.
    a.send(Command::NextDecision {
        choice: crate::watch_party::room::NextChoice::Share,
    })
    .await;
    settle().await;
    assert_eq!(room.snapshot().await.item_id.as_deref(), Some("e2"));
    assert!(room.pass_info("u2").await.expect("u2 pass").holds_pass);
    assert!(room.pass_info("u3").await.expect("u3 pass").holds_pass);
}

// ---- the queue and the suggestions ----

fn file(id: &str, duration_ms: i64) -> ItemFile {
    ItemFile {
        item_id: id.into(),
        file_id: format!("f-{id}"),
        duration_ms,
    }
}

async fn queue_error(conn: &mut Connection) -> &'static str {
    expect(conn, |e| match e {
        ServerEvent::Error(code) => Some(*code),
        _ => None,
    })
    .await
}

#[tokio::test(start_paused = true)]
async fn the_queue_plays_before_the_suggested_episode() {
    use crate::watch_party::room::QueueAt;
    let fx = fixture();
    fx.deps.set_file("e1", file("e1", 2000));
    fx.deps.set_next("e1", file("e2", 600_000));
    let room = fx
        .reg
        .create("u1".into(), "u1".into(), Some("e1".into()), None, 0, None)
        .await
        .expect("create");
    let a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    settle().await;
    // The next episode is suggested while the queue is empty.
    let snap = room.snapshot().await;
    assert_eq!(snap.suggested.len(), 1);
    assert_eq!(snap.suggested[0].item_id, "e2");
    a.send(Command::QueueAdd {
        item_id: "film".into(),
        at: QueueAt::End,
    })
    .await;
    settle().await;
    let snap = room.snapshot().await;
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].added_by, "u1");
    let rev = snap.rev;
    a.send(Command::Ready {
        rev,
        position_ms: 0,
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let snap = room.snapshot().await;
    assert_eq!(snap.phase, Phase::Ended);
    assert_eq!(snap.up_next.expect("up next").item_id, "film");
    tokio::time::sleep(Duration::from_secs(11)).await;
    let snap = room.snapshot().await;
    assert_eq!(snap.item_id.as_deref(), Some("film"));
    assert!(snap.queue.is_empty(), "the entry went with the switch");
    // The suggestion follows the title that plays now.
    assert!(snap.suggested.iter().all(|s| s.item_id != "film"));
}

#[tokio::test(start_paused = true)]
async fn an_empty_queue_advances_to_the_first_suggestion_of_the_chain() {
    use crate::watch_party::room::SuggestReason;
    let fx = fixture();
    fx.deps.set_file("e1", file("e1", 2000));
    fx.deps.set_suggestions(
        "e1",
        vec![
            (file("cw", 600_000), SuggestReason::ContinueWatching),
            (file("new", 600_000), SuggestReason::LatestAddedAny),
        ],
    );
    let room = fx
        .reg
        .create("u1".into(), "u1".into(), Some("e1".into()), None, 0, None)
        .await
        .expect("create");
    let a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    settle().await;
    let snap = room.snapshot().await;
    let ids: Vec<&str> = snap.suggested.iter().map(|s| s.item_id.as_str()).collect();
    assert_eq!(ids, ["cw", "new"]);
    a.send(Command::Ready {
        rev: snap.rev,
        position_ms: 0,
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(room.snapshot().await.up_next.expect("next").item_id, "cw");
}

#[tokio::test(start_paused = true)]
async fn queueing_a_suggestion_fills_the_list_up_again() {
    use crate::watch_party::room::{QueueAt, SuggestReason};
    let fx = fixture();
    fx.deps.set_suggestions(
        "item",
        vec![
            (file("s1", 600_000), SuggestReason::NextEpisode),
            (file("s2", 600_000), SuggestReason::ContinueWatching),
            (file("s3", 600_000), SuggestReason::Pick),
        ],
    );
    let room = make(&fx, "u1").await;
    let a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    settle().await;
    let ids = |room: &RoomHandle| {
        room.snapshot_now()
            .suggested
            .into_iter()
            .map(|s| s.item_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&room), ["s1", "s2", "s3"]);
    a.send(Command::QueueAdd {
        item_id: "s1".into(),
        at: QueueAt::End,
    })
    .await;
    settle().await;
    // The queued title is not suggested, and the room asked again.
    assert_eq!(ids(&room), ["s2", "s3"]);
    assert_eq!(room.snapshot_now().queue.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_actor_checks_the_file_and_the_senders_access_for_a_queue_add() {
    use crate::watch_party::room::QueueAt;
    let fx = fixture();
    fx.deps.deny("u2", "secret");
    let room = make(&fx, "u1").await;
    let mut a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    let mut b = room.connect(req("b", "u2")).await.expect("b");
    b.send(Command::Here { auto: false }).await;
    a.send(Command::QueueAdd {
        item_id: "missing-film".into(),
        at: QueueAt::End,
    })
    .await;
    assert_eq!(queue_error(&mut a).await, "no_file");
    // A member who has no access to the title cannot ask for it.
    b.send(Command::QueueRequest {
        item_id: "secret".into(),
    })
    .await;
    assert_eq!(queue_error(&mut b).await, "not_allowed");
    // A member asks for a title they may watch: the host sees the request.
    b.send(Command::QueueRequest {
        item_id: "film".into(),
    })
    .await;
    settle().await;
    let snap = room.snapshot().await;
    assert_eq!(snap.requests.len(), 1);
    a.send(Command::RequestAnswer {
        id: snap.requests[0].id,
        accept: true,
    })
    .await;
    settle().await;
    let snap = room.snapshot().await;
    assert!(snap.requests.is_empty());
    assert_eq!(snap.queue[0].item_id, "film");
    assert_eq!(snap.queue[0].added_by, "u2");
}

/// Real time, real SQLite: the queue and the history are stored, and a
/// restarted registry gives the room back with both.
#[tokio::test]
async fn the_real_store_keeps_the_queue_and_the_history() {
    use crate::watch_party::room::QueueAt;
    let db = dbtest::open_test_db().await;
    db.query(
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u1', 'u1', 'u1', 1, 1)",
    )
    .execute(db.db())
    .await
    .expect("user");
    let store = Arc::new(Store::new((*db).clone()));
    let reg = Registry::new(
        store.clone(),
        Arc::new(FakeDeps::default()),
        Arc::new(Timestamp::now),
        CancellationToken::new(),
        Bus::new(),
    );
    let room = reg
        .create("u1".into(), "u1".into(), Some("item".into()), None, 0, None)
        .await
        .expect("create");
    let a = room.connect(req("a", "u1")).await.expect("a");
    a.send(Command::Here { auto: false }).await;
    for item in ["x", "y", "z"] {
        a.send(Command::QueueAdd {
            item_id: item.into(),
            at: QueueAt::End,
        })
        .await;
    }
    a.send(Command::QueueMove { id: 3, to: 0 }).await;
    let mut saved = Vec::new();
    for _ in 0..100 {
        saved = store.load_all().await.expect("load")[0].queue.clone();
        if saved.len() == 3 && saved[0].item_id == "z" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let items: Vec<&str> = saved.iter().map(|e| e.item_id.as_str()).collect();
    assert_eq!(items, ["z", "x", "y"]);
    assert!(saved.iter().all(|e| e.added_by == "u1"));
    let rooms = store.load_all().await.expect("load");
    assert_eq!(rooms[0].history, ["item"]);

    // Deleting the room takes its rows with it.
    store.delete(&rooms[0].id).await.expect("delete");
    let left = db
        .db()
        .fetch_one("SELECT (SELECT COUNT(*) FROM watch_party_queue) + (SELECT COUNT(*) FROM watch_party_history) AS n")
        .await
        .expect("count");
    assert_eq!(left.get::<i64>("n").expect("n"), 0);
    reg.shutdown().await;
}

/// The member list the device has when it is told that another one watches.
async fn taken_over(conn: &mut Connection) -> Vec<(String, bool)> {
    let mut list = Vec::new();
    expect(conn, |ev| match ev {
        ServerEvent::Members(m) => {
            list = m.iter().map(|m| (m.id.clone(), m.watching)).collect();
            None
        }
        ServerEvent::TakenOver => Some(()),
        _ => None,
    })
    .await;
    list
}

#[tokio::test(start_paused = true)]
async fn the_last_device_that_watches_has_the_persons_place() {
    let fx = fixture();
    let room = make(&fx, "u1").await;
    let mut laptop = room.connect(req("laptop", "u1")).await.expect("laptop");
    laptop.send(Command::Here { auto: false }).await;
    let mut phone = room.connect(req("phone", "u1")).await.expect("phone");
    settle().await;
    while let Ok(ev) = laptop.events.try_recv() {
        assert!(!matches!(ev, ServerEvent::TakenOver), "only connected");
    }

    phone.send(Command::Here { auto: false }).await;
    assert_eq!(taken_over(&mut laptop).await, [("phone".into(), true)]);

    // The laptop stays connected, so it can take the place back.
    laptop.send(Command::Here { auto: false }).await;
    assert_eq!(taken_over(&mut phone).await, [("laptop".into(), true)]);
}

/// The rooms announced since the last call.
fn announced(heard: &mut tokio::sync::broadcast::Receiver<Batch>) -> Vec<Change> {
    let mut out = Vec::new();
    while let Ok(batch) = heard.try_recv() {
        out.extend(batch.iter().cloned());
    }
    out
}

/// A room is announced when it opens, when something that the lists show of
/// it changes, and when it ends; play, pause and seek announce nothing. Only
/// the server hears of it.
#[tokio::test(start_paused = true)]
async fn a_room_is_announced_when_its_list_entry_can_change() {
    let fx = fixture();
    let mut heard = fx.bus.subscribe();
    let room = make(&fx, "u1").await;
    let change = vec![Change::watch_party(room.id())];
    assert_eq!(announced(&mut heard), change, "opened");
    assert!(!change[0].audience.reaches("u1", true, |_| true));

    let a = room.connect(req("a", "u1")).await.expect("host");
    a.send(Command::Here { auto: false }).await;
    settle().await;
    announced(&mut heard); // the host's name takes the place of the saved one
    let rev = room.snapshot_now().rev;
    a.send(Command::Ready {
        rev,
        position_ms: 0,
    })
    .await;
    settle().await;
    assert!(room.snapshot_now().rev > rev);
    assert_eq!(announced(&mut heard), vec![], "play");

    let before = fx.reg.listed_revs("u3").await;
    let b = room.connect(req("b", "u2")).await.expect("member");
    settle().await;
    assert_eq!(announced(&mut heard), change, "a member came");
    assert_ne!(fx.reg.listed_revs("u3").await, before);

    let patch = SettingsPatch {
        access: Some(Access::Hidden),
        ..SettingsPatch::default()
    };
    a.send(Command::SetSettings(patch)).await;
    settle().await;
    assert_eq!(announced(&mut heard), change, "hidden");
    assert!(fx.reg.listed_revs("u3").await.is_empty());
    assert_eq!(fx.reg.listed_revs("u2").await.len(), 1);

    a.send(Command::End).await;
    settle().await;
    assert_eq!(announced(&mut heard), change, "ended");
    assert!(fx.reg.listed_revs("u2").await.is_empty());
    drop(b);
}

/// A user is in one room at a time. A room that let in a member of another room
/// could not be saved any more, and a restart lost all that happened in it.
#[tokio::test(start_paused = true)]
async fn a_member_of_one_room_is_not_let_into_another() {
    let fx = fixture();
    let first = make(&fx, "u1").await;
    let second = make(&fx, "u2").await;
    let host = fx.reg.connect(&second, req("h", "u2")).await.expect("host");
    let guest = fx.reg.connect(&first, req("g", "g")).await.expect("guest");
    let refused = fx.reg.connect(&second, req("g2", "g")).await.err();
    assert_eq!(refused, Some(JoinError::UserInRoom));
    host.send(Command::SetSettings(SettingsPatch {
        name: Some("Renamed".into()),
        ..SettingsPatch::default()
    }))
    .await;
    settle().await;
    let saved = fx.store.load_all().await.expect("load");
    let stored = saved.iter().find(|r| r.id == second.id()).expect("room");
    assert_eq!(stored.settings.name, "Renamed");

    // Offline the person keeps their place, and comes back to it. Another
    // device of the person is in the same room.
    drop(guest);
    settle().await;
    let refused = fx.reg.connect(&second, req("g2", "g")).await.err();
    assert_eq!(refused, Some(JoinError::UserInRoom));
    let _again = fx.reg.connect(&first, req("g", "g")).await.expect("again");
    let _tv = fx.reg.connect(&first, req("g-tv", "g")).await.expect("tv");
    assert_eq!(fx.reg.current("g").await.expect("room").id(), first.id());
}

/// The apps send `leave` and may ask for the next room at once.
#[tokio::test(start_paused = true)]
async fn a_person_who_left_or_whose_room_ended_joins_the_next_at_once() {
    let fx = fixture();
    let first = make(&fx, "u1").await;
    let second = make(&fx, "u2").await;
    let guest = fx.reg.connect(&first, req("g", "g")).await.expect("guest");
    guest.send(Command::Leave).await;
    let _guest = fx.reg.connect(&second, req("g", "g")).await.expect("left");
    let host = fx.reg.connect(&first, req("h", "u1")).await.expect("host");
    host.send(Command::End).await;
    let _host = fx.reg.connect(&second, req("h", "u1")).await.expect("over");
    let saved = fx.store.load_all().await.expect("load");
    let rooms: Vec<(&str, usize)> = saved
        .iter()
        .map(|r| (r.id.as_str(), r.members.len()))
        .collect();
    assert_eq!(rooms, [(second.id(), 3)]);
}

#[tokio::test(start_paused = true)]
async fn two_joins_at_once_put_a_person_in_one_room() {
    let fx = fixture();
    let first = make(&fx, "u1").await;
    let second = make(&fx, "u2").await;
    let (a, b) = tokio::join!(
        fx.reg.connect(&first, req("a", "g")),
        fx.reg.connect(&second, req("b", "g")),
    );
    assert_eq!(
        [a.err(), b.err()],
        [None, Some(JoinError::UserInRoom)],
        "the first one is in"
    );
}
