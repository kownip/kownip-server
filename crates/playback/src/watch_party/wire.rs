//! The socket's JSON (plan 4.1). Frames are `{"t": "<type>", ...}` with
//! snake_case keys. Times are epoch milliseconds of the moss clock and
//! positions are milliseconds.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::actor::ServerEvent;
use super::room::{
    Access, Caps, Command, Control, Gate, MemberView, NextChoice, Phase, QueueAdds, QueueAt,
    SettingsPatch, Snapshot, StallPolicy, SuggestReason,
};
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND};

/// The phase as the wire names it.
pub fn phase_name(phase: &Phase) -> &'static str {
    match phase {
        Phase::Idle => "idle",
        Phase::Paused => "paused",
        Phase::Playing => "playing",
        Phase::Waiting { .. } => "waiting",
        Phase::Ended => "ended",
    }
}

fn gate_name(gate: Gate) -> &'static str {
    match gate {
        Gate::Normal => "normal",
        Gate::Joining => "joining",
        Gate::CatchUp => "catch_up",
    }
}

/// `room.settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingsOut {
    /// Room name.
    pub name: String,
    /// Who controls playback.
    pub control: Control,
    /// What a stall does.
    pub stall_policy: StallPolicy,
    /// Whether the next episode starts by itself.
    pub auto_next: bool,
    /// Who may join.
    pub access: Access,
    /// The member limit.
    pub max_members: u8,
    /// The ready gate's timeout.
    pub gate_timeout_ms: i64,
    /// Who may add titles to the queue.
    pub queue_adds: QueueAdds,
}

/// One entry of `queue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueEntryOut {
    /// The entry id.
    pub id: u64,
    /// The title.
    pub item_id: String,
    /// The account that queued it.
    pub added_by: String,
}

/// One entry of `requests`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueRequestOut {
    /// The request id.
    pub id: u64,
    /// The title.
    pub item_id: String,
    /// The account that asks.
    pub by: String,
}

/// `up_next`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpNextOut {
    /// The next item.
    pub item_id: String,
    /// When it starts, if scheduled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

/// The `room` object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoomOut {
    /// State revision.
    pub rev: u64,
    /// Room name.
    pub name: String,
    /// The item; null while the room has no title.
    pub item_id: Option<String>,
    /// The file; null while the room has no title.
    pub file_id: Option<String>,
    /// `idle`, `paused`, `playing`, `waiting` or `ended`.
    pub phase: &'static str,
    /// While waiting: whether play follows the gate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
    /// While waiting: when the gate gives up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline: Option<i64>,
    /// Position at `anchor`.
    pub position_ms: i64,
    /// The time `position_ms` applies to.
    pub anchor: i64,
    /// Settings.
    pub settings: SettingsOut,
    /// The host's account id.
    pub host: String,
    /// The account that acts as host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acting_host: Option<String>,
    /// The accounts the gate waits for.
    pub waiting_on: Vec<String>,
    /// Present while the first film of the room waits for everybody.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starting: Option<StartingOut>,
    /// The account whose command made the last playback change; absent when
    /// the room changed on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<String>,
    /// The member id of the device that sent it; with `changed_by`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_by_device: Option<String>,
    /// The next item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up_next: Option<UpNextOut>,
    /// The queued titles, in play order.
    pub queue: Vec<QueueEntryOut>,
    /// Open requests to queue a title.
    pub requests: Vec<QueueRequestOut>,
    /// What plays after the queue: up to five titles, none of them queued.
    pub suggested: Vec<SuggestedOut>,
}

/// `starting`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StartingOut {
    /// The accounts that are ready, by join order.
    pub ready: Vec<String>,
}

/// One entry of `suggested`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuggestedOut {
    /// The title.
    pub item_id: String,
    /// Why: `next_episode`, `next_in_collection`, `continue_watching`,
    /// `room_history`, `latest_added`, `same_genre`, `latest_added_any` or
    /// `pick`.
    pub reason: SuggestReason,
}

impl From<&Snapshot> for RoomOut {
    fn from(s: &Snapshot) -> RoomOut {
        let (resume, deadline) = match s.phase {
            Phase::Waiting {
                resume, deadline, ..
            } => {
                // The first film has no deadline until somebody is ready.
                let runs = s.starting.as_ref().is_none_or(|ready| !ready.is_empty());
                (Some(resume), runs.then_some(deadline.0))
            }
            _ => (None, None),
        };
        RoomOut {
            rev: s.rev,
            name: s.name.clone(),
            item_id: s.item_id.clone(),
            file_id: s.file_id.clone(),
            phase: phase_name(&s.phase),
            resume,
            deadline,
            position_ms: s.position_ms,
            anchor: s.anchor.0,
            settings: SettingsOut {
                name: s.settings.name.clone(),
                control: s.settings.control,
                stall_policy: s.settings.stall_policy,
                auto_next: s.settings.auto_next,
                access: s.settings.access,
                max_members: s.settings.max_members,
                gate_timeout_ms: s.settings.gate_timeout.0 / MILLISECOND.0,
                queue_adds: s.settings.queue_adds,
            },
            host: s.host.clone(),
            acting_host: s.acting_host.clone(),
            waiting_on: s.waiting_on.clone(),
            starting: s.starting.as_ref().map(|ready| StartingOut {
                ready: ready.clone(),
            }),
            changed_by: s.changed_by.as_ref().map(|a| a.user_id.clone()),
            changed_by_device: s.changed_by.as_ref().map(|a| a.device.clone()),
            up_next: s.up_next.as_ref().map(|u| UpNextOut {
                item_id: u.item_id.clone(),
                at: u.at.map(|t| t.0),
            }),
            queue: s
                .queue
                .iter()
                .map(|e| QueueEntryOut {
                    id: e.id,
                    item_id: e.item_id.clone(),
                    added_by: e.added_by.clone(),
                })
                .collect(),
            requests: s
                .requests
                .iter()
                .map(|r| QueueRequestOut {
                    id: r.id,
                    item_id: r.item_id.clone(),
                    by: r.by.clone(),
                })
                .collect(),
            suggested: s
                .suggested
                .iter()
                .map(|g| SuggestedOut {
                    item_id: g.item_id.clone(),
                    reason: g.reason,
                })
                .collect(),
        }
    }
}

/// A user in a share prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserOut {
    /// Account id.
    pub user_id: String,
    /// Display name.
    pub name: String,
}

/// One entry of `members`: an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemberOut {
    /// The member id of the device that stands for the account.
    pub id: String,
    /// The account.
    pub user_id: String,
    /// The display name.
    pub name: String,
    /// Whether a device of the account is connected.
    pub connected: bool,
    /// Whether the device is connected and shows the room's player.
    pub watching: bool,
    /// `normal`, `joining` or `catch_up`.
    pub gate: &'static str,
    /// Whether the device is stalled.
    pub stalled: bool,
    /// Whether the user has their own access to the item.
    pub own_access: bool,
    /// Why the device cannot play the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cant_play: Option<String>,
}

impl From<&MemberView> for MemberOut {
    fn from(m: &MemberView) -> MemberOut {
        MemberOut {
            id: m.id.clone(),
            user_id: m.user_id.clone(),
            name: m.name.clone(),
            connected: m.connected,
            watching: m.watching,
            gate: gate_name(m.gate),
            stalled: m.stalled,
            own_access: m.own_access,
            cant_play: m.cant_play.clone(),
        }
    }
}

/// A frame moss sends.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// The first frame of a joined connection.
    Welcome {
        /// The device's member id.
        member_id: String,
        /// The account: how the room's other frames name this person.
        user_id: String,
        /// The moss clock.
        server_now: i64,
        /// The room.
        room: RoomOut,
    },
    /// The answer to `ping`.
    Pong {
        /// The client's value, untouched.
        c0: Value,
        /// When moss received the ping.
        s1: i64,
        /// When moss sent the pong.
        s2: i64,
    },
    /// The room changed.
    State {
        /// The room.
        room: RoomOut,
    },
    /// The member list.
    Members {
        /// The members.
        members: Vec<MemberOut>,
    },
    /// Fetch the state again.
    Resync {},
    /// A rejected command, or the reason the connection closes.
    Error {
        /// The code.
        code: String,
    },
    /// Late joiners the host may wait for.
    JoinPrompt {
        /// The joiners.
        user_ids: Vec<String>,
    },
    /// Another device of the account watches: this one closes the room's
    /// player. It stays connected.
    TakenOver {},
    /// The host is asked to share the item.
    SharePrompt {
        /// `join`, `next` or `item`.
        kind: String,
        /// The users without access.
        users: Vec<UserOut>,
        /// The item.
        item_id: String,
        /// Whether the library allows sharing.
        shareable: bool,
    },
    /// The user waits for the host to let them in.
    Pending {
        /// Always `approval`.
        reason: String,
    },
    /// The user was removed; the socket closes.
    Removed {
        /// Why.
        reason: String,
    },
    /// The room ended; the socket closes.
    Ended {
        /// Why.
        reason: String,
    },
}

impl ServerMsg {
    /// An `error` frame.
    pub fn error(code: &str) -> ServerMsg {
        ServerMsg::Error {
            code: code.to_string(),
        }
    }

    /// The frame for what the room told this device.
    pub fn from_event(event: &ServerEvent) -> ServerMsg {
        match event {
            ServerEvent::Members(list) => ServerMsg::Members {
                members: list.iter().map(MemberOut::from).collect(),
            },
            ServerEvent::Resync => ServerMsg::Resync {},
            ServerEvent::Error(code) => ServerMsg::error(code),
            ServerEvent::JoinPrompt(user_ids) => ServerMsg::JoinPrompt {
                user_ids: user_ids.clone(),
            },
            ServerEvent::TakenOver => ServerMsg::TakenOver {},
            ServerEvent::SharePrompt {
                kind,
                users,
                item_id,
                shareable,
            } => ServerMsg::SharePrompt {
                kind: (*kind).to_string(),
                users: users
                    .iter()
                    .map(|u| UserOut {
                        user_id: u.user_id.clone(),
                        name: u.name.clone(),
                    })
                    .collect(),
                item_id: item_id.clone(),
                shareable: *shareable,
            },
            ServerEvent::Removed(reason) => ServerMsg::Removed {
                reason: (*reason).to_string(),
            },
            ServerEvent::Ended(reason) => ServerMsg::Ended {
                reason: (*reason).to_string(),
            },
        }
    }

    /// The JSON text of the frame.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| r#"{"t":"error","code":"internal"}"#.into())
    }
}

/// `hello.caps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct CapsIn {
    /// The player can change its playback rate.
    #[serde(default)]
    pub rate: bool,
}

/// `next_decision.choice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceIn {
    /// Share the item.
    Share,
    /// Continue without them.
    Without,
    /// Stop here.
    Stop,
}

/// A frame a client sends.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// The first frame.
    Hello {
        /// A stable id of this device.
        device_id: String,
        /// Capabilities.
        caps: CapsIn,
        /// The player engine, for telemetry.
        #[serde(default)]
        engine: String,
    },
    /// Clock sync.
    Ping {
        /// The client's send time, echoed.
        c0: Value,
    },
    /// Play.
    Play {
        /// The revision the client saw.
        seen_rev: u64,
    },
    /// Pause.
    Pause {
        /// The revision the client saw.
        seen_rev: u64,
    },
    /// Seek.
    Seek {
        /// Target position.
        position_ms: i64,
    },
    /// Ready for the gate.
    Ready {
        /// The gate's revision.
        rev: u64,
        /// The position the device is at.
        position_ms: i64,
    },
    /// The device stalls.
    Buffering {
        /// Where.
        position_ms: i64,
    },
    /// The device recovered.
    Buffered {
        /// Where.
        position_ms: i64,
    },
    /// A joiner caught up.
    InSync {
        /// Where.
        position_ms: i64,
        /// When (moss clock).
        at: i64,
    },
    /// The stream restarts.
    Restarting {},
    /// The device cannot play the file.
    CantPlay {
        /// Why.
        reason: String,
    },
    /// Join the gate again.
    RejoinGate {},
    /// Drift telemetry.
    Report {
        /// Where.
        position_ms: i64,
        /// When (moss clock).
        at: i64,
    },
    /// Wait for a member.
    WaitFor {
        /// The account.
        user_id: String,
    },
    /// Stop waiting.
    ResumeNow {},
    /// Change the title (host, or the acting host).
    SetItem {
        /// The item.
        item_id: String,
        /// A file of the item; the default file when absent.
        #[serde(default)]
        file_id: Option<String>,
        /// Where the title starts; at 0 when absent.
        #[serde(default)]
        position_ms: Option<i64>,
    },
    /// Add a title to the queue. The host adds at `next` or `end`; a member
    /// adds at `end` when the room lets anyone add.
    QueueAdd {
        /// The item.
        item_id: String,
        /// Where it goes.
        at: QueueAt,
    },
    /// Ask the host to add a title to the queue.
    QueueRequest {
        /// The item.
        item_id: String,
    },
    /// The host's answer to a queue request.
    RequestAnswer {
        /// The request.
        id: u64,
        /// Add the title to the queue.
        accept: bool,
    },
    /// Take an entry out of the queue (the host, or the member who added it).
    QueueRemove {
        /// The entry.
        id: u64,
    },
    /// Move an entry to an index of the queue (the host).
    QueueMove {
        /// The entry.
        id: u64,
        /// The new index.
        to: usize,
    },
    /// Stop the title for everyone (host, or the acting host).
    ClearItem {},
    /// This device shows the room's player.
    Here {
        /// The page did it by itself: a device of the account that watches
        /// keeps its place.
        #[serde(default)]
        auto: bool,
    },
    /// This device no longer shows the room's player.
    Away {},
    /// Start the next item now.
    NextNow {},
    /// Cancel the up-next countdown.
    CancelNext {},
    /// The host's answer to the next-item prompt.
    NextDecision {
        /// The choice.
        choice: ChoiceIn,
    },
    /// Share the item with users.
    Share {
        /// The users.
        user_ids: Vec<String>,
    },
    /// The host's answer to a join prompt.
    ShareDecision {
        /// The user.
        user_id: String,
        /// Share and let in.
        allow: bool,
    },
    /// Invite users.
    Invite {
        /// The users.
        user_ids: Vec<String>,
    },
    /// Withdraw an invite.
    Uninvite {
        /// The user.
        user_id: String,
    },
    /// Remove a member.
    Kick {
        /// The account.
        user_id: String,
    },
    /// Hand the host role on.
    Transfer {
        /// The account.
        user_id: String,
    },
    /// Hand the acting role on.
    TransferActing {
        /// The account.
        user_id: String,
    },
    /// Leave the room.
    Leave {},
    /// End the room (host only).
    End {},
    /// Change settings (every field optional).
    SetSettings {
        /// New name.
        #[serde(default)]
        name: Option<String>,
        /// New control mode.
        #[serde(default)]
        control: Option<Control>,
        /// New stall policy.
        #[serde(default)]
        stall_policy: Option<StallPolicy>,
        /// New auto-next.
        #[serde(default)]
        auto_next: Option<bool>,
        /// New access.
        #[serde(default)]
        access: Option<Access>,
        /// New member limit.
        #[serde(default)]
        max_members: Option<u8>,
        /// New gate timeout.
        #[serde(default)]
        gate_timeout_ms: Option<i64>,
        /// New rule for who adds titles to the queue.
        #[serde(default)]
        queue_adds: Option<QueueAdds>,
    },
}

impl ClientMsg {
    /// Parses a text frame.
    pub fn parse(text: &str) -> Result<ClientMsg, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The room command for this frame. `None` for frames the connection
    /// answers itself (`hello`, `ping`).
    pub fn into_command(self) -> Option<Command> {
        Some(match self {
            ClientMsg::Hello { .. } | ClientMsg::Ping { .. } => return None,
            ClientMsg::Report { position_ms, at } => Command::Report {
                position_ms,
                at: Timestamp(at),
            },
            ClientMsg::Play { seen_rev } => Command::Play { seen_rev },
            ClientMsg::Pause { seen_rev } => Command::Pause {
                seen_rev,
                position_ms: None,
            },
            ClientMsg::Seek { position_ms } => Command::Seek { position_ms },
            ClientMsg::Ready { rev, position_ms } => Command::Ready { rev, position_ms },
            ClientMsg::Buffering { position_ms } => Command::Buffering { position_ms },
            ClientMsg::Buffered { position_ms } => Command::Buffered { position_ms },
            ClientMsg::InSync { position_ms, at } => Command::InSync {
                position_ms,
                at: Timestamp(at),
            },
            ClientMsg::Restarting {} => Command::Restarting,
            ClientMsg::CantPlay { reason } => Command::CantPlay { reason },
            ClientMsg::RejoinGate {} => Command::RejoinGate,
            ClientMsg::WaitFor { user_id } => Command::WaitFor { user_id },
            ClientMsg::ResumeNow {} => Command::ResumeNow,
            ClientMsg::SetItem {
                item_id,
                file_id,
                position_ms,
            } => Command::SetItem {
                item_id,
                file_id,
                position_ms,
            },
            ClientMsg::QueueAdd { item_id, at } => Command::QueueAdd { item_id, at },
            ClientMsg::QueueRequest { item_id } => Command::QueueRequest { item_id },
            ClientMsg::RequestAnswer { id, accept } => Command::RequestAnswer { id, accept },
            ClientMsg::QueueRemove { id } => Command::QueueRemove { id },
            ClientMsg::QueueMove { id, to } => Command::QueueMove { id, to },
            ClientMsg::ClearItem {} => Command::ClearItem,
            ClientMsg::Here { auto } => Command::Here { auto },
            ClientMsg::Away {} => Command::Away,
            ClientMsg::NextNow {} => Command::NextNow,
            ClientMsg::CancelNext {} => Command::CancelNext,
            ClientMsg::NextDecision { choice } => Command::NextDecision {
                choice: match choice {
                    ChoiceIn::Share => NextChoice::Share,
                    ChoiceIn::Without => NextChoice::Without,
                    ChoiceIn::Stop => NextChoice::Stop,
                },
            },
            ClientMsg::Share { user_ids } => Command::Share { user_ids },
            ClientMsg::ShareDecision { user_id, allow } => {
                Command::ShareDecision { user_id, allow }
            }
            ClientMsg::Invite { user_ids } => Command::Invite { user_ids },
            ClientMsg::Uninvite { user_id } => Command::Uninvite { user_id },
            ClientMsg::Kick { user_id } => Command::Kick { user_id },
            ClientMsg::Transfer { user_id } => Command::Transfer { user_id },
            ClientMsg::TransferActing { user_id } => Command::TransferActing { user_id },
            ClientMsg::Leave {} => Command::Leave,
            ClientMsg::End {} => Command::End,
            ClientMsg::SetSettings {
                name,
                control,
                stall_policy,
                auto_next,
                access,
                max_members,
                gate_timeout_ms,
                queue_adds,
            } => Command::SetSettings(SettingsPatch {
                name,
                control,
                stall_policy,
                auto_next,
                access,
                max_members,
                gate_timeout: gate_timeout_ms.map(|ms| Duration(ms.saturating_mul(MILLISECOND.0))),
                queue_adds,
            }),
        })
    }

    /// The caps of a `hello`.
    pub fn caps(caps: CapsIn) -> Caps {
        Caps { rate: caps.rate }
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod wire_tests;
