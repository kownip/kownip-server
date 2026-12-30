------------------------ MODULE WatchPartyReturn -------------------------
(***************************************************************************)
(* The only watcher of a playing room loses the connection and comes back. *)
(*                                                                         *)
(* Promises: nobody did anything and the device is back in time: the room  *)
(* never stopped, and the device never read "paused" (it would stop its    *)
(* player, which plays on from the buffer). Whatever a person does before  *)
(* that counts: the room is paused then, and only a person starts it       *)
(* again. A room that nobody watches does not play longer than the limit.  *)
(* What is seen of the film is not skipped: a player that did not play on  *)
(* finds the room at the place of the loss. The same holds after the       *)
(* return: a stream that opens again alone finds the room where its player *)
(* stopped, and nobody else waits for it.                                  *)
(*                                                                         *)
(* Models crates/playback/src/watch_party/room.rs: `Lost`,                 *)
(* `wait_for_return` (from `disconnect` and from `join`, when the new      *)
(* connection comes before the loss is noticed), `stop_waiting`,           *)
(* `review_lost`, `here` (`auto`), `away`, `report`, `restarting`,         *)
(* `cant_play`, `presence_changed`, `tick`, `save`, `restore`.             *)
(*                                                                         *)
(* "tv" and "phone" are two devices of one person, "guest" is a device of  *)
(* another person; both only look at the room until they say `here`.       *)
(* `Fault` plants one broken rule; each must break its invariant.          *)
(* Not modelled: positions and times other than "at the loss", "at the     *)
(* limit" and "goes on", the acting host (somebody in charge is `Act`),    *)
(* and a room with a second watcher from the start (WatchPartyPlace).      *)
(***************************************************************************)
EXTENDS Naturals

CONSTANT Fault
Devices == {"tv", "phone", "guest"}
MaxSteps == 9

VARIABLES
    phase,    \* "playing" | "waiting" (then plays) | "paused"
    line,     \* the tv has a connection, as the room knows it
    watch,    \* devices that show the player (Member.watching)
    broken,   \* the tv's player cannot play now (cant_play)
    cut,      \* the tv lost the line as the only watcher of a playing room, and is not back
    lost,     \* the room waits for the tv (Room.lost)
    late,     \* AWAY_GRACE passed since the loss
    place,    \* "live" | "loss": the room's place, once a loss was
    \* The promise:
    plays,    \* the tv's player plays on from its buffer
    touched,  \* a person did something since the loss
    stopped,  \* a person paused the room, and nobody pressed Play since
    readBad,  \* the tv read "paused" at a return that should go on
    skipped,  \* a player that did not play on follows the live place
    steps
vars == <<phase, line, watch, broken, cut, lost, late, place, plays, touched, stopped, readBad, skipped, steps>>

Shows(d, w, l, b) == d \in w /\ (d = "tv" => l /\ ~b)
Watched(w, l, b) == \E d \in Devices : Shows(d, w, l, b)

Init ==
    /\ phase = "playing" /\ line = TRUE /\ watch = {"tv"} /\ broken = FALSE
    /\ cut = FALSE /\ lost = FALSE /\ late = FALSE /\ place = "live"
    /\ plays = TRUE /\ touched = FALSE /\ stopped = FALSE /\ readBad = FALSE /\ skipped = FALSE
    /\ steps = 0

Step == steps < MaxSteps /\ steps' = steps + 1

\* Room::stop_waiting before an act of a person: the phase and the place that the act meets.
Back == Shows("tv", watch, line, broken)
Settled == IF lost /\ phase = "playing" /\ ~Back THEN "paused" ELSE phase
SettledPlace == IF lost /\ phase = "playing" /\ ~Back THEN "loss" ELSE place

Lose ==
    /\ Step /\ line
    /\ line' = FALSE
    /\ LET sole == phase = "playing" /\ watch = {"tv"} /\ ~broken
       IN /\ lost' = (lost \/ sole)
          /\ cut' = sole
          /\ late' = IF lost THEN late ELSE FALSE
          /\ touched' = IF lost THEN touched ELSE FALSE
          /\ phase' = IF phase = "playing" /\ ~lost /\ ~sole /\ ~Watched(watch, FALSE, broken) THEN "paused" ELSE phase
    /\ UNCHANGED <<watch, broken, place, plays, stopped, readBad, skipped>>

\* The buffer is empty, the app stopped the player, or the stream was lost too. With a line also when its stream goes
\* while the room knows the player: a new quality, or a loss that shows only after the return.
PlayerStops ==
    /\ Step /\ (~line \/ (Back /\ ~lost)) /\ plays /\ plays' = FALSE
    /\ UNCHANGED <<cut, phase, line, watch, broken, lost, late, place, touched, stopped, readBad, skipped>>

\* Room::tick at the limit.
Limit ==
    /\ Step /\ (lost \/ cut) /\ ~late /\ late' = TRUE
    /\ IF Fault = "no_limit" THEN UNCHANGED <<phase, place, lost>>
       ELSE /\ phase' = Settled /\ place' = SettledPlace /\ lost' = FALSE
    /\ UNCHANGED <<cut, line, watch, broken, plays, touched, stopped, readBad, skipped>>

\* Room::join and the player's own `here`, in one step: the connection is new, the player is the old one. Also when the
\* room did not notice the loss. A tv that comes back to a room that did stop just follows it.
Return ==
    /\ Step /\ plays
    /\ line' = TRUE /\ broken' = FALSE
    /\ watch' = IF "phone" \in watch THEN watch ELSE watch \cup {"tv"}
    /\ LET unnoticed == line /\ ~lost /\ phase = "playing" /\ watch = {"tv"} /\ ~broken
       IN /\ lost' = (lost \/ unnoticed)
          /\ late' = (late /\ ~unnoticed)
          /\ touched' = (touched /\ ~unnoticed)
          /\ phase' = IF Fault = "pauses" /\ lost /\ ~line THEN "paused" ELSE phase
    /\ readBad' = (readBad \/ (cut /\ ~touched /\ ~late /\ phase' # "playing"))
    /\ cut' = FALSE
    /\ UNCHANGED <<place, plays, stopped, skipped>>

\* It comes back with a player that did not play on. The stream opens again (`restarting`), or the person opened the
\* player (`here` without auto).
ReturnAnew ==
    /\ Step /\ ~line /\ ~plays /\ "phone" \notin watch
    /\ line' = TRUE /\ broken' = FALSE /\ watch' = watch \cup {"tv"} /\ plays' = TRUE
    /\ \E stream \in BOOLEAN :
         /\ phase' = IF lost /\ phase = "playing" /\ Fault # "skips" THEN (IF stream THEN "waiting" ELSE "paused") ELSE phase
         /\ place' = IF lost /\ phase = "playing" /\ Fault # "skips" THEN "loss" ELSE place
    /\ lost' = FALSE
    /\ skipped' = (skipped \/ (lost /\ phase' = "playing" /\ place' = "live"))
    /\ cut' = FALSE
    /\ UNCHANGED <<late, touched, stopped, readBad>>

\* It comes back broken (`cant_play`): the wait goes on.
ReturnBroken ==
    /\ Step /\ ~line /\ ~plays /\ "phone" \notin watch
    /\ line' = TRUE /\ broken' = TRUE /\ watch' = watch \cup {"tv"}
    /\ phase' = IF phase = "playing" /\ ~lost /\ ~Watched(watch', TRUE, TRUE) THEN "paused" ELSE phase
    /\ cut' = FALSE
    /\ UNCHANGED <<lost, late, place, plays, touched, stopped, readBad, skipped>>

\* Room::restarting after the player spoke: alone the room waits where the player stopped. It waits already when it acted
\* on the stall first (Room::tick_stalls). With another watcher it plays on, and the tv catches up.
Alone == watch = {"tv"}
Reopen ==
    /\ Step /\ Back /\ ~lost /\ ~plays /\ plays' = TRUE
    /\ phase' = IF phase = "playing" /\ (Alone \/ Fault = "all_wait") /\ Fault # "reopen_runs" THEN "waiting"
                ELSE IF phase = "waiting" /\ Alone /\ Fault = "reopen_passes" THEN "playing" ELSE phase
    /\ skipped' = (skipped \/ (Alone /\ phase' = "playing"))
    /\ UNCHANGED <<cut, line, watch, broken, lost, late, place, touched, stopped, readBad>>

\* Room::tick_stalls: the room waits for its only watcher, whose player stands still.
Stall ==
    /\ Step /\ Back /\ Alone /\ ~lost /\ ~plays /\ phase = "playing"
    /\ phase' = "waiting"
    /\ UNCHANGED <<cut, line, watch, broken, lost, late, place, plays, touched, stopped, readBad, skipped>>

\* Room::report: the room is where the player is.
Speak ==
    /\ Step /\ Back /\ lost /\ phase = "playing"
    /\ lost' = FALSE /\ place' = "live"
    /\ UNCHANGED <<cut, phase, line, watch, broken, late, plays, touched, stopped, readBad, skipped>>

\* The gate of a stream that opened again passes.
Ready ==
    /\ Step /\ phase = "waiting" /\ Back /\ plays
    /\ phase' = "playing" /\ place' = "live"
    /\ UNCHANGED <<cut, line, watch, broken, lost, late, plays, touched, stopped, readBad, skipped>>

\* A person's Pause, from any device: also one that only looks.
Pause ==
    /\ Step
    /\ phase' = IF Fault = "drops_pause" /\ lost THEN phase ELSE "paused"
    /\ stopped' = TRUE /\ touched' = TRUE
    /\ place' = SettledPlace /\ lost' = FALSE
    /\ UNCHANGED <<cut, line, watch, broken, late, plays, readBad, skipped>>

\* Play needs a watcher that can play. In a room that waits for the tv it finds none.
Play ==
    /\ Step
    /\ LET starts == Settled = "paused" /\ Watched(watch, line, broken)
       IN /\ phase' = IF starts THEN "playing" ELSE Settled
          /\ stopped' = (stopped /\ ~starts)
          /\ place' = IF starts THEN "live" ELSE SettledPlace
    /\ touched' = TRUE /\ lost' = FALSE
    /\ UNCHANGED <<cut, line, watch, broken, late, plays, readBad, skipped>>

\* A seek, a new title or somebody else in the host's role.
Act ==
    /\ Step
    /\ phase' = Settled /\ place' = SettledPlace /\ lost' = FALSE /\ touched' = TRUE
    /\ UNCHANGED <<cut, line, watch, broken, late, plays, stopped, readBad, skipped>>

\* Room::here of another device: of the other person, or of the same one.
Here(d) ==
    /\ Step /\ d # "tv" /\ d \notin watch
    /\ watch' = IF d = "phone" THEN (watch \ {"tv"}) \cup {d} ELSE watch \cup {d}
    /\ touched' = TRUE
    /\ lost' = FALSE
    /\ phase' = IF Fault = "any_device" THEN phase ELSE Settled
    /\ place' = IF Fault = "any_device" THEN place ELSE SettledPlace
    /\ skipped' = (skipped \/ (lost /\ ~Back /\ phase' = "playing"))
    /\ UNCHANGED <<cut, line, broken, late, plays, stopped, readBad>>

\* A device closes the player, leaves the room or is removed from it.
Leave(d) ==
    /\ Step /\ d \in watch
    /\ watch' = watch \ {d}
    /\ place' = IF d = "tv" THEN SettledPlace ELSE place
    /\ touched' = TRUE
    /\ lost' = IF d = "tv" THEN FALSE ELSE lost
    /\ phase' = IF phase = "playing" /\ ~lost' /\ ~Watched(watch', line, broken) THEN "paused" ELSE phase
    /\ plays' = IF d = "tv" THEN FALSE ELSE plays
    /\ UNCHANGED <<cut, line, broken, late, stopped, readBad, skipped>>

\* Room::save and Room::restore: paused, and nothing is known of the wait.
Restart ==
    /\ Step
    /\ phase' = "paused" /\ place' = SettledPlace /\ lost' = FALSE
    /\ line' = FALSE /\ watch' = {} /\ touched' = TRUE
    /\ UNCHANGED <<cut, broken, late, plays, stopped, readBad, skipped>>

Next ==
    \/ Lose \/ PlayerStops \/ Limit \/ Return \/ ReturnAnew \/ ReturnBroken \/ Reopen \/ Stall \/ Speak \/ Ready
    \/ Pause \/ Play \/ Act \/ Restart
    \/ \E d \in Devices : Here(d) \/ Leave(d)

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ phase \in {"playing", "waiting", "paused"} /\ place \in {"live", "loss"}
    /\ watch \subseteq Devices
    /\ {line, broken, cut, lost, late, plays, touched, stopped, readBad, skipped} \subseteq BOOLEAN

\* 1. A cut that nothing happened in leaves no trace.
GoesOn == ~readBad
\* 2. A person's pause stays until a person presses Play.
PauseStays == stopped => phase = "paused"
\* 3. Nobody watches: the room plays only while it waits, and not after the limit.
NotForNobody == (phase = "playing" /\ ~Watched(watch, line, broken)) => (lost /\ ~late)
\* 4. Nothing of the film is left out for a player that did not play on.
NothingSkipped == ~skipped
\* 5. The room waits only for the tv, and only while it plays.
WaitsForOne == lost => (phase = "playing" /\ \A d \in watch : d = "tv")
\* 6. A room that stopped by itself starts again only by a person or for a stream that opens again.
StoppedStays == [][(phase = "paused" /\ phase' # "paused") => Play]_vars
\* 7. Who watches too does not wait for a stream that opens again.
OthersPlayOn == [][(Reopen /\ ~Alone) => phase' = phase]_vars
=============================================================================
