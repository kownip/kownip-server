//! The first film of a room: it waits on pause until everybody is ready and
//! then plays. And who the host removed.

use super::*;

impl Sim {
    /// Members of a room that never had a film: none of them shows a player.
    fn lobby(members: &[&str]) -> Sim {
        let mut sim = Sim::idle_with(members);
        for m in members {
            sim.cmd(m, Command::Away);
        }
        sim
    }

    fn first_film(members: &[&str]) -> Sim {
        let mut sim = Sim::lobby(members);
        sim.set_item("a", next_item(&[], true));
        sim
    }

    /// Opens the film and has it loaded.
    fn opens(&mut self, member: &str) {
        self.here(member);
        self.ready(member);
    }

    /// Lets the actor's clock run: a tick at every wake time within `ms`.
    fn run(&mut self, ms: i64) {
        let end = self.now.0 + ms;
        while let Some(at) = self.room.next_wake().filter(|t| t.0 <= end) {
            self.now = Timestamp(at.0.max(self.now.0));
            self.event(Event::Tick);
        }
        self.now = Timestamp(end);
    }

    fn waits_for(&self) -> Vec<UserId> {
        self.snap().waiting_on
    }

    fn are_ready(&self) -> Option<Vec<UserId>> {
        self.snap().starting
    }
}

fn users(list: &[&str]) -> Vec<UserId> {
    list.iter().map(|u| (*u).to_string()).collect()
}

#[test]
fn the_first_film_waits_for_everybody_and_then_plays_by_itself() {
    let mut sim = Sim::first_film(&["a", "b", "c"]);
    assert_eq!(sim.waits_for(), users(&["u-host", "b", "c"]));
    assert_eq!(sim.are_ready(), Some(vec![]));

    sim.opens("a");
    sim.here("b");
    assert_eq!(sim.are_ready(), Some(users(&["u-host"])));
    assert_eq!(sim.waits_for(), users(&["b", "c"]), "c has not opened it");

    let outs = sim.ready("b");
    assert_eq!(states(&outs), 1, "everybody sees who is ready");
    assert_eq!(sim.are_ready(), Some(users(&["u-host", "b"])));
    assert!(is_waiting_resume(&sim));

    sim.opens("c");
    let snap = sim.snap();
    assert_eq!(snap.phase, Phase::Playing);
    assert_eq!((snap.starting, snap.waiting_on), (None, vec![]));
}

#[test]
fn alone_in_the_room_the_film_starts_when_the_person_is_ready() {
    let mut sim = Sim::first_film(&["a"]);
    sim.here("a");
    sim.run(10 * START_WAIT);
    assert!(is_waiting_resume(&sim), "a slow player is waited for");
    sim.ready("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

/// A client from before this rule that never says ready, and a person who
/// never opens the film, hold the others for `START_WAIT` and no longer.
#[test]
fn nobody_holds_the_room_for_ever() {
    for watches in [false, true] {
        let mut sim = Sim::first_film(&["a", "b"]);
        if watches {
            sim.here("b");
        }
        sim.run(5 * START_WAIT);
        sim.opens("a");
        sim.run(START_WAIT - 1);
        assert!(is_waiting_resume(&sim), "watches: {watches}");
        sim.run(1);
        assert_eq!(sim.snap().phase, Phase::Playing, "watches: {watches}");
        assert_eq!(sim.snap().starting, None);
        assert_eq!(sim.gate_of("a"), Gate::Normal);
        if watches {
            assert_eq!(sim.gate_of("b"), Gate::Joining, "b can still catch up");
            sim.in_sync("b", 0);
            assert_eq!(sim.gate_of("b"), Gate::Normal);
        }
    }
}

#[test]
fn who_comes_and_goes_does_not_make_the_others_wait_longer() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    for _ in 0..5 {
        sim.run(START_WAIT / 6);
        sim.here("b");
        sim.cmd("b", Command::Restarting);
        sim.cmd("b", Command::Away);
        assert!(is_waiting_resume(&sim));
    }
    sim.run(START_WAIT / 6);
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_room_where_nobody_is_ready_has_no_deadline() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.here("a");
    sim.here("b");
    assert_eq!(sim.room.next_wake(), None);
    sim.run(3 * START_WAIT);
    assert!(is_waiting_resume(&sim));
    sim.ready("a");
    assert_eq!(
        sim.room.gate_deadline(),
        Some(Timestamp(sim.now.0 + START_WAIT))
    );
}

#[test]
fn a_member_who_loses_the_line_or_leaves_is_not_waited_for() {
    let mut sim = Sim::first_film(&["a", "b", "c"]);
    sim.opens("a");
    sim.drop_member("b");
    assert_eq!(sim.waits_for(), users(&["c"]));
    sim.cmd("c", Command::Leave);
    assert_eq!(sim.snap().phase, Phase::Playing);

    // The line of the only ready person drops: nothing starts without them.
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    sim.drop_member("a");
    sim.run(3 * START_WAIT);
    assert!(is_waiting_resume(&sim));
}

#[test]
fn a_member_who_joins_while_the_room_waits_is_waited_for_too() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    sim.join_only("c");
    assert_eq!(sim.waits_for(), users(&["b", "c"]));
    sim.opens("b");
    assert!(is_waiting_resume(&sim));
    sim.opens("c");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_device_that_cannot_play_is_not_waited_for() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    sim.here("b");
    sim.cmd(
        "b",
        Command::CantPlay {
            reason: "codec".into(),
        },
    );
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn play_now_is_for_everyone_who_may_press_play() {
    let mut sim = Sim::first_film(&["a", "b"]);
    assert!(sim.cmd("b", Command::ResumeNow).is_empty(), "no player yet");
    assert!(is_waiting_resume(&sim));
    sim.opens("b");
    sim.cmd("b", Command::ResumeNow);
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.changed_by().as_deref(), Some("b"));

    let mut sim = Sim::first_film(&["a", "b"]);
    let mut p = patch();
    p.control = Some(Control::Host);
    sim.set("a", p);
    sim.opens("b");
    assert!(has_error(&sim.cmd("b", Command::ResumeNow), "not_allowed"));
    sim.cmd("a", Command::ResumeNow);
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_wait_that_somebody_paused_ends_paused_unless_somebody_plays() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    sim.pause("a");
    sim.opens("b");
    assert_eq!(sim.snap().phase, Phase::Paused);

    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    sim.pause("a");
    sim.cmd("a", Command::ResumeNow);
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_seek_and_another_film_keep_the_first_wait() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    sim.seek("a", 90_000);
    assert_eq!(sim.are_ready(), Some(vec![]), "a loads the new place");
    sim.ready("a");
    assert_eq!(sim.waits_for(), users(&["b"]));

    let mut other = next_item(&[], true);
    other.item_id = "other".into();
    sim.set_item("a", other);
    assert_eq!(sim.waits_for(), users(&["u-host", "b"]));
    sim.ready("a");
    sim.opens("b");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_restart_of_the_server_keeps_the_first_wait() {
    let mut sim = Sim::first_film(&["a", "b"]);
    sim.opens("a");
    let saved = sim.room.save(sim.now);
    assert_eq!(saved.phase, SavedPhase::Starting);
    let (room, ended) = Room::restore(saved, sim.now);
    assert!(!ended);
    sim.room = room;
    sim.join("a");
    sim.join("b");
    sim.ready("a");
    assert!(is_waiting_resume(&sim));
    sim.ready("b");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_removed_user_stays_out_until_the_host_invites_them_again() {
    for access in [Access::Open, Access::Closed, Access::Hidden] {
        let mut sim = Sim::playing_with(&["a", "b"]);
        sim.access(access);
        sim.cmd(
            "a",
            Command::Kick {
                user_id: "b".into(),
            },
        );
        // By link or list, and by code.
        assert_eq!(sim.decision("b"), JoinDecision::Removed);
        assert_eq!(
            sim.room.join_decision("b", true, true),
            JoinDecision::Removed
        );
        assert_eq!(sim.room.list_entry("b", true), None);

        let saved = sim.room.save(sim.now);
        sim.room = Room::restore(saved, sim.now).0;
        assert_eq!(sim.decision("b"), JoinDecision::Removed, "after a restart");
        sim.join("a");

        sim.cmd(
            "a",
            Command::Invite {
                user_ids: users(&["b"]),
            },
        );
        assert_eq!(sim.decision("b"), JoinDecision::Allow);
        assert!(sim.room.list_entry("b", true).is_some());
    }
}

#[test]
fn a_member_who_left_may_come_back() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.cmd("b", Command::Leave);
    assert_eq!(sim.decision("b"), JoinDecision::Allow);
}
