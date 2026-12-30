//! The room state machine. Pure: every rule takes `now` and returns the
//! outputs to broadcast. A later actor owns the clock, sends `Event::Tick` at
//! or after [`Room::next_wake`], and fans the outputs out.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::names;
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND, SECOND};

/// A member's connection id within a room.
pub type MemberId = String;
/// An account id.
pub type UserId = String;

/// How close (ms) a member's reported position must be to the room's.
pub const READY_TOLERANCE_MS: i64 = 500;
/// The smallest start lead when the room begins playing, in ms.
pub const MIN_LEAD: i64 = 300;
/// The largest start lead when the room begins playing, in ms.
pub const MAX_LEAD: i64 = 1500;
/// Minimum drift (ms) before a solo watcher's `report` re-anchors the room.
pub const SOLO_REANCHOR_TOLERANCE_MS: i64 = 50;
/// Maximum age/skew (ms) accepted on a solo watcher's `report` timestamp.
const SOLO_REPORT_MAX_AGE_MS: i64 = 10_000;
/// Seeks closer together than this (ms) merge into one wait.
pub const SEEK_DEBOUNCE: i64 = 250;
/// A play/pause that reverses the previous one within this (ms) may be dropped.
pub const TOGGLE_DEBOUNCE: i64 = 1500;

/// How long a stall may last before the room acts, in ms.
pub const STALL_GRACE: i64 = 2_000;
/// Long stalls within `REPEAT_WINDOW` that move a member to CatchUp.
pub const REPEAT_STALLS: usize = 3;
/// The window for `REPEAT_STALLS`, in ms.
pub const REPEAT_WINDOW: i64 = 120_000;

/// How long the host (or the acting host) must be away before the role moves, in ms.
pub const HANDOFF_DELAY: i64 = 5_000;
/// A device that is back sooner than this (ms) never really left: it gets no
/// join prompt, and a room that only it watched plays on (`Lost`).
pub const AWAY_GRACE: i64 = 30_000;
/// How long the join prompt stays open, in ms.
pub const JOIN_PROMPT: i64 = 10_000;
/// The gate deadline when the host waits for a joiner, in ms.
pub const JOIN_WAIT_TIMEOUT: i64 = 30_000;
/// How long the first film of a room waits for the others once one person is
/// ready, in ms.
pub const START_WAIT: i64 = 60_000;
/// A seek this close (ms) to the end, or past it, ends the item.
pub const END_EPSILON_MS: i64 = 1_000;
/// The up-next countdown, in ms.
pub const UP_NEXT: i64 = 10_000;
/// How long the host has to answer the share question about a new title, in ms.
pub const ITEM_PROMPT: i64 = 60_000;
/// The most titles a room queues.
pub const QUEUE_MAX: usize = 50;
/// The most open add requests in a room.
pub const REQUESTS_MAX: usize = 20;
/// The most open add requests of one user.
pub const REQUESTS_PER_USER: usize = 3;
/// How many titles a room suggests.
pub const SUGGESTED_MAX: usize = 5;
/// How many titles a room remembers it played.
pub const HISTORY_MAX: usize = 20;
/// A room nobody touched for this long (ms) is ended and deleted: 7 days.
pub const ROOM_IDLE_END: i64 = 7 * 24 * 60 * 60 * 1000;
/// A player that runs reports its position at least this often, in ms. One that
/// came back and reported nothing for this long does not run any more.
pub const RETURN_REPORT: i64 = 5_000;
/// Stands for "never seen" when a host has no device in the room.
const NEVER_SEEN: i64 = i64::MIN / 2;

/// Who may send play, pause and seek.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Every member.
    Everyone,
    /// The host (or the acting host) only.
    Host,
}

/// What a long stall does to the room. Stored only in this step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StallPolicy {
    /// Pause the room, until a member stalls too often and catches up alone.
    /// A member who watches alone is always waited for.
    PauseOnce,
    /// Never pause the room.
    Never,
    /// Wait for every long stall.
    Always,
}

/// Who can find and join the room. Stored only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Listed with its title.
    Open,
    /// Listed without its title.
    Closed,
    /// Listed only to invited users.
    Hidden,
}

/// Who may add titles to the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueAdds {
    /// The host (or the acting host) only.
    Host,
    /// Members ask; the host accepts or declines.
    #[default]
    Ask,
    /// Every member adds at the end.
    Anyone,
}

/// Where in the queue a title goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueAt {
    /// At the front: it plays after the current title.
    Next,
    /// At the end.
    End,
}

/// Why the room suggests a title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestReason {
    /// The next episode of the title that plays now.
    NextEpisode,
    /// The next movie of the collection of the movie that plays now.
    NextInCollection,
    /// The first title of the host's Continue Watching.
    ContinueWatching,
    /// The next episode of a show this room played before.
    RoomHistory,
    /// The latest title added to the library of the title that plays now.
    LatestAdded,
    /// A title that shares a genre with the title that plays now.
    SameGenre,
    /// The latest title added to any library the host can see.
    LatestAddedAny,
    /// A title picked at random.
    Pick,
}

/// A title the room suggests, and plays when the queue is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggested {
    /// The title.
    pub item_id: String,
    /// Why.
    pub reason: SuggestReason,
}

/// A queued title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    /// The entry id, unique in the room.
    pub id: u64,
    /// The title.
    pub item_id: String,
    /// Who queued it.
    pub added_by: UserId,
}

/// A member's open request to queue a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRequest {
    /// The request id, unique in the room.
    pub id: u64,
    /// The title.
    pub item_id: String,
    /// The asking user.
    pub by: UserId,
}

/// What a sender wants to do with the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueIntent {
    /// Add a title at a place.
    Add(QueueAt),
    /// Ask to add a title.
    Request,
}

/// What the room does with a [`QueueIntent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueRoute {
    /// Add the title at the place.
    Add(QueueAt),
    /// Keep a request for the host.
    Request,
}

/// Room settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The room name.
    pub name: String,
    /// Who may control playback.
    pub control: Control,
    /// Stall handling.
    pub stall_policy: StallPolicy,
    /// Move to the next episode together.
    pub auto_next: bool,
    /// Visibility.
    pub access: Access,
    /// Member cap.
    pub max_members: u8,
    /// How long the gate waits for members who are not ready.
    #[serde(with = "duration_ms")]
    pub gate_timeout: Duration,
    /// Who may add titles to the queue.
    #[serde(default)]
    pub queue_adds: QueueAdds,
}

/// Stores a `Duration` as whole milliseconds.
mod duration_ms {
    use serde::{Deserialize, Deserializer, Serializer};

    use moss_platform::timestamp::{Duration, MILLISECOND};

    pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_i64(d.0 / MILLISECOND.0)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
        Ok(Duration(i64::deserialize(d)?.saturating_mul(MILLISECOND.0)))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            name: String::new(),
            control: Control::Everyone,
            stall_policy: StallPolicy::PauseOnce,
            auto_next: true,
            access: Access::Open,
            max_members: 8,
            gate_timeout: Duration(5 * SECOND.0),
            queue_adds: QueueAdds::default(),
        }
    }
}

/// The room's playback phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The room has no title yet: no file, no position, no gate.
    Idle,
    /// Stopped at `position_ms`.
    Paused,
    /// Playing from `position_ms` at `anchor`.
    Playing,
    /// Waiting for members to be ready at `position_ms`.
    Waiting {
        /// Start playing once the gate passes.
        resume: bool,
        /// When the gate passes regardless. While `starting`, it counts only
        /// once somebody is ready ([`Room::gate_deadline`]).
        deadline: Timestamp,
        /// The first film of the room: the gate waits for everybody who is
        /// connected, also for those who have not opened the film.
        starting: bool,
    },
    /// The item finished.
    Ended,
}

/// A partial update of the settings; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsPatch {
    /// The room name.
    pub name: Option<String>,
    /// Who may control playback.
    pub control: Option<Control>,
    /// Stall handling.
    pub stall_policy: Option<StallPolicy>,
    /// Move to the next episode together.
    pub auto_next: Option<bool>,
    /// Visibility.
    pub access: Option<Access>,
    /// Member cap.
    pub max_members: Option<u8>,
    /// How long the gate waits for members who are not ready.
    pub gate_timeout: Option<Duration>,
    /// Who may add titles to the queue.
    pub queue_adds: Option<QueueAdds>,
}

/// What the transport layer does with a join attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinDecision {
    /// Let the user in.
    Allow,
    /// Ask for the join code.
    NeedCode,
    /// The user has no access; the host must share the item.
    NeedShare,
    /// The host removed the user, and has not invited them again.
    Removed,
    /// The room has no free place.
    Full,
    /// The room is over.
    Refuse,
}

/// How a listed room can be joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListJoin {
    /// Anyone with access.
    Open,
    /// The user is invited or already a member.
    Invited,
    /// A code is needed.
    Locked,
}

/// A room as listed to one user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListEntry {
    /// How the user can join.
    pub join: ListJoin,
    /// The room is at its member cap.
    pub full: bool,
    /// The title may be shown.
    pub show_title: bool,
}

/// Everything of a room that a list of rooms is made from, for any user. A
/// list can be old only when this changed (or the user's access did).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    over: bool,
    name: String,
    host: UserId,
    access: Access,
    max_members: u8,
    item_id: Option<String>,
    invited: BTreeSet<UserId>,
    removed: BTreeSet<UserId>,
    members: Vec<(UserId, String)>,
}

/// A user without access who asked to join.
#[derive(Debug, Clone)]
struct JoinRequest {
    user_id: UserId,
    #[allow(dead_code)]
    name: String,
    expires: Timestamp,
}

/// How long a join request waits for the host, in ms.
pub const JOIN_REQUEST_TTL: i64 = 60_000;

/// A member's connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conn {
    /// Connected.
    Connected,
    /// Disconnected since the given time.
    Away {
        /// When the member went away.
        since: Timestamp,
    },
}

/// Whether a member holds the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Counted by the gate.
    Normal,
    /// Still loading; not counted.
    Joining,
    /// Too slow; catches up alone, not counted.
    CatchUp,
}

/// What a member's player can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// Can adjust playback rate.
    pub rate: bool,
}

/// One device of an account in the room. An account can connect several; at
/// most one of them watches ([`Room::here`]) and stands for the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Connection id.
    pub id: MemberId,
    /// Account id.
    pub user_id: UserId,
    /// Display name.
    pub name: String,
    /// Player capabilities.
    pub caps: Caps,
    /// Connection state.
    pub conn: Conn,
    /// The device shows the room's player (`here`). Only a connected,
    /// watching device takes part in gates. It stays set while the device is
    /// Away, so that a quick return is known; another device's `here` ends it.
    pub watching: bool,
    /// When the device last started watching. The gate waits for it from here.
    here_at: Timestamp,
    /// When the device last connected or started watching.
    active_at: Timestamp,
    /// The device was watching when it dropped and came back within
    /// `AWAY_GRACE`: its next `here` opens no join prompt.
    quiet_return: bool,
    /// Last round-trip time.
    pub rtt: Duration,
    /// Gate state.
    pub gate: Gate,
    /// The rev this member last reported ready at.
    pub ready_rev: Option<u64>,
    /// When the device joined, or the device whose place it took.
    pub joined_at: Timestamp,
    /// The member can access the item through their own library grants
    /// (not a room pass).
    pub own_access: bool,
    /// Why the member's device cannot play the file.
    pub cant_play: Option<String>,
    /// When the member's current stall started.
    pub stalled_since: Option<Timestamp>,
    /// The position the member reported when the current stall started.
    stalled_pos: Option<i64>,
    /// The current stall already reached `STALL_GRACE` and was handled.
    stall_counted: bool,
    /// When recent stalls reached `STALL_GRACE`.
    pub long_stalls: Vec<Timestamp>,
}

/// An account as listed to the room: one entry, whatever devices it has
/// connected. What the entry says is true of the device that stands for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberView {
    /// The device that stands for the account: the one that watches, else the
    /// connected one that was active last.
    pub id: MemberId,
    /// Account id.
    pub user_id: UserId,
    /// Display name.
    pub name: String,
    /// Whether a device of the account is connected.
    pub connected: bool,
    /// Whether the device is connected and watching.
    pub watching: bool,
    /// Gate state.
    pub gate: Gate,
    /// Whether the member is stalled now.
    pub stalled: bool,
    /// Whether the member has their own access to the item.
    pub own_access: bool,
    /// Why the member's device cannot play the file.
    pub cant_play: Option<String>,
}

/// What a room starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomInit {
    /// Room id.
    pub id: String,
    /// Join code.
    pub code: String,
    /// The host's account id.
    pub host: UserId,
    /// The item being watched; `None` starts the room Idle.
    pub item_id: Option<String>,
    /// The file being played; `None` exactly when `item_id` is.
    pub file_id: Option<String>,
    /// The item length in ms.
    pub duration_ms: i64,
    /// Where to start in ms.
    pub start_ms: i64,
    /// Settings.
    pub settings: Settings,
}

/// The item that follows the current one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextItem {
    /// The item.
    pub item_id: String,
    /// The file to play.
    pub file_id: String,
    /// The item length in ms.
    pub duration_ms: i64,
    /// Member users without their own access to it.
    pub no_access: Vec<UserId>,
    /// Whether the user who decides has their own access to it: the acting
    /// host's user if set, else the host, for the next item; the sender, for
    /// `set_item`.
    pub host_has_access: bool,
    /// Where it starts, in ms: the place of the person who picked it. 0 for
    /// a title that follows another.
    pub start_ms: i64,
}

/// The host's answer when members cannot access the next item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextChoice {
    /// Share the item with them for this room.
    Share,
    /// Continue and remove them.
    Without,
    /// Do not continue.
    Stop,
}

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    /// The account.
    pub user_id: UserId,
    /// The device it was made on.
    pub device: MemberId,
}

/// A title the host picked while members lack access, until the host answers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingItem {
    item: NextItem,
    /// Who asked for the change.
    by: Author,
    /// When the question counts as `Stop`.
    expires: Timestamp,
}

/// The next item and when the room switches to it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UpNext {
    item: NextItem,
    /// `None` while the countdown waits for the host.
    at: Option<Timestamp>,
    /// The queue entry this item came from; the room removes it on the switch.
    queue_entry: Option<u64>,
}

/// The next item as members see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpNextView {
    /// The item.
    pub item_id: String,
    /// When the room switches; `None` while it waits for the host.
    pub at: Option<Timestamp>,
}

/// A member's playback command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Start playing.
    Play {
        /// The rev the sender last saw.
        seen_rev: u64,
    },
    /// Stop playing.
    Pause {
        /// The rev the sender last saw.
        seen_rev: u64,
        /// The sender's position; unused for now.
        position_ms: Option<i64>,
    },
    /// Jump to a position.
    Seek {
        /// The target in ms.
        position_ms: i64,
    },
    /// The sender is settled at a position.
    Ready {
        /// The rev the sender is ready for.
        rev: u64,
        /// The sender's position in ms.
        position_ms: i64,
    },
    /// The sender's playback stalled.
    Buffering {
        /// The sender's position in ms.
        position_ms: i64,
    },
    /// The sender's stall is over.
    Buffered {
        /// The sender's position in ms.
        position_ms: i64,
    },
    /// The sender leaves CatchUp and catches up again.
    RejoinGate,
    /// The acting host gives the acting role to another member.
    TransferActing {
        /// The new acting host.
        user_id: UserId,
    },
    /// A host device makes another user the host for good.
    Transfer {
        /// The new host.
        user_id: UserId,
    },
    /// Removes every device of a user.
    Kick {
        /// The user to remove.
        user_id: UserId,
    },
    /// The sender's user leaves the room.
    Leave,
    /// The host ends the room.
    End,
    /// Drift telemetry. The actor reads it; the room ignores it.
    Report {
        /// The sender's position in ms.
        position_ms: i64,
        /// The time `position_ms` was measured at.
        at: Timestamp,
    },
    /// A joining sender reports it is in sync with the playing room.
    InSync {
        /// The sender's position in ms.
        position_ms: i64,
        /// The time `position_ms` was measured at.
        at: Timestamp,
    },
    /// The sender's stream restarts; it becomes a joiner without a prompt.
    Restarting,
    /// A host device asks the room to wait for a joiner.
    WaitFor {
        /// The joiner to wait for.
        user_id: UserId,
    },
    /// A host device ends the gate now.
    ResumeNow,
    /// A host device answers the share question about the next item.
    NextDecision {
        /// The answer.
        choice: NextChoice,
    },
    /// Change the title. The actor resolves the file and the members' access
    /// and feeds the room [`Event::SetItem`]; the room ignores this form.
    SetItem {
        /// The item.
        item_id: String,
        /// A file of the item; the default file when `None`.
        file_id: Option<String>,
        /// Where the title starts (a resume); at 0 when `None`.
        position_ms: Option<i64>,
    },
    /// Queue a title. The actor resolves the file and the sender's access
    /// and feeds the room [`Event::QueueAdd`]; the room ignores this form.
    QueueAdd {
        /// The item.
        item_id: String,
        /// Where it goes.
        at: QueueAt,
    },
    /// Ask the host to queue a title. The actor feeds [`Event::QueueRequest`];
    /// the room ignores this form.
    QueueRequest {
        /// The item.
        item_id: String,
    },
    /// A host device answers a queue request.
    RequestAnswer {
        /// The request.
        id: u64,
        /// Queue the title.
        accept: bool,
    },
    /// Take an entry out of the queue.
    QueueRemove {
        /// The entry.
        id: u64,
    },
    /// Move an entry to a place in the queue (a host device).
    QueueMove {
        /// The entry.
        id: u64,
        /// The new index.
        to: usize,
    },
    /// Stop the title for everyone: the room goes Idle.
    ClearItem,
    /// The sender's device shows the room's player: it is watching. It takes
    /// the place of another device of the account.
    Here {
        /// The page did it by itself (a reload, a reconnect, a title that
        /// followed the last one): it leaves the place to a device of the
        /// account that watches.
        auto: bool,
    },
    /// The sender's device no longer shows the player: not watching.
    Away,
    /// Switch to the next item now.
    NextNow,
    /// Drop the next item.
    CancelNext,
    /// A host device changes settings.
    SetSettings(SettingsPatch),
    /// A host device invites users.
    Invite {
        /// The users.
        user_ids: Vec<UserId>,
    },
    /// A host device withdraws an invite.
    Uninvite {
        /// The user.
        user_id: UserId,
    },
    /// A host device shares the current item with users.
    Share {
        /// The users.
        user_ids: Vec<UserId>,
    },
    /// A host device answers a join request.
    ShareDecision {
        /// The asking user.
        user_id: UserId,
        /// Let them in.
        allow: bool,
    },
    /// The sender's device cannot play the file.
    CantPlay {
        /// Why.
        reason: String,
    },
}

impl Command {
    /// What a device's player says about itself. Only the player of a device
    /// that watches counts.
    fn is_from_player(&self) -> bool {
        matches!(
            self,
            Command::Ready { .. }
                | Command::Buffering { .. }
                | Command::Buffered { .. }
                | Command::RejoinGate
                | Command::Report { .. }
                | Command::InSync { .. }
                | Command::Restarting
                | Command::CantPlay { .. }
        )
    }
}

/// An input to the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A member joins or reconnects.
    Join {
        /// Connection id.
        member: MemberId,
        /// Account id.
        user_id: UserId,
        /// Display name.
        name: String,
        /// Player capabilities.
        caps: Caps,
        /// The member can access the item through their own grants.
        own_access: bool,
        /// The user came in with the join code.
        via_code: bool,
    },
    /// A user without access asks to join.
    JoinRequest {
        /// The asking user.
        user_id: UserId,
        /// Their display name.
        name: String,
    },
    /// A user's own access to the item changed.
    AccessChanged {
        /// The user.
        user_id: UserId,
        /// Whether they have their own access now.
        own_access: bool,
    },
    /// A user's account was deleted: they leave as on Leave.
    UserDeleted {
        /// The user.
        user_id: UserId,
    },
    /// The library no longer allows sharing.
    SharingDisabled,
    /// The file is gone.
    FileGone,
    /// A member's connection dropped.
    Disconnect {
        /// Connection id.
        member: MemberId,
    },
    /// A round-trip measurement.
    Rtt {
        /// Connection id.
        member: MemberId,
        /// The measured time.
        rtt: Duration,
    },
    /// A playback command.
    Command {
        /// Sender.
        member: MemberId,
        /// The command.
        command: Command,
    },
    /// The next item, as the actor found it after `Out::NeedNext`.
    NextCandidate(Option<NextItem>),
    /// The next item came from the queue entry `entry`, as the actor found it
    /// after `Out::NeedNext`.
    NextQueued {
        /// The queue entry.
        entry: u64,
        /// The item, its file, and who lacks access to it.
        item: NextItem,
    },
    /// The actor found that a queue entry cannot play (no file); it goes.
    QueueDrop {
        /// The entry.
        id: u64,
    },
    /// The actor found what to suggest.
    Suggested {
        /// The title the suggestions were made for; a stale answer is ignored.
        for_item: String,
        /// The suggestions, the first is the next to play.
        suggestions: Vec<Suggested>,
    },
    /// A member queues a title; the actor resolved the file and access.
    QueueAdd {
        /// The sender.
        member: MemberId,
        /// The item.
        item_id: String,
        /// Where it goes.
        at: QueueAt,
    },
    /// A member asks to queue a title; the actor resolved the file and access.
    QueueRequest {
        /// The sender.
        member: MemberId,
        /// The item.
        item_id: String,
    },
    /// A member asks to change the title; the actor resolved the item.
    SetItem {
        /// The sender.
        member: MemberId,
        /// The item, its file, and who lacks access to it.
        item: NextItem,
    },
    /// Time passed; see [`Room::next_wake`].
    Tick,
    /// The room sat idle too long; it ends with reason `"idle"`.
    Expire,
}

/// The room state as members see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// State revision.
    pub rev: u64,
    /// Room name.
    pub name: String,
    /// The item; `None` while the room is Idle.
    pub item_id: Option<String>,
    /// The file; `None` while the room is Idle.
    pub file_id: Option<String>,
    /// The phase.
    pub phase: Phase,
    /// Position in ms at `anchor` (or the held position).
    pub position_ms: i64,
    /// The time `position_ms` applies to.
    pub anchor: Timestamp,
    /// Settings.
    pub settings: Settings,
    /// The host's account id.
    pub host: UserId,
    /// The account that acts as host.
    pub acting_host: Option<UserId>,
    /// The accounts the gate waits for. Empty outside Waiting.
    pub waiting_on: Vec<UserId>,
    /// While the first film of the room waits for everybody: the accounts
    /// that are ready, by join order.
    pub starting: Option<Vec<UserId>>,
    /// Whose command made the last playback change; `None` when the room
    /// changed on its own (gate, stall, item end, up-next switch).
    pub changed_by: Option<Author>,
    /// The next item, once the room knows it.
    pub up_next: Option<UpNextView>,
    /// The queued titles, in play order.
    pub queue: Vec<QueueEntry>,
    /// Open requests to queue a title.
    pub requests: Vec<QueueRequest>,
    /// What plays after the queue, at most `SUGGESTED_MAX`; none of them is
    /// queued.
    pub suggested: Vec<Suggested>,
}

/// A user and the name to show for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedUser {
    /// Account id.
    pub user_id: UserId,
    /// Display name.
    pub name: String,
}

/// An output of the room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    /// Broadcast a new state.
    State(Box<Snapshot>),
    /// Broadcast the member list.
    Members(Vec<MemberView>),
    /// Send the current state to one member only.
    Resync {
        /// Recipient.
        member: MemberId,
    },
    /// The room ended; no further events apply.
    Ended {
        /// Why.
        reason: &'static str,
    },
    /// The members the host is asked to wait for; empty closes the prompt.
    JoinPrompt {
        /// The joiners.
        user_ids: Vec<UserId>,
    },
    /// Another device of the account watches: this one stops, or does not
    /// start.
    TakenOver {
        /// The device that does not watch.
        member: MemberId,
    },
    /// The item ended; the actor answers with `Event::NextCandidate`.
    NeedNext,
    /// Ask the host to share an item with users who cannot access it.
    SharePrompt {
        /// What the question is about: `"next"`, `"join"` or `"item"`.
        kind: &'static str,
        /// The users without access.
        users: Vec<NamedUser>,
        /// The item.
        item_id: String,
    },
    /// A user was removed from the room.
    Removed {
        /// The user.
        user_id: UserId,
        /// Why.
        reason: &'static str,
    },
    /// A join request was approved.
    JoinApproved {
        /// The user.
        user_id: UserId,
    },
    /// A join request was denied or timed out.
    JoinDenied {
        /// The user.
        user_id: UserId,
    },
    /// Reject a command.
    Error {
        /// Recipient.
        member: MemberId,
        /// Machine-readable code.
        code: &'static str,
    },
}

/// The last applied play/pause change.
#[derive(Debug, Clone)]
struct Toggle {
    at: Timestamp,
    user: UserId,
    rev_after: u64,
    play: bool,
}

/// The only watcher of a playing room lost the connection. Its player plays on
/// from the buffer, so for `AWAY_GRACE` the room plays on too: a device that
/// comes back never reads "paused", which would stop its player. The room holds
/// this until the player says where it is. When anybody does something first, or
/// the time is over, the room is paused at the place of the loss.
///
/// Only in memory: a restored room is paused, whoever paused it.
#[derive(Debug, Clone)]
struct Lost {
    device: MemberId,
    user: UserId,
    /// The room's position when the connection was lost.
    position_ms: i64,
    until: Timestamp,
}

/// One room.
#[derive(Debug, Clone)]
pub struct Room {
    id: String,
    code: String,
    host: UserId,
    item_id: Option<String>,
    file_id: Option<String>,
    duration_ms: i64,
    settings: Settings,
    phase: Phase,
    position_ms: i64,
    anchor: Timestamp,
    rev: u64,
    created_at: Timestamp,
    /// Every device, with at most one watching for each account.
    members: BTreeMap<MemberId, Member>,
    acting_host: Option<UserId>,
    lost: Option<Lost>,
    changed_by: Option<Author>,
    last_toggle: Option<Toggle>,
    /// When the seek that created the current Waiting was applied.
    last_seek: Option<Timestamp>,
    /// Joiners the host may wait for, with when each prompt expires.
    pending_prompt: Vec<(UserId, Timestamp)>,
    /// Joiners the host chose to wait for in the current gate.
    waited_for: Vec<UserId>,
    up_next: Option<UpNext>,
    /// Users who get a room pass for the next item.
    next_passes: BTreeSet<UserId>,
    /// A title change waiting for the host's answer.
    pending_item: Option<PendingItem>,
    /// Users who may stream the current item without their own access.
    passes: BTreeSet<UserId>,
    /// Set once the room has emitted `Out::Ended`.
    over: bool,
    /// Users the host invited.
    invited: BTreeSet<UserId>,
    /// Users the host removed. They stay out until the host invites them.
    removed: BTreeSet<UserId>,
    join_requests: Vec<JoinRequest>,
    queue: Vec<QueueEntry>,
    /// The id the next queue entry gets.
    next_entry_id: u64,
    /// Open requests to queue a title. Not saved.
    requests: Vec<QueueRequest>,
    next_request_id: u64,
    suggested: Vec<Suggested>,
    /// The titles the room played, the latest first, at most `HISTORY_MAX`.
    history: Vec<String>,
}

impl Member {
    /// Connected and showing the room's player.
    pub fn is_watching(&self) -> bool {
        self.conn == Conn::Connected && self.watching
    }

    /// Watching, and able to play the file.
    fn can_show(&self) -> bool {
        self.is_watching() && self.cant_play.is_none()
    }

    /// Which device of an account stands for it: the highest one.
    fn rank(&self) -> (bool, bool, i64, &str) {
        (
            self.is_watching(),
            self.conn == Conn::Connected,
            self.active_at.0,
            &self.id,
        )
    }

    /// The device gives up its place.
    fn stop_watching(&mut self) {
        self.watching = false;
        self.quiet_return = false;
        self.stalled_since = None;
    }

    /// The device watched and is connected, or dropped less than `AWAY_GRACE`
    /// ago.
    fn watched_until_lately(&self, now: Timestamp) -> bool {
        let long_away = matches!(self.conn, Conn::Away { since } if now.0 - since.0 >= AWAY_GRACE);
        self.watching && !long_away
    }

    /// A stall that is running and has not yet been handled.
    fn stall_pending(&self) -> bool {
        self.is_watching()
            && self.gate == Gate::Normal
            && self.stalled_since.is_some()
            && !self.stall_counted
    }
}

/// An account in the room: its devices as one.
struct Person<'a> {
    /// The device that stands for it.
    place: &'a Member,
    /// When the first of its devices joined.
    joined_at: Timestamp,
}

fn ms(d: Duration) -> i64 {
    d.0 / MILLISECOND.0
}

/// The id of the placeholder device a restored room holds for `user`.
fn restored_id(user: &str) -> MemberId {
    format!("restored:{user}")
}

/// A room's phase as saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedPhase {
    /// No title.
    Idle,
    /// Stopped.
    Paused,
    /// Playing.
    Playing,
    /// Waiting for members.
    Waiting,
    /// The first film waits for everybody and then plays.
    Starting,
    /// The item finished.
    Ended,
}

impl SavedPhase {
    /// The stored text.
    pub fn as_str(self) -> &'static str {
        match self {
            SavedPhase::Idle => "idle",
            SavedPhase::Paused => "paused",
            SavedPhase::Playing => "playing",
            SavedPhase::Waiting => "waiting",
            SavedPhase::Starting => "starting",
            SavedPhase::Ended => "ended",
        }
    }

    /// Parses the stored text.
    pub fn parse(text: &str) -> Option<SavedPhase> {
        Some(match text {
            "idle" => SavedPhase::Idle,
            "paused" => SavedPhase::Paused,
            "playing" => SavedPhase::Playing,
            "waiting" => SavedPhase::Waiting,
            "starting" => SavedPhase::Starting,
            "ended" => SavedPhase::Ended,
            _ => return None,
        })
    }
}

/// A saved member: one per user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedMember {
    /// Account id.
    pub user_id: UserId,
    /// Display name.
    pub name: String,
    /// When the user first joined.
    pub joined_at: Timestamp,
}

/// A room as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedRoom {
    /// Room id.
    pub id: String,
    /// Join code.
    pub code: String,
    /// The host's account id.
    pub host: UserId,
    /// The item; `None` for a room with no title.
    pub item_id: Option<String>,
    /// The file; `None` for a room with no title.
    pub file_id: Option<String>,
    /// The item length in ms.
    pub duration_ms: i64,
    /// Settings.
    pub settings: Settings,
    /// The phase.
    pub phase: SavedPhase,
    /// Position in ms at `anchor`.
    pub position_ms: i64,
    /// The time `position_ms` applies to.
    pub anchor: Timestamp,
    /// State revision.
    pub rev: u64,
    /// When the room was created.
    pub created_at: Timestamp,
    /// When the room last changed or had a member.
    pub last_active_at: Timestamp,
    /// The member users.
    pub members: Vec<SavedMember>,
    /// Invited users.
    pub invited: Vec<UserId>,
    /// Users the host removed.
    pub removed: Vec<UserId>,
    /// Users with a room pass for the item.
    pub passes: Vec<UserId>,
    /// The queued titles, in play order.
    pub queue: Vec<QueueEntry>,
    /// The titles the room played, the latest first.
    pub history: Vec<String>,
}

impl Room {
    /// A new room, waiting for its first member.
    pub fn new(now: Timestamp, init: RoomInit) -> Room {
        let phase = if init.item_id.is_some() {
            Self::start_gate(now)
        } else {
            Phase::Idle
        };
        let history = init.item_id.iter().cloned().collect();
        Room {
            id: init.id,
            code: init.code,
            host: init.host,
            item_id: init.item_id,
            file_id: init.file_id,
            duration_ms: init.duration_ms,
            position_ms: init.start_ms.clamp(0, init.duration_ms.max(0)),
            settings: init.settings,
            phase,
            anchor: now,
            rev: 1,
            created_at: now,
            members: BTreeMap::new(),
            acting_host: None,
            lost: None,
            changed_by: None,
            last_toggle: None,
            last_seek: None,
            pending_prompt: Vec::new(),
            waited_for: Vec::new(),
            up_next: None,
            next_passes: BTreeSet::new(),
            pending_item: None,
            passes: BTreeSet::new(),
            over: false,
            invited: BTreeSet::new(),
            removed: BTreeSet::new(),
            join_requests: Vec::new(),
            queue: Vec::new(),
            next_entry_id: 1,
            requests: Vec::new(),
            next_request_id: 1,
            suggested: Vec::new(),
            history,
        }
    }

    /// Applies one event and returns what to send: any direct replies, then
    /// `State` when the snapshot changed, then `Members` when the member
    /// list changed. A room that is over sends neither.
    pub fn handle(&mut self, now: Timestamp, event: Event) -> Vec<Out> {
        if self.over {
            return Vec::new();
        }
        let before = self.snapshot();
        let before_members = self.member_views();
        let before_prompt = self.prompt_ids();
        let before_charge = self.lost.is_some().then(|| self.in_charge().cloned());
        let mut outs = self.apply(now, event);
        if outs.iter().any(|o| matches!(o, Out::Ended { .. })) {
            // The devices go on alone: a last state, which says that the title
            // ended, would pause their players just before they leave.
            self.over = true;
            return outs;
        }
        self.update_acting(now);
        self.review_lost(now, before_charge);
        self.prune_requests();
        let after = self.snapshot();
        if after != before {
            outs.push(Out::State(Box::new(after)));
        }
        let members = self.member_views();
        if members != before_members {
            outs.push(Out::Members(members));
        }
        self.prune_prompts();
        let prompt = self.prompt_ids();
        if prompt != before_prompt {
            outs.push(Out::JoinPrompt { user_ids: prompt });
        }
        // A device that does not get the place reads first who has it.
        outs.sort_by_key(|o| matches!(o, Out::TakenOver { .. }));
        debug_assert!(self.one_place_each(), "an account watches on two devices");
        outs
    }

    fn apply(&mut self, now: Timestamp, event: Event) -> Vec<Out> {
        match event {
            Event::Join {
                member,
                user_id,
                name,
                caps,
                own_access,
                via_code,
            } => self.join(now, member, user_id, name, caps, own_access, via_code),
            Event::JoinRequest { user_id, name } => self.join_request(now, user_id, name),
            Event::AccessChanged {
                user_id,
                own_access,
            } => self.access_changed(now, &user_id, own_access),
            Event::UserDeleted { user_id } => self.user_leaves(now, &user_id),
            Event::SharingDisabled => self.sharing_disabled(now),
            Event::FileGone if self.item_id.is_none() => Vec::new(),
            Event::FileGone => self.end_room("file_gone"),
            Event::Disconnect { member } => self.disconnect(now, &member),
            Event::Rtt { member, rtt } => {
                if let Some(m) = self.members.get_mut(&member) {
                    m.rtt = rtt;
                }
                Vec::new()
            }
            Event::Command { member, command } => {
                let Some(sender) = self.members.get(&member) else {
                    return Vec::new();
                };
                if command.is_from_player() && !sender.is_watching() {
                    return Vec::new();
                }
                let by = Author {
                    user_id: sender.user_id.clone(),
                    device: member.clone(),
                };
                if self.phase == Phase::Idle
                    && matches!(
                        command,
                        Command::Play { .. }
                            | Command::Pause { .. }
                            | Command::Seek { .. }
                            | Command::NextNow
                            | Command::CancelNext
                    )
                {
                    return Self::error(&member, "no_title");
                }
                let author = matches!(
                    command,
                    Command::Play { .. }
                        | Command::Pause { .. }
                        | Command::Seek { .. }
                        | Command::NextNow
                        | Command::CancelNext
                        | Command::ResumeNow
                        | Command::WaitFor { .. }
                        | Command::ClearItem
                );
                if matches!(
                    command,
                    Command::Play { .. } | Command::Pause { .. } | Command::Seek { .. }
                ) && self.may_control(&member)
                {
                    self.stop_waiting(now);
                }
                let rev_before = self.rev;
                let outs = match command {
                    Command::Ready { rev, position_ms } => {
                        self.ready(now, &member, rev, position_ms)
                    }
                    Command::Play { seen_rev } => {
                        self.controlled(&member, |r| r.play(now, &member, seen_rev))
                    }
                    Command::Pause { seen_rev, .. } => {
                        self.controlled(&member, |r| r.pause(now, &member, seen_rev))
                    }
                    Command::Seek { position_ms } => {
                        self.controlled(&member, |r| r.seek(now, position_ms))
                    }
                    Command::Buffering { position_ms } => self.buffering(now, &member, position_ms),
                    Command::Buffered { .. } => {
                        if let Some(m) = self.members.get_mut(&member) {
                            m.stalled_since = None;
                            m.stalled_pos = None;
                        }
                        Vec::new()
                    }
                    Command::TransferActing { user_id } => self.transfer_acting(&member, &user_id),
                    Command::Transfer { user_id } => self.transfer(&member, &user_id),
                    Command::Kick { user_id } => self.kick(now, &member, &user_id),
                    Command::Leave => self.leave(now, &member),
                    Command::End => self.end(&member),
                    Command::RejoinGate => {
                        if let Some(m) = self.members.get_mut(&member) {
                            if m.gate == Gate::CatchUp {
                                m.gate = Gate::Joining;
                                self.add_prompt(now, &by.user_id);
                            }
                        }
                        Vec::new()
                    }
                    Command::InSync { position_ms, at } => self.in_sync(&member, position_ms, at),
                    Command::Restarting => self.restarting(now, &member),
                    Command::WaitFor { user_id } => self.wait_for(now, &member, &user_id),
                    Command::ResumeNow => self.resume_now(now, &member),
                    Command::NextDecision { choice } => self.next_decision(now, &member, choice),
                    // The actor turns it into `Event::SetItem`.
                    Command::SetItem { .. }
                    | Command::QueueAdd { .. }
                    | Command::QueueRequest { .. } => Vec::new(),
                    Command::RequestAnswer { id, accept } => {
                        self.request_answer(now, &member, id, accept)
                    }
                    Command::QueueRemove { id } => self.queue_remove(&member, id),
                    Command::QueueMove { id, to } => self.queue_move(&member, id, to),
                    Command::ClearItem => self.clear_item(now, &by),
                    Command::Here { auto } => self.here(now, &member, auto),
                    Command::Away => self.away(now, &member),
                    Command::NextNow => self.controlled(&member, |r| r.next_now(now)),
                    Command::CancelNext => self.controlled(&member, |r| r.cancel_next()),
                    Command::SetSettings(patch) => self.set_settings(&member, patch),
                    Command::Invite { user_ids } => self.invite(&member, user_ids),
                    Command::Uninvite { user_id } => self.uninvite(&member, &user_id),
                    Command::Share { user_ids } => self.share(&member, user_ids),
                    Command::ShareDecision { user_id, allow } => {
                        self.share_decision(&member, user_id, allow)
                    }
                    Command::CantPlay { reason } => self.cant_play(now, &member, reason),
                    Command::Report { position_ms, at } => {
                        self.report(now, &member, position_ms, at)
                    }
                };
                if author && self.rev != rev_before {
                    self.changed_by = Some(by);
                }
                outs
            }
            Event::NextCandidate(candidate) => self.advance_to(now, candidate, None),
            Event::NextQueued { entry, item } => self.next_queued(now, entry, item),
            Event::QueueDrop { id } => {
                self.queue.retain(|e| e.id != id);
                Vec::new()
            }
            Event::Suggested {
                for_item,
                suggestions,
            } => {
                if self.item_id.as_deref() == Some(for_item.as_str()) {
                    self.suggested = suggestions
                        .into_iter()
                        .filter(|s| !self.queued(&s.item_id))
                        .take(SUGGESTED_MAX)
                        .collect();
                }
                Vec::new()
            }
            Event::QueueAdd {
                member,
                item_id,
                at,
            } => self.queue_add(&member, item_id, QueueIntent::Add(at)),
            Event::QueueRequest { member, item_id } => {
                self.queue_add(&member, item_id, QueueIntent::Request)
            }
            Event::SetItem { member, item } => self.set_item(now, &member, item),
            Event::Tick => self.tick(now),
            Event::Expire => self.end_room("idle"),
        }
    }

    /// The room as stored. Call it only on a room that is not over.
    pub fn save(&self, now: Timestamp) -> SavedRoom {
        debug_assert!(!self.over, "a room that is over is not saved");
        let members = self
            .people()
            .into_iter()
            .map(|p| SavedMember {
                user_id: p.place.user_id.clone(),
                name: p.place.name.clone(),
                joined_at: p.joined_at,
            })
            .collect();
        SavedRoom {
            id: self.id.clone(),
            code: self.code.clone(),
            host: self.host.clone(),
            item_id: self.item_id.clone(),
            file_id: self.file_id.clone(),
            duration_ms: self.duration_ms,
            settings: self.settings.clone(),
            phase: match self.phase {
                _ if self.lost.is_some() => SavedPhase::Paused,
                Phase::Idle => SavedPhase::Idle,
                Phase::Paused => SavedPhase::Paused,
                Phase::Playing => SavedPhase::Playing,
                Phase::Waiting {
                    resume: true,
                    starting: true,
                    ..
                } => SavedPhase::Starting,
                Phase::Waiting { .. } => SavedPhase::Waiting,
                Phase::Ended => SavedPhase::Ended,
            },
            position_ms: self
                .lost
                .as_ref()
                .map_or(self.position_ms, |lost| lost.position_ms),
            anchor: self.anchor,
            rev: self.rev,
            created_at: self.created_at,
            last_active_at: now,
            members,
            invited: self.invited.iter().cloned().collect(),
            removed: self.removed.iter().cloned().collect(),
            passes: self.passes.iter().cloned().collect(),
            queue: self.queue.clone(),
            history: self.history.clone(),
        }
    }

    /// A room rebuilt from storage after a restart. Playing and Waiting come
    /// back Paused (Playing at the position it had at `last_active_at`), and
    /// a first film that waits for everybody goes on waiting;
    /// members come back as Away placeholder devices. The flag is true when
    /// the item had ended: the actor asks for the next item again.
    pub fn restore(saved: SavedRoom, now: Timestamp) -> (Room, bool) {
        let duration = saved.duration_ms.max(0);
        let (phase, position_ms) = match saved.phase {
            _ if saved.item_id.is_none() => (Phase::Idle, 0),
            SavedPhase::Playing => {
                let at = saved.last_active_at;
                let position = if at < saved.anchor {
                    saved.position_ms
                } else {
                    (saved.position_ms + (at.0 - saved.anchor.0)).clamp(0, duration)
                };
                (Phase::Paused, position)
            }
            SavedPhase::Idle | SavedPhase::Waiting | SavedPhase::Paused => {
                (Phase::Paused, saved.position_ms)
            }
            SavedPhase::Starting => (Self::start_gate(now), saved.position_ms),
            SavedPhase::Ended => (Phase::Ended, saved.position_ms),
        };
        let passes: BTreeSet<UserId> = saved.passes.into_iter().collect();
        let members = saved
            .members
            .into_iter()
            .map(|m| {
                let id = restored_id(&m.user_id);
                let own_access = !passes.contains(&m.user_id);
                let member = Member {
                    id: id.clone(),
                    user_id: m.user_id,
                    name: m.name,
                    caps: Caps { rate: false },
                    conn: Conn::Away {
                        since: saved.last_active_at,
                    },
                    watching: false,
                    here_at: now,
                    active_at: saved.last_active_at,
                    quiet_return: false,
                    rtt: Duration::ZERO,
                    gate: Gate::Joining,
                    ready_rev: None,
                    joined_at: m.joined_at,
                    own_access,
                    cant_play: None,
                    stalled_since: None,
                    stalled_pos: None,
                    stall_counted: false,
                    long_stalls: Vec::new(),
                };
                (id, member)
            })
            .collect();
        let ended = phase == Phase::Ended;
        let mut history = saved.history;
        history.truncate(HISTORY_MAX);
        let next_entry_id = saved.queue.iter().map(|e| e.id).max().map_or(1, |m| m + 1);
        let room = Room {
            id: saved.id,
            code: saved.code,
            host: saved.host,
            item_id: saved.item_id,
            file_id: saved.file_id,
            duration_ms: saved.duration_ms,
            settings: saved.settings,
            phase,
            position_ms,
            anchor: now,
            rev: saved.rev,
            created_at: saved.created_at,
            members,
            acting_host: None,
            lost: None,
            changed_by: None,
            last_toggle: None,
            last_seek: None,
            pending_prompt: Vec::new(),
            waited_for: Vec::new(),
            up_next: None,
            next_passes: BTreeSet::new(),
            pending_item: None,
            passes,
            over: false,
            invited: saved.invited.into_iter().collect(),
            removed: saved.removed.into_iter().collect(),
            join_requests: Vec::new(),
            queue: saved.queue,
            next_entry_id,
            requests: Vec::new(),
            next_request_id: 1,
            suggested: Vec::new(),
            history,
        };
        (room, ended)
    }

    /// The current state.
    pub fn snapshot(&self) -> Snapshot {
        let waiting_on = if self.is_starting() {
            self.starters()
                .into_iter()
                .filter(|m| !self.is_ready(m))
                .map(|m| m.user_id.clone())
                .collect()
        } else if matches!(self.phase, Phase::Waiting { .. }) {
            self.gate_members()
                .filter(|m| m.ready_rev != Some(self.rev))
                .map(|m| m.user_id.clone())
                .collect()
        } else {
            Vec::new()
        };
        Snapshot {
            rev: self.rev,
            name: self.settings.name.clone(),
            item_id: self.item_id.clone(),
            file_id: self.file_id.clone(),
            phase: self.phase,
            position_ms: self.position_ms,
            anchor: self.anchor,
            settings: self.settings.clone(),
            host: self.host.clone(),
            acting_host: self.acting_host.clone(),
            waiting_on,
            starting: self.is_starting().then(|| {
                self.starters()
                    .into_iter()
                    .filter(|m| self.is_ready(m))
                    .map(|m| m.user_id.clone())
                    .collect()
            }),
            changed_by: self.changed_by.clone(),
            up_next: self.up_next.as_ref().map(|u| UpNextView {
                item_id: u.item.item_id.clone(),
                at: u.at,
            }),
            queue: self.queue.clone(),
            requests: self.requests.clone(),
            suggested: self.suggested.clone(),
        }
    }

    /// The titles the room played, the latest first.
    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Records that the room plays `item_id` now.
    fn note_played(&mut self, item_id: &str) {
        self.history.retain(|h| h != item_id);
        self.history.insert(0, item_id.to_string());
        self.history.truncate(HISTORY_MAX);
    }

    /// Whether `user` has a room pass for the current item.
    pub fn has_pass(&self, user: &str) -> bool {
        self.passes.contains(user)
    }

    /// The media position at `t`.
    pub fn position_at(&self, t: Timestamp) -> i64 {
        if self.phase == Phase::Playing && t >= self.anchor {
            (self.position_ms + (t.0 - self.anchor.0)).clamp(0, self.duration_ms.max(0))
        } else {
            self.position_ms
        }
    }

    /// When the actor should next send `Tick`: the gate deadline or the
    /// moment a stall reaches `STALL_GRACE`, whichever is first.
    pub fn next_wake(&self) -> Option<Timestamp> {
        let gate = self.gate_deadline();
        let stall = if self.phase == Phase::Playing {
            self.members
                .values()
                .filter(|m| m.stall_pending())
                .filter_map(|m| m.stalled_since.map(|t| Timestamp(t.0 + STALL_GRACE)))
                .min_by_key(|t| t.0)
        } else {
            None
        };
        let prompt = self
            .pending_prompt
            .iter()
            .map(|(_, at)| *at)
            .min_by_key(|t| t.0);
        let next = self.up_next.as_ref().and_then(|u| u.at);
        let request = self
            .join_requests
            .iter()
            .map(|r| r.expires)
            .min_by_key(|t| t.0);
        let item = self.pending_item.as_ref().map(|p| p.expires);
        [
            gate,
            stall,
            prompt,
            self.ends_at(),
            self.lost.as_ref().map(|lost| lost.until),
            next,
            request,
            item,
            self.handoff_wake(),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|t| t.0)
    }

    /// When a playing title ends. Not while the room waits for its only watcher,
    /// and after the return not before its player had the time to say that it
    /// is behind: the end starts the next title.
    fn ends_at(&self) -> Option<Timestamp> {
        if self.phase != Phase::Playing {
            return None;
        }
        let end = Timestamp(self.anchor.0 + self.duration_ms - self.position_ms);
        let Some(lost) = &self.lost else {
            return Some(end);
        };
        let back = self.members.get(&lost.device).filter(|m| m.can_show())?;
        Some(Timestamp(end.0.max(back.here_at.0 + RETURN_REPORT)))
    }

    /// The members, one entry for each account, by join order.
    pub fn member_views(&self) -> Vec<MemberView> {
        self.people()
            .into_iter()
            .map(|p| p.place)
            .map(|m| MemberView {
                id: m.id.clone(),
                user_id: m.user_id.clone(),
                name: m.name.clone(),
                connected: m.conn == Conn::Connected,
                watching: m.is_watching(),
                gate: m.gate,
                stalled: m.stalled_since.is_some(),
                own_access: m.own_access,
                cant_play: m.cant_play.clone(),
            })
            .collect()
    }

    /// Whether the device may act as host: any device of the host or of the
    /// acting host.
    pub fn is_host_like(&self, member: &str) -> bool {
        self.is_host(member)
    }

    /// A device by id.
    pub fn member(&self, id: &str) -> Option<&Member> {
        self.members.get(id)
    }

    // ---- helpers ----

    /// The accounts in the room, by join order.
    fn people(&self) -> Vec<Person<'_>> {
        let mut by_user: BTreeMap<&str, Person<'_>> = BTreeMap::new();
        for m in self.members.values() {
            let p = by_user.entry(&m.user_id).or_insert(Person {
                place: m,
                joined_at: m.joined_at,
            });
            p.joined_at = p.joined_at.min(m.joined_at);
            if m.rank() > p.place.rank() {
                p.place = m;
            }
        }
        let mut people: Vec<Person<'_>> = by_user.into_values().collect();
        people.sort_by_key(|p| p.joined_at);
        people
    }

    fn devices<'a>(&'a self, user: &'a str) -> impl Iterator<Item = &'a Member> {
        self.members.values().filter(move |m| m.user_id == user)
    }

    /// An account watches on one device at most.
    fn one_place_each(&self) -> bool {
        let mut seen = BTreeSet::new();
        self.members
            .values()
            .filter(|m| m.watching)
            .all(|m| seen.insert(&m.user_id))
    }

    /// Who may take the acting role: a connected account with its own access
    /// that is not the host. Any of its devices says so.
    fn qualifies(&self, m: &Member) -> bool {
        m.conn == Conn::Connected && m.own_access && m.user_id != self.host
    }

    /// The account that takes the acting role: one that watches first, then
    /// join order.
    fn first_qualifying(&self) -> Option<UserId> {
        self.people()
            .into_iter()
            .filter(|p| self.qualifies(p.place))
            .min_by_key(|p| !p.place.watching)
            .map(|p| p.place.user_id.clone())
    }

    /// `None` while any device of the user is connected; otherwise when the
    /// user was last seen.
    fn gone_since(&self, user: &str) -> Option<i64> {
        let mut latest = NEVER_SEEN;
        for m in self.devices(user) {
            match m.conn {
                Conn::Connected => return None,
                Conn::Away { since } => latest = latest.max(since.0),
            }
        }
        Some(latest)
    }

    fn handoff_wake(&self) -> Option<Timestamp> {
        let gone = self.gone_since(&self.host)?;
        let gone = match &self.acting_host {
            None => self.first_qualifying().map(|_| gone),
            Some(user) => self.gone_since(user),
        };
        gone.map(|t| Timestamp(t + HANDOFF_DELAY))
    }

    /// Moves or clears the acting host with the host's presence.
    fn update_acting(&mut self, now: Timestamp) {
        let Some(gone) = self.gone_since(&self.host) else {
            if self.acting_host.take().is_some() {
                self.bump(true);
            }
            return;
        };
        let keep = match &self.acting_host {
            None => now.0 - gone < HANDOFF_DELAY,
            Some(user) => {
                self.devices(user).any(|m| m.own_access)
                    && self
                        .gone_since(user)
                        .is_none_or(|t| now.0 - t < HANDOFF_DELAY)
            }
        };
        if keep {
            return;
        }
        let next = self.first_qualifying();
        if next != self.acting_host {
            self.acting_host = next;
            self.bump(true);
        }
    }

    fn is_host_user(&self, member: &str) -> bool {
        self.members
            .get(member)
            .is_some_and(|m| m.user_id == self.host)
    }

    fn error(member: &str, code: &'static str) -> Vec<Out> {
        vec![Out::Error {
            member: member.to_string(),
            code,
        }]
    }

    /// Removes every device of `user`; clears the acting role if it was theirs.
    fn remove_user(&mut self, now: Timestamp, user: &str) {
        self.members.retain(|_, m| m.user_id != user);
        if self.acting_host.as_deref() == Some(user) {
            self.acting_host = None;
            self.bump(true);
        }
        self.presence_changed(now);
    }

    /// After a device stopped watching: a gate waiting only on it passes,
    /// and a playing room nobody watches any more pauses where it is, unless it
    /// waits for its only watcher to come back (`Lost`). A CatchUp member left
    /// alone is Normal again: no other member goes on without it, and the room
    /// must follow it (`report`).
    fn presence_changed(&mut self, now: Timestamp) {
        if let Some(m) = self
            .sole_watcher()
            .and_then(|id| self.members.get_mut(&id))
            .filter(|m| m.gate == Gate::CatchUp)
        {
            m.gate = Gate::Normal;
        }
        if matches!(self.phase, Phase::Waiting { .. }) && self.gate_satisfied() {
            self.pass_gate(now);
        }
        if self.phase == Phase::Playing && !self.has_playable_watcher() && self.lost.is_none() {
            self.pause_at(now, self.position_at(now));
        }
    }

    /// The room pauses by itself.
    fn pause_at(&mut self, now: Timestamp, position_ms: i64) {
        self.position_ms = position_ms;
        self.phase = Phase::Paused;
        self.anchor = now;
        self.last_seek = None;
        self.changed_by = None;
        self.bump(false);
    }

    /// The room waits at `position_ms` by itself, and then plays.
    fn wait_at(&mut self, now: Timestamp, position_ms: i64) {
        self.position_ms = position_ms;
        self.phase = Phase::Waiting {
            resume: true,
            deadline: Timestamp(now.0 + self.gate_timeout_ms()),
            starting: false,
        };
        self.anchor = now;
        self.last_seek = None;
        self.changed_by = None;
        self.bump(false);
    }

    /// The connection of the device is lost: a room that only it watches waits
    /// for it. A device that is lost again before its player spoke keeps the
    /// first place and limit.
    fn wait_for_return(&mut self, now: Timestamp, id: &str) {
        if self.phase != Phase::Playing
            || self.lost.is_some()
            || self.sole_watcher().as_deref() != Some(id)
        {
            return;
        }
        if let Some(user) = self.user_of(id) {
            self.lost = Some(Lost {
                device: id.to_string(),
                user,
                position_ms: self.position_at(now),
                until: Timestamp(now.0 + AWAY_GRACE),
            });
        }
    }

    fn waits_for_return_of(&self, id: &str) -> bool {
        self.lost.as_ref().is_some_and(|lost| lost.device == id)
    }

    /// Ends the wait for the only watcher. When its player is not back, the room
    /// is paused where the connection was lost.
    fn stop_waiting(&mut self, now: Timestamp) {
        let Some(lost) = self.lost.take() else {
            return;
        };
        let back = self.members.get(&lost.device).is_some_and(Member::can_show);
        if self.phase == Phase::Playing && !back {
            self.pause_at(now, lost.position_ms);
        }
    }

    /// After an event: ends the wait when it has lost its reason, because the
    /// room does not play any more, the person is no longer in it, somebody else
    /// watches, or somebody else has the host's role now (`before`: who had it).
    fn review_lost(&mut self, now: Timestamp, before: Option<Option<UserId>>) {
        let Some(lost) = &self.lost else {
            return;
        };
        let charge = self.in_charge();
        let new_charge = before.is_some_and(|b| b.as_ref() != charge)
            && charge.is_some_and(|user| *user != lost.user);
        if self.phase != Phase::Playing
            || new_charge
            || !self.is_member_user(&lost.user)
            || self.playable_watchers().any(|m| m.id != lost.device)
        {
            self.stop_waiting(now);
        }
    }

    /// Who has the host's role: the host while connected, else the acting host.
    fn in_charge(&self) -> Option<&UserId> {
        if self.gone_since(&self.host).is_none() {
            Some(&self.host)
        } else {
            self.acting_host.as_ref()
        }
    }

    /// The gate of the first film of a room, from now.
    fn start_gate(now: Timestamp) -> Phase {
        Phase::Waiting {
            resume: true,
            deadline: Timestamp(now.0 + START_WAIT),
            starting: true,
        }
    }

    fn is_starting(&self) -> bool {
        matches!(self.phase, Phase::Waiting { starting: true, .. })
    }

    /// The accounts the first film waits for, by join order: everybody who is
    /// connected, except a device that cannot play the file.
    fn starters(&self) -> Vec<&Member> {
        self.people()
            .into_iter()
            .map(|p| p.place)
            .filter(|m| m.conn == Conn::Connected && m.cant_play.is_none())
            .collect()
    }

    /// The device has the film loaded at the room's position.
    fn is_ready(&self, m: &Member) -> bool {
        m.is_watching() && m.cant_play.is_none() && m.ready_rev == Some(self.rev)
    }

    fn anyone_ready(&self) -> bool {
        self.members.values().any(|m| self.is_ready(m))
    }

    /// When the gate passes regardless. The first film has no deadline while
    /// nobody is ready: nobody is held up, and it could not start.
    pub fn gate_deadline(&self) -> Option<Timestamp> {
        match self.phase {
            Phase::Waiting {
                deadline, starting, ..
            } => (!starting || self.anyone_ready()).then_some(deadline),
            _ => None,
        }
    }

    fn gate_members(&self) -> impl Iterator<Item = &Member> {
        self.members.values().filter(|m| {
            m.is_watching()
                && m.cant_play.is_none()
                && (m.gate == Gate::Normal
                    || (m.gate == Gate::Joining && self.waited_for.contains(&m.user_id)))
        })
    }

    /// Moves every gate member that is Normal and not ready to the gate that
    /// `to` gives it.
    fn demote_laggards(&mut self, to: impl Fn(&Member) -> Gate) {
        let rev = self.rev;
        let gates: Vec<(MemberId, Gate)> = self
            .gate_members()
            .filter(|m| m.gate == Gate::Normal && m.ready_rev != Some(rev))
            .map(|m| (m.id.clone(), to(m)))
            .collect();
        for (id, gate) in gates {
            if let Some(m) = self.members.get_mut(&id) {
                m.gate = gate;
            }
        }
    }

    fn prompt_ids(&self) -> Vec<UserId> {
        self.pending_prompt
            .iter()
            .map(|(user, _)| user.clone())
            .collect()
    }

    /// Whether the user watches and is still catching up.
    fn is_joining(members: &BTreeMap<MemberId, Member>, user: &str) -> bool {
        members
            .values()
            .any(|m| m.user_id == user && m.is_watching() && m.gate == Gate::Joining)
    }

    /// Drops prompt entries whose user left or is no longer Joining.
    fn prune_prompts(&mut self) {
        let members = &self.members;
        self.pending_prompt
            .retain(|(user, _)| Self::is_joining(members, user));
    }

    /// Opens the join prompt for a joiner while the room plays.
    fn add_prompt(&mut self, now: Timestamp, user: &str) {
        if self.phase == Phase::Playing && !self.pending_prompt.iter().any(|(u, _)| u == user) {
            self.pending_prompt
                .push((user.to_string(), Timestamp(now.0 + JOIN_PROMPT)));
        }
    }

    fn gate_satisfied(&self) -> bool {
        if self.is_starting() {
            return self.anyone_ready() && self.starters().into_iter().all(|m| self.is_ready(m));
        }
        self.gate_members().all(|m| m.ready_rev == Some(self.rev))
    }

    fn lead_ms(&self) -> i64 {
        // A solo watcher has nobody else to coordinate a future start instant with;
        // starting immediately avoids pausing and restarting the local player.
        if self.gate_members().count() <= 1 {
            return 0;
        }
        let max = self.gate_members().map(|m| ms(m.rtt)).max().unwrap_or(0);
        max.clamp(MIN_LEAD, MAX_LEAD)
    }

    fn gate_timeout_ms(&self) -> i64 {
        ms(self.settings.gate_timeout)
    }

    /// Bumps the rev. Ready members stay ready (at the new rev) when
    /// `keep_ready`, otherwise every ready flag is cleared.
    fn bump(&mut self, keep_ready: bool) {
        let old = self.rev;
        self.rev += 1;
        // Stalls belong to one stretch of play; a client still stalled
        // reports again.
        for m in self.members.values_mut() {
            m.stalled_since = None;
            m.stalled_pos = None;
        }
        for m in self.members.values_mut() {
            m.ready_rev = if keep_ready && m.ready_rev == Some(old) {
                Some(self.rev)
            } else {
                None
            };
        }
    }

    fn playable_watchers(&self) -> impl Iterator<Item = &Member> {
        self.members.values().filter(|m| m.can_show())
    }

    fn has_playable_watcher(&self) -> bool {
        self.playable_watchers().next().is_some()
    }

    /// The only member who watches and can play, if there is exactly one.
    /// The room follows it, and never sets it aside.
    fn sole_watcher(&self) -> Option<MemberId> {
        let mut watchers = self.playable_watchers();
        let only = watchers.next()?;
        watchers.next().is_none().then(|| only.id.clone())
    }

    /// Leaves Waiting: plays (with a lead) when `resume` and at least one
    /// watching member can play, else pauses.
    fn start_or_hold(&mut self, now: Timestamp, resume: bool) {
        if resume && self.has_playable_watcher() {
            self.phase = Phase::Playing;
            self.anchor = Timestamp(now.0 + self.lead_ms());
        } else {
            self.phase = Phase::Paused;
            self.anchor = now;
        }
        self.last_seek = None;
        self.waited_for.clear();
        self.changed_by = None;
        self.bump(true);
    }

    /// Leaves Ended for Paused (a seek back or a Play after the end). Up next is cancelled.
    fn leave_ended(&mut self) {
        self.phase = Phase::Paused;
        self.up_next = None;
        self.next_passes.clear();
    }

    fn pass_gate(&mut self, now: Timestamp) {
        if let Phase::Waiting { resume, .. } = self.phase {
            self.start_or_hold(now, resume);
        }
    }

    fn is_host(&self, member: &str) -> bool {
        self.members.get(member).is_some_and(|m| {
            m.user_id == self.host || self.acting_host.as_ref() == Some(&m.user_id)
        })
    }

    fn may_control(&self, member: &str) -> bool {
        self.settings.control != Control::Host || self.is_host(member)
    }

    fn controlled(&mut self, member: &str, f: impl FnOnce(&mut Room) -> Vec<Out>) -> Vec<Out> {
        if !self.may_control(member) {
            return vec![Out::Error {
                member: member.to_string(),
                code: "not_allowed",
            }];
        }
        f(self)
    }

    fn debounced(&self, now: Timestamp, member: &str, seen_rev: u64, play: bool) -> bool {
        match &self.last_toggle {
            Some(t) if t.play != play && now.0 - t.at.0 < TOGGLE_DEBOUNCE => {
                self.user_of(member).as_ref() != Some(&t.user) || seen_rev < t.rev_after
            }
            _ => false,
        }
    }

    fn record_toggle(&mut self, now: Timestamp, member: &str, play: bool) {
        let Some(user) = self.user_of(member) else {
            return;
        };
        self.last_toggle = Some(Toggle {
            at: now,
            user,
            rev_after: self.rev,
            play,
        });
    }

    // ---- rules ----

    #[allow(clippy::too_many_arguments)]
    fn join(
        &mut self,
        now: Timestamp,
        id: MemberId,
        user_id: UserId,
        name: String,
        caps: Caps,
        own_access: bool,
        via_code: bool,
    ) -> Vec<Out> {
        // A new connection can come before the loss of the old one is noticed.
        self.wait_for_return(now, &id);
        let returns = self.waits_for_return_of(&id);
        let was_member = self.is_member_user(&user_id);
        // A device of this user takes over the restored placeholder, which
        // never sent anything, and keeps its place in the join order.
        let placeholder = (id != restored_id(&user_id))
            .then(|| self.members.remove(&restored_id(&user_id)))
            .flatten()
            .map(|m| m.joined_at);
        // The user's other devices that are Away are dropped: the new device
        // stands for them. It keeps the user's place in the join order, and a
        // device that watched a moment ago makes it a quick return.
        let stale: Vec<Member> = self
            .devices(&user_id)
            .filter(|m| m.id != id && matches!(m.conn, Conn::Away { .. }))
            .cloned()
            .collect();
        for m in &stale {
            self.members.remove(&m.id);
        }
        let quiet = returns || stale.iter().any(|m| m.watched_until_lately(now));
        let place = stale
            .iter()
            .map(|m| m.joined_at)
            .chain(placeholder)
            .min()
            .unwrap_or(now);
        if via_code {
            self.invited.insert(user_id.clone());
        }
        // An idle room has nothing to catch up with: late-join rules start
        // with the first title. And a room that waited for this device follows
        // it.
        let entry_gate = if self.phase == Phase::Idle || returns {
            Gate::Normal
        } else {
            Gate::Joining
        };
        // The join prompt opens on `here`, when the device starts watching.
        match self.members.get_mut(&id) {
            Some(m) => {
                m.quiet_return = quiet || m.watched_until_lately(now);
                m.watching = false;
                m.conn = Conn::Connected;
                m.active_at = now;
                m.joined_at = m.joined_at.min(place);
                m.gate = entry_gate;
                m.ready_rev = None;
                m.name = name;
                m.caps = caps;
                m.own_access = own_access;
                m.stalled_since = None;
                m.stalled_pos = None;
            }
            None => {
                self.members.insert(
                    id.clone(),
                    Member {
                        id,
                        user_id,
                        name,
                        caps,
                        conn: Conn::Connected,
                        watching: false,
                        here_at: now,
                        active_at: now,
                        quiet_return: quiet,
                        rtt: Duration::ZERO,
                        gate: entry_gate,
                        ready_rev: None,
                        joined_at: place,
                        own_access,
                        cant_play: None,
                        stalled_since: None,
                        stalled_pos: None,
                        stall_counted: false,
                        long_stalls: Vec::new(),
                    },
                );
            }
        }
        if !was_member && self.up_next.take().is_some() {
            self.next_passes.clear();
            self.bump(true);
            return vec![Out::NeedNext];
        }
        Vec::new()
    }

    /// The device starts watching. During an Idle room or an active Waiting gate
    /// it joins the gate as Normal so everyone starting together waits for each
    /// other; during Playing/Paused/Ended it joins as a late joiner.
    ///
    /// An account has one place in the room, and this is the only code that
    /// gives it to a device. The last device that asks gets it: the one that
    /// had it stops watching and is told. An `auto` request does not take the
    /// place from a device that is connected and watches. Both devices change
    /// before the room looks at who watches, so a room that plays goes on.
    ///
    /// In a room that waits for its only watcher, `auto` from that device says
    /// that its player played on. Any other request finds the room paused.
    fn here(&mut self, now: Timestamp, id: &str, auto: bool) -> Vec<Out> {
        let Some(user) = self
            .members
            .get(id)
            .filter(|m| m.conn == Conn::Connected && !m.watching)
            .map(|m| m.user_id.clone())
        else {
            return Vec::new();
        };
        let returns = auto && self.waits_for_return_of(id);
        if !returns {
            self.stop_waiting(now);
        }
        let idle = self.phase == Phase::Idle;
        let waiting = matches!(self.phase, Phase::Waiting { .. });
        let holder = self
            .members
            .values_mut()
            .find(|m| m.user_id == user && m.watching);
        let mut outs = Vec::new();
        let mut moved = false;
        if let Some(holder) = holder {
            if holder.is_watching() {
                let loser = if auto { id } else { holder.id.as_str() };
                outs.push(Out::TakenOver {
                    member: loser.to_string(),
                });
                if auto {
                    return outs;
                }
            }
            moved = holder.watched_until_lately(now);
            holder.stop_watching();
        }
        let Some(m) = self.members.get_mut(id) else {
            return outs;
        };
        m.watching = true;
        m.here_at = now;
        m.active_at = now;
        if !auto {
            // A player the person opened tries the file again.
            m.cant_play = None;
        }
        let quiet = std::mem::take(&mut m.quiet_return) || moved;
        if idle {
            return outs;
        }
        m.gate = if waiting || returns {
            Gate::Normal
        } else {
            Gate::Joining
        };
        m.ready_rev = None;
        m.stalled_since = None;
        if !waiting && !quiet {
            self.add_prompt(now, &user);
        }
        if moved {
            self.presence_changed(now);
        }
        outs
    }

    /// The device stops watching; nothing waits for it any more.
    fn away(&mut self, now: Timestamp, id: &str) -> Vec<Out> {
        if self.waits_for_return_of(id) {
            self.stop_waiting(now);
        }
        let Some(m) = self.members.get_mut(id) else {
            return Vec::new();
        };
        m.quiet_return = false;
        if !m.watching {
            return Vec::new();
        }
        m.stop_watching();
        let user = m.user_id.clone();
        self.waited_for.retain(|u| *u != user);
        self.presence_changed(now);
        Vec::new()
    }

    /// The host stops the title for everyone: the room goes Idle and
    /// everything that belonged to the old item ends.
    fn clear_item(&mut self, now: Timestamp, by: &Author) -> Vec<Out> {
        if !self.is_host(&by.device) {
            return Self::error(&by.device, "not_allowed");
        }
        if self.phase == Phase::Idle {
            return Vec::new();
        }
        for m in self.members.values_mut() {
            m.gate = Gate::Normal;
            m.cant_play = None;
            m.stall_counted = false;
            m.long_stalls.clear();
        }
        self.item_id = None;
        self.file_id = None;
        self.duration_ms = 0;
        self.position_ms = 0;
        self.anchor = now;
        self.phase = Phase::Idle;
        self.pending_prompt.clear();
        self.waited_for.clear();
        self.up_next = None;
        self.next_passes.clear();
        self.pending_item = None;
        self.suggested.clear();
        self.passes.clear();
        self.last_seek = None;
        self.last_toggle = None;
        self.bump(false);
        self.changed_by = Some(by.clone());
        // An Idle room needs no access: waiting join requests are let in.
        let mut outs = Vec::new();
        for r in std::mem::take(&mut self.join_requests) {
            self.invited.insert(r.user_id.clone());
            outs.push(Out::JoinApproved { user_id: r.user_id });
        }
        outs
    }

    fn disconnect(&mut self, now: Timestamp, id: &str) -> Vec<Out> {
        self.wait_for_return(now, id);
        match self.members.get_mut(id) {
            Some(m) if m.conn == Conn::Connected => {
                m.conn = Conn::Away { since: now };
                m.stalled_since = None;
            }
            _ => return Vec::new(),
        }
        self.presence_changed(now);
        Vec::new()
    }

    fn ready(&mut self, now: Timestamp, id: &str, rev: u64, position_ms: i64) -> Vec<Out> {
        if rev != self.rev
            || (position_ms - self.position_ms).abs() > READY_TOLERANCE_MS
            || matches!(self.phase, Phase::Idle | Phase::Playing | Phase::Ended)
        {
            return Vec::new();
        }
        let current = self.rev;
        let first = !self.anyone_ready();
        let Some(m) = self.members.get_mut(id) else {
            return Vec::new();
        };
        m.ready_rev = Some(current);
        if m.gate == Gate::Joining {
            m.gate = Gate::Normal;
        }
        if let Phase::Waiting {
            deadline,
            starting: true,
            ..
        } = &mut self.phase
        {
            // From now on this person waits for the others.
            if first {
                *deadline = Timestamp(now.0 + START_WAIT);
            }
        }
        // A smaller waiting_on alone does not bump the rev, so in-flight
        // Readys stay valid.
        if matches!(self.phase, Phase::Waiting { .. }) && self.gate_satisfied() {
            self.pass_gate(now);
        }
        Vec::new()
    }

    fn transfer_acting(&mut self, sender: &str, target: &str) -> Vec<Out> {
        if self.acting_host.is_none() || self.acting_host != self.user_of(sender) {
            return Self::error(sender, "not_allowed");
        }
        if !self.devices(target).any(|m| self.qualifies(m)) {
            return Self::error(sender, "not_eligible");
        }
        if self.acting_host.as_deref() != Some(target) {
            self.acting_host = Some(target.to_string());
            self.bump(true);
        }
        Vec::new()
    }

    fn transfer(&mut self, sender: &str, target: &str) -> Vec<Out> {
        if !self.is_host_user(sender) {
            return Self::error(sender, "not_allowed");
        }
        if target == self.host || !self.devices(target).any(|m| m.own_access) {
            return Self::error(sender, "not_eligible");
        }
        self.host = target.to_string();
        self.acting_host = None;
        self.clear_stale_host_prompts();
        self.bump(true);
        Vec::new()
    }

    /// Clears title prompts that belonged to the previous host or cannot run
    /// under the new host.
    fn clear_stale_host_prompts(&mut self) {
        self.pending_item = None;
        if self
            .up_next
            .as_ref()
            .is_some_and(|u| u.at.is_none() || u.item.no_access.contains(&self.host))
        {
            self.up_next = None;
            self.next_passes.clear();
        }
    }

    fn kick(&mut self, now: Timestamp, sender: &str, target: &str) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        if !self.is_member_user(target) {
            return Self::error(sender, "not_eligible");
        }
        // The host is never removed: not by themselves, nor by the acting host.
        if target == self.host || self.user_of(sender).as_deref() == Some(target) {
            return Self::error(sender, "not_allowed");
        }
        self.invited.remove(target);
        self.removed.insert(target.to_string());
        self.remove_user(now, target);
        vec![Out::Removed {
            user_id: target.to_string(),
            reason: "kicked",
        }]
    }

    fn leave(&mut self, now: Timestamp, sender: &str) -> Vec<Out> {
        let Some(user) = self.members.get(sender).map(|m| m.user_id.clone()) else {
            return Vec::new();
        };
        self.user_leaves(now, &user)
    }

    /// The host ends the room. The acting host cannot.
    fn end(&mut self, sender: &str) -> Vec<Out> {
        if !self.is_host_user(sender) {
            return Self::error(sender, "not_allowed");
        }
        self.end_room("host_ended")
    }

    /// A user's members go, as on Leave: a host passes the role on.
    fn user_leaves(&mut self, now: Timestamp, user: &str) -> Vec<Out> {
        let user = user.to_string();
        if user != self.host {
            self.remove_user(now, &user);
            return Vec::new();
        }
        let successor = self
            .acting_host
            .clone()
            .filter(|a| self.is_member_user(a))
            .or_else(|| self.earliest_owner(true))
            .or_else(|| self.earliest_owner(false));
        self.members.retain(|_, m| m.user_id != user);
        self.acting_host = None;
        match successor {
            Some(next) => {
                self.host = next;
                self.clear_stale_host_prompts();
                self.bump(true);
                self.presence_changed(now);
                Vec::new()
            }
            None => {
                self.phase = Phase::Ended;
                self.bump(false);
                vec![Out::Ended { reason: "no_host" }]
            }
        }
    }

    /// The earliest-joined user with own access, other than the host,
    /// optionally only among connected users.
    fn earliest_owner(&self, connected_only: bool) -> Option<UserId> {
        self.people()
            .into_iter()
            .map(|p| p.place)
            .filter(|m| m.own_access && m.user_id != self.host)
            .find(|m| !connected_only || m.conn == Conn::Connected)
            .map(|m| m.user_id.clone())
    }

    fn member_users(&self) -> usize {
        self.people().len()
    }

    fn is_member_user(&self, user: &str) -> bool {
        self.devices(user).next().is_some()
    }

    /// The host removed the user, and has not invited them again.
    pub fn is_removed(&self, user: &str) -> bool {
        self.removed.contains(user)
    }

    /// What the transport layer should do with a join attempt. Pure.
    pub fn join_decision(&self, user_id: &str, own_access: bool, has_code: bool) -> JoinDecision {
        let member = self.is_member_user(user_id);
        if self.over {
            JoinDecision::Refuse
        } else if self.is_removed(user_id) {
            JoinDecision::Removed
        } else if !member && self.member_users() >= usize::from(self.settings.max_members) {
            JoinDecision::Full
        } else if self.item_id.is_some() && !own_access && !self.has_pass(user_id) {
            JoinDecision::NeedShare
        } else if self.settings.access != Access::Open
            && !self.invited.contains(user_id)
            && !member
            && !has_code
        {
            JoinDecision::NeedCode
        } else {
            JoinDecision::Allow
        }
    }

    /// What the lists of rooms are made from now.
    pub fn listing(&self) -> Listing {
        Listing {
            over: self.over,
            name: self.settings.name.clone(),
            host: self.host.clone(),
            access: self.settings.access,
            max_members: self.settings.max_members,
            item_id: self.item_id.clone(),
            invited: self.invited.clone(),
            removed: self.removed.clone(),
            members: self
                .member_views()
                .into_iter()
                .map(|m| (m.user_id, m.name))
                .collect(),
        }
    }

    /// How the room appears in `user_id`'s list, if it does. Pure.
    pub fn list_entry(&self, user_id: &str, own_access: bool) -> Option<ListEntry> {
        // A room with no title has nothing to watch: no access check.
        if self.over || self.is_removed(user_id) || (self.item_id.is_some() && !own_access) {
            return None;
        }
        let known = self.invited.contains(user_id) || self.is_member_user(user_id);
        let join = match self.settings.access {
            Access::Open => ListJoin::Open,
            Access::Hidden if !known => return None,
            _ if known => ListJoin::Invited,
            _ => ListJoin::Locked,
        };
        Some(ListEntry {
            join,
            full: self.member_users() >= usize::from(self.settings.max_members),
            show_title: join != ListJoin::Locked && self.item_id.is_some(),
        })
    }

    fn set_settings(&mut self, sender: &str, patch: SettingsPatch) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        let name = match &patch.name {
            Some(n) => match names::validate(n) {
                Ok(v) => Some(v),
                Err(_) => return Self::error(sender, "invalid"),
            },
            None => None,
        };
        if let Some(max) = patch.max_members {
            if !(2..=16).contains(&max) || usize::from(max) < self.member_users() {
                return Self::error(sender, "invalid");
            }
        }
        if let Some(t) = patch.gate_timeout {
            if t < Duration(3 * SECOND.0) || t > Duration(30 * SECOND.0) {
                return Self::error(sender, "invalid");
            }
        }
        if let Some(n) = name {
            self.settings.name = n;
        }
        if let Some(v) = patch.control {
            self.settings.control = v;
        }
        if let Some(v) = patch.stall_policy {
            self.settings.stall_policy = v;
        }
        if let Some(v) = patch.auto_next {
            self.settings.auto_next = v;
            if !v {
                self.up_next = None;
                self.next_passes.clear();
            }
        }
        if let Some(v) = patch.access {
            self.settings.access = v;
        }
        if let Some(v) = patch.max_members {
            self.settings.max_members = v;
        }
        if let Some(v) = patch.gate_timeout {
            self.settings.gate_timeout = v;
        }
        if let Some(v) = patch.queue_adds {
            self.settings.queue_adds = v;
        }
        self.bump(true);
        Vec::new()
    }

    /// The name to show for a user: a pending request's name, a member's, or
    /// the account id when the room knows neither.
    fn name_of(&self, user_id: &str) -> String {
        self.join_requests
            .iter()
            .find(|r| r.user_id == user_id)
            .map(|r| r.name.clone())
            .or_else(|| {
                self.members
                    .values()
                    .find(|m| m.user_id == user_id)
                    .map(|m| m.name.clone())
            })
            .unwrap_or_else(|| user_id.to_string())
    }

    fn invite(&mut self, sender: &str, user_ids: Vec<UserId>) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        self.let_in(user_ids);
        Vec::new()
    }

    /// The host asks for these users: a removed one may come back.
    fn let_in(&mut self, user_ids: Vec<UserId>) {
        for user in user_ids {
            self.removed.remove(&user);
            self.invited.insert(user);
        }
    }

    fn uninvite(&mut self, sender: &str, user: &str) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        self.invited.remove(user);
        Vec::new()
    }

    fn share(&mut self, sender: &str, user_ids: Vec<UserId>) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        self.passes.extend(user_ids.iter().cloned());
        self.let_in(user_ids);
        Vec::new()
    }

    fn join_request(&mut self, now: Timestamp, user_id: UserId, name: String) -> Vec<Out> {
        self.join_requests.retain(|r| r.user_id != user_id);
        self.join_requests.push(JoinRequest {
            user_id: user_id.clone(),
            name,
            expires: Timestamp(now.0 + JOIN_REQUEST_TTL),
        });
        let name = self.name_of(&user_id);
        vec![Out::SharePrompt {
            kind: "join",
            users: vec![NamedUser { user_id, name }],
            item_id: self.item_id.clone().unwrap_or_default(),
        }]
    }

    fn share_decision(&mut self, sender: &str, user_id: UserId, allow: bool) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        let before = self.join_requests.len();
        self.join_requests.retain(|r| r.user_id != user_id);
        if self.join_requests.len() == before {
            return Self::error(sender, "not_eligible");
        }
        if allow {
            self.invited.insert(user_id.clone());
            self.passes.insert(user_id.clone());
            vec![Out::JoinApproved { user_id }]
        } else {
            vec![Out::JoinDenied { user_id }]
        }
    }

    fn cant_play(&mut self, now: Timestamp, id: &str, reason: String) -> Vec<Out> {
        if let Some(m) = self.members.get_mut(id) {
            m.cant_play = Some(reason);
            m.stalled_since = None;
        }
        self.presence_changed(now);
        Vec::new()
    }

    /// Ends the room for everyone.
    fn end_room(&mut self, reason: &'static str) -> Vec<Out> {
        self.phase = Phase::Ended;
        self.up_next = None;
        self.bump(false);
        vec![Out::Ended { reason }]
    }

    fn access_changed(&mut self, now: Timestamp, user: &str, own_access: bool) -> Vec<Out> {
        if self.item_id.is_none() {
            return Vec::new();
        }
        let mut present = false;
        for m in self.members.values_mut().filter(|m| m.user_id == user) {
            m.own_access = own_access;
            present = true;
        }
        if own_access {
            return Vec::new();
        }
        if user == self.host {
            return self.end_room("host_no_access");
        }
        if !present {
            return Vec::new();
        }
        if self.has_pass(user) {
            if self.acting_host.as_deref() == Some(user) {
                // `update_acting` picks the next one right after this event.
                self.acting_host = None;
                self.bump(true);
            }
            return Vec::new();
        }
        self.remove_user(now, user);
        vec![Out::Removed {
            user_id: user.to_string(),
            reason: "access_revoked",
        }]
    }

    fn sharing_disabled(&mut self, now: Timestamp) -> Vec<Out> {
        let users: Vec<UserId> = self
            .passes
            .iter()
            .filter(|u| {
                self.members
                    .values()
                    .any(|m| &m.user_id == *u && !m.own_access)
            })
            .cloned()
            .collect();
        self.passes.clear();
        let mut outs = Vec::new();
        for user in users {
            self.remove_user(now, &user);
            outs.push(Out::Removed {
                user_id: user,
                reason: "sharing_off",
            });
        }
        outs
    }

    fn buffering(&mut self, now: Timestamp, id: &str, position_ms: i64) -> Vec<Out> {
        if self.phase != Phase::Playing {
            return Vec::new();
        }
        if self.waits_for_return_of(id) {
            self.lost = None; // the player says where it is
        }
        let ceiling = self.position_at(now);
        if let Some(m) = self.members.get_mut(id) {
            if m.gate == Gate::Normal && m.cant_play.is_none() && m.stalled_since.is_none() {
                m.stalled_since = Some(now);
                m.stalled_pos = Some(position_ms.clamp(0, ceiling));
                m.stall_counted = false;
            }
        }
        Vec::new()
    }

    /// Re-anchors the room timeline to the sole playable watching member so a
    /// user watching alone never drifts against an empty wall-clock room.
    fn report(&mut self, now: Timestamp, id: &str, position_ms: i64, at: Timestamp) -> Vec<Out> {
        if self.phase != Phase::Playing || at < self.anchor {
            return Vec::new();
        }
        if (at.0 - now.0).abs() > SOLO_REPORT_MAX_AGE_MS {
            return Vec::new();
        }
        let follows = self.sole_watcher().as_deref() == Some(id)
            && self.members.get(id).is_some_and(|m| m.gate == Gate::Normal);
        if !follows {
            return Vec::new();
        }
        self.lost = None; // the player says where it is
        let clamped = position_ms.clamp(0, self.duration_ms.max(0));
        if (clamped - self.position_at(at)).abs() <= SOLO_REANCHOR_TOLERANCE_MS {
            return Vec::new();
        }
        self.position_ms = clamped;
        self.anchor = at;
        Vec::new()
    }

    fn tick_stalls(&mut self, now: Timestamp) {
        if self.phase != Phase::Playing {
            return;
        }
        let policy = self.settings.stall_policy;
        let solo = self.sole_watcher().is_some();
        let mut pause = false;
        let mut solo_pause_pos: Option<i64> = None;
        for m in self.members.values_mut() {
            let due =
                m.stall_pending() && m.stalled_since.is_some_and(|t| now.0 - t.0 >= STALL_GRACE);
            if !due {
                continue;
            }
            m.stall_counted = true;
            m.long_stalls.retain(|t| now.0 - t.0 <= REPEAT_WINDOW);
            m.long_stalls.push(now);
            match policy {
                StallPolicy::Never => {}
                StallPolicy::Always => {
                    pause = true;
                    if solo {
                        solo_pause_pos = m.stalled_pos;
                    }
                }
                StallPolicy::PauseOnce if !solo && m.long_stalls.len() >= REPEAT_STALLS => {
                    m.gate = Gate::CatchUp;
                    m.stalled_since = None;
                    m.stalled_pos = None;
                }
                StallPolicy::PauseOnce => {
                    pause = true;
                    if solo {
                        solo_pause_pos = m.stalled_pos;
                    }
                }
            }
        }
        if pause {
            let position_ms = solo_pause_pos.unwrap_or_else(|| self.position_at(now));
            self.wait_at(now, position_ms);
        }
    }

    fn tick(&mut self, now: Timestamp) -> Vec<Out> {
        self.pending_prompt.retain(|(_, at)| now < *at);
        // No answer in time counts as Stop.
        if self.pending_item.as_ref().is_some_and(|p| now >= p.expires) {
            self.pending_item = None;
        }
        let mut outs = Vec::new();
        for r in self.join_requests.iter().filter(|r| now >= r.expires) {
            outs.push(Out::JoinDenied {
                user_id: r.user_id.clone(),
            });
        }
        self.join_requests.retain(|r| now < r.expires);
        if self.lost.as_ref().is_some_and(|lost| now >= lost.until) {
            self.stop_waiting(now);
        }
        if self.ends_at().is_some_and(|end| now >= end) {
            outs.extend(self.end_item(now));
            return outs;
        }
        self.tick_stalls(now);
        outs.extend(self.tick_gate(now));
        let due = self
            .up_next
            .as_ref()
            .is_some_and(|u| u.at.is_some_and(|at| now >= at));
        if self.phase == Phase::Ended && self.settings.auto_next && due {
            self.switch_item(now);
        }
        outs
    }

    /// The item reached its end: stop and ask for the next one.
    fn end_item(&mut self, now: Timestamp) -> Vec<Out> {
        self.phase = Phase::Ended;
        self.position_ms = self.duration_ms;
        self.anchor = now;
        self.last_seek = None;
        self.waited_for.clear();
        self.pending_item = None;
        self.changed_by = None;
        self.bump(false);
        vec![Out::NeedNext]
    }

    /// The next item is the head of the queue.
    fn next_queued(&mut self, now: Timestamp, entry: u64, item: NextItem) -> Vec<Out> {
        if !self.queue.iter().any(|e| e.id == entry) {
            return Vec::new();
        }
        self.advance_to(now, Some(item), Some(entry))
    }

    /// The next item is known: start its countdown, or ask the host to share
    /// it. `queue_entry` is the entry it came from. A queued title the host
    /// cannot watch goes out of the queue and the actor looks again.
    fn advance_to(
        &mut self,
        now: Timestamp,
        candidate: Option<NextItem>,
        queue_entry: Option<u64>,
    ) -> Vec<Out> {
        let Some(item) = candidate else {
            return Vec::new();
        };
        if self.phase != Phase::Ended || !self.settings.auto_next {
            return Vec::new();
        }
        if !item.host_has_access || item.no_access.contains(&self.host) {
            if let Some(id) = queue_entry {
                self.queue.retain(|e| e.id != id);
                return vec![Out::NeedNext];
            }
            if self.acting_host.is_some() {
                return Vec::new();
            }
            return vec![Out::Ended {
                reason: "host_no_access",
            }];
        }
        if item.no_access.is_empty() {
            self.up_next = Some(UpNext {
                item,
                at: Some(Timestamp(now.0 + UP_NEXT)),
                queue_entry,
            });
            self.bump(true);
            return Vec::new();
        }
        let out = Out::SharePrompt {
            kind: "next",
            users: item
                .no_access
                .iter()
                .map(|u| NamedUser {
                    user_id: u.clone(),
                    name: self.name_of(u),
                })
                .collect(),
            item_id: item.item_id.clone(),
        };
        self.up_next = Some(UpNext {
            item,
            at: None,
            queue_entry,
        });
        self.bump(true);
        vec![out]
    }

    // ---- queue ----

    /// What the room does when `member` sends `intent`, or the error code.
    /// The host and the acting host add anywhere. A member adds at the end
    /// under `anyone` and asks under `ask`; under `host` a member does
    /// neither.
    pub fn queue_route(
        &self,
        member: &str,
        intent: QueueIntent,
    ) -> Result<QueueRoute, &'static str> {
        if !self.members.contains_key(member) {
            return Err("not_allowed");
        }
        if self.is_host(member) {
            return Ok(match intent {
                QueueIntent::Add(at) => QueueRoute::Add(at),
                QueueIntent::Request => QueueRoute::Add(QueueAt::End),
            });
        }
        match (self.settings.queue_adds, intent) {
            (QueueAdds::Anyone, QueueIntent::Add(QueueAt::End) | QueueIntent::Request) => {
                Ok(QueueRoute::Add(QueueAt::End))
            }
            (QueueAdds::Ask, QueueIntent::Request) => Ok(QueueRoute::Request),
            _ => Err("not_allowed"),
        }
    }

    fn user_of(&self, member: &str) -> Option<UserId> {
        self.members.get(member).map(|m| m.user_id.clone())
    }

    fn queued(&self, item_id: &str) -> bool {
        self.queue.iter().any(|e| e.item_id == item_id)
    }

    /// A member adds a title or asks to.
    fn queue_add(&mut self, sender: &str, item_id: String, intent: QueueIntent) -> Vec<Out> {
        let route = match self.queue_route(sender, intent) {
            Ok(route) => route,
            Err(code) => return Self::error(sender, code),
        };
        let Some(user) = self.user_of(sender) else {
            return Self::error(sender, "not_allowed");
        };
        let result = match route {
            QueueRoute::Add(at) => self.push_entry(user, item_id, at),
            QueueRoute::Request => self.push_request(user, item_id),
        };
        match result {
            Ok(outs) => outs,
            Err(code) => Self::error(sender, code),
        }
    }

    /// Adds an entry; the title is no longer suggested. A room that has ended with nothing to play next starts on it.
    fn push_entry(
        &mut self,
        user: UserId,
        item_id: String,
        at: QueueAt,
    ) -> Result<Vec<Out>, &'static str> {
        if self.queued(&item_id) {
            return Err("already_queued");
        }
        if self.queue.len() >= QUEUE_MAX {
            return Err("queue_full");
        }
        let entry_item = item_id.clone();
        let entry = QueueEntry {
            id: self.next_entry_id,
            item_id,
            added_by: user,
        };
        self.next_entry_id += 1;
        match at {
            QueueAt::Next => self.queue.insert(0, entry),
            QueueAt::End => self.queue.push(entry),
        }
        self.suggested.retain(|s| s.item_id != entry_item);
        Ok(self.requeue_next())
    }

    /// After an add or a move in a room that waits at the end of a title: a countdown
    /// for a title that is no longer the queue's head (a suggestion, or an
    /// entry that a Play next or a move put behind another) gives way to the
    /// head, and a room with no countdown starts on the first title queued.
    fn requeue_next(&mut self) -> Vec<Out> {
        if self.phase != Phase::Ended || !self.settings.auto_next {
            return Vec::new();
        }
        let head = self.queue.first().map(|e| e.id);
        let replace = match &self.up_next {
            Some(u) => head.is_some() && u.queue_entry != head,
            None => self.queue.len() == 1,
        };
        if !replace {
            return Vec::new();
        }
        self.up_next = None;
        self.next_passes.clear();
        self.bump(true);
        vec![Out::NeedNext]
    }

    fn push_request(&mut self, user: UserId, item_id: String) -> Result<Vec<Out>, &'static str> {
        if self.queued(&item_id)
            || self
                .requests
                .iter()
                .any(|r| r.by == user && r.item_id == item_id)
        {
            return Err("already_queued");
        }
        if self.requests.len() >= REQUESTS_MAX
            || self.requests.iter().filter(|r| r.by == user).count() >= REQUESTS_PER_USER
        {
            return Err("too_many_requests");
        }
        self.requests.push(QueueRequest {
            id: self.next_request_id,
            item_id,
            by: user,
        });
        self.next_request_id += 1;
        Ok(Vec::new())
    }

    /// The host accepts a request (the title joins the queue at the end, as
    /// the asking user's) or declines it.
    fn request_answer(&mut self, _now: Timestamp, sender: &str, id: u64, accept: bool) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        let Some(pos) = self.requests.iter().position(|r| r.id == id) else {
            return Vec::new();
        };
        if !accept {
            self.requests.remove(pos);
            return Vec::new();
        }
        let request = self.requests[pos].clone();
        if self.queued(&request.item_id) {
            self.requests.remove(pos);
            return Vec::new();
        }
        match self.push_entry(request.by, request.item_id, QueueAt::End) {
            Ok(outs) => {
                self.requests.remove(pos);
                outs
            }
            Err(code) => Self::error(sender, code),
        }
    }

    /// The host takes any entry out; a member takes out their own. When the
    /// entry is the one the countdown runs for, the countdown ends and the
    /// room looks for the next title again.
    fn queue_remove(&mut self, sender: &str, id: u64) -> Vec<Out> {
        let Some(pos) = self.queue.iter().position(|e| e.id == id) else {
            return Vec::new();
        };
        let own = self.user_of(sender).as_deref() == Some(self.queue[pos].added_by.as_str());
        if !self.is_host(sender) && !own {
            return Self::error(sender, "not_allowed");
        }
        self.queue.remove(pos);
        if self
            .up_next
            .as_ref()
            .is_some_and(|u| u.queue_entry == Some(id))
        {
            self.up_next = None;
            self.next_passes.clear();
            self.bump(true);
            if self.phase == Phase::Ended {
                return vec![Out::NeedNext];
            }
        }
        Vec::new()
    }

    /// The host moves an entry to index `to` (the last place when too big).
    fn queue_move(&mut self, sender: &str, id: u64, to: usize) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        let Some(pos) = self.queue.iter().position(|e| e.id == id) else {
            return Vec::new();
        };
        let entry = self.queue.remove(pos);
        self.queue.insert(to.min(self.queue.len()), entry);
        self.requeue_next()
    }

    /// Drops the requests nobody can answer: those of a user who left, and
    /// all of them unless the setting is `ask`.
    fn prune_requests(&mut self) {
        if self.settings.queue_adds != QueueAdds::Ask {
            self.requests.clear();
            return;
        }
        let members = &self.members;
        self.requests
            .retain(|r| members.values().any(|m| m.user_id == r.by));
    }

    fn next_decision(&mut self, now: Timestamp, sender: &str, choice: NextChoice) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        if let Some(pending) = self.pending_item.take() {
            return self.item_decision(now, pending, choice);
        }
        let users = match &self.up_next {
            Some(UpNext { item, at: None, .. }) if self.phase == Phase::Ended => {
                item.no_access.clone()
            }
            _ => return Vec::new(),
        };
        let countdown = Some(Timestamp(now.0 + UP_NEXT));
        let mut outs = Vec::new();
        match choice {
            NextChoice::Stop => self.up_next = None,
            NextChoice::Share => {
                self.invited.extend(users.iter().cloned());
                self.next_passes.extend(users);
                if let Some(u) = &mut self.up_next {
                    u.at = countdown;
                }
            }
            NextChoice::Without => {
                if users.contains(&self.host) {
                    self.up_next = None;
                    self.next_passes.clear();
                } else {
                    for user in users {
                        self.remove_user(now, &user);
                        outs.push(Out::Removed {
                            user_id: user,
                            reason: "no_access",
                        });
                    }
                    if let Some(u) = &mut self.up_next {
                        u.at = countdown;
                    }
                }
            }
        }
        self.bump(true);
        outs
    }

    /// The host's answer about a title the room has not switched to yet.
    fn item_decision(
        &mut self,
        now: Timestamp,
        pending: PendingItem,
        choice: NextChoice,
    ) -> Vec<Out> {
        let PendingItem { item, by, .. } = pending;
        let mut outs = Vec::new();
        let mut passes = BTreeSet::new();
        match choice {
            NextChoice::Stop => return outs,
            NextChoice::Share => {
                self.invited.extend(item.no_access.iter().cloned());
                passes.extend(item.no_access.iter().cloned());
            }
            NextChoice::Without => {
                if item.no_access.contains(&self.host) {
                    return outs;
                }
                for user in &item.no_access {
                    self.remove_user(now, user);
                    outs.push(Out::Removed {
                        user_id: user.clone(),
                        reason: "no_access",
                    });
                }
            }
        }
        self.apply_item(now, by, item, passes);
        outs
    }

    /// A member asks to change the title.
    fn set_item(&mut self, now: Timestamp, sender: &str, item: NextItem) -> Vec<Out> {
        let Some(user_id) = self.user_of(sender) else {
            return Vec::new();
        };
        let by = Author {
            user_id,
            device: sender.to_string(),
        };
        if !self.is_host(sender) || !item.host_has_access || item.no_access.contains(&self.host) {
            return Self::error(sender, "not_allowed");
        }
        if self.phase != Phase::Idle
            && self.item_id.as_deref() == Some(item.item_id.as_str())
            && self.file_id.as_deref() == Some(item.file_id.as_str())
        {
            return Vec::new();
        }
        if item.no_access.is_empty() {
            self.apply_item(now, by, item, BTreeSet::new());
            return Vec::new();
        }
        if self.up_next.take().is_some() {
            self.next_passes.clear();
            self.bump(true);
        }
        let out = Out::SharePrompt {
            kind: "item",
            users: item
                .no_access
                .iter()
                .map(|u| NamedUser {
                    user_id: u.clone(),
                    name: self.name_of(u),
                })
                .collect(),
            item_id: item.item_id.clone(),
        };
        // The room keeps its current state while the host decides.
        self.pending_item = Some(PendingItem {
            item,
            by,
            expires: Timestamp(now.0 + ITEM_PROMPT),
        });
        vec![out]
    }

    /// The id of the title waiting for the host's answer.
    pub fn pending_item_id(&self) -> Option<&str> {
        self.pending_item.as_ref().map(|p| p.item.item_id.as_str())
    }

    /// Takes the pending title and its sender device so the actor can
    /// re-evaluate member access after a new user joins.
    pub fn take_pending_item(&mut self) -> Option<(MemberId, NextItem)> {
        self.pending_item.take().map(|p| (p.by.device, p.item))
    }

    /// Moves the room to `item` at its start position, in a gate that waits for every watching
    /// member. Resumes into playback when switching from an active/ended item
    /// (e.g. clicking Next episode), and holds paused when starting from
    /// Paused. The first film (from Idle, or in place of a first film that has
    /// not started) waits for everybody and then plays. The room's old passes end; `passes` are the users who get
    /// one for the new item.
    fn apply_item(&mut self, now: Timestamp, by: Author, item: NextItem, passes: BTreeSet<UserId>) {
        self.stop_waiting(now);
        let was_idle = self.phase == Phase::Idle;
        let starting = was_idle || self.is_starting();
        let resume = matches!(
            self.phase,
            Phase::Playing | Phase::Ended | Phase::Waiting { resume: true, .. }
        );
        for m in self.members.values_mut() {
            m.own_access = !item.no_access.contains(&m.user_id);
            m.cant_play = None;
            m.stall_counted = false;
            m.long_stalls.clear();
            // Everyone starting a new item together (CatchUp, Idle joiners, or
            // watching Joining members) enters the gate as Normal so the room
            // waits for all of them before playback starts.
            if m.gate == Gate::CatchUp || (m.gate == Gate::Joining && (was_idle || m.watching)) {
                m.gate = Gate::Normal;
            }
        }
        self.pending_item = None;
        self.pending_prompt.clear();
        self.up_next = None;
        self.next_passes.clear();
        self.suggested.clear();
        self.note_played(&item.item_id);
        // Play now on a queued title takes it out of the queue: the queue
        // holds what plays later, not what plays now.
        self.queue.retain(|e| e.item_id != item.item_id);
        self.item_id = Some(item.item_id);
        self.file_id = Some(item.file_id);
        self.duration_ms = item.duration_ms;
        self.passes = passes;
        self.position_ms = item.start_ms.clamp(0, item.duration_ms.max(0));
        self.anchor = now;
        self.phase = if starting {
            Self::start_gate(now)
        } else {
            Phase::Waiting {
                resume,
                deadline: Timestamp(now.0 + self.gate_timeout_ms()),
                starting: false,
            }
        };
        self.last_seek = None;
        self.last_toggle = None;
        self.waited_for.clear();
        self.bump(false);
        self.changed_by = Some(by);
    }

    fn next_now(&mut self, now: Timestamp) -> Vec<Out> {
        if self.phase == Phase::Ended && self.up_next.as_ref().is_some_and(|u| u.at.is_some()) {
            self.switch_item(now);
        }
        Vec::new()
    }

    fn cancel_next(&mut self) -> Vec<Out> {
        if self.phase == Phase::Ended && self.up_next.take().is_some() {
            self.bump(true);
        }
        Vec::new()
    }

    /// Moves the room to the up-next item, in a gate that resumes once every
    /// watching member is ready.
    fn switch_item(&mut self, now: Timestamp) {
        let Some(up) = self.up_next.take() else {
            return;
        };
        let item = up.item;
        if let Some(id) = up.queue_entry {
            self.queue.retain(|e| e.id != id);
        }
        self.suggested.clear();
        self.note_played(&item.item_id);
        for m in self.members.values_mut() {
            m.own_access = !item.no_access.contains(&m.user_id);
            m.cant_play = None;
            m.stall_counted = false;
            m.long_stalls.clear();
            if m.gate == Gate::CatchUp || (m.gate == Gate::Joining && m.watching) {
                m.gate = Gate::Normal;
            }
        }
        self.pending_item = None;
        self.pending_prompt.clear();
        self.item_id = Some(item.item_id);
        self.file_id = Some(item.file_id);
        self.duration_ms = item.duration_ms;
        self.passes = std::mem::take(&mut self.next_passes);
        self.position_ms = 0;
        self.anchor = now;
        self.phase = Phase::Waiting {
            resume: true,
            deadline: Timestamp(now.0 + self.gate_timeout_ms()),
            starting: false,
        };
        self.last_seek = None;
        self.last_toggle = None;
        self.waited_for.clear();
        self.changed_by = None;
        self.bump(false);
    }

    fn tick_gate(&mut self, now: Timestamp) -> Vec<Out> {
        let Phase::Waiting {
            resume, starting, ..
        } = self.phase
        else {
            return Vec::new();
        };
        if self.gate_deadline().is_none_or(|deadline| now < deadline) {
            return Vec::new();
        }
        if starting {
            // Those who are ready waited long enough. The others follow the
            // film as late joiners.
            self.demote_laggards(|_| Gate::Joining);
            self.pass_gate(now);
            return Vec::new();
        }
        let timeout = self.gate_timeout_ms();
        // The deadline lets the others go on. Alone there are none, and a
        // start would only skip what the member has not seen: wait on.
        if self.sole_watcher().is_some() && !self.gate_satisfied() {
            self.phase = Phase::Waiting {
                resume,
                deadline: Timestamp(now.0 + timeout),
                starting: false,
            };
            return Vec::new();
        }
        // Only a member who had the whole timeout is too slow. One who came
        // while the gate ran goes on as a late joiner.
        self.demote_laggards(|m| {
            if now.0 - m.here_at.0 < timeout {
                Gate::Joining
            } else {
                Gate::CatchUp
            }
        });
        self.pass_gate(now);
        Vec::new()
    }

    fn in_sync(&mut self, id: &str, position_ms: i64, at: Timestamp) -> Vec<Out> {
        if self.phase != Phase::Playing {
            return Vec::new();
        }
        let expected = self.position_at(at);
        let Some(m) = self.members.get_mut(id) else {
            return Vec::new();
        };
        if m.gate != Gate::Joining && m.cant_play.is_none() {
            return Vec::new();
        }
        if (position_ms - expected).abs() <= READY_TOLERANCE_MS {
            m.gate = Gate::Normal;
            m.cant_play = None;
            Vec::new()
        } else {
            vec![Out::Resync {
                member: id.to_string(),
            }]
        }
    }

    /// The stream of the device opens again: a new quality, or the old stream
    /// was lost. Others who watch do not wait for it, and it catches up with
    /// them. Alone the room waits for its player, at the place where that one
    /// stopped: the room would else play what nobody sees.
    fn restarting(&mut self, now: Timestamp, id: &str) -> Vec<Out> {
        let lost = self.lost.take_if(|lost| lost.device == id);
        let mut stood = None;
        if let Some(m) = self.members.get_mut(id) {
            stood = m.stalled_pos.take();
            m.cant_play = None;
            m.ready_rev = None;
            m.stalled_since = None;
        }
        let alone = self.sole_watcher().as_deref() == Some(id);
        // The first film waits for this device all the same.
        let gate = if self.is_starting() || alone {
            Gate::Normal
        } else {
            Gate::Joining
        };
        if let Some(m) = self.members.get_mut(id) {
            m.gate = gate;
        }
        if alone && self.phase == Phase::Playing {
            let place = lost.map(|lost| lost.position_ms).or(stood);
            self.wait_at(now, place.unwrap_or_else(|| self.position_at(now)));
        }
        if matches!(self.phase, Phase::Waiting { .. }) && self.gate_satisfied() {
            self.pass_gate(now);
        }
        Vec::new()
    }

    fn wait_for(&mut self, now: Timestamp, sender: &str, target: &str) -> Vec<Out> {
        if !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        let eligible = self.phase == Phase::Playing
            && self.pending_prompt.iter().any(|(user, _)| user == target)
            && Self::is_joining(&self.members, target);
        if !eligible {
            return Self::error(sender, "not_eligible");
        }
        self.position_ms = self.position_at(now);
        self.phase = Phase::Waiting {
            resume: true,
            deadline: Timestamp(now.0 + JOIN_WAIT_TIMEOUT),
            starting: false,
        };
        self.anchor = now;
        self.last_seek = None;
        self.bump(false);
        self.waited_for.push(target.to_string());
        self.pending_prompt.retain(|(user, _)| user != target);
        Vec::new()
    }

    /// Ends the wait: the host at any time, and before the first film anyone
    /// who may press Play. The first film then plays, also when somebody
    /// paused the wait.
    fn resume_now(&mut self, now: Timestamp, sender: &str) -> Vec<Out> {
        let starting = self.is_starting();
        let may_play = starting && self.settings.control == Control::Everyone;
        if !may_play && !self.is_host(sender) {
            return Self::error(sender, "not_allowed");
        }
        let Phase::Waiting { resume, .. } = self.phase else {
            return Vec::new();
        };
        if starting && !self.has_playable_watcher() {
            return Vec::new();
        }
        self.demote_laggards(|_| Gate::Joining);
        self.start_or_hold(now, resume || starting);
        Vec::new()
    }

    fn play(&mut self, now: Timestamp, member: &str, seen_rev: u64) -> Vec<Out> {
        let timeout = self.gate_timeout_ms();
        if self.phase == Phase::Ended {
            if self.debounced(now, member, seen_rev, true) {
                return vec![Out::Resync {
                    member: member.to_string(),
                }];
            }
            if !self.has_playable_watcher() {
                return Vec::new();
            }
            // Play after the end starts the title again from the start, as a player does.
            self.leave_ended();
            self.position_ms = 0;
            self.anchor = now;
        }
        match self.phase {
            Phase::Playing | Phase::Ended | Phase::Waiting { resume: true, .. } => {
                return Vec::new()
            }
            _ => {}
        }
        if self.debounced(now, member, seen_rev, true) {
            return vec![Out::Resync {
                member: member.to_string(),
            }];
        }
        if !self.has_playable_watcher() {
            return Vec::new();
        }
        match self.phase {
            Phase::Waiting {
                resume: false,
                deadline,
                starting,
            } => {
                self.phase = Phase::Waiting {
                    resume: true,
                    deadline,
                    starting,
                };
                if self.gate_satisfied() {
                    self.pass_gate(now);
                } else {
                    self.bump(true);
                }
            }
            Phase::Paused => {
                if self.gate_satisfied() {
                    self.start_or_hold(now, true);
                } else {
                    self.phase = Phase::Waiting {
                        resume: true,
                        deadline: Timestamp(now.0 + timeout),
                        starting: false,
                    };
                    self.last_seek = None;
                    self.bump(true);
                }
            }
            _ => return Vec::new(),
        }
        self.record_toggle(now, member, true);
        Vec::new()
    }

    fn pause(&mut self, now: Timestamp, member: &str, seen_rev: u64) -> Vec<Out> {
        match self.phase {
            Phase::Paused | Phase::Ended | Phase::Waiting { resume: false, .. } => {
                return Vec::new()
            }
            _ => {}
        }
        if self.debounced(now, member, seen_rev, false) {
            return vec![Out::Resync {
                member: member.to_string(),
            }];
        }
        match self.phase {
            Phase::Playing => {
                self.position_ms = self.position_at(now);
                self.phase = Phase::Paused;
                self.anchor = now;
                self.last_seek = None;
                self.bump(false);
            }
            Phase::Waiting {
                deadline, starting, ..
            } => {
                self.phase = Phase::Waiting {
                    resume: false,
                    deadline,
                    starting,
                };
                self.bump(true);
            }
            _ => return Vec::new(),
        }
        self.record_toggle(now, member, false);
        Vec::new()
    }

    fn seek(&mut self, now: Timestamp, position_ms: i64) -> Vec<Out> {
        let target = position_ms.clamp(0, self.duration_ms.max(0));
        if target >= self.duration_ms - END_EPSILON_MS {
            if self.phase == Phase::Ended {
                return Vec::new();
            }
            return self.end_item(now);
        }
        if self.phase == Phase::Ended {
            // A seek back after the end: the room waits at the target, paused.
            self.leave_ended();
        }
        let merge = matches!(self.phase, Phase::Waiting { .. })
            && self
                .last_seek
                .is_some_and(|at| now.0 - at.0 < SEEK_DEBOUNCE);
        if !merge {
            let resume = matches!(
                self.phase,
                Phase::Playing | Phase::Waiting { resume: true, .. }
            );
            self.phase = Phase::Waiting {
                resume,
                deadline: Timestamp(now.0 + self.gate_timeout_ms()),
                starting: self.is_starting(),
            };
            self.last_seek = Some(now);
        }
        self.position_ms = target;
        self.anchor = now;
        self.bump(false);
        Vec::new()
    }
}

#[cfg(test)]
mod tests;
