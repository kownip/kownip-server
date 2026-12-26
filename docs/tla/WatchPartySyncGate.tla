----------------------- MODULE WatchPartySyncGate ------------------------
(***************************************************************************)
(* Watch Party room playback sync, concurrent seeking, play/pause       *)
(* races, control/stall settings changes, and gate states (Normal,         *)
(* Joining, CatchUp, Waiting, Playing, Paused).                            *)
(*                                                                         *)
(* Models crates/playback/src/watch_party/room.rs (the symbols in the   *)
(* verify-watch-party coverage record) together with client optimistic  *)
(* command handling and State delivery in                                  *)
(* kow/apps/app/src/watch-party/driver.ts (Driver.handle, userPlay,     *)
(* userPause, userSeek, and settleAct: the commands of Safari's own        *)
(* full-screen player, whose attribution is WatchPartyNativeControls).     *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

Members == {"u1", "u2"}
MaxRev == 7
MaxSteps == 5

Phases == {"paused", "playing", "waiting"}
Gates == {"normal", "joining", "catch_up"}
Controls == {"everyone", "host"}
StallPolicies == {"pause_once", "never", "always"}

VARIABLES
    host,               \* "u1"
    phase,              \* Phases
    pos,                \* 0 | 10 | 20
    rev,                \* 1..MaxRev
    waitResume,         \* BOOLEAN (Phase::Waiting { resume })
    changedBy,          \* Members \cup {"none"} (Snapshot.changed_by)
    control,            \* Controls
    stallPolicy,        \* StallPolicies
    seekDebounce,       \* BOOLEAN: last_seek < SEEK_DEBOUNCE
    toggleDebounce,     \* BOOLEAN: last_toggle < TOGGLE_DEBOUNCE
    lastTogglePlay,     \* BOOLEAN: last_toggle.play
    lastToggleMember,   \* Members \cup {"none"}
    lastToggleRev,      \* 0..MaxRev
    watching,           \* [Members -> BOOLEAN]
    gate,               \* [Members -> Gates]
    readyRev,           \* [Members -> 0..MaxRev]
    cantPlay,           \* [Members -> BOOLEAN]
    longStalls,         \* [Members -> 0..3]
    waitedFor,          \* subset of Members
    pendingPrompt,      \* subset of Members
    clientRev,          \* [Members -> 1..MaxRev]
    clientPos,          \* [Members -> {0, 10, 20}]
    clientHold,         \* [Members -> BOOLEAN]
    inFlightCmd,        \* [Members -> {"none", "seek10", "seek20", "play", "pause"}]
    inFlightCmdRev,     \* [Members -> 0..MaxRev]
    inFlightReady,      \* [Members -> 0..MaxRev]
    sameUserFreshDrop,  \* BOOLEAN: same user with seen_rev >= last_toggle.rev_after was debounced
    holdClobbered,      \* BOOLEAN: clientHold cleared by another member's State while cmd in flight
    staleReadyAccepted, \* BOOLEAN: Ready(r # rev) altered room state
    nonHostControlLeak, \* BOOLEAN: non-host command altered playback while control = "host"
    justSwitchedItem,   \* BOOLEAN: TRUE immediately after SwitchToNewItem
    sameRev,            \* [Members -> BOOLEAN]: a State with the current rev is on its way to m
    cameLate,           \* subset of Members: came (`here`) while this gate ran, so less than its timeout ago (Member.here_at)
    lateSetAside,       \* BOOLEAN: a member of cameLate was moved to catch_up
    steps               \* 0..MaxSteps (bounds model depth)

vars == <<
    host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
    seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
    watching, gate, readyRev, cantPlay, longStalls,
    waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
    inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered,
    staleReadyAccepted, nonHostControlLeak, justSwitchedItem, sameRev, cameLate, lateSetAside, steps
>>

HasPlayableWatcher == \E m \in Members : watching[m] /\ ~cantPlay[m]

\* Room::sole_watcher: m is the only one who watches and can play, when `w` says who watches
Sole(m, w) == {x \in Members : w[x] /\ ~cantPlay[x]} = {m}

GateMembers ==
    {m \in Members :
        /\ watching[m]
        /\ ~cantPlay[m]
        /\ (gate[m] = "normal" \/ (gate[m] = "joining" /\ m \in waitedFor))}

GateSatisfied == \A m \in GateMembers : readyRev[m] = rev

WaitingOn ==
    IF phase = "waiting"
    THEN {m \in GateMembers : readyRev[m] # rev}
    ELSE {}

NextRev(r) == IF r < MaxRev THEN r + 1 ELSE MaxRev

BumpReady(keepReady, newR) ==
    [m \in Members |->
        IF keepReady /\ readyRev[m] = rev THEN newR ELSE 0]

\* Room::debounced: intentional LAN cross-user anti-flap + stale-rev guard
Debounced(m, seenR, playCmd) ==
    /\ toggleDebounce
    /\ lastTogglePlay # playCmd
    /\ (lastToggleMember # m \/ seenR < lastToggleRev)

Init ==
    /\ host = "u1"
    /\ phase = "paused"
    /\ pos = 10
    /\ rev = 1
    /\ waitResume = FALSE
    /\ changedBy = "none"
    /\ control = "everyone"
    /\ stallPolicy = "pause_once"
    /\ seekDebounce = FALSE
    /\ toggleDebounce = FALSE
    /\ lastTogglePlay = FALSE
    /\ lastToggleMember = "none"
    /\ lastToggleRev = 0
    /\ watching = [m \in Members |-> TRUE]
    /\ gate = [m \in Members |-> "normal"]
    /\ readyRev = [m \in Members |-> 1]
    /\ cantPlay = [m \in Members |-> FALSE]
    /\ longStalls = [m \in Members |-> 0]
    /\ waitedFor = {}
    /\ pendingPrompt = {}
    /\ clientRev = [m \in Members |-> 1]
    /\ clientPos = [m \in Members |-> 10]
    /\ clientHold = [m \in Members |-> FALSE]
    /\ inFlightCmd = [m \in Members |-> "none"]
    /\ inFlightCmdRev = [m \in Members |-> 0]
    /\ inFlightReady = [m \in Members |-> 0]
    /\ sameUserFreshDrop = FALSE
    /\ holdClobbered = FALSE
    /\ staleReadyAccepted = FALSE
    /\ nonHostControlLeak = FALSE
    /\ justSwitchedItem = FALSE
    /\ sameRev = [m \in Members |-> FALSE]
    /\ cameLate = {}
    /\ lateSetAside = FALSE
    /\ steps = 0

ClientSendSeek(m, target) ==
    /\ rev < MaxRev
    /\ inFlightCmd[m] = "none"
    /\ (control = "everyone" \/ m = host)
    /\ LET cmd == IF target = 10 THEN "seek10" ELSE "seek20"
       IN /\ inFlightCmd' = [inFlightCmd EXCEPT ![m] = cmd]
          /\ clientHold' = [clientHold EXCEPT ![m] = TRUE]
          /\ clientPos' = [clientPos EXCEPT ![m] = target]
          /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                         seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                         watching, gate, readyRev, cantPlay, longStalls,
                         waitedFor, pendingPrompt, clientRev, inFlightCmdRev, inFlightReady,
                         sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

ClientSendPlay(m) ==
    /\ rev < MaxRev
    /\ inFlightCmd[m] = "none"
    /\ (control = "everyone" \/ m = host)
    /\ inFlightCmd' = [inFlightCmd EXCEPT ![m] = "play"]
    /\ inFlightCmdRev' = [inFlightCmdRev EXCEPT ![m] = clientRev[m]]
    /\ clientHold' = [clientHold EXCEPT ![m] = IF phase = "waiting" THEN clientHold[m] ELSE TRUE]
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, gate, readyRev, cantPlay, longStalls,
                   waitedFor, pendingPrompt, clientRev, clientPos, inFlightReady,
                   sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

\* Driver.settleAct: a play in Safari's own full-screen player (iPhone) while another member watches. The element is
\* already playing, so the driver does not hold it: it goes back to the room's position and waits for the common start.
\* Its pause and seek there are ClientSendPause and ClientSendSeek (with a hold).
ClientSendNativePlay(m) ==
    /\ rev < MaxRev
    /\ inFlightCmd[m] = "none"
    /\ (control = "everyone" \/ m = host)
    /\ \E o \in Members : o # m /\ watching[o] /\ ~cantPlay[o]
    /\ inFlightCmd' = [inFlightCmd EXCEPT ![m] = "play"]
    /\ inFlightCmdRev' = [inFlightCmdRev EXCEPT ![m] = clientRev[m]]
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, gate, readyRev, cantPlay, longStalls,
                   waitedFor, pendingPrompt, clientRev, clientPos, clientHold, inFlightReady,
                   sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

ClientSendPause(m) ==
    /\ rev < MaxRev
    /\ inFlightCmd[m] = "none"
    /\ (control = "everyone" \/ m = host)
    /\ inFlightCmd' = [inFlightCmd EXCEPT ![m] = "pause"]
    /\ inFlightCmdRev' = [inFlightCmdRev EXCEPT ![m] = clientRev[m]]
    /\ clientHold' = [clientHold EXCEPT ![m] = TRUE]
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, gate, readyRev, cantPlay, longStalls,
                   waitedFor, pendingPrompt, clientRev, clientPos, inFlightReady,
                   sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

ServerHandleCmd(m) ==
    /\ inFlightCmd[m] # "none"
    /\ LET cmd == inFlightCmd[m]
           seenR == inFlightCmdRev[m]
           allowed == (control = "everyone" \/ m = host)
       IN /\ inFlightCmd' = [inFlightCmd EXCEPT ![m] = "none"]
          /\ IF ~allowed
             THEN \* Server returns Out::Error("not_allowed") -> Driver.handle clears holdUntil
                  /\ clientHold' = [clientHold EXCEPT ![m] = FALSE]
                  /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                                 seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                                 watching, gate, readyRev, cantPlay, longStalls,
                                 waitedFor, pendingPrompt, clientRev, clientPos,
                                 inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered,
                                 staleReadyAccepted, nonHostControlLeak>>
             ELSE /\ nonHostControlLeak' = (nonHostControlLeak \/ (control = "host" /\ m # host))
                  /\ CASE cmd = "seek10" \/ cmd = "seek20" ->
                       LET target == IF cmd = "seek10" THEN 10 ELSE 20
                           merge == (phase = "waiting" /\ seekDebounce)
                           newResume == IF merge THEN waitResume ELSE (phase = "playing" \/ (phase = "waiting" /\ waitResume))
                           newR == NextRev(rev)
                       IN /\ phase' = "waiting"
                          /\ waitResume' = newResume
                          /\ changedBy' = m
                          /\ seekDebounce' = IF merge THEN seekDebounce ELSE TRUE
                          /\ pos' = target
                          /\ rev' = newR
                          /\ readyRev' = BumpReady(FALSE, newR)
                          /\ UNCHANGED <<host, control, stallPolicy, toggleDebounce, lastTogglePlay,
                                         lastToggleMember, lastToggleRev, watching, gate, cantPlay,
                                         longStalls, waitedFor, pendingPrompt,
                                         clientRev, clientPos, clientHold, inFlightCmdRev, inFlightReady,
                                         sameUserFreshDrop, holdClobbered, staleReadyAccepted>>
                    [] cmd = "play" ->
                       IF phase = "playing" \/ (phase = "waiting" /\ waitResume) \/ ~HasPlayableWatcher
                       THEN UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                                        seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                                        watching, gate, readyRev, cantPlay, longStalls,
                                        waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
                                        inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted>>
                       ELSE IF Debounced(m, seenR, TRUE)
                            THEN /\ sameUserFreshDrop' = (sameUserFreshDrop \/ (lastToggleMember = m /\ seenR >= lastToggleRev))
                                 /\ clientHold' = [clientHold EXCEPT ![m] = FALSE]
                                 /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                                                seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                                                watching, gate, readyRev, cantPlay, longStalls,
                                                waitedFor, pendingPrompt, clientRev, clientPos,
                                                inFlightCmdRev, inFlightReady, holdClobbered, staleReadyAccepted>>
                            ELSE IF phase = "waiting" /\ ~waitResume
                                 THEN /\ IF GateSatisfied
                                         THEN /\ phase' = IF HasPlayableWatcher THEN "playing" ELSE "paused"
                                              /\ waitResume' = FALSE
                                              /\ rev' = NextRev(rev)
                                              /\ readyRev' = BumpReady(TRUE, rev')
                                              /\ seekDebounce' = FALSE
                                              /\ waitedFor' = {}
                                         ELSE /\ waitResume' = TRUE
                                              /\ rev' = NextRev(rev)
                                              /\ readyRev' = BumpReady(TRUE, rev')
                                              /\ UNCHANGED <<phase, seekDebounce, waitedFor>>
                                      /\ changedBy' = m
                                      /\ toggleDebounce' = TRUE
                                      /\ lastTogglePlay' = TRUE
                                      /\ lastToggleMember' = m
                                      /\ lastToggleRev' = rev'
                                      /\ UNCHANGED <<host, pos, control, stallPolicy, watching, gate, cantPlay,
                                                     longStalls, pendingPrompt, clientRev, clientPos,
                                                     clientHold, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted>>
                                 ELSE \* phase = "paused"
                                      /\ IF GateSatisfied
                                         THEN /\ phase' = IF HasPlayableWatcher THEN "playing" ELSE "paused"
                                              /\ waitResume' = FALSE
                                              /\ rev' = NextRev(rev)
                                              /\ readyRev' = BumpReady(TRUE, rev')
                                              /\ seekDebounce' = FALSE
                                              /\ waitedFor' = {}
                                         ELSE /\ phase' = "waiting"
                                              /\ waitResume' = TRUE
                                              /\ seekDebounce' = FALSE
                                              /\ rev' = NextRev(rev)
                                              /\ readyRev' = BumpReady(TRUE, rev')
                                              /\ UNCHANGED waitedFor
                                      /\ changedBy' = m
                                      /\ toggleDebounce' = TRUE
                                      /\ lastTogglePlay' = TRUE
                                      /\ lastToggleMember' = m
                                      /\ lastToggleRev' = rev'
                                      /\ UNCHANGED <<host, pos, control, stallPolicy, watching, gate, cantPlay,
                                                     longStalls, pendingPrompt, clientRev, clientPos,
                                                     clientHold, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted>>
                    [] cmd = "pause" ->
                       IF phase = "paused" \/ (phase = "waiting" /\ ~waitResume)
                       THEN UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                                        seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                                        watching, gate, readyRev, cantPlay, longStalls,
                                        waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
                                        inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted>>
                       ELSE IF Debounced(m, seenR, FALSE)
                            THEN /\ sameUserFreshDrop' = (sameUserFreshDrop \/ (lastToggleMember = m /\ seenR >= lastToggleRev))
                                 /\ clientHold' = [clientHold EXCEPT ![m] = FALSE]
                                 /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                                                seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                                                watching, gate, readyRev, cantPlay, longStalls,
                                                waitedFor, pendingPrompt, clientRev, clientPos,
                                                inFlightCmdRev, inFlightReady, holdClobbered, staleReadyAccepted>>
                            ELSE /\ IF phase = "playing"
                                    THEN /\ phase' = "paused"
                                         /\ seekDebounce' = FALSE
                                         /\ rev' = NextRev(rev)
                                         /\ readyRev' = BumpReady(FALSE, rev')
                                         /\ UNCHANGED waitResume
                                    ELSE \* waiting
                                         /\ waitResume' = FALSE
                                         /\ rev' = NextRev(rev)
                                         /\ readyRev' = BumpReady(TRUE, rev')
                                         /\ UNCHANGED <<phase, seekDebounce>>
                                 /\ changedBy' = m
                                 /\ toggleDebounce' = TRUE
                                 /\ lastTogglePlay' = FALSE
                                 /\ lastToggleMember' = m
                                 /\ lastToggleRev' = rev'
                                 /\ UNCHANGED <<host, pos, control, stallPolicy, watching, gate, cantPlay,
                                                longStalls, waitedFor, pendingPrompt,
                                                clientRev, clientPos, clientHold, inFlightCmdRev, inFlightReady,
                                                sameUserFreshDrop, holdClobbered, staleReadyAccepted>>

\* Driver.handle('state'): clears holdUntil only for a new rev (`newRev`) that is NOT byOther. The driver
\* takes every State, also one with the rev it has (sameRev): moss sends a State for each snapshot change
\* (Room::handle), and some changes do not bump the rev. Such a State answers no command and keeps the old
\* changed_by, so it must not end the hold.
DeliverState(m) ==
    /\ clientRev[m] < rev \/ sameRev[m]
    /\ sameRev' = [sameRev EXCEPT ![m] = FALSE]
    /\ LET byOther == (changedBy # "none" /\ changedBy # m)
           newRev == clientRev[m] < rev
           clearsHold == newRev /\ ~byOther
       IN /\ clientRev' = [clientRev EXCEPT ![m] = rev]
          /\ clientHold' = [clientHold EXCEPT ![m] = IF clearsHold THEN FALSE ELSE clientHold[m]]
          \* Clobbered: the hold of a command in flight ends on a State that cannot be its answer: another
          \* member's, or one that keeps the rev (a queue change, a suggestion, a smaller wait).
          /\ holdClobbered' = (holdClobbered \/ (clientHold[m] /\ inFlightCmd[m] # "none" /\ clearsHold /\ (byOther \/ ~newRev)))
          /\ clientPos' = [clientPos EXCEPT ![m] = IF clearsHold THEN pos ELSE clientPos[m]]
          /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                         seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                         watching, gate, readyRev, cantPlay, longStalls,
                         waitedFor, pendingPrompt, inFlightCmd, inFlightCmdRev,
                         inFlightReady, sameUserFreshDrop, staleReadyAccepted, nonHostControlLeak>>

ClientSendReady(m) ==
    /\ watching[m]
    /\ phase \in {"waiting", "paused"}
    /\ inFlightReady[m] = 0
    /\ inFlightReady' = [inFlightReady EXCEPT ![m] = clientRev[m]]
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, gate, readyRev, cantPlay, longStalls,
                   waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
                   inFlightCmd, inFlightCmdRev, sameUserFreshDrop, holdClobbered,
                   staleReadyAccepted, nonHostControlLeak>>

ServerHandleReady(m) ==
    /\ inFlightReady[m] > 0
    /\ LET r == inFlightReady[m]
       IN /\ inFlightReady' = [inFlightReady EXCEPT ![m] = 0]
          /\ IF r # rev \/ phase = "playing" \/ ~watching[m]
             THEN UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                              seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                              watching, gate, readyRev, cantPlay, longStalls,
                              waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
                              inFlightCmd, inFlightCmdRev, sameUserFreshDrop, holdClobbered,
                              staleReadyAccepted, nonHostControlLeak>>
             ELSE /\ staleReadyAccepted' = (staleReadyAccepted \/ (r # rev))
                  /\ LET newReady == [readyRev EXCEPT ![m] = rev]
                         newGate == [gate EXCEPT ![m] = IF gate[m] = "joining" THEN "normal" ELSE gate[m]]
                         sat == \A x \in GateMembers :
                                    (IF x = m THEN newReady[x] ELSE readyRev[x]) = rev
                     IN /\ gate' = newGate
                        /\ IF phase = "waiting" /\ sat
                           THEN LET newR == NextRev(rev)
                                IN /\ phase' = IF waitResume /\ HasPlayableWatcher THEN "playing" ELSE "paused"
                                   /\ waitResume' = FALSE
                                   /\ changedBy' = "none"
                                   /\ rev' = newR
                                   /\ readyRev' = [x \in Members |-> IF (IF x = m THEN newReady[x] ELSE readyRev[x]) = rev THEN newR ELSE 0]
                                   /\ seekDebounce' = FALSE
                                   /\ waitedFor' = {}
                           ELSE /\ readyRev' = newReady
                                /\ UNCHANGED <<phase, waitResume, changedBy, rev, seekDebounce, waitedFor>>
                        /\ UNCHANGED <<host, pos, control, stallPolicy, toggleDebounce, lastTogglePlay,
                                       lastToggleMember, lastToggleRev, watching, cantPlay,
                                       longStalls, pendingPrompt, clientRev, clientPos,
                                       clientHold, inFlightCmd, inFlightCmdRev,
                                       sameUserFreshDrop, holdClobbered, nonHostControlLeak>>

\* Room::tick_gate at the deadline. The only watcher is waited for (TickGateAlone). A member who had the whole timeout
\* is set aside; one who came while the gate ran goes on as a late joiner.
TickGate ==
    /\ rev < MaxRev
    /\ phase = "waiting"
    /\ (GateSatisfied \/ ~\E m \in Members : Sole(m, watching))
    /\ LET laggards == {m \in GateMembers : gate[m] = "normal" /\ readyRev[m] # rev}
           newGate == [m \in Members |-> IF m \in laggards THEN (IF m \in cameLate THEN "joining" ELSE "catch_up") ELSE gate[m]]
           newR == NextRev(rev)
       IN /\ gate' = newGate
          /\ phase' = IF waitResume /\ HasPlayableWatcher THEN "playing" ELSE "paused"
          /\ waitResume' = FALSE
          /\ changedBy' = "none"
          /\ rev' = newR
          /\ readyRev' = BumpReady(TRUE, newR)
          /\ seekDebounce' = FALSE
          /\ waitedFor' = {}
          /\ UNCHANGED <<host, pos, control, stallPolicy, toggleDebounce, lastTogglePlay,
                         lastToggleMember, lastToggleRev, watching, cantPlay,
                         longStalls, pendingPrompt, clientRev, clientPos,
                         clientHold, inFlightCmd, inFlightCmdRev,
                         inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

\* Room::tick_gate with one watcher who is not ready: the deadline starts again, with a State that keeps the rev.
TickGateAlone ==
    /\ phase = "waiting"
    /\ ~GateSatisfied
    /\ \E m \in Members : Sole(m, watching)
    /\ sameRev' = [m \in Members |-> TRUE]
    /\ cameLate' = {}
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, gate, readyRev, cantPlay, longStalls,
                   waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
                   inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered,
                   staleReadyAccepted, nonHostControlLeak, lateSetAside>>

\* Play now before the first film of a room, also for a guest, is in WatchPartyStart.
ResumeNow ==
    /\ rev < MaxRev
    /\ phase = "waiting"
    /\ LET laggards == {m \in GateMembers : gate[m] = "normal" /\ readyRev[m] # rev}
           newGate == [m \in Members |-> IF m \in laggards THEN "joining" ELSE gate[m]]
           newR == NextRev(rev)
       IN /\ gate' = newGate
          /\ phase' = IF waitResume /\ HasPlayableWatcher THEN "playing" ELSE "paused"
          /\ waitResume' = FALSE
          /\ changedBy' = host
          /\ rev' = newR
          /\ readyRev' = BumpReady(TRUE, newR)
          /\ seekDebounce' = FALSE
          /\ waitedFor' = {}
          /\ UNCHANGED <<host, pos, control, stallPolicy, toggleDebounce, lastTogglePlay,
                         lastToggleMember, lastToggleRev, watching, cantPlay,
                         longStalls, pendingPrompt, clientRev, clientPos,
                         clientHold, inFlightCmd, inFlightCmdRev, inFlightReady,
                         sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

MemberStallGrace(m) ==
    /\ rev < MaxRev
    /\ phase = "playing"
    /\ watching[m]
    /\ gate[m] = "normal"
    /\ ~cantPlay[m]
    /\ LET newCount == IF longStalls[m] < 3 THEN longStalls[m] + 1 ELSE 3
       IN /\ longStalls' = [longStalls EXCEPT ![m] = newCount]
          /\ IF stallPolicy = "never"
             THEN UNCHANGED <<phase, waitResume, changedBy, rev, readyRev, seekDebounce, gate>>
             ELSE IF stallPolicy = "pause_once" /\ newCount >= 3 /\ ~Sole(m, watching)
                  THEN /\ gate' = [gate EXCEPT ![m] = "catch_up"]
                       /\ UNCHANGED <<phase, waitResume, changedBy, rev, readyRev, seekDebounce>>
                  ELSE LET newR == NextRev(rev)
                       IN /\ phase' = "waiting"
                          /\ waitResume' = TRUE
                          /\ changedBy' = "none"
                          /\ rev' = newR
                          /\ readyRev' = BumpReady(FALSE, newR)
                          /\ seekDebounce' = FALSE
                          /\ UNCHANGED gate
    /\ UNCHANGED <<host, pos, control, stallPolicy, toggleDebounce, lastTogglePlay,
                   lastToggleMember, lastToggleRev, watching, cantPlay, waitedFor,
                   pendingPrompt, clientRev, clientPos, clientHold,
                   inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

RejoinGate(m) ==
    /\ gate[m] = "catch_up"
    /\ gate' = [gate EXCEPT ![m] = "joining"]
    /\ pendingPrompt' = IF phase = "playing" THEN (pendingPrompt \cup {m}) ELSE pendingPrompt
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, readyRev, cantPlay, longStalls,
                   waitedFor, clientRev, clientPos, clientHold,
                   inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

WaitFor(m) ==
    /\ rev < MaxRev
    /\ phase = "playing"
    /\ m \in pendingPrompt
    /\ gate[m] = "joining"
    /\ watching[m]
    /\ LET newR == NextRev(rev)
       IN /\ phase' = "waiting"
          /\ waitResume' = TRUE
          /\ changedBy' = host
          /\ rev' = newR
          /\ readyRev' = BumpReady(FALSE, newR)
          /\ seekDebounce' = FALSE
          /\ waitedFor' = waitedFor \cup {m}
          /\ pendingPrompt' = pendingPrompt \ {m}
          /\ UNCHANGED <<host, pos, control, stallPolicy, toggleDebounce, lastTogglePlay,
                         lastToggleMember, lastToggleRev, watching, gate, cantPlay,
                         longStalls, clientRev, clientPos, clientHold,
                         inFlightCmd, inFlightCmdRev, inFlightReady,
                         sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

InSync(m) ==
    /\ phase = "playing"
    /\ watching[m]
    /\ gate[m] = "joining"
    /\ gate' = [gate EXCEPT ![m] = "normal"]
    /\ pendingPrompt' = pendingPrompt \ {m}
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, readyRev, cantPlay, longStalls,
                   waitedFor, clientRev, clientPos, clientHold,
                   inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

GoAway(m) ==
    /\ rev < MaxRev
    /\ watching[m]
    /\ LET newWatch == [watching EXCEPT ![m] = FALSE]
           newWaited == waitedFor \ {m}
           newPrompt == pendingPrompt \ {m}
           \* Room::presence_changed: a catch_up member left alone is normal again, before the gate is read
           newGate == [x \in Members |-> IF gate[x] = "catch_up" /\ Sole(x, newWatch) THEN "normal" ELSE gate[x]]
           remGate == {x \in Members :
               newWatch[x] /\ ~cantPlay[x]
               /\ (newGate[x] = "normal" \/ (newGate[x] = "joining" /\ x \in newWaited))}
           gateSat == \A x \in remGate : readyRev[x] = rev
           anyPlayable == \E x \in Members : newWatch[x] /\ ~cantPlay[x]
       IN /\ watching' = newWatch
          /\ gate' = newGate
          /\ waitedFor' = newWaited
          /\ pendingPrompt' = newPrompt
          /\ IF phase = "waiting" /\ gateSat
             THEN /\ phase' = IF waitResume /\ anyPlayable THEN "playing" ELSE "paused"
                  /\ waitResume' = FALSE
                  /\ changedBy' = "none"
                  /\ rev' = NextRev(rev)
                  /\ readyRev' = BumpReady(TRUE, rev')
                  /\ seekDebounce' = FALSE
                  /\ waitedFor' = {}
             ELSE IF phase = "playing" /\ ~anyPlayable
                  THEN /\ phase' = "paused"
                       /\ changedBy' = "none"
                       /\ rev' = NextRev(rev)
                       /\ readyRev' = BumpReady(FALSE, rev')
                       /\ seekDebounce' = FALSE
                       /\ UNCHANGED waitResume
                  ELSE UNCHANGED <<phase, waitResume, changedBy, rev, readyRev, seekDebounce>>
          /\ UNCHANGED <<host, pos, control, stallPolicy, toggleDebounce, lastTogglePlay,
                         lastToggleMember, lastToggleRev, cantPlay,
                         longStalls, clientRev, clientPos, clientHold,
                         inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

ComeHere(m) ==
    /\ ~watching[m]
    /\ watching' = [watching EXCEPT ![m] = TRUE]
    /\ gate' = [gate EXCEPT ![m] = IF phase = "waiting" THEN "normal" ELSE "joining"]
    /\ readyRev' = [readyRev EXCEPT ![m] = 0]
    /\ pendingPrompt' = IF phase = "playing" THEN (pendingPrompt \cup {m}) ELSE pendingPrompt
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   cantPlay, longStalls, waitedFor,
                   clientRev, clientPos, clientHold, inFlightCmd,
                   inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

\* Room::here of another device of m while m watches: the place moves in one step, so the room sees no change of who
\* watches. The new device is not ready and has the whole gate timeout from now; no join prompt opens. A Ready of the
\* old device counts no more (Command::is_from_player); its play, pause and seek are still commands of m. The new page
\* starts with the State it gets, without a hold.
MovePlace(m) ==
    /\ watching[m]
    /\ gate' = [gate EXCEPT ![m] = IF phase = "waiting" THEN "normal" ELSE "joining"]
    /\ readyRev' = [readyRev EXCEPT ![m] = 0]
    /\ cantPlay' = [cantPlay EXCEPT ![m] = FALSE]
    /\ longStalls' = [longStalls EXCEPT ![m] = 0]
    /\ inFlightReady' = [inFlightReady EXCEPT ![m] = 0]
    /\ clientRev' = [clientRev EXCEPT ![m] = rev]
    /\ clientPos' = [clientPos EXCEPT ![m] = pos]
    /\ clientHold' = [clientHold EXCEPT ![m] = FALSE]
    /\ cameLate' = IF phase = "waiting" THEN cameLate \cup {m} ELSE cameLate
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, waitedFor, pendingPrompt, inFlightCmd, inFlightCmdRev,
                   sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak, lateSetAside>>

\* Room::apply_item / Room::switch_item: resets CatchUp, promotes watching Joining members to normal, and clears pendingPrompt
\* A title after another one. The first title of a room waits for everybody: WatchPartyStart.
SwitchToNewItem ==
    /\ rev < MaxRev
    /\ LET newR == NextRev(rev)
       IN /\ phase' = "waiting"
          /\ waitResume' = TRUE
          /\ changedBy' = "none"
          /\ pos' \in {0, 10}    \* 10: the place of the host who resumes the title (`set_item` with `position_ms`)
          /\ rev' = newR
          /\ readyRev' = BumpReady(FALSE, newR)
          /\ seekDebounce' = FALSE
          /\ toggleDebounce' = FALSE
          /\ waitedFor' = {}
          /\ pendingPrompt' = {}
          /\ cantPlay' = [m \in Members |-> FALSE]
          /\ gate' = [m \in Members |->
                IF gate[m] = "catch_up" \/ (gate[m] = "joining" /\ watching[m])
                THEN "normal"
                ELSE gate[m]]
          /\ longStalls' = [m \in Members |-> 0]
          /\ UNCHANGED <<host, control, stallPolicy, lastTogglePlay, lastToggleMember, lastToggleRev,
                         watching,
                         clientRev, clientPos, clientHold, inFlightCmd,
                         inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

ChangeControl ==
    /\ rev < MaxRev
    /\ control' = IF control = "everyone" THEN "host" ELSE "everyone"
    /\ rev' = NextRev(rev)
    /\ readyRev' = BumpReady(TRUE, rev')
    /\ UNCHANGED <<host, phase, pos, waitResume, changedBy, stallPolicy, seekDebounce, toggleDebounce,
                   lastTogglePlay, lastToggleMember, lastToggleRev, watching, gate,
                   cantPlay, longStalls, waitedFor, pendingPrompt,
                   clientRev, clientPos, clientHold, inFlightCmd,
                   inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

ChangeStallPolicy(p) ==
    /\ rev < MaxRev
    /\ stallPolicy # p
    /\ stallPolicy' = p
    /\ rev' = NextRev(rev)
    /\ readyRev' = BumpReady(TRUE, rev')
    /\ UNCHANGED <<host, phase, pos, waitResume, changedBy, control, seekDebounce, toggleDebounce,
                   lastTogglePlay, lastToggleMember, lastToggleRev, watching, gate,
                   cantPlay, longStalls, waitedFor, pendingPrompt,
                   clientRev, clientPos, clientHold, inFlightCmd,
                   inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

DebounceExpire ==
    /\ (seekDebounce \/ toggleDebounce)
    /\ seekDebounce' = FALSE
    /\ toggleDebounce' = FALSE
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   lastTogglePlay, lastToggleMember, lastToggleRev, watching, gate,
                   readyRev, cantPlay, longStalls, waitedFor,
                   pendingPrompt, clientRev, clientPos, clientHold, inFlightCmd,
                   inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered, staleReadyAccepted, nonHostControlLeak>>

\* A change of the snapshot that keeps the rev and changed_by (Room::handle sends a State for it):
\* a queue add, request, answer or move outside a countdown (Room::queue_add, Room::push_entry,
\* Room::push_request, Room::request_answer, Room::queue_move with no requeue_next), and the actor's
\* Event::Suggested and Event::QueueDrop. Only the State it sends is in this model.
QueueChange ==
    /\ sameRev' = [m \in Members |-> TRUE]
    /\ UNCHANGED <<host, phase, pos, rev, waitResume, changedBy, control, stallPolicy,
                   seekDebounce, toggleDebounce, lastTogglePlay, lastToggleMember, lastToggleRev,
                   watching, gate, readyRev, cantPlay, longStalls,
                   waitedFor, pendingPrompt, clientRev, clientPos, clientHold,
                   inFlightCmd, inFlightCmdRev, inFlightReady, sameUserFreshDrop, holdClobbered,
                   staleReadyAccepted, nonHostControlLeak>>

\* The States moss sends after a server step: a new rev reaches each client through clientRev < rev;
\* a snapshot change with the same rev (a Ready or an away that makes waiting_on smaller) sets sameRev.
SnapView == <<phase, pos, rev, waitResume, changedBy, control, stallPolicy, WaitingOn>>
TrackSameRev ==
    sameRev' = IF rev' # rev THEN [m \in Members |-> FALSE]
               ELSE IF SnapView' # SnapView THEN [m \in Members |-> TRUE]
               ELSE sameRev

\* Who came while this gate ran. A gate that opens now (a new deadline) gives every member the whole timeout.
OpensGate ==
    /\ phase' = "waiting"
    /\ (phase # "waiting" \/ justSwitchedItem' \/ (seekDebounce' /\ ~seekDebounce))
TrackLate ==
    /\ cameLate' = IF phase' # "waiting" \/ OpensGate THEN {}
                   ELSE {m \in Members : watching'[m] /\ (m \in cameLate \/ ~watching[m])}
    /\ lateSetAside' = (lateSetAside \/ \E m \in cameLate : gate[m] # "catch_up" /\ gate'[m] = "catch_up")

Done ==
    /\ steps = MaxSteps
    /\ UNCHANGED vars

StepSeekU1_10 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendSeek("u1", 10) /\ TrackSameRev /\ TrackLate
StepSeekU1_20 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendSeek("u1", 20) /\ TrackSameRev /\ TrackLate
StepSeekU2_10 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendSeek("u2", 10) /\ TrackSameRev /\ TrackLate
StepSeekU2_20 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendSeek("u2", 20) /\ TrackSameRev /\ TrackLate
StepPlayU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendPlay("u1") /\ TrackSameRev /\ TrackLate
StepPlayU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendPlay("u2") /\ TrackSameRev /\ TrackLate
StepNativePlayU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendNativePlay("u1") /\ TrackSameRev /\ TrackLate
StepNativePlayU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendNativePlay("u2") /\ TrackSameRev /\ TrackLate
StepPauseU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendPause("u1") /\ TrackSameRev /\ TrackLate
StepPauseU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendPause("u2") /\ TrackSameRev /\ TrackLate
StepHandleCmdU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ServerHandleCmd("u1") /\ TrackSameRev /\ TrackLate
StepHandleCmdU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ServerHandleCmd("u2") /\ TrackSameRev /\ TrackLate
StepDeliverU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ DeliverState("u1") /\ TrackLate
StepDeliverU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ DeliverState("u2") /\ TrackLate
StepSendReadyU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendReady("u1") /\ TrackSameRev /\ TrackLate
StepSendReadyU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ClientSendReady("u2") /\ TrackSameRev /\ TrackLate
StepHandleReadyU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ServerHandleReady("u1") /\ TrackSameRev /\ TrackLate
StepHandleReadyU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ServerHandleReady("u2") /\ TrackSameRev /\ TrackLate
StepStallU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ MemberStallGrace("u1") /\ TrackSameRev /\ TrackLate
StepStallU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ MemberStallGrace("u2") /\ TrackSameRev /\ TrackLate
StepRejoinU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ RejoinGate("u1") /\ TrackSameRev /\ TrackLate
StepRejoinU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ RejoinGate("u2") /\ TrackSameRev /\ TrackLate
StepWaitForU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ WaitFor("u1") /\ TrackSameRev /\ TrackLate
StepWaitForU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ WaitFor("u2") /\ TrackSameRev /\ TrackLate
StepInSyncU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ InSync("u1") /\ TrackSameRev /\ TrackLate
StepInSyncU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ InSync("u2") /\ TrackSameRev /\ TrackLate
StepGoAwayU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ GoAway("u1") /\ TrackSameRev /\ TrackLate
StepGoAwayU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ GoAway("u2") /\ TrackSameRev /\ TrackLate
StepComeHereU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ComeHere("u1") /\ TrackSameRev /\ TrackLate
StepComeHereU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ComeHere("u2") /\ TrackSameRev /\ TrackLate
StepMovePlaceU1 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ MovePlace("u1") /\ TrackSameRev
StepMovePlaceU2 == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ MovePlace("u2") /\ TrackSameRev
StepTickGate == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ TickGate /\ TrackSameRev /\ TrackLate
StepTickGateAlone == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ TickGateAlone
StepResumeNow == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ResumeNow /\ TrackSameRev /\ TrackLate
StepSwitchItem == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = TRUE /\ SwitchToNewItem /\ TrackSameRev /\ TrackLate
StepChangeControl == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ChangeControl /\ TrackSameRev /\ TrackLate
StepStallPauseOnce == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ChangeStallPolicy("pause_once") /\ TrackSameRev /\ TrackLate
StepStallNever == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ChangeStallPolicy("never") /\ TrackSameRev /\ TrackLate
StepStallAlways == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ ChangeStallPolicy("always") /\ TrackSameRev /\ TrackLate
StepDebounceExpire == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ DebounceExpire /\ TrackSameRev /\ TrackLate
StepQueueChange == steps < MaxSteps /\ steps' = steps + 1 /\ justSwitchedItem' = FALSE /\ QueueChange /\ TrackLate

Next ==
    \/ StepSeekU1_10 \/ StepSeekU1_20 \/ StepSeekU2_10 \/ StepSeekU2_20
    \/ StepPlayU1 \/ StepPlayU2 \/ StepPauseU1 \/ StepPauseU2
    \/ StepNativePlayU1 \/ StepNativePlayU2
    \/ StepHandleCmdU1 \/ StepHandleCmdU2
    \/ StepDeliverU1 \/ StepDeliverU2
    \/ StepSendReadyU1 \/ StepSendReadyU2
    \/ StepHandleReadyU1 \/ StepHandleReadyU2
    \/ StepStallU1 \/ StepStallU2
    \/ StepRejoinU1 \/ StepRejoinU2
    \/ StepWaitForU1 \/ StepWaitForU2
    \/ StepInSyncU1 \/ StepInSyncU2
    \/ StepGoAwayU1 \/ StepGoAwayU2
    \/ StepComeHereU1 \/ StepComeHereU2
    \/ StepMovePlaceU1 \/ StepMovePlaceU2
    \/ StepTickGate \/ StepTickGateAlone \/ StepResumeNow \/ StepSwitchItem \/ StepChangeControl
    \/ StepStallPauseOnce \/ StepStallNever \/ StepStallAlways
    \/ StepDebounceExpire
    \/ StepQueueChange
    \/ Done

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ phase \in Phases
    /\ pos \in {0, 10, 20}
    /\ rev \in 1..MaxRev
    /\ waitResume \in BOOLEAN
    /\ changedBy \in Members \cup {"none"}
    /\ control \in Controls
    /\ stallPolicy \in StallPolicies
    /\ gate \in [Members -> Gates]
    /\ sameRev \in [Members -> BOOLEAN]

WaitingOnValid ==
    /\ (phase # "waiting" => WaitingOn = {})
    /\ WaitingOn \subseteq GateMembers

NoPlayingWithoutWatchers ==
    (phase = "playing") => HasPlayableWatcher

NewItemResetsCatchUp ==
    justSwitchedItem =>
        /\ (\A m \in Members : gate[m] # "catch_up")
        /\ (\A m \in Members : watching[m] => (gate[m] = "normal" /\ m \in WaitingOn))

\* The room follows its only watcher (Room::report), so it never sets that member aside.
SoleWatcherNeverSetAside ==
    \A m \in Members : Sole(m, watching) => gate[m] # "catch_up"

LateComerNotSetAside ==
    ~lateSetAside

ClientHoldNotClobbered ==
    ~holdClobbered

SameUserFreshToggleNotDebounced ==
    ~sameUserFreshDrop

NoStaleReadyAccepted ==
    ~staleReadyAccepted

NonHostNeverControlsUnderHostOnly ==
    ~nonHostControlLeak

=============================================================================
