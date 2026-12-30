------------------------- MODULE WatchPartyPress -------------------------
(***************************************************************************)
(* The person's play or pause in the web player while the line to the room *)
(* is gone, or dead: open, and nothing arrives any more.                   *)
(*                                                                         *)
(* The last press counts at once on this device. The room hears it after   *)
(* the return, when it has the device back in its place, unless somebody   *)
(* else has changed the room meanwhile. A pause of the room itself names   *)
(* nobody and is no such change, and neither is the host's role that goes  *)
(* to somebody else and comes back.                                        *)
(*                                                                         *)
(* Models kow/apps/app/src/watch-party/press.ts (`stillCounts`,            *)
(* `untouched`),                                                           *)
(* driver.ts (`tell`, `isHeld`, `keepPress`, `endHold`, `handle` for a     *)
(* welcome and a state) and socket.ts (`unheard`, `ask`, `listen`,         *)
(* `lost`). A message on a line that is up arrives at once. One on a dead  *)
(* line is lost, or arrives late, when the line is already given up.       *)
(* Positions, seeks and the 2 s hold are not modelled.                     *)
(***************************************************************************)
EXTENDS Integers

CONSTANT Fault, MaxSteps

None == [play |-> "none", rev |-> 0, film |-> 0, sent |-> FALSE]

VARIABLES
    line,     \* "up", "dead" or "down"
    placed,   \* the members since the last welcome show this device
    room,     \* moss: [rev, plays, by, film]. `film` counts the changes of the film alone
    view,     \* what this device knows of it
    el,       \* the element plays
    press,    \* [play, rev, film, sent]: the room as the person saw it
    pipe,     \* the press on the dead line
    wish,     \* the person's last press, while it must come true
    undone,   \* a press undid what somebody else did after it
    heard,    \* how often the room changed for the last press
    steps

vars == <<line, placed, room, view, el, press, pipe, wish, undone, heard, steps>>

Word(b) == IF b THEN "play" ELSE "pause"

Init ==
    /\ line = "up" /\ placed = TRUE
    /\ \E p \in BOOLEAN : room = [rev |-> 1, plays |-> p, by |-> "none", film |-> 1] /\ el = p
    /\ view = room /\ press = None /\ pipe = None
    /\ wish = "none" /\ undone = FALSE /\ heard = 0 /\ steps = 0

Step == steps < MaxSteps /\ steps' = steps + 1

\* Room::play and Room::pause: a command that saw an older room is refused, and one that changes nothing does nothing.
Takes(p) == p.rev = room.rev /\ Word(room.plays) # p.play
After(p) == IF Takes(p) THEN [rev |-> room.rev + 1, plays |-> p.play = "play", by |-> "me", film |-> room.film + 1] ELSE room

\* press.ts
Counts(p, next) ==
    /\ p.play # "none" /\ Word(next.plays) # p.play
    /\ \/ Fault = "over_others"
       \/ next.rev = p.rev
       \/ next.film = p.film
       \/ next.rev = p.rev + 1 /\ next.by # "other"

\* Somebody else has changed the room, and this device does not know: its press was for the room before that.
Unseen == room.film > view.film + 1 \/ (room.film = view.film + 1 /\ (room.by = "other" \/ room.rev > view.rev + 1))

Press ==
    /\ Step
    /\ LET p == [play |-> Word(~el), rev |-> view.rev, film |-> view.film, sent |-> line # "down"] IN
       /\ el' = ~el /\ wish' = IF Unseen THEN "none" ELSE p.play
       /\ IF line = "up" /\ placed
          THEN /\ room' = After(p) /\ view' = room' /\ press' = None /\ pipe' = pipe
               /\ heard' = IF Takes(p) THEN 1 ELSE 0
          ELSE /\ press' = IF Fault = "lost" \/ (Fault = "dead_is_heard" /\ line = "dead") THEN None ELSE [p EXCEPT !.sent = line = "dead"]
               /\ pipe' = IF line = "dead" THEN p ELSE pipe
               /\ heard' = 0 /\ UNCHANGED <<room, view>>
    /\ UNCHANGED <<line, placed, undone>>

Cut ==
    /\ Step /\ line = "up"
    /\ \E l \in {"dead", "down"} : line' = l
    /\ UNCHANGED <<placed, room, view, el, press, pipe, wish, undone, heard>>

\* WatchPartySocket.listen: silent for DEAD_AFTER_MS after a press, or the browser closes it.
GiveUp ==
    /\ Step /\ line = "dead" /\ line' = "down"
    /\ UNCHANGED <<placed, room, view, el, press, pipe, wish, undone, heard>>

\* The bytes of the dead line arrive after all, before the new connection.
Late ==
    /\ Step /\ line = "down" /\ pipe # None
    /\ room' = After(pipe) /\ pipe' = None
    /\ heard' = IF Takes(pipe) /\ pipe.play = wish THEN heard + 1 ELSE heard
    /\ UNCHANGED <<line, placed, view, el, press, wish, undone>>

\* Somebody else plays or pauses. On a line that is up the state arrives at once, and what the person wished is over.
Other ==
    /\ Step
    /\ room' = [rev |-> room.rev + 1, plays |-> ~room.plays, by |-> "other", film |-> room.film + 1]
    /\ wish' = "none"
    /\ IF line = "up"
       THEN view' = room' /\ press' = IF Counts(press, room') THEN press ELSE None
       ELSE UNCHANGED <<view, press>>
    /\ UNCHANGED <<line, placed, el, pipe, undone, heard>>

\* Room::update_acting: the host has no line, and somebody else has the role until the return. Together with a change
\* of the film these are two changes, and the device cannot tell who made them: it drops the press. That is a known limit.
HandOff ==
    /\ Step /\ line # "up" /\ room' = [room EXCEPT !.rev = room.rev + 1]
    /\ wish' = IF room.film # view.film THEN "none" ELSE wish
    /\ UNCHANGED <<line, placed, view, el, press, pipe, undone, heard>>

\* Room::tick: the only watcher stayed away. A press that the room has had, or that came late, is over then.
RoomPauses ==
    /\ Step /\ line # "up" /\ room.plays
    /\ room' = [rev |-> room.rev + 1, plays |-> FALSE, by |-> "none", film |-> room.film + 1]
    /\ wish' = IF press = None \/ room.rev # view.rev THEN "none" ELSE wish
    /\ UNCHANGED <<line, placed, view, el, press, pipe, undone, heard>>

\* The welcome. What the old line still held is gone.
Return ==
    /\ Step /\ line = "down" /\ line' = "up"
    /\ placed' = FALSE /\ view' = room /\ pipe' = None
    /\ press' = IF Counts(press, room) THEN [press EXCEPT !.sent = FALSE] ELSE None
    /\ UNCHANGED <<room, el, wish, undone, heard>>

\* `here`, the members, and then the press with the present rev.
Placed ==
    /\ Step /\ line = "up" /\ ~placed /\ placed' = TRUE
    /\ LET p == [press EXCEPT !.rev = view.rev] IN
       /\ room' = IF press = None THEN room ELSE After(p)
       /\ undone' = (undone \/ (press # None /\ wish = "none"))
       /\ heard' = IF press # None /\ Takes(p) THEN heard + 1 ELSE heard
    /\ view' = room' /\ press' = None
    /\ UNCHANGED <<line, el, pipe, wish>>

\* Controller: with no press of the person the element follows the room.
Follow ==
    /\ press = None /\ el # view.plays /\ el' = view.plays
    /\ UNCHANGED <<line, placed, room, view, press, pipe, wish, undone, heard, steps>>

Next == Press \/ Cut \/ GiveUp \/ Late \/ Other \/ HandOff \/ RoomPauses \/ Return \/ Placed \/ Follow
Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
TypeOK ==
    /\ line \in {"up", "dead", "down"} /\ placed \in BOOLEAN /\ el \in BOOLEAN
    /\ press.play \in {"none", "play", "pause"} /\ wish \in {"none", "play", "pause"}
\* 1. The person's press stands on this device until the room has it: the element does not go back.
PressStands == (press # None) => (Word(el) = press.play)
\* 2. With the line back, the room does what the person pressed last, unless somebody else acted after it.
PressCounts == (line = "up" /\ placed /\ wish # "none") => (Word(room.plays) = wish)
\* 3. A press never undoes what somebody else did after it.
OthersStand == ~undone
\* 4. The room changes once for one press.
HeardOnce == heard <= 1
=============================================================================
