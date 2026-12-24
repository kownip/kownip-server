//! The limit on video conversions, over the real session registry.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::sessions::Session;

const DROP_S: i64 = 300;
const LINK_S: i64 = 6 * 3600;

fn secs(n: i64) -> Duration {
    Duration(n * SECOND.nanos())
}

/// A limiter over a registry, with a clock the test advances by hand.
struct Server {
    limiter: Arc<Limiter>,
    sessions: Arc<Registry>,
    clock: Arc<Mutex<Timestamp>>,
    rejected: Arc<AtomicUsize>,
    idle: Arc<AtomicUsize>,
}

fn counter() -> (Arc<AtomicUsize>, Arc<dyn Fn() + Send + Sync>) {
    let count = Arc::new(AtomicUsize::new(0));
    let handle = Arc::clone(&count);
    (
        count,
        Arc::new(move || {
            handle.fetch_add(1, Ordering::SeqCst);
        }),
    )
}

impl Server {
    fn new(limit: i64) -> Server {
        let clock = Arc::new(Mutex::new(Timestamp(1_793_102_400_000)));
        let sessions = Arc::new(Registry::new(secs(30), secs(DROP_S)));
        let (rejected, on_reject) = counter();
        let (idle, on_idle) = counter();
        let now = Arc::clone(&clock);
        let limiter = Limiter::new(Some(limit), Arc::clone(&sessions))
            .with_on_reject(on_reject)
            .with_on_idle(on_idle)
            .with_clock(Arc::new(move || *now.lock().expect("clock")));
        Server {
            limiter: Arc::new(limiter),
            sessions,
            clock,
            rejected,
            idle,
        }
    }

    fn now(&self) -> Timestamp {
        *self.clock.lock().expect("clock")
    }

    fn wait(&self, seconds: i64) {
        let mut clock = self.clock.lock().expect("clock");
        *clock = clock.add(secs(seconds));
    }

    /// What a playback start does: the admission, then the session. Returns the
    /// session id, `None` when it was refused.
    fn play(&self, wanted: Conversion) -> Option<String> {
        let user = wanted.player.user_id.clone();
        let file = wanted.file_id.clone();
        let slot = self.limiter.admit(wanted).ok()?;
        let mut session = Session::default();
        session.user.id = user;
        session.file_id = file;
        session.expires_at = self.now().add(secs(LINK_S));
        let id = self.sessions.start(session, self.now());
        slot.belongs_to(&id);
        Some(id)
    }

    fn stop(&self, id: &str, user: &str) {
        assert!(self.sessions.stop(id, user, self.now()).is_some());
    }
}

fn player(user: &str) -> Player {
    Player {
        user_id: user.to_string(),
        player_id: format!("tab-{user}"),
        item_id: "film".to_string(),
        client_name: "kownip Web".to_string(),
        client_ip: "192.0.2.1".to_string(),
    }
}

/// `user` wants `file` at `height`.
fn wants(user: &str, file: &str, height: i64) -> Conversion {
    Conversion {
        file_id: file.to_string(),
        spec: spec(height),
        audio_track: 1,
        packager: "fmp4".to_string(),
        player: player(user),
    }
}

fn spec(height: i64) -> TranscodeSpec {
    TranscodeSpec {
        video_codec: "h264".to_string(),
        max_height: height,
        ..TranscodeSpec::default()
    }
}

fn event(kind: &str, file: &str, spec: TranscodeSpec) -> TranscodeEvent {
    TranscodeEvent {
        kind: kind.to_string(),
        id: moss_vodengine::Id::new(file),
        spec,
        ..TranscodeEvent::default()
    }
}

// --- the automatic number ----------------------------------------------

fn on(cores: u64, gib: u64) -> i64 {
    automatic(Machine {
        cores,
        memory: Some(gib * GIB),
    })
}

#[test]
fn automatic_fits_the_machine() {
    // (cores, GiB) -> conversions
    for (cores, gib, want) in [
        (4, 4, 1),
        (4, 8, 2),
        (4, 16, 2),
        (4, 32, 2),
        (8, 4, 1),
        (8, 8, 2),
        (8, 16, 4),
        (8, 32, 4),
        (16, 8, 1),
        (16, 16, 3),
        (16, 32, 7),
        (1, 1, 1),
        (2, 64, 1),
    ] {
        assert_eq!(on(cores, gib), want, "{cores} cores, {gib} GiB");
    }
    let unknown = Machine {
        cores: 32,
        memory: None,
    };
    assert_eq!(automatic(unknown), 1);
}

/// The conversions it allows, each as large as the largest one measured (4K to
/// 4K), fit in the memory with room for the rest of the server. One conversion
/// is always allowed, so this says nothing about a machine too small for it.
#[test]
fn automatic_never_uses_up_the_memory() {
    let measured = [(4, 1533), (8, 2132), (16, 3135), (32, 4704)];
    for (cores, one) in measured {
        for gib in 1..=256 {
            let n = on(cores, gib) as u64;
            assert!(n >= 1 && n <= (cores / 2).max(1));
            assert!(
                n == 1 || n * one * MIB + GIB <= gib * GIB,
                "{n} conversions on {cores} cores and {gib} GiB"
            );
        }
    }
    // The most memory one 4K HDR film to 1080p took on the 4 GiB test host's
    // kind of machine leaves more than 3 GiB of 4.
    assert!(on(4, 4) as u64 * 875 * MIB < GIB);
}

#[test]
fn a_setting_is_automatic_a_number_or_no_limit() {
    assert_eq!(limit_of(AUTOMATIC, 2), Some(2));
    assert_eq!(limit_of(5, 2), Some(5));
    assert_eq!(limit_of(NO_LIMIT, 2), None);
}

// --- what counts -------------------------------------------------------

#[test]
fn a_start_over_the_limit_is_refused() {
    let server = Server::new(2);
    assert!(server.play(wants("a", "f1", 1080)).is_some());
    assert!(server.play(wants("b", "f2", 1080)).is_some());
    let refused = server.limiter.admit(wants("c", "f3", 1080));
    assert_eq!(refused.err(), Some(RETRY_AFTER));
    assert_eq!(server.rejected.load(Ordering::SeqCst), 1);
    assert_eq!(server.limiter.running(), 2);
}

#[test]
fn no_limit_refuses_nobody_and_a_new_limit_applies_to_the_next_start() {
    let server = Server::new(1);
    server.limiter.set_limit(None);
    for user in ["a", "b", "c"] {
        assert!(server.play(wants(user, user, 1080)).is_some());
    }
    server.limiter.set_limit(Some(3));
    assert!(server.play(wants("d", "d", 1080)).is_none());
    server.limiter.set_limit(Some(4));
    assert!(server.play(wants("d", "d", 1080)).is_some());
}

#[test]
fn viewers_of_one_stream_count_once() {
    let server = Server::new(2);
    for user in ["a", "b", "c"] {
        assert!(server.play(wants(user, "f1", 1080)).is_some(), "{user}");
    }
    assert_eq!(server.limiter.running(), 1);
    assert!(server.play(wants("d", "f2", 1080)).is_some());
    // Full, and one more viewer of a running stream is still let in.
    assert!(server.play(wants("e", "f1", 1080)).is_some());
    assert!(server.play(wants("f", "f1", 720)).is_none(), "another size");
    let mut other_audio = wants("f", "f1", 1080);
    other_audio.audio_track = 2;
    assert!(server.play(other_audio).is_none(), "another audio track");
}

/// Viewers at far-apart places of one stream have an ffmpeg each.
#[test]
fn far_apart_viewers_of_one_stream_count_as_their_processes() {
    let server = Server::new(2);
    server.play(wants("a", "f1", 1080)).expect("admitted");
    server.limiter.observe(&event("start", "f1", spec(1080)));
    server.limiter.observe(&event("start", "f1", spec(1080)));
    assert_eq!(server.limiter.running(), 1, "one viewer is at one place");
    server.play(wants("b", "f1", 1080)).expect("admitted");
    assert_eq!(server.limiter.running(), 2);
    assert!(server.play(wants("c", "f2", 1080)).is_none());
    server.limiter.observe(&event("end", "f1", spec(1080)));
    assert!(server.play(wants("c", "f2", 1080)).is_some());
}

/// An audio-only conversion makes no picture: its ffmpeg does not count, also
/// not for the same file.
#[test]
fn audio_only_processes_do_not_count() {
    let server = Server::new(2);
    server.play(wants("a", "f1", 1080)).expect("admitted");
    server.play(wants("b", "f1", 1080)).expect("admitted");
    for _ in 0..5 {
        server
            .limiter
            .observe(&event("start", "f1", TranscodeSpec::default()));
    }
    assert_eq!(server.limiter.running(), 1);
}

// --- the viewer's own stream -------------------------------------------

#[test]
fn a_viewer_who_changes_the_quality_replaces_their_own_stream() {
    let server = Server::new(1);
    let old = server.play(wants("a", "f1", 1080)).expect("admitted");
    // The player asks for the new stream before it stops the old one.
    assert!(server.play(wants("a", "f1", 720)).is_some());
    assert!(server.play(wants("b", "f2", 720)).is_none(), "both run now");
    server.stop(&old, "a");
    assert_eq!(server.limiter.running(), 1);
}

#[test]
fn a_reload_a_new_title_and_an_app_without_an_id_replace_their_own_stream() {
    let first = || wants("a", "f1", 1080);
    let reload = {
        let mut c = wants("a", "f1", 720);
        c.player.player_id = "the new page".to_string();
        c
    };
    let title = {
        let mut c = wants("a", "f2", 1080);
        c.player.item_id = "another film".to_string();
        c
    };
    let unnamed = |mut c: Conversion| {
        c.player.player_id = String::new();
        c
    };
    for (name, old, new) in [
        ("reload", first(), reload),
        ("title", first(), title),
        ("no id", unnamed(first()), unnamed(wants("a", "f1", 720))),
    ] {
        let server = Server::new(1);
        server.play(old).expect("admitted");
        assert!(server.play(new).is_some(), "{name}");
    }
}

#[test]
fn another_device_of_the_same_user_is_not_the_same_player() {
    let server = Server::new(1);
    server.play(wants("a", "f1", 1080)).expect("admitted");
    let mut tablet = wants("a", "f1", 720);
    tablet.player.player_id = "tablet".to_string();
    tablet.player.client_ip = "192.0.2.2".to_string();
    assert!(server.play(tablet.clone()).is_none());
    // No id says nothing: two apps without one are not the same player.
    tablet.player.player_id = String::new();
    assert!(server.play(tablet).is_none());
}

/// A viewer who shares a stream and wants another one needs a free slot, because
/// the stream goes on for the other viewer.
#[test]
fn leaving_a_shared_stream_needs_a_free_slot() {
    let server = Server::new(1);
    server.play(wants("a", "f1", 1080)).expect("admitted");
    server.play(wants("b", "f1", 1080)).expect("admitted");
    assert!(server.play(wants("a", "f1", 720)).is_none());
    // The refusal took nothing from the stream that plays.
    assert_eq!(server.limiter.running(), 1);
    assert!(server.play(wants("c", "f1", 1080)).is_some());
}

// --- every way a stream ends -------------------------------------------

/// A named way to end a stream.
type End = (&'static str, fn(&Server, &str));

#[test]
fn every_end_of_a_session_frees_its_slot() {
    let ends: [End; 5] = [
        ("stop", |s, id| s.stop(id, "a")),
        ("playback error", |s, id| s.sessions.failed(id)),
        ("a crashed player", |s, _| s.wait(DROP_S)),
        ("the link's expiry", |s, id| {
            for _ in 0..LINK_S / 60 {
                s.sessions.touch(id, s.now());
                s.wait(60);
            }
        }),
        ("a sweep of the registry", |s, id| {
            s.stop(id, "a");
            s.wait(LINK_S);
            s.sessions.snapshot(s.now());
        }),
    ];
    for (name, end) in ends {
        let server = Server::new(1);
        let id = server.play(wants("a", "f1", 1080)).expect("admitted");
        assert!(server.play(wants("b", "f2", 1080)).is_none(), "{name}");
        // What ffmpeg does in between never frees or takes a slot.
        server.limiter.observe(&event("start", "f1", spec(1080)));
        server.limiter.observe(&event("end", "f1", spec(1080)));
        assert!(server.play(wants("b", "f2", 1080)).is_none(), "{name}");
        end(&server, &id);
        assert_eq!(server.limiter.running(), 0, "{name}");
        assert!(server.play(wants("b", "f2", 1080)).is_some(), "{name}");
    }
}

#[test]
fn a_start_that_fails_after_the_admission_frees_its_slot() {
    let server = Server::new(1);
    let slot = server.limiter.admit(wants("a", "f1", 1080));
    assert!(server.play(wants("b", "f2", 1080)).is_none());
    drop(slot);
    assert!(server.play(wants("b", "f2", 1080)).is_some());
}

/// A long pause gives the slot to others. The viewer goes on without a new
/// admission, and counts again.
#[test]
fn a_paused_viewer_who_goes_on_is_not_refused() {
    let server = Server::new(1);
    let id = server.play(wants("a", "f1", 1080)).expect("admitted");
    server.wait(DROP_S - 1);
    assert!(server.play(wants("b", "f2", 1080)).is_none(), "short pause");
    server.wait(1);
    let other = server.play(wants("b", "f2", 1080)).expect("admitted");
    assert!(server.sessions.touch(&id, server.now()));
    assert_eq!(server.limiter.running(), 2);
    server.stop(&other, "b");
    assert!(server.play(wants("c", "f3", 1080)).is_none());
}

// --- a race for the last slot ------------------------------------------

#[test]
fn exactly_one_of_many_starts_gets_the_last_slot() {
    for _ in 0..50 {
        let server = Arc::new(Server::new(2));
        server.play(wants("first", "f", 1080)).expect("admitted");
        let gate = Arc::new(std::sync::Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let (server, gate) = (Arc::clone(&server), Arc::clone(&gate));
                std::thread::spawn(move || {
                    let who = format!("u{n}");
                    gate.wait();
                    server.play(wants(&who, &who, 1080)).is_some()
                })
            })
            .collect();
        let admitted = threads
            .into_iter()
            .map(|t| t.join().expect("thread"))
            .filter(|admitted| *admitted)
            .count();
        assert_eq!(admitted, 1);
    }
}

// --- what the background jobs see --------------------------------------

#[test]
fn it_is_busy_until_the_last_stream_can_end() {
    let server = Server::new(3);
    assert_eq!(server.limiter.busy_until(), None);
    let id = server.play(wants("a", "f1", 1080)).expect("admitted");
    let until = server.now().add(secs(DROP_S));
    assert_eq!(server.limiter.busy_until(), Some(until));
    server.wait(10);
    server.sessions.touch(&id, server.now());
    assert_eq!(server.limiter.busy_until(), Some(until.add(secs(10))));
    server.stop(&id, "a");
    assert_eq!(server.limiter.busy_until(), None);
}

#[test]
fn the_end_of_the_last_conversion_wakes_the_scheduler_once() {
    let server = Server::new(3);
    let idle = || server.idle.load(Ordering::SeqCst);
    let id = server.play(wants("a", "f1", 1080)).expect("admitted");
    server.limiter.observe(&event("start", "f1", spec(1080)));
    server.limiter.observe(&event("end", "f1", spec(1080)));
    assert_eq!(idle(), 0, "a seek ends a process, not the stream");
    server.limiter.observe(&event("start", "f1", spec(1080)));
    server.stop(&id, "a");
    server.limiter.observe(&event("end", "f1", spec(1080)));
    assert_eq!(idle(), 1);
    server.limiter.observe(&event("end", "f1", spec(1080)));
    assert_eq!(idle(), 1);
}
