------------------------- MODULE WatchPartyStart -------------------------
(***************************************************************************)
(* The first film of a room: it waits on pause until everybody is ready    *)
(* and then plays by itself.                                               *)
(*                                                                         *)
(* Promises: it starts at once when everybody who is connected and can     *)
(* play is ready; it never starts by itself while nobody is ready; nobody  *)
(* who is ready waits longer than `Wait`, whatever the others do (a client *)
(* that never says ready, a person who never opens the film, joins, drops);*)
(* Play now is for who may press Play; a wait that somebody paused ends    *)
(* paused.                                                                 *)
(*                                                                         *)
(* Models crates/playback/src/watch_party/room.rs: `Phase::Waiting` with   *)
(* `starting`, `start_gate`, `starters`, `is_ready`, `gate_deadline`,      *)
(* `gate_satisfied`, `ready`, `presence_changed`, `tick_gate`,             *)
(* `resume_now`, `play`, `pause`, `seek`. A tick is a part of START_WAIT.  *)
(* `Fault` plants one broken rule; each must break its invariant.          *)
(* Not modelled: the members after the start (WatchPartySyncGate has the   *)
(* late joiner), several devices of one account, stale revs (a Ready for   *)
(* an old rev is dropped, WatchPartySyncGate has it).                      *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Fault
Members == {"h", "g", "n"}
Host == "h"
Wait == 2
MaxSteps == 9

VARIABLES
    control,  \* "everyone" | "host": who may press Play
    phase,    \* "start" | "playing" | "paused"
    resume,   \* the wait ends in play
    on,       \* connected members
    sees,     \* members whose device shows the player
    cant,     \* members whose device cannot play the file
    ready,    \* members with the film loaded at the room's place
    clock,    \* ticks since the first one was ready
    waited,   \* per member: ticks since they were ready
    how,      \* what started the film: "none" | "all" | "deadline" | "now"
    by,       \* who pressed Play now
    okAll,    \* at the start: everybody was ready
    okAny,    \* at the start: somebody was ready
    steps
vars == <<control, phase, resume, on, sees, cant, ready, clock, waited, how, by, okAll, okAny, steps>>

Counted(o, s, c) ==
    IF Fault = "only_watchers" THEN (o \cap s) \ c ELSE o \ c
All(o, s, c, r) == Counted(o, s, c) \subseteq r
Any(r) == r # {}

Init ==
    /\ control \in {"everyone", "host"}
    /\ phase = "start" /\ resume = TRUE
    /\ on \in {o \in SUBSET Members : Host \in o}
    /\ sees = {} /\ cant = {} /\ ready = {}
    /\ clock = 0 /\ waited = [m \in Members |-> 0]
    /\ how = "none" /\ by = Host /\ okAll = FALSE /\ okAny = FALSE /\ steps = 0

\* Every event ends here: the room starts when the gate is satisfied.
After(o, s, c, r, t, w, res) ==
    /\ on' = o /\ sees' = s /\ cant' = c /\ ready' = r /\ waited' = w /\ resume' = res
    /\ clock' = IF Any(r) THEN t ELSE 0
    /\ LET satisfied == All(o, s, c, r) /\ (Any(r) \/ Fault = "nobody")
           late == Any(r) /\ t >= Wait /\ Fault # "no_deadline"
       IN IF satisfied \/ late
          THEN /\ phase' = IF res THEN "playing" ELSE "paused"
               /\ how' = IF satisfied THEN "all" ELSE "deadline"
               /\ okAll' = ((o \ c) \subseteq r) /\ okAny' = Any(r)
          ELSE UNCHANGED <<phase, how, okAll, okAny>>
    /\ UNCHANGED <<control, by>>

Start == phase = "start"
Opens(m) == Start /\ m \in on \ sees /\ After(on, sees \cup {m}, cant \ {m}, ready, clock, waited, resume)
Closes(m) == Start /\ m \in on \cap sees
    /\ After(on, sees \ {m}, cant, ready \ {m}, clock, waited, resume)
Loaded(m) == Start /\ m \in (on \cap sees) \ (ready \cup cant)
    /\ After(on, sees, cant, ready \cup {m},
             IF ready = {} \/ Fault = "clock_restarts" THEN 0 ELSE clock,
             [waited EXCEPT ![m] = 0], resume)
CannotPlay(m) == Start /\ m \in (on \cap sees) \ cant
    /\ After(on, sees, cant \cup {m}, ready \ {m}, clock, waited, resume)
Drops(m) == Start /\ m \in on
    /\ After(on \ {m}, sees \ {m}, cant, ready \ {m}, clock, waited, resume)
Joins(m) == Start /\ m \in Members \ on /\ After(on \cup {m}, sees, cant, ready, clock, waited, resume)
Seeks == Start /\ sees # {} /\ After(on, sees, cant, {}, 0, waited, resume)
Pauses == Start /\ resume /\ After(on, sees, cant, ready, clock, waited, FALSE)
Plays == Start /\ ~resume /\ After(on, sees, cant, ready, clock, waited, TRUE)

MayPlay(m) == control = "everyone" \/ m = Host
PlayNow(m) ==
    /\ Start /\ m \in on /\ (MayPlay(m) \/ Fault = "anyone_starts")
    /\ sees \ cant # {}
    /\ phase' = "playing" /\ how' = "now" /\ by' = m
    /\ UNCHANGED <<control, resume, on, sees, cant, ready, clock, waited, okAll, okAny>>

\* The actor wakes at the deadline, so a tick cannot pass it.
Tick ==
    /\ Start /\ Any(ready) /\ \A m \in ready : waited[m] <= Wait
    /\ After(on, sees, cant, ready, clock + 1,
             [m \in Members |-> IF m \in ready THEN waited[m] + 1 ELSE waited[m]], resume)

Next ==
    /\ steps < MaxSteps /\ steps' = steps + 1
    /\ \/ \E m \in Members : Opens(m) \/ Closes(m) \/ Loaded(m) \/ CannotPlay(m) \/ Drops(m) \/ Joins(m) \/ PlayNow(m)
       \/ Seeks \/ Pauses \/ Plays \/ Tick
Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ phase \in {"start", "playing", "paused"} /\ how \in {"none", "all", "deadline", "now"}
    /\ sees \subseteq on /\ cant \subseteq Members /\ ready \subseteq sees \ cant
    /\ (phase = "start") = (how = "none")

\* It waits for everybody: a start before the deadline has nobody left out.
StartsWithEverybody == how = "all" => okAll
\* It waits no longer than needed.
StartsWhenAllReady == Start => ~(Any(ready) /\ (on \ cant) \subseteq ready)
\* It never starts by itself for nobody.
SomebodyIsReady == how \in {"all", "deadline"} => okAny
\* Nobody holds a person who is ready for longer than Wait.
NobodyIsHeld == Start => \A m \in ready : waited[m] < Wait
\* Play now is for who may press Play.
PlayNowByRight == how = "now" => MayPlay(by)
\* A wait that somebody paused starts nothing.
PausedStaysPaused == phase = "playing" => (resume \/ how = "now")
=============================================================================
