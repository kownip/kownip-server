use serde_json::{json, Value};

use super::*;
use crate::watch_party::room::{
    Author, NamedUser, QueueAdds, QueueAt, QueueEntry, QueueRequest, Settings, SuggestReason,
    Suggested, UpNextView,
};
use moss_platform::timestamp::Timestamp;

fn parse(v: Value) -> ClientMsg {
    ClientMsg::parse(&v.to_string()).unwrap_or_else(|e| panic!("{v}: {e}"))
}

fn command(v: Value) -> Command {
    parse(v).into_command().expect("a command")
}

#[test]
fn every_client_message_maps_to_its_command() {
    let cases: Vec<(Value, Command)> = vec![
        (
            json!({"t":"play","seen_rev":3}),
            Command::Play { seen_rev: 3 },
        ),
        (
            json!({"t":"pause","seen_rev":3}),
            Command::Pause {
                seen_rev: 3,
                position_ms: None,
            },
        ),
        (
            json!({"t":"seek","position_ms":900}),
            Command::Seek { position_ms: 900 },
        ),
        (
            json!({"t":"ready","rev":4,"position_ms":10}),
            Command::Ready {
                rev: 4,
                position_ms: 10,
            },
        ),
        (
            json!({"t":"buffering","position_ms":5}),
            Command::Buffering { position_ms: 5 },
        ),
        (
            json!({"t":"buffered","position_ms":6}),
            Command::Buffered { position_ms: 6 },
        ),
        (
            json!({"t":"in_sync","position_ms":7,"at":8}),
            Command::InSync {
                position_ms: 7,
                at: Timestamp(8),
            },
        ),
        (
            json!({"t":"set_item","item_id":"i2","file_id":"f2","position_ms":9000}),
            Command::SetItem {
                item_id: "i2".into(),
                file_id: Some("f2".into()),
                position_ms: Some(9000),
            },
        ),
        (
            json!({"t":"set_item","item_id":"i2"}),
            Command::SetItem {
                item_id: "i2".into(),
                file_id: None,
                position_ms: None,
            },
        ),
        (json!({"t":"restarting"}), Command::Restarting),
        (
            json!({"t":"cant_play","reason":"codec"}),
            Command::CantPlay {
                reason: "codec".into(),
            },
        ),
        (json!({"t":"rejoin_gate"}), Command::RejoinGate),
        (
            json!({"t":"wait_for","user_id":"u"}),
            Command::WaitFor {
                user_id: "u".into(),
            },
        ),
        (json!({"t":"resume_now"}), Command::ResumeNow),
        (json!({"t":"next_now"}), Command::NextNow),
        (json!({"t":"clear_item"}), Command::ClearItem),
        (json!({"t":"here"}), Command::Here { auto: false }),
        (
            json!({"t":"here","auto":true}),
            Command::Here { auto: true },
        ),
        (json!({"t":"away"}), Command::Away),
        (json!({"t":"cancel_next"}), Command::CancelNext),
        (
            json!({"t":"next_decision","choice":"share"}),
            Command::NextDecision {
                choice: NextChoice::Share,
            },
        ),
        (
            json!({"t":"next_decision","choice":"without"}),
            Command::NextDecision {
                choice: NextChoice::Without,
            },
        ),
        (
            json!({"t":"next_decision","choice":"stop"}),
            Command::NextDecision {
                choice: NextChoice::Stop,
            },
        ),
        (
            json!({"t":"share","user_ids":["a","b"]}),
            Command::Share {
                user_ids: vec!["a".into(), "b".into()],
            },
        ),
        (
            json!({"t":"share_decision","user_id":"a","allow":true}),
            Command::ShareDecision {
                user_id: "a".into(),
                allow: true,
            },
        ),
        (
            json!({"t":"invite","user_ids":["a"]}),
            Command::Invite {
                user_ids: vec!["a".into()],
            },
        ),
        (
            json!({"t":"uninvite","user_id":"a"}),
            Command::Uninvite {
                user_id: "a".into(),
            },
        ),
        (
            json!({"t":"kick","user_id":"u"}),
            Command::Kick {
                user_id: "u".into(),
            },
        ),
        (
            json!({"t":"transfer","user_id":"u"}),
            Command::Transfer {
                user_id: "u".into(),
            },
        ),
        (
            json!({"t":"transfer_acting","user_id":"u"}),
            Command::TransferActing {
                user_id: "u".into(),
            },
        ),
        (
            json!({"t":"queue_add","item_id":"i2","at":"next"}),
            Command::QueueAdd {
                item_id: "i2".into(),
                at: QueueAt::Next,
            },
        ),
        (
            json!({"t":"queue_add","item_id":"i2","at":"end"}),
            Command::QueueAdd {
                item_id: "i2".into(),
                at: QueueAt::End,
            },
        ),
        (
            json!({"t":"queue_request","item_id":"i3"}),
            Command::QueueRequest {
                item_id: "i3".into(),
            },
        ),
        (
            json!({"t":"request_answer","id":4,"accept":false}),
            Command::RequestAnswer {
                id: 4,
                accept: false,
            },
        ),
        (
            json!({"t":"queue_remove","id":5}),
            Command::QueueRemove { id: 5 },
        ),
        (
            json!({"t":"queue_move","id":5,"to":2}),
            Command::QueueMove { id: 5, to: 2 },
        ),
        (
            json!({"t":"set_settings","queue_adds":"anyone"}),
            Command::SetSettings(SettingsPatch {
                queue_adds: Some(QueueAdds::Anyone),
                ..SettingsPatch::default()
            }),
        ),
        (json!({"t":"leave"}), Command::Leave),
        (json!({"t":"end"}), Command::End),
    ];
    for (frame, expected) in cases {
        assert_eq!(command(frame.clone()), expected, "{frame}");
    }
}

fn snapshot() -> Snapshot {
    Snapshot {
        rev: 7,
        name: "Velvet Otter".into(),
        item_id: Some("i1".into()),
        file_id: Some("f1".into()),
        phase: Phase::Paused,
        position_ms: 1500,
        anchor: Timestamp(1_000_000),
        settings: Settings {
            name: "Velvet Otter".into(),
            ..Settings::default()
        },
        host: "u1".into(),
        acting_host: None,
        starting: None,
        waiting_on: vec![],
        changed_by: None,
        up_next: None,
        queue: vec![],
        requests: vec![],
        suggested: vec![],
    }
}

fn room_json() -> Value {
    json!({
        "rev": 7, "name": "Velvet Otter", "item_id": "i1", "file_id": "f1",
        "phase": "paused", "position_ms": 1500, "anchor": 1_000_000,
        "settings": {
            "name": "Velvet Otter", "control": "everyone", "stall_policy": "pause_once",
            "auto_next": true, "access": "open", "max_members": 8, "gate_timeout_ms": 5000,
            "queue_adds": "ask"
        },
        "host": "u1", "waiting_on": [], "queue": [], "requests": [], "suggested": []
    })
}

fn to_value(msg: &ServerMsg) -> Value {
    serde_json::from_str(&msg.to_json()).expect("json")
}

#[test]
fn room_snapshots_match_the_wire_format() {
    assert_eq!(
        serde_json::to_value(RoomOut::from(&snapshot())).unwrap(),
        room_json()
    );

    let mut changed = snapshot();
    changed.changed_by = Some(Author {
        user_id: "u1".into(),
        device: "u1:tv".into(),
    });
    let v = serde_json::to_value(RoomOut::from(&changed)).unwrap();
    assert_eq!(v["changed_by"], "u1");
    assert_eq!(v["changed_by_device"], "u1:tv");

    let mut waiting = snapshot();
    waiting.phase = Phase::Waiting {
        resume: true,
        deadline: Timestamp(1_005_000),
        starting: false,
    };
    waiting.acting_host = Some("u2".into());
    waiting.waiting_on = vec!["u3".into()];
    waiting.up_next = Some(UpNextView {
        item_id: "i2".into(),
        at: Some(Timestamp(9)),
    });
    let v = serde_json::to_value(RoomOut::from(&waiting)).unwrap();
    assert_eq!(v["phase"], "waiting");
    assert_eq!(v["resume"], true);
    assert_eq!(v["deadline"], 1_005_000);
    assert_eq!(v["acting_host"], "u2");
    assert_eq!(v["waiting_on"], json!(["u3"]));
    assert_eq!(v["up_next"], json!({"item_id": "i2", "at": 9}));

    for (phase, name) in [
        (Phase::Playing, "playing"),
        (Phase::Ended, "ended"),
        (Phase::Idle, "idle"),
    ] {
        let mut s = snapshot();
        s.phase = phase;
        let v = serde_json::to_value(RoomOut::from(&s)).unwrap();
        assert_eq!(v["phase"], name);
        assert!(v.get("resume").is_none() && v.get("deadline").is_none());
    }
    let mut s = snapshot();
    s.up_next = Some(UpNextView {
        item_id: "i2".into(),
        at: None,
    });
    assert_eq!(
        serde_json::to_value(RoomOut::from(&s)).unwrap()["up_next"],
        json!({"item_id": "i2"})
    );
}

// ---- the shared examples (plan 4.1) ----
//
// `wire_examples.json` holds one frame per message type. kow keeps a copy and
// checks its own types and builders against it, so both sides test one format.

const SERVER_TYPES: [&str; 12] = [
    "welcome",
    "pong",
    "state",
    "members",
    "resync",
    "error",
    "join_prompt",
    "taken_over",
    "share_prompt",
    "removed",
    "ended",
    "pending",
];

fn examples() -> Value {
    serde_json::from_str(include_str!("wire_examples.json")).expect("wire_examples.json")
}

fn example_keys(side: &Value) -> Vec<String> {
    let mut keys: Vec<String> = side.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

fn sorted(types: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = types.iter().map(|t| t.to_string()).collect();
    v.sort();
    v
}

#[test]
fn every_server_example_is_what_moss_sends() {
    use moss_platform::timestamp::SECOND;
    let ex = examples();
    let server = &ex["server"];

    let mut welcome_room = snapshot();
    welcome_room.name = "Velvet Otter".into();
    welcome_room.item_id = Some("item-1".into());
    welcome_room.file_id = Some("file-1".into());
    welcome_room.anchor = Timestamp(1_793_275_199_000);
    let welcome = ServerMsg::Welcome {
        member_id: "u1:dev-4242".into(),
        user_id: "u1".into(),
        server_now: 1_793_275_200_000,
        room: RoomOut::from(&welcome_room),
    };

    let mut state_room = snapshot();
    state_room.rev = 9;
    state_room.item_id = Some("item-2".into());
    state_room.file_id = Some("file-2".into());
    state_room.phase = Phase::Waiting {
        resume: true,
        deadline: Timestamp(1_793_275_205_000),
        starting: false,
    };
    state_room.position_ms = 90_000;
    state_room.anchor = Timestamp(1_793_275_200_000);
    state_room.settings = Settings {
        name: "Velvet Otter".into(),
        control: Control::Host,
        stall_policy: StallPolicy::Always,
        auto_next: false,
        access: Access::Hidden,
        max_members: 16,
        gate_timeout: Duration(30 * SECOND.0),
        queue_adds: QueueAdds::Anyone,
    };
    state_room.acting_host = Some("u2".into());
    state_room.waiting_on = vec!["u3".into()];
    state_room.changed_by = Some(Author {
        user_id: "u2".into(),
        device: "u2:dev-a".into(),
    });
    state_room.up_next = Some(UpNextView {
        item_id: "item-3".into(),
        at: Some(Timestamp(1_793_275_260_000)),
    });
    state_room.queue = vec![
        QueueEntry {
            id: 4,
            item_id: "item-5".into(),
            added_by: "u1".into(),
        },
        QueueEntry {
            id: 5,
            item_id: "item-6".into(),
            added_by: "u3".into(),
        },
    ];
    state_room.requests = vec![QueueRequest {
        id: 2,
        item_id: "item-7".into(),
        by: "u3".into(),
    }];
    state_room.suggested = vec![
        Suggested {
            item_id: "item-8".into(),
            reason: SuggestReason::NextEpisode,
        },
        Suggested {
            item_id: "item-9".into(),
            reason: SuggestReason::ContinueWatching,
        },
    ];

    let members = ServerMsg::from_event(&ServerEvent::Members(vec![
        MemberView {
            id: "u1:dev-4242".into(),
            user_id: "u1".into(),
            name: "Ann".into(),
            connected: true,
            watching: true,
            gate: Gate::CatchUp,
            stalled: false,
            own_access: true,
            cant_play: Some("no_codec".into()),
        },
        MemberView {
            id: "u3:dev-b".into(),
            user_id: "u3".into(),
            name: "Ben".into(),
            connected: false,
            watching: false,
            gate: Gate::Joining,
            stalled: true,
            own_access: false,
            cant_play: None,
        },
    ]));
    let share_prompt = ServerMsg::from_event(&ServerEvent::SharePrompt {
        kind: "join",
        users: vec![NamedUser {
            user_id: "u3".into(),
            name: "Ben".into(),
        }],
        item_id: "item-1".into(),
        shareable: true,
    });

    let built: Vec<(&str, ServerMsg)> = vec![
        ("welcome", welcome),
        (
            "pong",
            ServerMsg::Pong {
                c0: json!(4242.5),
                s1: 1_793_275_200_010,
                s2: 1_793_275_200_011,
            },
        ),
        (
            "state",
            ServerMsg::State {
                room: RoomOut::from(&state_room),
            },
        ),
        ("members", members),
        ("resync", ServerMsg::from_event(&ServerEvent::Resync)),
        (
            "error",
            ServerMsg::from_event(&ServerEvent::Error("not_allowed")),
        ),
        (
            "join_prompt",
            ServerMsg::from_event(&ServerEvent::JoinPrompt(vec!["u3".into()])),
        ),
        ("taken_over", ServerMsg::from_event(&ServerEvent::TakenOver)),
        ("share_prompt", share_prompt),
        (
            "removed",
            ServerMsg::from_event(&ServerEvent::Removed("kicked")),
        ),
        (
            "ended",
            ServerMsg::from_event(&ServerEvent::Ended("host_ended")),
        ),
        (
            "pending",
            ServerMsg::Pending {
                reason: "approval".into(),
            },
        ),
    ];
    assert_eq!(built.len(), SERVER_TYPES.len());
    for (name, msg) in built {
        assert_eq!(to_value(&msg), server[name], "{name}");
    }

    // The variants: an idle room, a share prompt about a new title, and the
    // error an idle room gives.
    let variants = &ex["server_variants"];
    let mut idle_room = snapshot();
    idle_room.rev = 1;
    idle_room.phase = Phase::Idle;
    idle_room.item_id = None;
    idle_room.file_id = None;
    idle_room.position_ms = 0;
    idle_room.anchor = Timestamp(1_793_275_199_000);
    let idle = ServerMsg::Welcome {
        member_id: "u1:dev-4242".into(),
        user_id: "u1".into(),
        server_now: 1_793_275_200_000,
        room: RoomOut::from(&idle_room),
    };
    let item_prompt = ServerMsg::from_event(&ServerEvent::SharePrompt {
        kind: "item",
        users: vec![NamedUser {
            user_id: "u3".into(),
            name: "Ben".into(),
        }],
        item_id: "item-4242".into(),
        shareable: false,
    });
    let built = [
        ("welcome_idle", idle),
        ("share_prompt_item", item_prompt),
        (
            "error_no_title",
            ServerMsg::from_event(&ServerEvent::Error("no_title")),
        ),
        // The socket sends this itself when the session ends.
        ("error_unauthenticated", ServerMsg::error("unauthenticated")),
    ];
    let names: Vec<&str> = built.iter().map(|(n, _)| *n).collect();
    let mut keys: Vec<String> = example_keys(variants);
    keys.retain(|k| k != "_note");
    assert_eq!(keys, sorted(&names));
    for (name, msg) in built {
        assert_eq!(to_value(&msg), variants[name], "{name}");
    }
}

#[test]
fn every_client_example_parses_to_a_command() {
    let ex = examples();
    let client = ex["client"].as_object().expect("client examples");
    for (name, frame) in client {
        let msg = ClientMsg::parse(&frame.to_string()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let is_command = msg.into_command().is_some();
        assert_eq!(is_command, name != "hello" && name != "ping", "{name}");
    }
    for name in [
        "queue_add",
        "queue_request",
        "request_answer",
        "queue_remove",
        "queue_move",
    ] {
        assert!(client.contains_key(name), "{name} has an example");
    }
}

#[test]
fn a_queue_add_needs_a_place() {
    assert!(ClientMsg::parse(r#"{"t":"queue_add","item_id":"i"}"#).is_err());
    assert!(ClientMsg::parse(r#"{"t":"queue_add","item_id":"i","at":"middle"}"#).is_err());
}

#[test]
fn the_wait_of_the_first_film_names_who_is_ready_and_has_a_deadline_only_then() {
    let mut s = snapshot();
    s.phase = Phase::Waiting {
        resume: true,
        deadline: Timestamp(9000),
        starting: true,
    };
    s.starting = Some(vec![]);
    let out = serde_json::to_value(RoomOut::from(&s)).unwrap();
    assert_eq!(out["starting"], json!({"ready": []}));
    assert!(out.get("deadline").is_none());
    s.starting = Some(vec!["u1".into()]);
    let out = serde_json::to_value(RoomOut::from(&s)).unwrap();
    assert_eq!(out["starting"], json!({"ready": ["u1"]}));
    assert_eq!(out["deadline"], 9000);
}
