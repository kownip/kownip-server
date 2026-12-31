//! The session registry tests, ported from
//! `internal/playback/sessions/sessions_test.go`.

use super::*;

const TEST_IDLE: i64 = 30;
const TEST_DROP: i64 = 300;

fn t0() -> Timestamp {
    // 2026-10-29T12:00:00Z
    Timestamp(1_793_275_200_000)
}

fn new_registry() -> Registry {
    Registry::new(secs(TEST_IDLE), secs(TEST_DROP))
}

fn secs(n: i64) -> Duration {
    Duration(n * 1_000_000_000)
}

fn start_at(registry: &Registry, now: Timestamp, mode: &str) -> String {
    registry.start(
        Session {
            user: User {
                id: "local".to_string(),
                name: "local".to_string(),
            },
            item: Item {
                id: "movie-1".to_string(),
                kind: "movie".to_string(),
                title: "Alien".to_string(),
                year: 1979,
                ..Item::default()
            },
            file_id: "file-1".to_string(),
            mode: mode.to_string(),
            expires_at: now.add(secs(3600)),
            ..Session::default()
        },
        now,
    )
}

#[test]
fn readers_hide_expired_sessions_without_a_sweep() {
    // Profile P5: the sweep runs at most once a second, so every reader must
    // treat an expired session as absent itself. Here the expired session is
    // still in the map when the readers are asked.
    let registry = new_registry();
    let id = start_at(&registry, t0(), "transcode");
    let expiry = t0().add(secs(3600));
    assert!(registry.touch(&id, expiry.sub(secs(1))));
    // A start one second before the check sets the sweep clock, so the pass is
    // not due yet.
    let live = start_at(&registry, expiry.sub(secs(1)), "remux");
    let now = expiry.add(Duration(500 * 1_000_000));

    assert_eq!(
        registry
            .inner
            .lock()
            .expect("sessions: lock")
            .sessions
            .len(),
        2,
        "the expired session is still held: the sweep is rate-limited"
    );
    let views = registry.snapshot(now);
    assert_eq!(views.len(), 1, "an expired session is not listed");
    assert_eq!(views[0].session.id, live, "the listed copy carries its id");
    assert_eq!(registry.counts(now), (1, 0), "counts skip the expired one");
    assert!(!registry.touch(&id, now), "touch after link expiry");
    // Bytes for an expired session are ignored the way they are for an
    // unknown one: nothing observes them.
    registry.add_bytes(&id, 10, now);
    assert_eq!(registry.snapshot(now).len(), 1);
    // Once the pass is due it drops the entry, and no answer changes.
    let later = now.add(secs(1));
    assert_eq!(registry.snapshot(later).len(), 1);
    assert_eq!(
        registry
            .inner
            .lock()
            .expect("sessions: lock")
            .sessions
            .len(),
        1,
        "the sweep dropped the expired session"
    );
}

#[test]
fn a_followed_registry_keeps_an_expired_session_until_a_read_after_its_grace() {
    let registry = new_registry();
    registry.follow();
    let id = start_at(&registry, t0(), "remux");
    let expiry = t0().add(secs(3600));
    // Hidden from the readers at once, but still held for the recorder.
    let after = |ms: i64| Timestamp(expiry.0 + ms);
    assert_eq!(registry.counts(after(1_000)), (0, 0));
    assert!(registry.snapshot(after(2_000)).is_empty());
    let state = |ms: i64| registry.states(after(ms));
    assert_eq!(state(3_000)[0].liveness, Liveness::Expired);
    registry.add_bytes(&id, 7, after(4_000));
    assert_eq!(state(5_000)[0].bytes, 7);
    // The read after the grace is the last: it says Over, then the session goes.
    assert_eq!(state(GRACE_MS)[0].liveness, Liveness::Over);
    assert!(state(GRACE_MS + 2_000).is_empty());
}

#[test]
fn an_unfollowed_registry_drops_an_expired_session_at_once() {
    let registry = new_registry();
    start_at(&registry, t0(), "remux");
    let late = Timestamp(t0().add(secs(3600)).0 + 2_000);
    registry.counts(late);
    assert!(registry.states(late).is_empty());
}

#[test]
fn only_the_owner_stops_a_session_and_it_stays_stopped() {
    let registry = new_registry();
    registry.follow();
    let id = start_at(&registry, t0(), "remux");
    let now = Timestamp(t0().0 + 10_000);
    assert!(registry.stop(&id, "someone-else", now).is_none());
    assert!(registry.stop("nope", "local", now).is_none());
    assert_eq!(registry.counts(now), (1, 0));
    assert!(registry.stop(&id, "local", now).is_some());
    // Gone from the readers, not credited, and reported stopped.
    assert_eq!(registry.counts(now), (0, 0));
    assert!(!registry.touch(&id, now));
    let states = registry.states(now);
    assert_eq!(
        (states[0].liveness, states[0].stopped),
        (Liveness::Expired, true)
    );
    // A second stop changes nothing.
    assert!(registry
        .stop(&id, "local", Timestamp(now.0 + 5_000))
        .is_none());
    assert_eq!(registry.owner(&id).as_deref(), Some("local"));
    assert_eq!(
        registry.states(Timestamp(now.0 + GRACE_MS))[0].liveness,
        Liveness::Over
    );
}

#[test]
fn a_link_ends_only_when_it_is_asked_for_and_stays_ended() {
    let registry = new_registry();
    let id = start_at(&registry, t0(), "remux");
    registry.stop(&id, "local", t0()).expect("stopped");
    assert!(!registry.is_link_ended(&id), "a stop alone keeps it");
    registry.end_link(&id);
    // Long after the registry forgot the session.
    let late = Timestamp(t0().0 + 100 * GRACE_MS);
    registry.counts(late);
    assert!(registry.states(late).is_empty());
    assert!(registry.is_link_ended(&id));
    assert!(!registry.is_link_ended(""));
}

#[test]
fn stop_ends_the_callers_session() {
    let registry = new_registry();
    let first = start_at(&registry, t0(), "transcode");
    let second = start_at(&registry, t0(), "transcode");

    assert!(
        registry.stop(&first, "someone-else", t0()).is_none(),
        "another user's"
    );
    assert!(registry.stop("unknown", "local", t0()).is_none());

    let stopped = registry.stop(&first, "local", t0()).expect("stopped");
    assert_eq!(stopped.session.file_id, "file-1");
    assert_eq!(stopped.session.id, first, "the viewer vod releases");
    assert_eq!(registry.snapshot(t0()).len(), 1);
    assert!(registry.stop(&first, "local", t0()).is_none(), "only once");

    // A quiet session whose link is still valid still stops: the history
    // records that the player stopped it.
    let later = t0().add(secs(TEST_DROP + 1));
    assert!(registry.stop(&second, "local", later).is_some(), "dropped");
}

#[test]
fn only_a_session_that_re_encodes_the_video_counts_as_a_transcode() {
    let registry = new_registry();
    for play_method in ["direct_play", "direct_stream", "transcode"] {
        let session = Session {
            // An audio-only conversion has this mode too.
            mode: "transcode".to_string(),
            play_method: play_method.to_string(),
            expires_at: t0().add(secs(3600)),
            ..Session::default()
        };
        registry.start(session, t0());
    }
    assert_eq!(registry.counts(t0()), (3, 1));
}
