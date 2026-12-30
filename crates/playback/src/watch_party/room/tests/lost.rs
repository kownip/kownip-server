//! The only watcher loses the connection while the room plays. The film plays
//! on from its buffer, so a device that comes back soon finds the room as it
//! left it.

use super::*;

const LINE_CUT: i64 = 8_000;

impl Sim {
    /// The connection opens again and the open player says `here` by itself.
    fn come_back(&mut self, member: &str) -> Vec<Out> {
        let mut outs = self.join_only(member);
        outs.extend(self.cmd(member, Command::Here { auto: true }));
        outs
    }

    fn report(&mut self, member: &str, position_ms: i64) -> Vec<Out> {
        let at = self.now;
        self.cmd(member, Command::Report { position_ms, at })
    }

    /// Time passes, and the actor ticks whenever the room asks for it.
    fn pass(&mut self, ms: i64) {
        let end = self.now.0 + ms;
        while let Some(wake) = self.room.next_wake().filter(|t| t.0 <= end) {
            self.now = Timestamp(wake.0.max(self.now.0));
            self.event(Event::Tick);
            assert_ne!(self.room.next_wake(), Some(wake), "the tick did nothing");
        }
        self.now = Timestamp(end);
    }

    fn here_now(&self) -> i64 {
        self.room.position_at(self.now)
    }
}

/// "a" alone in a playing room; the place where its line is cut.
fn cut_alone() -> (Sim, i64) {
    let mut sim = Sim::playing_with(&["a"]);
    let place = sim.here_now();
    sim.drop_member("a");
    (sim, place)
}

fn assert_paused_at(sim: &Sim, place: i64) {
    let snap = sim.snap();
    assert_eq!((snap.phase, snap.position_ms), (Phase::Paused, place));
}

#[test]
fn a_short_cut_leaves_the_room_as_it_was() {
    let mut sim = Sim::playing_with(&["a"]);
    let before = sim.snap();
    let place = sim.here_now();
    sim.drop_member("a");
    sim.pass(LINE_CUT);
    let outs = sim.come_back("a");
    // Not even for a moment does the app read "paused": it would stop its player.
    assert_eq!(states(&outs), 0);
    let after = sim.snap();
    assert_eq!(
        (after.phase, after.position_ms, after.anchor, after.rev),
        (
            Phase::Playing,
            before.position_ms,
            before.anchor,
            before.rev
        )
    );
    assert_eq!(sim.here_now(), place + LINE_CUT);
    assert_eq!(sim.room.member("a").unwrap().gate, Gate::Normal);
    sim.pass(AWAY_GRACE);
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn the_room_follows_the_player_that_came_back() {
    let (mut sim, place) = cut_alone();
    sim.pass(LINE_CUT);
    sim.come_back("a");
    // The buffer was shorter than the cut.
    sim.report("a", place + 3_000);
    assert_eq!(sim.here_now(), place + 3_000);
    assert_eq!(sim.snap().phase, Phase::Playing);
}

/// A converted stream has a short buffer, and the server needs time to go on.
#[test]
fn a_player_that_ran_dry_waits_where_it_stands() {
    let (mut sim, place) = cut_alone();
    sim.pass(LINE_CUT);
    sim.come_back("a");
    let position_ms = place + 3_000;
    sim.cmd("a", Command::Buffering { position_ms });
    sim.pass(STALL_GRACE);
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.pos(), position_ms);
    sim.ready("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.here_now(), position_ms);
}

#[test]
fn a_stream_that_was_lost_too_opens_again_at_the_place_of_the_cut() {
    for says_it_cannot in [false, true] {
        let (mut sim, place) = cut_alone();
        sim.pass(LINE_CUT);
        sim.come_back("a");
        if says_it_cannot {
            let reason = "network".into();
            sim.cmd("a", Command::CantPlay { reason });
            sim.pass(1_000);
        }
        sim.cmd("a", Command::Restarting);
        assert!(is_waiting_resume(&sim));
        assert_eq!(sim.pos(), place);
        sim.ready("a");
        assert_eq!(sim.snap().phase, Phase::Playing);
    }
}

/// An original file has a short buffer, so the player ran dry during the cut and
/// its stream is lost too. It says where it stands, and then opens the stream
/// again: before the room acts on the stall, or after it.
#[test]
fn a_stream_that_opens_again_after_the_player_spoke_leaves_nothing_out() {
    for reopens_after in [500, STALL_GRACE + 500, 10_000] {
        for says_its_place in [false, true] {
            let (mut sim, place) = cut_alone();
            let position_ms = place + 5_000;
            sim.pass(LINE_CUT);
            sim.come_back("a");
            if says_its_place {
                sim.report("a", position_ms);
                sim.pass(500);
            }
            sim.cmd("a", Command::Buffering { position_ms });
            sim.pass(reopens_after);
            sim.cmd("a", Command::Restarting);
            assert!(is_waiting_resume(&sim), "after {reopens_after} ms");
            assert_eq!(sim.pos(), position_ms);
            // However long the stream takes.
            sim.pass(20_000);
            assert!(is_waiting_resume(&sim));
            sim.ready("a");
            assert_eq!(sim.snap().phase, Phase::Playing);
            assert_eq!(sim.here_now(), position_ms);
            assert_eq!(sim.room.member("a").unwrap().gate, Gate::Normal);
        }
    }
}

/// The same without a cut: a new quality, or a stream that broke.
#[test]
fn alone_the_room_waits_for_a_stream_that_opens_again() {
    let mut sim = Sim::playing_with(&["a"]);
    // Who only looks at the room does not miss anything.
    sim.join_only("b");
    let place = sim.here_now();
    sim.cmd("a", Command::Restarting);
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.pos(), place);
    sim.pass(8_000);
    sim.ready("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.here_now(), place);
}

#[test]
fn alone_a_paused_room_stays_paused_when_the_stream_opens_again() {
    let mut sim = Sim::playing_with(&["a"]);
    sim.pause("a");
    let place = sim.here_now();
    sim.cmd("a", Command::Restarting);
    sim.pass(8_000);
    assert_paused_at(&sim, place);
    // Play before the new stream has a picture.
    sim.play("a");
    assert!(is_waiting_resume(&sim));
    sim.pass(8_000);
    sim.ready("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.here_now(), place);
}

/// Nobody waits for the stream of one of several watchers, also not when that
/// one had the connection cut or had said that it stands still.
#[test]
fn the_others_do_not_wait_for_a_stream_that_opens_again() {
    for cut in [false, true] {
        for stalls in [false, true] {
            let mut sim = Sim::playing_with(&["a", "b"]);
            if cut {
                sim.drop_member("a");
                sim.pass(LINE_CUT);
                sim.come_back("a");
            }
            if stalls {
                let position_ms = sim.here_now();
                sim.cmd("a", Command::Buffering { position_ms });
                sim.pass(500);
            }
            let before = sim.snap();
            sim.cmd("a", Command::Restarting);
            let after = sim.snap();
            assert_eq!((after.phase, after.rev), (before.phase, before.rev));
            assert_eq!(sim.room.member("a").unwrap().gate, Gate::Joining);
            sim.pass(20_000);
            assert_eq!(sim.snap().phase, Phase::Playing);
            assert_eq!(sim.snap().rev, before.rev);
        }
    }
}

/// Somebody opens the film while the room waits for the only watcher: they
/// start together, and one of them alone holds the other no longer than a gate.
#[test]
fn who_joins_the_wait_for_a_stream_is_not_held_for_ever() {
    let mut sim = Sim::playing_with(&["a"]);
    sim.cmd("a", Command::Restarting);
    sim.join("b");
    sim.ready("b");
    assert!(is_waiting_resume(&sim));
    sim.pass(ms(Settings::default().gate_timeout));
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.room.member("b").unwrap().gate, Gate::Normal);
}

#[test]
fn a_player_that_comes_back_broken_pauses_the_room_at_the_place_of_the_cut() {
    let (mut sim, place) = cut_alone();
    sim.pass(LINE_CUT);
    sim.come_back("a");
    let reason = "network".into();
    sim.cmd("a", Command::CantPlay { reason });
    sim.pass(AWAY_GRACE);
    assert_paused_at(&sim, place);
}

#[test]
fn after_the_limit_the_room_is_paused_at_the_place_of_the_cut() {
    let (mut sim, place) = cut_alone();
    sim.pass(AWAY_GRACE - 1);
    assert_eq!(sim.snap().phase, Phase::Playing);
    sim.pass(1);
    assert_paused_at(&sim, place);
    assert_eq!(sim.changed_by(), None);
    sim.come_back("a");
    assert_paused_at(&sim, place);
}

#[test]
fn a_person_who_goes_by_themselves_pauses_the_room_at_once() {
    let away: fn(&mut Sim) = |sim| {
        sim.cmd("a", Command::Away);
    };
    let leave: fn(&mut Sim) = |sim| {
        sim.cmd("a", Command::Leave);
    };
    let deleted: fn(&mut Sim) = |sim| {
        let user_id = "u-host".into();
        sim.event(Event::UserDeleted { user_id });
    };
    for go in [away, leave, deleted] {
        let mut sim = Sim::playing_with(&["a"]);
        sim.join_only("b");
        let place = sim.here_now();
        go(&mut sim);
        assert_paused_at(&sim, place);
    }
}

#[test]
fn a_person_removed_during_the_cut_does_not_hold_the_room() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.cmd("a", Command::Away);
    let place = sim.here_now();
    sim.drop_member("b");
    sim.pass(1_000);
    let user_id = "b".into();
    sim.cmd("a", Command::Kick { user_id });
    assert_paused_at(&sim, place);
}

/// What another person does in the room during the cut counts, and what it
/// meets is the room as it was paused before: at the place of the cut.
#[test]
fn whatever_a_person_does_during_the_cut_ends_the_wait() {
    let mut sim = Sim::playing_with(&["a"]);
    sim.join_only("b");
    let place = sim.here_now();
    sim.drop_member("a");
    sim.pass(3_000);
    let cut = sim;

    let mut sim = cut.fork();
    sim.pause("b");
    assert_paused_at(&sim, place);
    sim.come_back("a");
    assert_paused_at(&sim, place);

    let mut sim = cut.fork();
    sim.play("b");
    sim.come_back("a");
    assert_paused_at(&sim, place);

    let mut sim = cut.fork();
    sim.seek("b", 90_000);
    sim.come_back("a");
    sim.ready("a");
    assert_paused_at(&sim, 90_000);

    let mut sim = cut.fork();
    sim.cmd("b", Command::Here { auto: false });
    assert_paused_at(&sim, place);
    sim.come_back("a");
    assert_paused_at(&sim, place);
}

#[test]
fn a_press_that_is_refused_changes_nothing() {
    let mut sim = Sim::with(
        Settings {
            control: Control::Host,
            ..Settings::default()
        },
        0,
    );
    sim.join("a");
    sim.ready("a");
    sim.join_only("b");
    sim.drop_member("a");
    sim.pass(1_000);
    assert!(has_error(&sim.pause("b"), "not_allowed"));
    sim.come_back("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_new_title_during_the_cut_waits_paused() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.cmd("a", Command::Away);
    sim.drop_member("b");
    sim.pass(1_000);
    let item = NextItem {
        item_id: "other".into(),
        file_id: "other-file".into(),
        duration_ms: DURATION,
        no_access: Vec::new(),
        host_has_access: true,
        start_ms: 0,
    };
    let member = "a".into();
    sim.event(Event::SetItem { member, item });
    sim.come_back("b");
    sim.ready("b");
    assert_paused_at(&sim, 0);
}

#[test]
fn a_new_host_during_the_cut_ends_the_wait() {
    let mut sim = Sim::playing_with(&["a"]);
    sim.join_only("b");
    let place = sim.here_now();
    sim.drop_member("a");
    sim.pass(HANDOFF_DELAY);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    assert_paused_at(&sim, place);
    sim.come_back("a");
    assert_paused_at(&sim, place);
}

/// The acting host is alone: nobody takes the role while the line is cut.
#[test]
fn the_role_that_waits_for_the_same_person_is_no_change() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.drop_member("a");
    sim.pass(HANDOFF_DELAY);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    sim.drop_member("b");
    sim.pass(LINE_CUT);
    sim.come_back("b");
    assert_eq!(sim.acting().as_deref(), Some("b"));
    assert_eq!(sim.snap().phase, Phase::Playing);
}

/// The server hears nothing of the loss, and the device is back before it
/// notices: the new connection takes the place of the dead one.
#[test]
fn a_connection_replaced_before_the_loss_is_noticed_goes_on() {
    let mut sim = Sim::playing_with(&["a"]);
    let before = sim.snap();
    sim.pass(LINE_CUT);
    let outs = sim.come_back("a");
    assert_eq!(states(&outs), 0);
    assert_eq!(sim.snap().anchor, before.anchor);
    assert_eq!(sim.room.member("a").unwrap().gate, Gate::Normal);
}

/// The app started again: its page is back and shows no player.
#[test]
fn a_device_that_comes_back_without_its_player_does_not_hold_the_room() {
    for noticed in [true, false] {
        let mut sim = Sim::playing_with(&["a"]);
        let place = sim.here_now();
        if noticed {
            sim.drop_member("a");
        }
        sim.join_only("a");
        sim.pass(AWAY_GRACE);
        assert_paused_at(&sim, place);
    }
}

#[test]
fn a_player_that_the_person_opens_again_finds_the_place_of_the_cut() {
    let (mut sim, place) = cut_alone();
    sim.pass(LINE_CUT);
    sim.join_only("a");
    sim.cmd("a", Command::Here { auto: false });
    assert_paused_at(&sim, place);
}

/// Only the device whose player went on knows how far the person saw.
#[test]
fn another_device_of_the_person_finds_the_place_of_the_cut() {
    let (mut sim, place) = cut_alone();
    sim.pass(3_000);
    sim.join_as("phone", "u-host", true);
    assert_eq!(sim.snap().phase, Phase::Playing);

    let mut watches = sim.fork();
    watches.cmd("phone", Command::Here { auto: false });
    assert_paused_at(&watches, place);

    // The phone only looks at the room, and the first device comes back.
    sim.come_back("a");
    sim.pass(AWAY_GRACE);
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.room.member("a").unwrap().gate, Gate::Normal);
}

#[test]
fn a_second_person_in_the_room_keeps_it_going_as_before() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.drop_member("a");
    sim.pass(LINE_CUT);
    sim.come_back("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.room.member("a").unwrap().gate, Gate::Joining);
}

#[test]
fn somebody_who_comes_right_after_the_return_does_not_pause_the_room() {
    let (mut sim, _) = cut_alone();
    sim.pass(LINE_CUT);
    sim.come_back("a");
    sim.join("b");
    assert_eq!(sim.snap().phase, Phase::Playing);
    sim.pass(AWAY_GRACE);
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_pause_before_the_cut_stays() {
    let mut sim = Sim::playing_with(&["a"]);
    sim.pause("a");
    let before = sim.snap();
    sim.drop_member("a");
    sim.pass(LINE_CUT);
    sim.come_back("a");
    assert_eq!(sim.snap(), before);
}

/// The end of the title starts the next one: not while nobody watches.
#[test]
fn the_title_does_not_end_during_the_cut() {
    let mut sim = Sim::playing_with(&["a"]);
    let left = DURATION - sim.here_now();
    sim.pass(left - 10_000);
    let place = sim.here_now();
    sim.drop_member("a");
    let cut = sim;

    let mut gone = cut.fork();
    gone.pass(AWAY_GRACE);
    assert_paused_at(&gone, place);

    // Its buffer ended before the title did.
    let mut dry = cut.fork();
    dry.pass(20_000);
    dry.come_back("a");
    dry.pass(1_000);
    dry.report("a", place + 5_000);
    assert_eq!(dry.snap().phase, Phase::Playing);
    assert_eq!(dry.here_now(), place + 5_000);

    // It played to the end, so it has nothing to report.
    let mut done = cut.fork();
    done.pass(20_000);
    done.come_back("a");
    done.pass(RETURN_REPORT);
    assert_eq!(done.snap().phase, Phase::Ended);
}

/// A server that stops during the cut forgets that it waits.
#[test]
fn a_restart_leaves_the_room_paused_at_the_place_of_the_cut() {
    let (mut sim, place) = cut_alone();
    sim.pass(3_000);
    let (room, _) = Room::restore(sim.room.save(sim.now), sim.now);
    sim.room = room;
    assert_paused_at(&sim, place);
    sim.come_back("a");
    sim.pass(AWAY_GRACE);
    assert_paused_at(&sim, place);
}

#[test]
fn a_line_cut_again_before_the_player_spoke_keeps_the_first_limit() {
    let (mut sim, place) = cut_alone();
    sim.pass(LINE_CUT);
    sim.come_back("a");
    sim.pass(1_000);
    sim.drop_member("a");
    sim.pass(AWAY_GRACE);
    assert_paused_at(&sim, place);
}

#[test]
fn each_cut_after_a_report_has_its_own_limit() {
    let mut sim = Sim::playing_with(&["a"]);
    for _ in 0..5 {
        sim.drop_member("a");
        sim.pass(AWAY_GRACE - 1_000);
        sim.come_back("a");
        let position_ms = sim.here_now();
        sim.report("a", position_ms);
        assert_eq!(sim.snap().phase, Phase::Playing);
    }
}
