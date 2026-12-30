------------------------ MODULE WatchPartyPlace -------------------------
(***************************************************************************)
(* One place for an account in a Watch Party room: two pages (or devices)  *)
(* of one person and the frames between them and moss.                     *)
(*                                                                         *)
(* Models                                                                  *)
(*  - crates/playback/src/watch_party/room.rs: Room::here (take, auto),    *)
(*    Room::away, Room::disconnect, Room::join (a device that returns),    *)
(*    Room::ready, the gate over watching devices, Room::presence_changed, *)
(*    Command::is_from_player, Room::clear_item, Room::stop_waiting;       *)
(*  - kow/apps/app/src/watch-party/presence.ts (useRoomPresence),          *)
(*    PlayerHost.tsx (the close on a take-over, `asked`), session.tsx      *)
(*    (claim, release), WatchPartyBridge.tsx (the next title).             *)
(*                                                                         *)
(* Frames of one socket arrive in order. A drop of the socket loses what   *)
(* is on its way in both directions. "other" is another member; it watches *)
(* from the start or never does.                                           *)
(*                                                                         *)
(* The constants are the rules. FALSE is a broken variant: an invariant    *)
(* must fail (WatchPartyPlace*.cfg).                                       *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Evicts,         \* a `here` that gets the place stops the device that had it
    AutoYields,     \* a page that says `here` by itself marks it, and it takes no place
    Atomic,         \* the old device stops and the new one starts before the room looks at who watches
    LoserKeepsRoom, \* a page that lost the place sends `away` at the close, not the host's `clear_item`
    ChecksPlace     \* frames of a player count only from a device that watches

Pages == {"a", "b"}
MaxActs == 4        \* acts of the person
MaxFaults == 2      \* drops, next titles, a room pause or seek
MaxBox == 3

VARIABLES
    otherWatches,   \* BOOLEAN, fixed
    phase,          \* "playing" | "waiting" | "paused" | "idle"
    linked,         \* [Pages -> BOOLEAN] the socket is open
    watching,       \* [Pages -> BOOLEAN] Member.watching (stays set while the device is Away)
    ready,          \* subset of Pages \cup {"other"}: ready in this gate
    up,             \* [Pages -> Seq(frame)] on the way to moss
    down,           \* [Pages -> Seq(frame)] on the way to the page
    player,         \* [Pages -> BOOLEAN] the room's player is open: a stream runs
    moved,          \* BOOLEAN: a change of device paused the room or started a gate
    stolen,         \* BOOLEAN: a device lost the place to a page the person did not touch
    cleared,        \* BOOLEAN: a page that had lost the place cleared the title
    ghostReady,     \* BOOLEAN: a gate passed on the word of a device that does not watch
    acts, faults

vars == <<otherWatches, phase, linked, watching, ready, up, down, player,
          moved, stolen, cleared, ghostReady, acts, faults>>

\* Member::is_watching
Watches(p) == linked[p] /\ watching[p]
WatcherSet(w, l) == {p \in Pages : w[p] /\ l[p]} \cup (IF otherWatches THEN {"other"} ELSE {})
Watchers == WatcherSet(watching, linked)

Init ==
    /\ otherWatches \in BOOLEAN
    /\ phase = "playing"
    /\ linked = [p \in Pages |-> TRUE]
    /\ watching = [p \in Pages |-> p = "a"]
    /\ ready = {}
    /\ up = [p \in Pages |-> <<>>]
    /\ down = [p \in Pages |-> <<>>]
    /\ player = [p \in Pages |-> p = "a"]
    /\ moved = FALSE
    /\ stolen = FALSE
    /\ cleared = FALSE
    /\ ghostReady = FALSE
    /\ acts = 0
    /\ faults = 0

\* `why` is not on the wire: "person" asked for it, the page did it "self", or the page "lost" the place.
Frame(t, auto, why) == [t |-> t, auto |-> auto, why |-> why]
\* Bounds what a page starts by itself or the person does. What is on its way is always read.
Free(p) == Len(up[p]) < MaxBox
SendTo(p, f) == up' = [up EXCEPT ![p] = IF linked[p] THEN Append(@, f) ELSE @]

\* ---- The person and the pages ----

\* Watch here, Join, Play: the player opens and says `here` (presence.ts, its first `here`).
Open(p) ==
    /\ acts < MaxActs /\ acts' = acts + 1
    /\ ~player[p] /\ phase # "idle" /\ Free(p)
    /\ player' = [player EXCEPT ![p] = TRUE]
    /\ SendTo(p, Frame("here", FALSE, "person"))
    /\ UNCHANGED <<otherWatches, phase, linked, watching, ready, down, moved, stolen, cleared, ghostReady, faults>>

\* The page opens the player without the person: a reload on the player page, the stage of the Watch Party page.
OpenByItself(p) ==
    /\ faults < MaxFaults /\ faults' = faults + 1
    /\ ~player[p] /\ phase # "idle" /\ Free(p)
    /\ player' = [player EXCEPT ![p] = TRUE]
    /\ SendTo(p, Frame("here", AutoYields, "self"))
    /\ UNCHANGED <<otherWatches, phase, linked, watching, ready, down, moved, stolen, cleared, ghostReady, acts>>

\* The person closes the player. The account is the host: its Stop clears the title for everyone.
Stop(p) ==
    /\ acts < MaxActs /\ acts' = acts + 1
    /\ player[p] /\ Free(p)
    /\ player' = [player EXCEPT ![p] = FALSE]
    /\ SendTo(p, Frame("clear_item", FALSE, "person"))
    /\ UNCHANGED <<otherWatches, phase, linked, watching, ready, down, moved, stolen, cleared, ghostReady, faults>>

\* A player that is open answers the gate (driver.ts). It may not know yet that it lost the place.
SayReady(p) ==
    /\ player[p] /\ phase = "waiting" /\ linked[p] /\ Free(p)
    /\ ~\E i \in 1..Len(up[p]) : up[p][i].t = "ready"
    /\ (p \notin ready)
    /\ ChecksPlace => watching[p] \/ up[p] # <<>> \/ down[p] # <<>> \* a refused frame changes nothing: no need to repeat it
    /\ SendTo(p, Frame("ready", FALSE, "self"))
    /\ UNCHANGED <<otherWatches, phase, linked, watching, ready, down, player, moved, stolen, cleared, ghostReady, acts, faults>>

\* PlayerHost giveUp: the player closes, and presence.ts says `away` (or, in the broken variant, the host's `clear_item`).
\* A room with no title closes the player of the title it had, and that close says `away`.
PageReads(p) ==
    /\ down[p] # <<>>
    /\ down' = [down EXCEPT ![p] = Tail(@)]
    /\ IF player[p]
       THEN /\ player' = [player EXCEPT ![p] = FALSE]
            /\ SendTo(p, IF Head(down[p]) = "taken_over" /\ ~LoserKeepsRoom
                         THEN Frame("clear_item", FALSE, "lost") ELSE Frame("away", FALSE, "self"))
       ELSE UNCHANGED <<player, up>>
    /\ UNCHANGED <<otherWatches, phase, linked, watching, ready, moved, stolen, cleared, ghostReady, acts, faults>>

\* ---- The network ----

\* Room::disconnect: the device is Away, and `watching` stays set for a quick return. A room that nobody watches now
\* plays on until StopWaiting.
Drop(p) ==
    /\ faults < MaxFaults /\ faults' = faults + 1
    /\ linked[p]
    /\ linked' = [linked EXCEPT ![p] = FALSE]
    /\ up' = [up EXCEPT ![p] = <<>>]
    /\ down' = [down EXCEPT ![p] = <<>>]
    /\ phase' = IF phase = "waiting" /\ WatcherSet(watching, linked') # {} /\ WatcherSet(watching, linked') \subseteq ready THEN "playing"
                ELSE phase
    /\ UNCHANGED <<otherWatches, watching, ready, player, moved, stolen, cleared, ghostReady, acts>>

\* Room::stop_waiting: the time is over or somebody did something. Here it may come at any moment; WatchPartyReturn has
\* the rules.
StopWaiting ==
    /\ phase = "playing" /\ Watchers = {}
    /\ phase' = "paused"
    /\ UNCHANGED <<otherWatches, linked, watching, ready, up, down, player, moved, stolen, cleared, ghostReady, acts, faults>>

\* Room::join of a device that was Away: it does not watch. Its open player says `here` again, by itself. In a room with
\* no title the page closes the player.
Return(p) ==
    /\ ~linked[p]
    /\ linked' = [linked EXCEPT ![p] = TRUE]
    /\ watching' = [watching EXCEPT ![p] = FALSE]
    /\ ready' = ready \ {p}
    /\ player' = [player EXCEPT ![p] = @ /\ phase # "idle"]
    /\ up' = [up EXCEPT ![p] = IF player'[p] THEN <<Frame("here", AutoYields, "self")>> ELSE <<>>]
    /\ UNCHANGED <<otherWatches, phase, down, moved, stolen, cleared, ghostReady, acts, faults>>

\* ---- moss ----

Other(p) == CHOOSE q \in Pages : q # p

\* Room::presence_changed after a change of who watches.
After(w, r) ==
    IF phase = "playing" /\ WatcherSet(w, linked) = {} THEN "paused"
    ELSE IF phase = "waiting" /\ WatcherSet(w, linked) # {} /\ WatcherSet(w, linked) \subseteq r THEN "playing"
    ELSE phase

ReadHere(p, f) ==
    LET q == Other(p)
        refused == f.auto /\ Watches(q)
        w == [watching EXCEPT ![p] = TRUE, ![q] = IF Evicts THEN FALSE ELSE @]
        r == ready \ {p, q}
        \* Not atomic: the old device stops first, and the room sees nobody.
        between == [watching EXCEPT ![q] = FALSE]
        paused == ~Atomic /\ Evicts /\ Watches(q) /\ phase = "playing" /\ WatcherSet(between, linked) = {}
    IN IF watching[p] THEN UNCHANGED <<watching, ready, down, phase, moved, stolen>>
       ELSE IF refused
       THEN /\ down' = [down EXCEPT ![p] = Append(@, "taken_over")]
            /\ UNCHANGED <<watching, ready, phase, moved, stolen>>
       ELSE /\ watching' = w
            /\ ready' = r
            /\ down' = [down EXCEPT ![q] = IF Evicts /\ Watches(q) THEN Append(@, "taken_over") ELSE @]
            /\ phase' = IF paused THEN "paused" ELSE After(w, r)
            /\ moved' = (moved \/ (Watches(q) /\ phase' # phase /\ phase' = "paused"))
            /\ stolen' = (stolen \/ (Watches(q) /\ f.why # "person"))

MossReads(p) ==
    /\ linked[p] /\ up[p] # <<>>
    /\ LET f == Head(up[p])
       IN /\ up' = [up EXCEPT ![p] = Tail(@)]
          /\ CASE f.t = "here" ->
                  ReadHere(p, f) /\ UNCHANGED <<cleared, ghostReady>>
               [] f.t = "away" ->
                  /\ watching' = [watching EXCEPT ![p] = FALSE]
                  /\ ready' = ready \ {p}
                  /\ phase' = After(watching', ready')
                  /\ UNCHANGED <<down, moved, stolen, cleared, ghostReady>>
               [] f.t = "clear_item" ->
                  /\ phase' = "idle"
                  /\ cleared' = (cleared \/ f.why = "lost")
                  /\ down' = [q \in Pages |-> IF linked[q] THEN Append(down[q], "idle") ELSE down[q]]
                  /\ UNCHANGED <<watching, ready, moved, stolen, ghostReady>>
               [] f.t = "ready" ->
                  LET counts == phase = "waiting" /\ (~ChecksPlace \/ watching[p])
                      r == IF counts THEN ready \cup {p} ELSE ready
                  IN /\ ready' = r
                     /\ phase' = After(watching, r)
                     /\ ghostReady' = (ghostReady \/ (counts /\ ~watching[p]))
                     /\ UNCHANGED <<watching, down, moved, stolen, cleared>>
    /\ UNCHANGED <<otherWatches, linked, player, acts, faults>>

\* A seek or the next title: a gate over everyone who watches now.
Gate ==
    /\ faults < MaxFaults /\ faults' = faults + 1
    /\ phase = "playing"
    /\ phase' = "waiting"
    /\ ready' = {}
    /\ UNCHANGED <<otherWatches, linked, watching, up, down, player, moved, stolen, cleared, ghostReady, acts>>

OtherReady ==
    /\ phase = "waiting" /\ otherWatches /\ "other" \notin ready
    /\ ready' = ready \cup {"other"}
    /\ phase' = After(watching, ready')
    /\ UNCHANGED <<otherWatches, linked, watching, up, down, player, moved, stolen, cleared, ghostReady, acts, faults>>

Next ==
    \/ \E p \in Pages : PageReads(p) \/ Return(p) \/ MossReads(p) \/ SayReady(p)
    \/ OtherReady \/ StopWaiting
    \/ \E p \in Pages : Open(p) \/ OpenByItself(p) \/ Stop(p) \/ Drop(p)
    \/ Gate

\* Frames on their way arrive, on each socket, and a dropped socket opens again.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A p \in Pages : WF_vars(PageReads(p)) /\ WF_vars(MossReads(p)) /\ WF_vars(Return(p))

\* ---- Properties ----

TypeOK ==
    /\ phase \in {"playing", "waiting", "paused", "idle"}
    /\ ready \subseteq Pages \cup {"other"}
    /\ up \in [Pages -> Seq([t : {"here", "away", "ready", "clear_item"}, auto : BOOLEAN, why : {"person", "self", "lost"}])]
    /\ down \in [Pages -> Seq({"taken_over", "idle"})]

\* 1. An account watches on one device (also counting a device that is Away).
OnePlace == ~(watching["a"] /\ watching["b"])

\* 2. A change of device never pauses the room.
MoveKeepsRoom == ~moved

\* 3. Only the person moves the place: never a reconnect, a reload or the next title.
OnlyThePersonMoves == ~stolen

\* 4. A page that lost the place never clears the title for everyone.
LoserNeverClears == ~cleared

\* 5. No gate passes on the word of a device that does not watch.
ReadyOnlyFromWatcher == ~ghostReady

\* 6. When every frame arrived: a page that plays the room's title has the place. So one account has one stream.
Quiet == \A p \in Pages : linked[p] /\ up[p] = <<>> /\ down[p] = <<>>
OneStreamAtRest == (Quiet /\ phase # "idle") => \A p \in Pages : player[p] => watching[p]

\* 7. And a device with the place has a player: no gate waits for a page that shows nothing.
NoGhostAtRest == (Quiet /\ phase # "idle") => \A p \in Pages : watching[p] => player[p]

\* 8. The pages do not fight: after the last act and the last fault the frames end.
Settles == <>[]Quiet

=============================================================================
