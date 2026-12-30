//! Room state machine tests.

use super::*;

mod lost;
mod place;
mod start;

const T0: i64 = 1_793_275_200_000;
const DURATION: i64 = 600_000;

struct Sim {
    room: Room,
    now: Timestamp,
}

impl Sim {
    fn with(settings: Settings, start_ms: i64) -> Sim {
        let now = Timestamp(T0);
        let room = Room::new(
            now,
            RoomInit {
                id: "r1".into(),
                code: "ABC".into(),
                host: "u-host".into(),
                item_id: Some("item".into()),
                file_id: Some("file".into()),
                duration_ms: DURATION,
                start_ms,
                settings,
            },
        );
        Sim { room, now }
    }

    fn new() -> Sim {
        Sim::with(Settings::default(), 0)
    }

    /// The same room at the same moment, to try something else in it.
    fn fork(&self) -> Sim {
        Sim {
            room: self.room.clone(),
            now: self.now,
        }
    }

    fn advance(&mut self, ms: i64) {
        self.now = Timestamp(self.now.0 + ms);
    }

    fn event(&mut self, event: Event) -> Vec<Out> {
        self.room.handle(self.now, event)
    }

    fn cmd(&mut self, member: &str, command: Command) -> Vec<Out> {
        self.event(Event::Command {
            member: member.into(),
            command,
        })
    }

    /// Joins and starts watching, as a device that shows the player does.
    fn join(&mut self, member: &str) -> Vec<Out> {
        let mut outs = self.join_only(member);
        outs.extend(self.cmd(member, Command::Here { auto: false }));
        outs
    }

    /// Joins without watching: a device connected only for the widget.
    fn join_only(&mut self, member: &str) -> Vec<Out> {
        // The host member is "a"; everyone else is a plain user.
        let user_id = if member == "a" { "u-host" } else { member };
        self.event(Event::Join {
            member: member.into(),
            user_id: user_id.into(),
            name: member.into(),
            caps: Caps { rate: true },
            own_access: true,
            via_code: false,
        })
    }

    fn rev(&self) -> u64 {
        self.room.snapshot().rev
    }

    fn pos(&self) -> i64 {
        self.room.snapshot().position_ms
    }

    fn ready(&mut self, member: &str) -> Vec<Out> {
        let (rev, position_ms) = (self.rev(), self.pos());
        self.cmd(member, Command::Ready { rev, position_ms })
    }

    fn play(&mut self, member: &str) -> Vec<Out> {
        let seen_rev = self.rev();
        self.cmd(member, Command::Play { seen_rev })
    }

    fn pause(&mut self, member: &str) -> Vec<Out> {
        let seen_rev = self.rev();
        self.cmd(
            member,
            Command::Pause {
                seen_rev,
                position_ms: None,
            },
        )
    }

    fn seek(&mut self, member: &str, position_ms: i64) -> Vec<Out> {
        self.cmd(member, Command::Seek { position_ms })
    }

    fn snap(&self) -> Snapshot {
        self.room.snapshot()
    }

    /// Members join and settle: the room ends Paused.
    fn paused_with(members: &[&str]) -> Sim {
        let mut sim = Sim::new();
        for m in members {
            sim.join(m);
        }
        // The first film would play by itself.
        sim.pause(members[0]);
        for m in members {
            sim.ready(m);
        }
        sim.advance(TOGGLE_DEBOUNCE);
        assert_eq!(sim.snap().phase, Phase::Paused);
        sim
    }

    /// Members join, settle and play; the lead has elapsed.
    fn playing_with(members: &[&str]) -> Sim {
        let mut sim = Sim::paused_with(members);
        sim.play(members[0]);
        assert_eq!(sim.snap().phase, Phase::Playing);
        sim.advance(2_000);
        sim
    }
}

fn last_snapshot(outs: &[Out]) -> Option<Snapshot> {
    outs.iter().rev().find_map(|o| match o {
        Out::State(s) => Some((**s).clone()),
        _ => None,
    })
}

fn states(outs: &[Out]) -> usize {
    outs.iter().filter(|o| matches!(o, Out::State(_))).count()
}

fn members_outs(outs: &[Out]) -> usize {
    outs.iter().filter(|o| matches!(o, Out::Members(_))).count()
}

// ---- stalls ----

impl Sim {
    fn buffering(&mut self, member: &str) -> Vec<Out> {
        let position_ms = self.room.position_at(self.now);
        self.cmd(member, Command::Buffering { position_ms })
    }

    fn buffered(&mut self, member: &str) -> Vec<Out> {
        let position_ms = self.room.position_at(self.now);
        self.cmd(member, Command::Buffered { position_ms })
    }

    /// `member` stalls and stays stalled past the grace; returns the tick's outs.
    fn long_stall(&mut self, member: &str) -> Vec<Out> {
        self.buffering(member);
        self.advance(STALL_GRACE);
        self.event(Event::Tick)
    }

    /// Everyone reports ready for the open gate and the lead elapses.
    fn resume(&mut self, members: &[&str]) {
        for m in members {
            self.ready(m);
        }
        assert_eq!(self.snap().phase, Phase::Playing);
        self.advance(2_000);
    }
}

fn is_waiting_resume(sim: &Sim) -> bool {
    matches!(sim.snap().phase, Phase::Waiting { resume: true, .. })
}

// ---- hosts ----

impl Sim {
    fn join_as(&mut self, member: &str, user: &str, own_access: bool) -> Vec<Out> {
        self.event(Event::Join {
            member: member.into(),
            user_id: user.into(),
            name: member.into(),
            caps: Caps { rate: true },
            own_access,
            via_code: false,
        })
    }

    fn drop_member(&mut self, member: &str) {
        self.event(Event::Disconnect {
            member: member.into(),
        });
    }

    fn acting(&self) -> Option<String> {
        self.snap().acting_host
    }

    fn changed_by(&self) -> Option<String> {
        self.snap().changed_by.map(|a| a.user_id)
    }
}

/// Host "a" (user u-host), then b, c, each joined 10 ms apart, all ready.
fn host_room(control: Control) -> Sim {
    let mut sim = Sim::with(
        Settings {
            control,
            ..Settings::default()
        },
        0,
    );
    for m in ["a", "b", "c"] {
        sim.join(m);
        sim.advance(10);
    }
    sim.pause("a"); // the first film would play by itself
    for m in ["a", "b", "c"] {
        sim.ready(m);
    }
    sim.advance(TOGGLE_DEBOUNCE);
    assert_eq!(sim.snap().phase, Phase::Paused);
    sim
}

#[test]
fn a_second_host_device_keeps_the_host_present() {
    let mut sim = Sim::new();
    sim.join("a");
    sim.advance(10);
    sim.join_as("a2", "u-host", true);
    sim.advance(10);
    sim.join("b");
    for m in ["a", "a2", "b"] {
        sim.ready(m);
    }
    sim.drop_member("a");
    sim.advance(60_000);
    assert!(sim.event(Event::Tick).is_empty());
    assert_eq!(sim.acting(), None);
    sim.drop_member("a2");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
}

#[test]
fn a_new_device_drops_the_users_away_devices_and_keeps_their_place() {
    let mut sim = Sim::new();
    sim.join("a");
    sim.advance(10);
    sim.join_as("s1", "sam", true);
    let s1_joined = sim.room.member("s1").unwrap().joined_at;
    sim.advance(10);
    sim.join_as("s2", "sam", true);
    sim.drop_member("s1");
    sim.advance(60_000);
    // s2 is still connected: s1 stays as the user's other device until a
    // new device joins.
    sim.drop_member("s2");
    sim.join_as("s3", "sam", true);
    assert!(sim.room.member("s1").is_none());
    assert!(sim.room.member("s2").is_none());
    assert_eq!(sim.room.member("s3").unwrap().joined_at, s1_joined);
    assert!(sim.room.member("a").is_some());
}

#[test]
fn a_connected_second_device_is_kept() {
    let mut sim = Sim::new();
    sim.join("a");
    sim.join_as("s1", "sam", true);
    sim.join_as("s2", "sam", true);
    assert!(sim.room.member("s1").is_some());
    assert!(sim.room.member("s2").is_some());
}

#[test]
fn kick_follows_the_host_rules() {
    let mut sim = host_room(Control::Everyone);
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    let kick = |u: &str| Command::Kick { user_id: u.into() };
    assert_eq!(
        sim.cmd("b", kick("u-host")),
        vec![Out::Error {
            member: "b".into(),
            code: "not_allowed"
        }]
    );
    assert!(matches!(
        sim.cmd("c", kick("b")).as_slice(),
        [Out::Error {
            code: "not_allowed",
            ..
        }]
    ));
    let outs = sim.cmd("b", kick("c"));
    assert_eq!(members_outs(&outs), 1);
    assert!(sim.room.member("c").is_none());

    // The host kicks the acting host: both the member and the role go.
    sim.join("a");
    assert_eq!(sim.acting(), None);
    let outs = sim.cmd("a", kick("b"));
    assert_eq!(members_outs(&outs), 1);
    assert!(sim.room.member("b").is_none());
}

// ---- late joiners ----

fn has_error(outs: &[Out], code: &str) -> bool {
    outs.iter()
        .any(|o| matches!(o, Out::Error { code: c, .. } if *c == code))
}

impl Sim {
    fn in_sync(&mut self, member: &str, offset: i64) -> Vec<Out> {
        let at = self.now;
        let position_ms = self.room.position_at(at) + offset;
        self.cmd(member, Command::InSync { position_ms, at })
    }

    fn gate_of(&self, member: &str) -> Gate {
        self.room.member(member).unwrap().gate
    }
}

#[test]
fn resume_now_ends_the_gate_and_laggards_become_joining() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.join("c");
    sim.cmd(
        "a",
        Command::WaitFor {
            user_id: "c".into(),
        },
    );
    sim.ready("a");
    sim.cmd("a", Command::ResumeNow);
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.gate_of("b"), Gate::Joining);
    assert_eq!(sim.gate_of("c"), Gate::Joining);
    assert_eq!(sim.gate_of("a"), Gate::Normal);
}

// ---- item end and up next ----

fn next_item(no_access: &[&str], host_has_access: bool) -> NextItem {
    NextItem {
        item_id: "item2".into(),
        file_id: "file2".into(),
        duration_ms: 300_000,
        no_access: no_access.iter().map(|u| u.to_string()).collect(),
        host_has_access,
        start_ms: 0,
    }
}

fn has_out(outs: &[Out], f: impl Fn(&Out) -> bool) -> bool {
    outs.iter().any(f)
}

impl Sim {
    /// Members play to the end of the item; the room is Ended.
    fn ended_with(members: &[&str]) -> Sim {
        let mut sim = Sim::playing_with(members);
        sim.advance(DURATION);
        let outs = sim.event(Event::Tick);
        assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
        assert_eq!(sim.snap().phase, Phase::Ended);
        sim
    }

    fn candidate(&mut self, item: NextItem) -> Vec<Out> {
        self.event(Event::NextCandidate(Some(item)))
    }
}

// ---- settings, invites and access ----

fn patch() -> SettingsPatch {
    SettingsPatch::default()
}

impl Sim {
    fn set(&mut self, member: &str, p: SettingsPatch) -> Vec<Out> {
        self.cmd(member, Command::SetSettings(p))
    }

    fn access(&mut self, access: Access) {
        self.set(
            "a",
            SettingsPatch {
                access: Some(access),
                ..patch()
            },
        );
    }

    fn decision(&self, user: &str) -> JoinDecision {
        self.room.join_decision(user, true, false)
    }
}

#[test]
fn join_decision_covers_every_answer() {
    let mut sim = host_room(Control::Everyone);
    assert_eq!(sim.decision("x"), JoinDecision::Allow);
    assert_eq!(
        sim.room.join_decision("x", false, false),
        JoinDecision::NeedShare
    );

    sim.access(Access::Closed);
    assert_eq!(sim.decision("x"), JoinDecision::NeedCode);
    assert_eq!(sim.room.join_decision("x", true, true), JoinDecision::Allow);
    assert_eq!(sim.decision("b"), JoinDecision::Allow); // a member
    sim.cmd(
        "a",
        Command::Invite {
            user_ids: vec!["x".into()],
        },
    );
    assert_eq!(sim.decision("x"), JoinDecision::Allow);
    sim.cmd(
        "a",
        Command::Uninvite {
            user_id: "x".into(),
        },
    );
    assert_eq!(sim.decision("x"), JoinDecision::NeedCode);
    let outs = sim.cmd(
        "b",
        Command::Invite {
            user_ids: vec!["x".into()],
        },
    );
    assert!(has_error(&outs, "not_allowed"));

    sim.set(
        "a",
        SettingsPatch {
            max_members: Some(3),
            ..patch()
        },
    );
    assert_eq!(sim.decision("x"), JoinDecision::Full);
    assert_eq!(sim.decision("b"), JoinDecision::Allow);

    sim.event(Event::FileGone);
    assert_eq!(sim.decision("b"), JoinDecision::Refuse);
}

#[test]
fn a_cant_play_member_is_cleared_by_in_sync() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.join("c");
    sim.cmd(
        "c",
        Command::CantPlay {
            reason: "codec".into(),
        },
    );
    sim.in_sync("c", 0);
    assert_eq!(sim.room.member("c").unwrap().cant_play, None);
    assert_eq!(sim.gate_of("c"), Gate::Normal);
}

#[test]
fn switching_items_clears_cant_play() {
    let mut sim = Sim::ended_with(&["a", "b"]);
    sim.cmd(
        "b",
        Command::CantPlay {
            reason: "codec".into(),
        },
    );
    assert!(sim.room.member("b").unwrap().cant_play.is_some());
    sim.candidate(next_item(&[], true));
    sim.cmd("a", Command::NextNow);
    assert_eq!(sim.snap().item_id.as_deref(), Some("item2"));
    assert!(sim.room.member("b").unwrap().cant_play.is_none());
}

// ---- save and restore ----

#[test]
fn the_snapshot_names_who_changed_playback() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    // The settle that ended the first wait was the gate's doing.
    assert_eq!(sim.snap().changed_by, None);

    // A play by "b" is theirs, even though the gate then passes on its own
    // (that later change clears the author).
    sim.cmd(
        "b",
        Command::Play {
            seen_rev: sim.rev(),
        },
    );
    assert_eq!(sim.changed_by().as_deref(), Some("b"));
    sim.advance(2_000);
    sim.event(Event::Tick);

    sim.seek("a", 4_000);
    assert_eq!(sim.changed_by().as_deref(), Some("u-host"));
    // The seek opens a gate; both members settle and the gate passes.
    sim.ready("a");
    let outs = sim.ready("b");
    let after = last_snapshot(&outs).expect("a state");
    assert_eq!(after.changed_by, None, "a gate pass is automatic");

    sim.pause("b");
    assert_eq!(sim.changed_by().as_deref(), Some("b"));
    // A rejected command does not claim authorship.
    let rev = sim.rev();
    sim.cmd("b", Command::Play { seen_rev: rev - 1 });
    assert_eq!(sim.changed_by().as_deref(), Some("b"));
}

// ---- audit additions (plan section 8.1) ----

#[test]
fn each_stall_policy_against_the_same_stall_script() {
    // Member b stalls past the grace three times, the room resumes between.
    let run = |policy: StallPolicy| {
        let mut sim = Sim::with(
            Settings {
                stall_policy: policy,
                ..Settings::default()
            },
            0,
        );
        for m in ["a", "b"] {
            sim.join(m);
        }
        sim.ready("a");
        sim.ready("b");
        sim.play("a");
        sim.advance(2_000);
        let mut pauses = 0;
        for _ in 0..3 {
            sim.long_stall("b");
            if is_waiting_resume(&sim) {
                pauses += 1;
                sim.resume(&["a", "b"]);
            } else {
                sim.buffered("b");
                sim.advance(100);
            }
        }
        (pauses, sim.gate_of("b"))
    };
    assert_eq!(run(StallPolicy::PauseOnce), (2, Gate::CatchUp));
    assert_eq!(run(StallPolicy::Never), (0, Gate::Normal));
    assert_eq!(run(StallPolicy::Always), (3, Gate::Normal));
}

#[test]
fn up_next_runs_under_the_acting_host() {
    let mut sim = Sim::playing_with(&["a", "b", "c"]);
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    sim.advance(DURATION);
    sim.event(Event::Tick);
    assert_eq!(sim.snap().phase, Phase::Ended);

    // The acting host can access the next item: the countdown runs.
    sim.candidate(next_item(&[], true));
    assert!(sim.snap().up_next.unwrap().at.is_some());
    // Members without access are put to the acting host.
    sim.cmd("b", Command::CancelNext);
    assert_eq!(sim.snap().up_next, None);
    let outs = sim.candidate(next_item(&["c"], true));
    assert!(has_out(&outs, |o| matches!(
        o,
        Out::SharePrompt { kind: "next", .. }
    )));
    let outs = sim.cmd(
        "b",
        Command::NextDecision {
            choice: NextChoice::Without,
        },
    );
    assert!(!has_error(&outs, "not_allowed"));
    sim.cmd("b", Command::NextNow);
    assert_eq!(sim.snap().item_id.as_deref(), Some("item2"));
}

#[test]
fn a_deleted_host_account_passes_the_role_on_as_leave_does() {
    let mut sim = host_room(Control::Host);
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    let outs = sim.event(Event::UserDeleted {
        user_id: "u-host".into(),
    });
    assert_eq!(states(&outs), 1);
    let s = sim.snap();
    assert_eq!(s.host, "b");
    assert_eq!(s.acting_host, None);
    assert!(sim.room.member("a").is_none());

    // No acting host: the member who joined first.
    let mut sim = host_room(Control::Host);
    sim.event(Event::UserDeleted {
        user_id: "u-host".into(),
    });
    assert_eq!(sim.snap().host, "b");

    // A deleted member who is not the host just goes.
    sim.event(Event::UserDeleted {
        user_id: "c".into(),
    });
    assert!(sim.room.member("c").is_none());
    assert_eq!(sim.snap().host, "b");

    // Nobody left to take over: the room ends.
    let outs = sim.event(Event::UserDeleted {
        user_id: "b".into(),
    });
    assert!(outs.contains(&Out::Ended { reason: "no_host" }));
}

// ---- rooms without a title and set_item (L13) ----

impl Sim {
    /// A room with no title; the members have joined.
    fn idle_with(members: &[&str]) -> Sim {
        let mut sim = Sim::new();
        sim.room = Room::new(
            sim.now,
            RoomInit {
                id: "r1".into(),
                code: "ABC".into(),
                host: "u-host".into(),
                item_id: None,
                file_id: None,
                duration_ms: 0,
                start_ms: 0,
                settings: Settings::default(),
            },
        );
        for m in members {
            sim.join(m);
            sim.advance(1);
        }
        sim
    }

    fn here(&mut self, member: &str) -> Vec<Out> {
        self.cmd(member, Command::Here { auto: false })
    }

    fn set_item(&mut self, member: &str, item: NextItem) -> Vec<Out> {
        self.event(Event::SetItem {
            member: member.into(),
            item,
        })
    }
}

#[test]
fn a_room_with_no_title_is_listed_by_its_access_mode_alone() {
    let mut sim = Sim::idle_with(&["a", "b"]);
    // Without own access, and without a title: still listed.
    let open = sim.room.list_entry("stranger", false).expect("open");
    assert_eq!(open.join, ListJoin::Open);
    assert!(!open.show_title);
    sim.set(
        "a",
        SettingsPatch {
            access: Some(Access::Closed),
            ..patch()
        },
    );
    assert_eq!(
        sim.room.list_entry("stranger", false).unwrap().join,
        ListJoin::Locked
    );
    assert_eq!(
        sim.room.list_entry("b", false).unwrap().join,
        ListJoin::Invited
    );
    sim.set(
        "a",
        SettingsPatch {
            access: Some(Access::Hidden),
            ..patch()
        },
    );
    assert_eq!(sim.room.list_entry("stranger", false), None);
    assert!(sim.room.list_entry("b", false).is_some());
}

#[test]
fn a_title_starts_where_the_host_resumes_it() {
    let at = |start_ms| NextItem {
        start_ms,
        ..next_item(&[], true)
    };
    // Past the end is the end, and never before 0.
    for (start, want) in [(90_000, 90_000), (900_000, 300_000), (-5, 0)] {
        let mut sim = Sim::idle_with(&["a", "b"]);
        sim.set_item("a", at(start));
        let snap = sim.room.snapshot();
        assert!(matches!(snap.phase, Phase::Waiting { .. }));
        assert_eq!(snap.position_ms, want);
    }
    // The question about a member without access keeps it.
    let mut sim = Sim::idle_with(&["a", "b"]);
    sim.set_item(
        "a",
        NextItem {
            no_access: vec!["b".into()],
            ..at(90_000)
        },
    );
    let (_, item) = sim.room.take_pending_item().expect("a question");
    assert_eq!(item.start_ms, 90_000);
}

#[test]
fn members_of_an_idle_room_are_normal_and_all_wait_in_the_first_gate() {
    let mut sim = Sim::idle_with(&["a", "b"]);
    assert!(sim
        .room
        .member_views()
        .iter()
        .all(|m| m.gate == Gate::Normal));
    sim.set_item("a", next_item(&[], true));
    assert_eq!(
        sim.snap().waiting_on,
        vec!["u-host".to_string(), "b".to_string()]
    );
    sim.ready("a");
    assert_eq!(sim.snap().waiting_on, vec!["b".to_string()]);
    sim.ready("b");
    assert_eq!(sim.snap().phase, Phase::Playing);
    // With a title, a new joiner is Joining again.
    sim.join("c");
    assert_eq!(sim.room.member("c").unwrap().gate, Gate::Joining);
}

// ---- clear_item, here and away (2026-11-23) ----

#[test]
fn host_inheritance_clears_stale_title_prompts_and_never_kicks_new_host() {
    // Up-next prompt: u-host leaves, b (lacking item2) inherits host -> up_next is cleared.
    let mut sim = Sim::ended_with(&["a", "b"]);
    sim.candidate(next_item(&["b"], true));
    assert!(sim.snap().up_next.is_some());
    sim.cmd("a", Command::Leave);
    assert_eq!(sim.snap().host, "b");
    assert_eq!(sim.snap().up_next, None);
    let outs = sim.cmd(
        "b",
        Command::NextDecision {
            choice: NextChoice::Without,
        },
    );
    assert!(outs.is_empty());
    assert!(sim.room.member("b").is_some());

    // Pending set_item prompt: u-host leaves, b (lacking item2) inherits host -> pending_item cleared.
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.set_item("a", next_item(&["b"], true));
    assert_eq!(sim.room.pending_item_id(), Some("item2"));
    sim.cmd("a", Command::Leave);
    assert_eq!(sim.snap().host, "b");
    assert_eq!(sim.room.pending_item_id(), None);
    sim.cmd(
        "b",
        Command::NextDecision {
            choice: NextChoice::Without,
        },
    );
    assert_eq!(sim.snap().item_id.as_deref(), Some("item"));
}

#[test]
fn restored_pass_only_member_does_not_inherit_host() {
    let mut sim = Sim::paused_with(&["a"]);
    sim.cmd(
        "a",
        Command::Share {
            user_ids: vec!["guest".into()],
        },
    );
    sim.join_as("g1", "guest", false);
    let saved = sim.room.save(sim.now);
    let (mut restored, _) = Room::restore(saved, sim.now);
    let outs = restored.handle(
        sim.now,
        Event::Command {
            member: "restored:u-host".into(),
            command: Command::Leave,
        },
    );
    assert!(has_out(&outs, |o| matches!(
        o,
        Out::Ended { reason: "no_host" }
    )));
}

#[test]
fn turning_auto_next_off_cancels_active_up_next() {
    let mut sim = Sim::ended_with(&["a", "b"]);
    sim.candidate(next_item(&[], true));
    assert!(sim.snap().up_next.is_some());
    sim.set(
        "a",
        SettingsPatch {
            auto_next: Some(false),
            ..patch()
        },
    );
    assert_eq!(sim.snap().up_next, None);
    sim.advance(UP_NEXT + 1_000);
    sim.event(Event::Tick);
    assert_eq!(sim.snap().item_id.as_deref(), Some("item"));
    assert_eq!(sim.snap().phase, Phase::Ended);
}

#[test]
fn pending_item_and_up_next_do_not_collide_or_leak() {
    // set_item while up_next is open supersedes up_next.
    let mut sim = Sim::ended_with(&["a", "b"]);
    sim.candidate(next_item(&["b"], true));
    assert!(sim.snap().up_next.is_some());
    sim.set_item("a", next_item(&["b"], true));
    assert_eq!(sim.snap().up_next, None);
    assert_eq!(sim.room.pending_item_id(), Some("item2"));

    // end_item clears an unanswered pending_item.
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.set_item("a", next_item(&["b"], true));
    assert_eq!(sim.room.pending_item_id(), Some("item2"));
    sim.advance(DURATION);
    sim.event(Event::Tick);
    assert_eq!(sim.snap().phase, Phase::Ended);
    assert_eq!(sim.room.pending_item_id(), None);
}

#[test]
fn play_does_not_start_with_zero_playable_watchers() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.cmd("a", Command::Away);
    sim.cmd("b", Command::Away);
    sim.play("a");
    assert_eq!(sim.snap().phase, Phase::Paused);

    // Same when the only watching member cannot play the file.
    sim.cmd("a", Command::Here { auto: false });
    sim.cmd(
        "a",
        Command::CantPlay {
            reason: "codec".into(),
        },
    );
    sim.play("a");
    assert_eq!(sim.snap().phase, Phase::Paused);
}

#[test]
fn switching_or_setting_items_resets_catch_up_and_long_stalls() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    for _ in 0..3 {
        sim.long_stall("b");
        if is_waiting_resume(&sim) {
            sim.resume(&["a", "b"]);
        }
    }
    assert_eq!(sim.gate_of("b"), Gate::CatchUp);
    assert!(!sim.room.member("b").unwrap().long_stalls.is_empty());

    // Switching via up_next resets CatchUp and long_stalls.
    sim.advance(DURATION);
    sim.event(Event::Tick);
    sim.candidate(next_item(&[], true));
    sim.cmd("a", Command::NextNow);
    assert_eq!(sim.gate_of("b"), Gate::Normal);
    assert!(sim.room.member("b").unwrap().long_stalls.is_empty());

    // Direct set_item resets CatchUp too.
    sim.resume(&["a", "b"]);
    for _ in 0..3 {
        sim.long_stall("b");
        if is_waiting_resume(&sim) {
            sim.resume(&["a", "b"]);
        }
    }
    assert_eq!(sim.gate_of("b"), Gate::CatchUp);
    sim.set_item(
        "a",
        NextItem {
            item_id: "item3".into(),
            file_id: "file3".into(),
            duration_ms: 300_000,
            no_access: Vec::new(),
            host_has_access: true,
            start_ms: 0,
        },
    );
    assert_eq!(sim.gate_of("b"), Gate::Normal);
}

#[test]
fn acting_host_cannot_switch_to_title_that_real_host_lacks_access_to() {
    let mut sim = host_room(Control::Everyone);
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    // Acting host b has access to item2, but real host u-host does not.
    let outs = sim.set_item("b", next_item(&["u-host"], true));
    assert!(has_error(&outs, "not_allowed"));
    assert_eq!(sim.room.pending_item_id(), None);
}

#[test]
fn acting_host_loses_role_when_new_title_leaves_it_without_own_access() {
    let mut sim = host_room(Control::Everyone);
    // Host opens a pending item that b lacks access to, then disconnects.
    sim.set_item("a", next_item(&["b"], true));
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    // b shares item2; after switching, b only has a pass so acting_host moves to c (who owns item2).
    sim.cmd(
        "b",
        Command::NextDecision {
            choice: NextChoice::Share,
        },
    );
    assert_eq!(sim.snap().item_id.as_deref(), Some("item2"));
    assert_eq!(sim.acting().as_deref(), Some("c"));
}

#[test]
fn solo_watcher_plays_with_zero_lead_and_reanchors_on_report() {
    let mut sim = Sim::paused_with(&["a"]);
    let t0 = sim.now;
    sim.play("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
    // Solo watcher gets 0 ms lead (no future anchor that forces a local pause-and-restart).
    assert_eq!(sim.snap().anchor, t0);

    sim.advance(5_000);
    let rev_before = sim.rev();
    // Solo watcher reports actual position 600 ms behind server wall clock: room re-anchors cleanly without bumping rev.
    let outs = sim.cmd(
        "a",
        Command::Report {
            position_ms: 4_400,
            at: sim.now,
        },
    );
    assert_eq!(states(&outs), 1);
    assert_eq!(sim.rev(), rev_before);
    assert_eq!(sim.pos(), 4_400);

    // Once a second watcher joins, lead_ms returns to >= MIN_LEAD and reports no longer re-anchor.
    sim.join("b");
    sim.cmd(
        "b",
        Command::InSync {
            position_ms: 4_400,
            at: sim.now,
        },
    );
    sim.advance(2_000);
    let outs2 = sim.cmd(
        "a",
        Command::Report {
            position_ms: 5_000,
            at: sim.now,
        },
    );
    assert_eq!(states(&outs2), 0);
    assert_eq!(sim.pos(), 4_400);
    assert_eq!(sim.room.position_at(sim.now), 6_400);
}

#[test]
fn solo_watcher_stall_pauses_at_stalled_position_instead_of_skipping_ahead() {
    let mut sim = Sim::playing_with(&["a"]);
    sim.advance(10_000);
    // Stalls at 10_000 ms; after STALL_GRACE (2_000 ms) the room pauses at 10_000 ms, not 12_000 ms.
    sim.cmd(
        "a",
        Command::Buffering {
            position_ms: 10_000,
        },
    );
    sim.advance(STALL_GRACE);
    sim.event(Event::Tick);
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.snap().position_ms, 10_000);
}

/// A member who opens the player while the room waits for a title.
#[test]
fn the_gate_sets_aside_only_a_member_who_had_the_whole_timeout() {
    let timeout = ms(Settings::default().gate_timeout);
    let mut sim = Sim::paused_with(&["a", "slow"]);
    sim.set_item("a", next_item(&[], true));
    sim.ready("a");
    sim.advance(timeout - 1_000);
    sim.join("late");
    assert_eq!(sim.gate_of("late"), Gate::Normal);
    sim.advance(1_000);
    sim.event(Event::Tick);
    assert_eq!(sim.snap().phase, Phase::Paused);
    assert_eq!(sim.gate_of("slow"), Gate::CatchUp);
    // One second is no proof of a slow device: it goes on as a late joiner and is back with its own ready.
    assert_eq!(sim.gate_of("late"), Gate::Joining);
    sim.ready("late");
    assert_eq!(sim.gate_of("late"), Gate::Normal);
}

impl Sim {
    /// "b" watches with "a" in a playing room that has set "b" aside.
    fn playing_with_b_set_aside() -> Sim {
        let mut sim = Sim::playing_with(&["a", "b"]);
        sim.seek("a", 60_000);
        sim.ready("a");
        sim.advance(ms(Settings::default().gate_timeout));
        sim.event(Event::Tick);
        assert_eq!(sim.snap().phase, Phase::Playing);
        assert_eq!(sim.gate_of("b"), Gate::CatchUp);
        sim.advance(2_000);
        sim
    }

    /// `member` reports that it plays `behind` ms behind the room; the room's position after it.
    fn report_behind(&mut self, member: &str, behind: i64) -> i64 {
        let at = self.now;
        let position_ms = self.room.position_at(at) - behind;
        self.cmd(member, Command::Report { position_ms, at });
        self.room.position_at(at) - position_ms
    }
}

#[test]
fn a_member_left_alone_is_no_longer_set_aside_and_the_room_follows_it() {
    let ways: [fn(&mut Sim); 5] = [
        |sim| drop(sim.cmd("a", Command::Away)),
        |sim| sim.drop_member("a"),
        |sim| drop(sim.cmd("a", Command::CantPlay { reason: "x".into() })),
        |sim| drop(sim.cmd("a", Command::Leave)),
        |sim| {
            drop(sim.event(Event::UserDeleted {
                user_id: "u-host".into(),
            }))
        },
    ];
    for (i, leave) in ways.into_iter().enumerate() {
        let mut sim = Sim::playing_with_b_set_aside();
        assert_eq!(
            sim.report_behind("b", 900),
            900,
            "with a there, b is no reference"
        );
        leave(&mut sim);
        assert_eq!(sim.gate_of("b"), Gate::Normal, "way {i}");
        assert_eq!(sim.report_behind("b", 900), 0, "way {i}");
    }
}

#[test]
fn a_room_waits_for_the_set_aside_member_who_is_left_alone() {
    let mut sim = Sim::playing_with_b_set_aside();
    sim.seek("a", 90_000);
    sim.cmd("a", Command::Away);
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.snap().waiting_on, vec!["b".to_string()]);
    sim.ready("b");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_room_never_starts_without_its_only_watcher() {
    let timeout = ms(Settings::default().gate_timeout);
    let mut sim = Sim::playing_with(&["a"]);
    sim.seek("a", 60_000);
    for _ in 0..3 {
        sim.advance(timeout);
        sim.event(Event::Tick);
        assert!(is_waiting_resume(&sim));
        assert_eq!(sim.gate_of("a"), Gate::Normal);
        assert!(sim.room.next_wake().is_some_and(|t| t.0 > sim.now.0));
    }
    sim.ready("a");
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.room.position_at(sim.now), 60_000);
}

#[test]
fn an_only_watcher_that_stalls_often_is_waited_for_each_time() {
    let mut sim = Sim::playing_with(&["a"]);
    for _ in 0..REPEAT_STALLS + 1 {
        sim.long_stall("a");
        assert!(is_waiting_resume(&sim));
        assert_eq!(sim.gate_of("a"), Gate::Normal);
        sim.resume(&["a"]);
    }
}

#[test]
fn next_episode_waits_for_every_watching_member_including_joining_and_here_during_wait() {
    // Member b joined mid-episode (Gate::Joining) and is watching alongside a.
    let mut sim = Sim::playing_with(&["a"]);
    sim.join("b");
    assert_eq!(sim.gate_of("b"), Gate::Joining);

    // Host clicks Next episode (set_item while Playing): room waits for BOTH a and b, then plays.
    sim.set_item("a", next_item(&[], true));
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.gate_of("b"), Gate::Normal);
    assert_eq!(
        sim.snap().waiting_on,
        vec!["u-host".to_string(), "b".to_string()]
    );
    sim.ready("a");
    // Must stay Waiting until b is ready too.
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.snap().waiting_on, vec!["b".to_string()]);
    sim.ready("b");
    assert_eq!(sim.snap().phase, Phase::Playing);

    // A member who was idle (watching = false) and opens the player while the room is Waiting for
    // the next episode joins the gate as Normal and is waited on before playback starts.
    sim.join_only("c");
    assert!(!sim.room.member("c").unwrap().watching);
    sim.advance(DURATION);
    sim.event(Event::Tick);
    sim.candidate(next_item(&[], true));
    sim.cmd("a", Command::NextNow);
    assert!(is_waiting_resume(&sim));
    sim.cmd("c", Command::Here { auto: false });
    assert_eq!(sim.gate_of("c"), Gate::Normal);
    assert!(sim.snap().waiting_on.contains(&"c".to_string()));
    sim.ready("a");
    sim.ready("b");
    assert!(is_waiting_resume(&sim));
    assert_eq!(sim.snap().waiting_on, vec!["c".to_string()]);
    sim.ready("c");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

// ---- queue, requests and suggestions ----

impl Sim {
    fn queue_add(&mut self, member: &str, item: &str, at: QueueAt) -> Vec<Out> {
        self.event(Event::QueueAdd {
            member: member.into(),
            item_id: item.into(),
            at,
        })
    }

    fn queue_request(&mut self, member: &str, item: &str) -> Vec<Out> {
        self.event(Event::QueueRequest {
            member: member.into(),
            item_id: item.into(),
        })
    }

    fn queued_items(&self) -> Vec<String> {
        self.snap().queue.into_iter().map(|e| e.item_id).collect()
    }

    fn queue_adds(&mut self, rule: QueueAdds) {
        self.set(
            "a",
            SettingsPatch {
                queue_adds: Some(rule),
                ..patch()
            },
        );
    }

    fn entry_of(&self, item: &str) -> u64 {
        self.snap()
            .queue
            .iter()
            .find(|e| e.item_id == item)
            .expect("queued")
            .id
    }

    /// The room is Ended with `queued` in its queue and `members` in it.
    fn ended_with_queue(members: &[&str], queued: &[&str]) -> Sim {
        let mut sim = Sim::playing_with(members);
        for q in queued {
            sim.queue_add("a", q, QueueAt::End);
        }
        sim.advance(DURATION);
        let outs = sim.event(Event::Tick);
        assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
        sim
    }
}

fn queued_next(sim: &mut Sim, entry: u64, item: &str) -> Vec<Out> {
    let mut next = next_item(&[], true);
    next.item_id = item.into();
    sim.event(Event::NextQueued { entry, item: next })
}

#[test]
fn the_default_rule_is_ask_and_an_old_settings_row_reads_back_with_it() {
    assert_eq!(Settings::default().queue_adds, QueueAdds::Ask);
    let old = r#"{"name":"n","control":"everyone","stall_policy":"pause_once","auto_next":true,
        "access":"open","max_members":8,"gate_timeout":5000}"#;
    let settings: Settings = serde_json::from_str(old).expect("old row");
    assert_eq!(settings.queue_adds, QueueAdds::Ask);
}

#[test]
fn the_host_adds_at_the_front_and_at_the_end() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.queue_add("a", "x", QueueAt::End);
    sim.queue_add("a", "y", QueueAt::End);
    sim.queue_add("a", "z", QueueAt::Next);
    assert_eq!(sim.queued_items(), ["z", "x", "y"]);
    let ids: BTreeSet<u64> = sim.snap().queue.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 3);
    assert!(sim.snap().queue.iter().all(|e| e.added_by == "u-host"));
    // The queue does not move the playback revision.
    let rev = sim.rev();
    sim.queue_add("a", "w", QueueAt::End);
    assert_eq!(sim.rev(), rev);
}

#[test]
fn the_acting_host_adds_like_the_host() {
    let mut sim = Sim::playing_with(&["a", "b", "c"]);
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    let outs = sim.queue_add("b", "x", QueueAt::Next);
    assert!(!has_error(&outs, "not_allowed"));
    assert_eq!(sim.queued_items(), ["x"]);
    sim.queue_add("b", "y", QueueAt::End);
    let y = sim.entry_of("y");
    assert!(!has_error(
        &sim.cmd("b", Command::QueueMove { id: y, to: 0 }),
        "not_allowed"
    ));
    assert_eq!(sim.queued_items(), ["y", "x"]);
}

#[test]
fn a_member_adds_by_the_rule_of_the_room() {
    // Only the host: nothing.
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.queue_adds(QueueAdds::Host);
    assert!(has_error(
        &sim.queue_add("b", "x", QueueAt::End),
        "not_allowed"
    ));
    assert!(has_error(&sim.queue_request("b", "x"), "not_allowed"));
    assert!(sim.snap().queue.is_empty() && sim.snap().requests.is_empty());

    // Ask the host: a request, never an add.
    sim.queue_adds(QueueAdds::Ask);
    assert!(has_error(
        &sim.queue_add("b", "x", QueueAt::End),
        "not_allowed"
    ));
    assert!(!has_error(&sim.queue_request("b", "x"), "not_allowed"));
    assert!(sim.snap().queue.is_empty());
    assert_eq!(sim.snap().requests.len(), 1);
    assert_eq!(sim.snap().requests[0].by, "b");

    // Anyone: at the end only; a request is an add at the end.
    sim.queue_adds(QueueAdds::Anyone);
    assert!(sim.snap().requests.is_empty(), "requests end with `ask`");
    assert!(has_error(
        &sim.queue_add("b", "x", QueueAt::Next),
        "not_allowed"
    ));
    sim.queue_add("a", "first", QueueAt::End);
    assert!(!has_error(
        &sim.queue_add("b", "y", QueueAt::End),
        "not_allowed"
    ));
    sim.queue_request("b", "z");
    assert_eq!(sim.queued_items(), ["first", "y", "z"]);
    assert_eq!(sim.snap().queue[1].added_by, "b");
}

#[test]
fn a_title_is_queued_once() {
    let mut sim = Sim::paused_with(&["a"]);
    sim.queue_add("a", "x", QueueAt::End);
    assert!(has_error(
        &sim.queue_add("a", "x", QueueAt::Next),
        "already_queued"
    ));
    assert_eq!(sim.queued_items(), ["x"]);
}

#[test]
fn the_queue_holds_fifty_titles() {
    let mut sim = Sim::paused_with(&["a"]);
    for n in 0..QUEUE_MAX {
        let outs = sim.queue_add("a", &format!("t{n}"), QueueAt::End);
        assert!(!has_error(&outs, "queue_full"), "{n}");
    }
    assert!(has_error(
        &sim.queue_add("a", "one more", QueueAt::End),
        "queue_full"
    ));
    assert_eq!(sim.snap().queue.len(), QUEUE_MAX);
}

#[test]
fn requests_are_capped_for_a_user_and_for_the_room() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    for n in 0..REQUESTS_PER_USER {
        assert!(!has_error(
            &sim.queue_request("b", &format!("r{n}")),
            "too_many_requests"
        ));
    }
    assert!(has_error(
        &sim.queue_request("b", "r9"),
        "too_many_requests"
    ));
    assert!(has_error(&sim.queue_request("b", "r0"), "already_queued"));

    // Seven more users fill the room's 20 places (3 each).
    sim.set(
        "a",
        SettingsPatch {
            max_members: Some(16),
            ..patch()
        },
    );
    for n in 0..6 {
        let user = format!("m{n}");
        sim.join(&user);
        for k in 0..REQUESTS_PER_USER {
            sim.queue_request(&user, &format!("{user}-{k}"));
        }
    }
    assert_eq!(sim.snap().requests.len(), REQUESTS_MAX);
    sim.join("late");
    assert!(has_error(
        &sim.queue_request("late", "x"),
        "too_many_requests"
    ));
}

#[test]
fn the_host_accepts_or_declines_a_request() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.queue_add("a", "first", QueueAt::End);
    sim.queue_request("b", "x");
    sim.queue_request("b", "y");
    let (x, y) = (sim.snap().requests[0].id, sim.snap().requests[1].id);
    let answer = |id, accept| Command::RequestAnswer { id, accept };
    // A member cannot answer.
    assert!(has_error(&sim.cmd("b", answer(x, true)), "not_allowed"));
    assert_eq!(sim.snap().requests.len(), 2);
    // Accept: the title joins the end, as the asking user's.
    sim.cmd("a", answer(x, true));
    assert_eq!(sim.queued_items(), ["first", "x"]);
    assert_eq!(sim.snap().queue[1].added_by, "b");
    // Decline: nothing is queued.
    sim.cmd("a", answer(y, false));
    assert!(sim.snap().requests.is_empty());
    assert_eq!(sim.queued_items(), ["first", "x"]);
    // An old id is no error.
    assert!(!has_error(&sim.cmd("a", answer(y, true)), "not_allowed"));
}

#[test]
fn a_full_queue_keeps_the_request_for_the_host() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.queue_request("b", "x");
    for n in 0..QUEUE_MAX {
        sim.queue_add("a", &format!("t{n}"), QueueAt::End);
    }
    let id = sim.snap().requests[0].id;
    let outs = sim.cmd("a", Command::RequestAnswer { id, accept: true });
    assert!(has_error(&outs, "queue_full"));
    assert_eq!(sim.snap().requests.len(), 1);
}

#[test]
fn a_request_ends_when_its_user_leaves_or_the_rule_leaves_ask() {
    let mut sim = Sim::paused_with(&["a", "b", "c"]);
    sim.queue_request("b", "x");
    sim.queue_request("c", "y");
    sim.cmd("b", Command::Leave);
    assert_eq!(sim.snap().requests.len(), 1);
    assert_eq!(sim.snap().requests[0].by, "c");
    sim.queue_adds(QueueAdds::Host);
    assert!(sim.snap().requests.is_empty());
    sim.queue_adds(QueueAdds::Ask);
    assert!(sim.snap().requests.is_empty(), "they do not come back");
}

#[test]
fn a_member_removes_only_their_own_entry() {
    let mut sim = Sim::paused_with(&["a", "b", "c"]);
    sim.queue_adds(QueueAdds::Anyone);
    sim.queue_add("a", "host's", QueueAt::End);
    sim.queue_add("b", "b's", QueueAt::End);
    sim.queue_add("c", "c's", QueueAt::End);
    let id = |sim: &Sim, item: &str| sim.entry_of(item);
    let (h, b) = (id(&sim, "host's"), id(&sim, "b's"));
    assert!(has_error(
        &sim.cmd("b", Command::QueueRemove { id: h }),
        "not_allowed"
    ));
    sim.cmd("b", Command::QueueRemove { id: b });
    assert_eq!(sim.queued_items(), ["host's", "c's"]);
    // The host removes any entry.
    let c = id(&sim, "c's");
    sim.cmd("a", Command::QueueRemove { id: c });
    assert_eq!(sim.queued_items(), ["host's"]);
    // An entry that is gone is no error.
    assert!(!has_error(
        &sim.cmd("a", Command::QueueRemove { id: c }),
        "not_allowed"
    ));
}

#[test]
fn only_the_host_moves_entries() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.queue_adds(QueueAdds::Anyone);
    for item in ["x", "y", "z"] {
        sim.queue_add("b", item, QueueAt::End);
    }
    let z = sim.entry_of("z");
    assert!(has_error(
        &sim.cmd("b", Command::QueueMove { id: z, to: 0 }),
        "not_allowed"
    ));
    sim.cmd("a", Command::QueueMove { id: z, to: 0 });
    assert_eq!(sim.queued_items(), ["z", "x", "y"]);
    sim.cmd("a", Command::QueueMove { id: z, to: 99 });
    assert_eq!(sim.queued_items(), ["x", "y", "z"]);
}

#[test]
fn the_queue_plays_first_and_the_entry_goes_when_the_room_switches() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x", "y"]);
    let x = sim.entry_of("x");
    let outs = queued_next(&mut sim, x, "x");
    assert!(!has_out(&outs, |o| matches!(o, Out::Ended { .. })));
    let up = sim.snap().up_next.expect("countdown");
    assert_eq!(up.item_id, "x");
    assert!(up.at.is_some());
    assert_eq!(
        sim.queued_items(),
        ["x", "y"],
        "still queued during the countdown"
    );
    sim.advance(UP_NEXT);
    sim.event(Event::Tick);
    assert_eq!(sim.snap().item_id.as_deref(), Some("x"));
    assert_eq!(sim.queued_items(), ["y"]);
}

#[test]
fn stopping_the_countdown_keeps_the_entry() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x"]);
    let x = sim.entry_of("x");
    queued_next(&mut sim, x, "x");
    sim.cmd("a", Command::CancelNext);
    assert_eq!(sim.snap().up_next, None);
    assert_eq!(sim.queued_items(), ["x"]);
}

#[test]
fn play_now_keeps_the_queue_but_takes_out_the_title_it_plays() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.queue_add("a", "x", QueueAt::End);
    sim.queue_add("a", "item2", QueueAt::End);
    sim.set_item("a", next_item(&[], true));
    assert_eq!(sim.snap().item_id.as_deref(), Some("item2"));
    assert_eq!(sim.queued_items(), ["x"]);
}

#[test]
fn a_queued_title_the_host_cannot_watch_goes_and_the_actor_looks_again() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x", "y"]);
    let x = sim.entry_of("x");
    let mut item = next_item(&[], false);
    item.item_id = "x".into();
    let outs = sim.event(Event::NextQueued { entry: x, item });
    assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert!(!has_out(&outs, |o| matches!(o, Out::Ended { .. })));
    assert_eq!(sim.queued_items(), ["y"]);
}

#[test]
fn an_answer_for_a_gone_entry_or_with_auto_next_off_is_ignored() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x"]);
    let x = sim.entry_of("x");
    sim.cmd("a", Command::QueueRemove { id: x });
    queued_next(&mut sim, x, "x");
    assert_eq!(sim.snap().up_next, None);

    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x"]);
    let x = sim.entry_of("x");
    sim.set(
        "a",
        SettingsPatch {
            auto_next: Some(false),
            ..patch()
        },
    );
    queued_next(&mut sim, x, "x");
    assert_eq!(sim.snap().up_next, None);
    assert_eq!(sim.queued_items(), ["x"], "auto_next off keeps the queue");
}

#[test]
fn a_queued_title_without_files_is_dropped() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x", "y"]);
    let x = sim.entry_of("x");
    sim.event(Event::QueueDrop { id: x });
    assert_eq!(sim.queued_items(), ["y"]);
}

#[test]
fn removing_the_entry_that_counts_down_asks_for_the_next_title() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x"]);
    let x = sim.entry_of("x");
    queued_next(&mut sim, x, "x");
    let outs = sim.cmd("a", Command::QueueRemove { id: x });
    assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert_eq!(sim.snap().up_next, None);
}

#[test]
fn an_add_to_a_room_that_waits_at_the_end_starts_the_queue() {
    // Nothing follows: the room waits.
    let mut sim = Sim::ended_with(&["a", "b"]);
    let outs = sim.queue_add("a", "x", QueueAt::End);
    assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
    // A countdown for a suggested title gives way to the queue.
    let mut sim = Sim::ended_with(&["a", "b"]);
    sim.candidate(next_item(&[], true));
    assert!(sim.snap().up_next.is_some());
    let outs = sim.queue_add("a", "x", QueueAt::Next);
    assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert_eq!(sim.snap().up_next, None);
    // A second add changes nothing for a countdown that is the queue's.
    let x = sim.entry_of("x");
    queued_next(&mut sim, x, "x");
    let outs = sim.queue_add("a", "y", QueueAt::End);
    assert!(!has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert_eq!(sim.snap().up_next.expect("still").item_id, "x");
    // Play next during the countdown: the new head counts down instead.
    let outs = sim.queue_add("a", "z", QueueAt::Next);
    assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert_eq!(sim.snap().up_next, None);
    assert_eq!(sim.queued_items(), ["z", "x", "y"]);
}

#[test]
fn moving_another_entry_to_the_front_replaces_the_countdown() {
    let mut sim = Sim::ended_with_queue(&["a", "b"], &["x", "y"]);
    let x = sim.entry_of("x");
    queued_next(&mut sim, x, "x");
    // A move behind the head changes nothing.
    let y = sim.entry_of("y");
    let outs = sim.cmd("a", Command::QueueMove { id: y, to: 1 });
    assert!(!has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert_eq!(sim.snap().up_next.expect("still").item_id, "x");
    let outs = sim.cmd("a", Command::QueueMove { id: y, to: 0 });
    assert!(has_out(&outs, |o| matches!(o, Out::NeedNext)));
    assert_eq!(sim.snap().up_next, None);
}

fn suggestion(item: &str, reason: SuggestReason) -> Suggested {
    Suggested {
        item_id: item.into(),
        reason,
    }
}

#[test]
fn suggestions_are_kept_for_the_current_title_only_and_never_hold_a_queued_one() {
    let mut sim = Sim::paused_with(&["a"]);
    sim.queue_add("a", "queued", QueueAt::End);
    let list = vec![
        suggestion("queued", SuggestReason::NextEpisode),
        suggestion("s1", SuggestReason::ContinueWatching),
        suggestion("s2", SuggestReason::Pick),
    ];
    // A stale answer, made for another title, is ignored.
    sim.event(Event::Suggested {
        for_item: "other".into(),
        suggestions: list.clone(),
    });
    assert!(sim.snap().suggested.is_empty());
    sim.event(Event::Suggested {
        for_item: "item".into(),
        suggestions: list,
    });
    assert_eq!(
        sim.snap().suggested,
        [
            suggestion("s1", SuggestReason::ContinueWatching),
            suggestion("s2", SuggestReason::Pick)
        ]
    );
    // Queueing a suggestion takes it off the list.
    sim.queue_add("a", "s1", QueueAt::End);
    assert_eq!(
        sim.snap().suggested,
        [suggestion("s2", SuggestReason::Pick)]
    );
    // A new title clears the list.
    sim.set_item("a", next_item(&[], true));
    assert!(sim.snap().suggested.is_empty());
}

#[test]
fn at_most_five_titles_are_suggested() {
    let mut sim = Sim::paused_with(&["a"]);
    let list = (0..9)
        .map(|n| suggestion(&format!("s{n}"), SuggestReason::LatestAddedAny))
        .collect();
    sim.event(Event::Suggested {
        for_item: "item".into(),
        suggestions: list,
    });
    assert_eq!(sim.snap().suggested.len(), SUGGESTED_MAX);
}

#[test]
fn a_restored_room_keeps_its_queue_history_and_entry_counter() {
    let mut sim = Sim::paused_with(&["a", "b"]);
    sim.queue_add("a", "x", QueueAt::End);
    sim.queue_add("a", "y", QueueAt::End);
    sim.set_item("a", next_item(&[], true));
    let before = sim.snap().queue;
    let saved = sim.room.save(sim.now);
    assert_eq!(saved.history, ["item2", "item"]);
    let (mut restored, _) = Room::restore(saved, sim.now);
    assert_eq!(restored.snapshot().queue, before);
    assert_eq!(restored.history(), ["item2", "item"]);
    restored.handle(
        sim.now,
        Event::Join {
            member: "a".into(),
            user_id: "u-host".into(),
            name: "a".into(),
            caps: Caps { rate: true },
            own_access: true,
            via_code: false,
        },
    );
    restored.handle(
        sim.now,
        Event::QueueAdd {
            member: "a".into(),
            item_id: "z".into(),
            at: QueueAt::End,
        },
    );
    let ids: BTreeSet<u64> = restored.snapshot().queue.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 3, "a new entry never reuses an id");
    // Requests and suggestions are not saved.
    assert!(restored.snapshot().requests.is_empty());
    assert!(restored.snapshot().suggested.is_empty());
}

#[test]
fn the_history_keeps_twenty_titles_the_latest_first_without_repeats() {
    let mut sim = Sim::paused_with(&["a"]);
    for n in 0..25 {
        let mut item = next_item(&[], true);
        item.item_id = format!("t{n}");
        item.file_id = format!("f{n}");
        sim.set_item("a", item);
    }
    let mut again = next_item(&[], true);
    again.item_id = "t20".into();
    again.file_id = "f20".into();
    sim.set_item("a", again);
    let history = sim.room.history();
    assert_eq!(history.len(), HISTORY_MAX);
    assert_eq!(history[0], "t20");
    assert_eq!(history.iter().filter(|h| *h == "t20").count(), 1);
}

/// The end of the room is not the end of the title: a last state with the
/// phase Ended would pause every player just before it leaves the room.
#[test]
fn a_room_that_ends_sends_no_last_state() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    let outs = sim.cmd("a", Command::End);
    assert!(matches!(outs[..], [Out::Ended { .. }]), "{outs:?}");
}
