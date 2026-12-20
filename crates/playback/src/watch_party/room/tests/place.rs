//! One place for an account: of the devices it has in the room, one watches.

use proptest::prelude::*;

use super::*;

impl Sim {
    fn here(&mut self, member: &str) -> Vec<Out> {
        self.cmd(member, Command::Here { auto: false })
    }

    fn here_auto(&mut self, member: &str) -> Vec<Out> {
        self.cmd(member, Command::Here { auto: true })
    }

    fn watching(&self, member: &str) -> bool {
        self.room.member(member).is_some_and(Member::is_watching)
    }

    /// The device that stands for `user` in the member list.
    fn place(&self, user: &str) -> String {
        let views = self.room.member_views();
        let mut of_user = views.iter().filter(|m| m.user_id == user);
        let place = of_user.next().expect("a member").id.clone();
        assert!(of_user.next().is_none(), "one entry for {user}");
        place
    }
}

fn taken_over(outs: &[Out]) -> Vec<&str> {
    outs.iter()
        .filter_map(|o| match o {
            Out::TakenOver { member } => Some(member.as_str()),
            _ => None,
        })
        .collect()
}

/// Host "a" watches a playing room alone; the account's second device "a2" is
/// connected.
fn host_with_idle_second_device() -> Sim {
    let mut sim = Sim::playing_with(&["a"]);
    sim.join_as("a2", "u-host", true);
    sim
}

#[test]
fn the_last_device_that_starts_to_watch_takes_the_place() {
    let mut sim = host_with_idle_second_device();
    let before = sim.snap();
    let outs = sim.here("a2");
    assert_eq!(taken_over(&outs), ["a"]);
    assert!(!sim.watching("a") && sim.watching("a2"));
    assert_eq!(sim.room.member("a").unwrap().conn, Conn::Connected);
    // The room goes on: nothing about it changed, not even its rev.
    assert_eq!(sim.snap(), before);
    assert_eq!(sim.snap().phase, Phase::Playing);
    // A change of device is no new member: the host is asked nothing.
    assert!(!has_out(&outs, |o| matches!(o, Out::JoinPrompt { .. })));

    // "Watch here" on the first device takes it back.
    assert_eq!(taken_over(&sim.here("a")), ["a2"]);
    assert!(sim.watching("a") && !sim.watching("a2"));
    assert_eq!(sim.snap(), before);
}

#[test]
fn a_gate_waits_for_the_device_that_has_the_place() {
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.join_as("b2", "b", true);
    sim.seek("a", 60_000);
    sim.ready("a");
    assert_eq!(sim.snap().waiting_on, ["b"]);
    assert_eq!(taken_over(&sim.here("b2")), ["b"]);
    assert_eq!(sim.snap().waiting_on, ["b"]);
    // A late answer of the old device does not count.
    sim.ready("b");
    assert!(is_waiting_resume(&sim));
    sim.ready("b2");
    assert_eq!(sim.snap().phase, Phase::Playing);
    assert_eq!(sim.snap().position_ms, 60_000);
}

#[test]
fn an_open_join_prompt_follows_the_account_to_its_new_device() {
    let mut sim = Sim::playing_with(&["a"]);
    let outs = sim.join("b");
    let asked = |o: &Out| matches!(o, Out::JoinPrompt { user_ids } if user_ids == &["b"]);
    assert!(has_out(&outs, asked));
    sim.join_as("b2", "b", true);
    let outs = sim.here("b2");
    assert!(!has_out(&outs, |o| matches!(o, Out::JoinPrompt { .. })));
    sim.cmd(
        "a",
        Command::WaitFor {
            user_id: "b".into(),
        },
    );
    assert!(is_waiting_resume(&sim));
    sim.ready("a");
    assert_eq!(sim.snap().waiting_on, ["b"]);
    sim.ready("b2");
    assert_eq!(sim.snap().phase, Phase::Playing);
}

#[test]
fn a_page_that_opens_by_itself_leaves_the_place() {
    let mut sim = host_with_idle_second_device();
    assert!(sim.watching("a") && !sim.watching("a2"));
    let outs = sim.here_auto("a2");
    assert_eq!(
        outs,
        [Out::TakenOver {
            member: "a2".into()
        }]
    );
    assert!(sim.watching("a") && !sim.watching("a2"));
    // With nobody of the account watching, it starts as any device does.
    sim.cmd("a", Command::Away);
    assert!(taken_over(&sim.here_auto("a2")).is_empty());
    assert!(sim.watching("a2"));
}

#[test]
fn the_list_has_one_entry_for_each_account() {
    let mut sim = Sim::new();
    sim.join("a");
    sim.advance(10);
    sim.join("b");
    sim.advance(10);
    // A second device behind one that watches changes nothing that members see.
    assert_eq!(members_outs(&sim.join_as("a2", "u-host", true)), 0);
    assert_eq!(sim.place("u-host"), "a");
    // The entry keeps its place in the order when the device changes.
    sim.here("a2");
    assert_eq!(sim.place("u-host"), "a2");
    let users: Vec<String> = sim
        .room
        .member_views()
        .into_iter()
        .map(|m| m.user_id)
        .collect();
    assert_eq!(users, ["u-host", "b"]);
    // Nobody watches: the device that was active last stands for the account.
    sim.cmd("a2", Command::Away);
    assert_eq!(sim.place("u-host"), "a2");
    sim.drop_member("a2");
    assert_eq!(sim.place("u-host"), "a");
    assert!(sim.room.member_views()[0].connected);
    sim.drop_member("a");
    assert!(!sim.room.member_views()[0].connected);
}

#[test]
fn a_device_that_comes_back_does_not_take_the_place() {
    let mut sim = host_with_idle_second_device();
    // "a" drops, the person goes on with "a2".
    sim.drop_member("a");
    sim.advance(1_000);
    assert!(taken_over(&sim.here("a2")).is_empty(), "nobody to tell");
    // "a" comes back and says `here` by itself, as its player is still open.
    sim.join_as("a", "u-host", true);
    assert_eq!(taken_over(&sim.here_auto("a")), ["a"]);
    assert!(sim.watching("a2"));
    // "a2" goes: the next `here` of "a" is a new start.
    sim.drop_member("a2");
    assert!(taken_over(&sim.here_auto("a")).is_empty());
    assert!(sim.watching("a"));
}

#[test]
fn a_quick_return_on_the_same_or_a_new_device_opens_no_prompt() {
    for back in ["b", "b2"] {
        let mut sim = Sim::playing_with(&["a", "b"]);
        sim.drop_member("b");
        sim.advance(AWAY_GRACE - 1);
        sim.join_as(back, "b", true);
        let outs = sim.here_auto(back);
        assert!(sim.watching(back));
        assert!(!has_out(&outs, |o| matches!(o, Out::JoinPrompt { .. })));
        assert_eq!(sim.place("b"), back);
    }
    let mut sim = Sim::playing_with(&["a", "b"]);
    sim.drop_member("b");
    sim.advance(AWAY_GRACE);
    sim.join_as("b2", "b", true);
    let outs = sim.here_auto("b2");
    assert!(has_out(&outs, |o| matches!(o, Out::JoinPrompt { .. })));
}

#[test]
fn frames_of_a_device_that_does_not_watch_change_nothing() {
    let mut sim = host_with_idle_second_device();
    sim.join("b");
    sim.in_sync("b", 0);
    sim.here("a2");
    sim.in_sync("a2", 0);
    let (room, views) = (sim.snap(), sim.room.member_views());
    let (rev, at) = (sim.rev(), sim.now);
    let position_ms = 5_000;
    for frame in [
        Command::Ready { rev, position_ms },
        Command::Buffering { position_ms },
        Command::Buffered { position_ms },
        Command::InSync { position_ms, at },
        Command::Report { position_ms, at },
        Command::Restarting,
        Command::RejoinGate,
        Command::CantPlay {
            reason: "codec".into(),
        },
    ] {
        assert_eq!(sim.cmd("a", frame), []);
    }
    sim.advance(STALL_GRACE);
    sim.event(Event::Tick);
    assert_eq!((sim.snap(), sim.room.member_views()), (room, views));
    assert_eq!(sim.room.member("a").unwrap().cant_play, None);
}

#[test]
fn the_other_devices_of_a_host_keep_the_hosts_rights() {
    let mut sim = host_with_idle_second_device();
    sim.join("b");
    sim.join("c");
    sim.cmd("a2", Command::SetSettings(patch()));
    let kick = |u: &str| Command::Kick { user_id: u.into() };
    let outs = sim.cmd("a2", kick("c"));
    assert!(has_out(
        &outs,
        |o| matches!(o, Out::Removed { user_id, .. } if user_id == "c")
    ));
    // Not their own account, whatever the device.
    assert!(has_error(&sim.cmd("a2", kick("u-host")), "not_allowed"));
    let give = Command::Transfer {
        user_id: "b".into(),
    };
    assert!(!has_error(&sim.cmd("a2", give), "not_allowed"));
    assert_eq!(sim.snap().host, "b");
}

#[test]
fn the_acting_role_stays_with_the_account_when_its_device_changes() {
    let mut sim = host_room(Control::Host);
    sim.join_as("b2", "b", true);
    sim.drop_member("a");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!(sim.acting().as_deref(), Some("b"));
    // Either device of the acting host may act, and losing one changes nothing.
    assert!(!has_error(&sim.play("b2"), "not_allowed"));
    let rev = sim.rev();
    sim.drop_member("b2");
    sim.advance(HANDOFF_DELAY);
    sim.event(Event::Tick);
    assert_eq!((sim.acting().as_deref(), sim.rev()), (Some("b"), rev));
    // A reload: the old page goes, a new one joins within the grace.
    sim.drop_member("b");
    sim.advance(HANDOFF_DELAY - 1);
    sim.join_as("b3", "b", true);
    assert_eq!(sim.acting().as_deref(), Some("b"));
}

#[test]
fn a_restored_room_gives_the_place_to_the_first_device_that_watches() {
    let mut sim = host_with_idle_second_device();
    sim.here("a2");
    let (room, _) = Room::restore(sim.room.save(sim.now), sim.now);
    assert!(room.members.values().all(|m| !m.watching));
    sim.room = room;
    sim.join_as("a", "u-host", true);
    sim.join_as("a2", "u-host", true);
    assert!(taken_over(&sim.here_auto("a")).is_empty());
    assert_eq!(taken_over(&sim.here_auto("a2")), ["a2"]);
    assert_eq!(taken_over(&sim.here("a2")), ["a"]);
    assert_eq!(sim.place("u-host"), "a2");
}

/// The devices of the random runs: two or three for each of three accounts.
const DEVICES: [(&str, &str); 7] = [
    ("h1", "u-host"),
    ("h2", "u-host"),
    ("h3", "u-host"),
    ("b1", "b"),
    ("b2", "b"),
    ("c1", "c"),
    ("c2", "c"),
];
const ACCOUNTS: [&str; 3] = ["u-host", "b", "c"];

#[derive(Debug, Clone)]
enum Act {
    Join(usize),
    Drop(usize),
    Here(usize, bool),
    Away(usize),
    Ready(usize),
    InSync(usize),
    Buffering(usize),
    CantPlay(usize),
    Play(usize),
    Pause(usize),
    Seek(usize),
    ClearItem(usize),
    SetItem(usize),
    Kick(usize, usize),
    Transfer(usize, usize),
    TransferActing(usize, usize),
    WaitFor(usize, usize),
    Leave(usize),
    LoseAccess(usize),
    Wait(i64),
    Restore,
}

fn act() -> impl Strategy<Value = Act> {
    let d = 0..DEVICES.len();
    let u = 0..ACCOUNTS.len();
    prop_oneof![
        6 => d.clone().prop_map(Act::Join),
        3 => d.clone().prop_map(Act::Drop),
        8 => (d.clone(), any::<bool>()).prop_map(|(d, auto)| Act::Here(d, auto)),
        2 => d.clone().prop_map(Act::Away),
        4 => d.clone().prop_map(Act::Ready),
        2 => d.clone().prop_map(Act::InSync),
        1 => d.clone().prop_map(Act::Buffering),
        1 => d.clone().prop_map(Act::CantPlay),
        4 => d.clone().prop_map(Act::Play),
        1 => d.clone().prop_map(Act::Pause),
        1 => d.clone().prop_map(Act::Seek),
        1 => d.clone().prop_map(Act::ClearItem),
        2 => d.clone().prop_map(Act::SetItem),
        1 => (d.clone(), u.clone()).prop_map(|(d, u)| Act::Kick(d, u)),
        1 => (d.clone(), u.clone()).prop_map(|(d, u)| Act::Transfer(d, u)),
        1 => (d.clone(), u.clone()).prop_map(|(d, u)| Act::TransferActing(d, u)),
        1 => (d.clone(), u.clone()).prop_map(|(d, u)| Act::WaitFor(d, u)),
        1 => d.prop_map(Act::Leave),
        1 => u.prop_map(Act::LoseAccess),
        4 => (1i64..8_000).prop_map(Act::Wait),
        1 => Just(Act::Restore),
    ]
}

impl Sim {
    fn act(&mut self, act: &Act) -> Vec<Out> {
        let device = |d: &usize| DEVICES[*d].0;
        let user_id = |u: &usize| ACCOUNTS[*u].to_string();
        match act {
            Act::Join(d) => self.join_as(DEVICES[*d].0, DEVICES[*d].1, true),
            Act::Drop(d) => self.event(Event::Disconnect {
                member: device(d).into(),
            }),
            Act::Here(d, auto) => self.cmd(device(d), Command::Here { auto: *auto }),
            Act::Away(d) => self.cmd(device(d), Command::Away),
            Act::Ready(d) => self.ready(device(d)),
            Act::InSync(d) => self.in_sync(device(d), 0),
            Act::Buffering(d) => self.buffering(device(d)),
            Act::CantPlay(d) => self.cmd(
                device(d),
                Command::CantPlay {
                    reason: "codec".into(),
                },
            ),
            Act::Play(d) => self.play(device(d)),
            Act::Pause(d) => self.pause(device(d)),
            Act::Seek(d) => self.seek(device(d), 30_000),
            Act::ClearItem(d) => self.cmd(device(d), Command::ClearItem),
            Act::SetItem(d) => self.set_item(device(d), next_item(&[], true)),
            Act::Kick(d, u) => self.cmd(
                device(d),
                Command::Kick {
                    user_id: user_id(u),
                },
            ),
            Act::Transfer(d, u) => self.cmd(
                device(d),
                Command::Transfer {
                    user_id: user_id(u),
                },
            ),
            Act::TransferActing(d, u) => self.cmd(
                device(d),
                Command::TransferActing {
                    user_id: user_id(u),
                },
            ),
            Act::WaitFor(d, u) => self.cmd(
                device(d),
                Command::WaitFor {
                    user_id: user_id(u),
                },
            ),
            Act::Leave(d) => self.cmd(device(d), Command::Leave),
            Act::LoseAccess(u) => self.event(Event::AccessChanged {
                user_id: user_id(u),
                own_access: false,
            }),
            Act::Wait(ms) => {
                self.advance(*ms);
                self.event(Event::Tick)
            }
            Act::Restore => {
                if !self.room.over {
                    self.room = Room::restore(self.room.save(self.now), self.now).0;
                }
                Vec::new()
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    /// Whatever the devices do: an account watches on one device, has one
    /// entry in the list, and every account the room names has an entry. A
    /// `here` that moves the place never changes the state of the room.
    #[test]
    fn an_account_has_one_place(acts in prop::collection::vec(act(), 1..60)) {
        let mut sim = Sim::new();
        sim.join_as("h1", "u-host", true);
        for a in &acts {
            let (before, watched) = (sim.snap(), DEVICES.map(|(d, _)| sim.watching(d)));
            let outs = sim.act(a);
            if sim.room.over {
                break;
            }
            prop_assert!(sim.room.one_place_each(), "{a:?}");
            let views = sim.room.member_views();
            let users: BTreeSet<&str> = views.iter().map(|m| m.user_id.as_str()).collect();
            prop_assert_eq!(users.len(), views.len(), "{:?}", a);
            for m in sim.room.members.values().filter(|m| m.is_watching()) {
                prop_assert!(views.iter().any(|v| v.id == m.id && v.watching), "{:?}", a);
            }
            let snap = sim.snap();
            for user in snap.waiting_on.iter().chain(&snap.acting_host).chain(sim.room.prompt_ids().iter()) {
                prop_assert!(users.contains(user.as_str()), "{a:?} names {user}");
            }
            if let Act::Here(d, auto) = a {
                let told = taken_over(&outs);
                if !told.is_empty() {
                    prop_assert_eq!((snap.phase, snap.position_ms, snap.anchor, snap.rev),
                        (before.phase, before.position_ms, before.anchor, before.rev));
                }
                if *auto {
                    for (i, (device, _)) in DEVICES.iter().enumerate() {
                        prop_assert!(!watched[i] || sim.watching(device), "{a:?} stopped {device}");
                    }
                } else if sim.room.member(DEVICES[*d].0).is_some_and(|m| m.conn == Conn::Connected) {
                    prop_assert!(sim.watching(DEVICES[*d].0), "{a:?} did not start");
                }
            }
        }
    }
}
