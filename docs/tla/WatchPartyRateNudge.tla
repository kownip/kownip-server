---------------------- MODULE WatchPartyRateNudge -----------------------
(***************************************************************************)
(* Client playback-rate nudging, landing, re-landing, solo-watcher drift   *)
(* prevention, paused-player recovery, and drift prompt state machine for  *)
(* kownip Watch Party.                                                  *)
(*                                                                         *)
(* Models kow/apps/app/src/watch-party/controller.ts (step, nudge,      *)
(* landing) and kow/apps/app/src/watch-party/driver.ts (Driver.runStep, *)
(* readStart, report).                                                     *)
(*                                                                         *)
(* Drift units: 1 unit = 10ms.                                             *)
(*   RATE_STOP = 2 (20ms), RATE_START = 10 (100ms), READY_TOL = 50 (500ms),*)
(*   NUDGE_LIMIT = 50 (500ms), HARD_SEEK = 200 (2000ms).                   *)
(***************************************************************************)
EXTENDS Naturals, Integers

DriftValues == {-250, -60, -15, -5, 0, 5, 15, 60, 250}
AvgNull == 999
MaxSteps == 10

Abs(x) == IF x < 0 THEN -x ELSE x

\* One discrete step closer to 0 for a given drift value when nudging
StepTowardZero(d) ==
    CASE d = 250  -> 60
      [] d = 60   -> 15
      [] d = 15   -> 5
      [] d = 5    -> 0
      [] d = -250 -> -60
      [] d = -60  -> -15
      [] d = -15  -> -5
      [] d = -5   -> 0
      [] OTHER    -> 0

\* Exponentially smoothed average (DRIFT_SMOOTH = 0.3), rounded to DriftValues bucket
SmoothAvg(prevAvg, d) ==
    IF prevAvg = AvgNull THEN d
    ELSE LET raw == (7 * prevAvg + 3 * d) \div 10
         IN IF raw >= 200 THEN 250
            ELSE IF raw >= 50 THEN 60
            ELSE IF raw >= 10 THEN 15
            ELSE IF raw >= 2 THEN 5
            ELSE IF raw > -2 THEN 0
            ELSE IF raw > -10 THEN -5
            ELSE IF raw > -50 THEN -15
            ELSE IF raw > -200 THEN -60
            ELSE -250

DesiredRate(d) ==
    IF d > 0 THEN "fast" ELSE IF d < 0 THEN "slow" ELSE "normal"

VARIABLES
    roomPhase,      \* "playing" | "paused" | "waiting" | "ended"
    gate,           \* "normal" | "joining" | "catch_up"
    solo,           \* BOOLEAN: this device is the sole playable watching member
    canRate,        \* BOOLEAN: Driver.followsRate (never in WebKit) && prefs.nudge && startCheck === null
    localPaused,    \* BOOLEAN
    rate,           \* "slow" | "normal" | "fast"
    drift,          \* DriftValues (expected - local; >0 means behind room)
    landing,        \* "none" | "seeking" | "played"
    relanded,       \* BOOLEAN
    relandCount,    \* 0..2 (checks NoDoubleReland)
    nudgeAvg,       \* DriftValues \cup {AvgNull}
    nudgeOver,      \* BOOLEAN: NUDGE_CONFIRM satisfied
    nudgeResting,   \* BOOLEAN: restUntil active
    nudgeNow,       \* BOOLEAN: Nudge.now
    promptOpen,     \* BOOLEAN: DriftPrompt open
    stayBase,       \* 0 | 250
    inSyncSent,     \* BOOLEAN
    keyEpoch,       \* 1..2 (models room key change)
    pausedMissed,   \* BOOLEAN: ControllerStep ran while playing+localPaused+no landing without recovering
    rateFlipped,    \* BOOLEAN: rate jumped directly between "fast" and "slow" without passing "normal"
    offOver,        \* BOOLEAN: State.offSince is RELAND_CONFIRM old (more than READY_TOL off, no rate control)
    landAfter,      \* State.landAfter: "open" (null or passed) | "away" (Infinity) | "rest" (OFFSET_REST runs)
    returned,       \* BOOLEAN: the device was within READY_TOL since its last landing
    landRepeated,   \* BOOLEAN: BAD: an offset landing ran although the last landing had not brought the device back
    offStuck,       \* BOOLEAN: BAD: a confirmed offset that nothing corrects was left alone
    nudgedLand,     \* BOOLEAN: BAD: an offset landing on a device that can be nudged, or within READY_TOL
    smallReland,    \* BOOLEAN: StartResidualCheck triggered a pause+seek landing for Abs(res) <= NUDGE_LIMIT (50)
    steps           \* 0..MaxSteps (bounds model depth)

vars == <<
    roomPhase, gate, solo, canRate, localPaused, rate, drift, landing, relanded,
    relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen,
    stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland, steps,
    offOver, landAfter, returned, landRepeated, offStuck, nudgedLand
>>

\* The memory of the offset landing (controller.ts `follow`).
offset == <<offOver, landAfter, returned, landRepeated, offStuck, nudgedLand>>

\* A step with no landing: step() after `drift` is known, and the rest of `follow`.
OffsetStep ==
    LET in == Abs(drift) <= 50 \* READY_TOL
        follows == ~in /\ Abs(drift) < 200 /\ ~localPaused /\ ~promptOpen
                      /\ ~(solo /\ gate = "normal") \* the steps that run `follow`
    IN /\ offOver' = (IF follows THEN ~canRate ELSE offOver /\ ~in /\ ~(solo /\ gate = "normal"))
       /\ landAfter' = IF in /\ landAfter = "away" THEN "rest" ELSE landAfter
       /\ returned' = (returned \/ in)
       /\ offStuck' = (offStuck \/ (follows /\ ~canRate /\ offOver /\ returned /\ landAfter # "rest"))
       /\ UNCHANGED <<landRepeated, nudgedLand>>

\* `follow`: a device that cannot be nudged and has been off for RELAND_CONFIRM lands.
FollowLands == ~canRate /\ Abs(drift) > 50 /\ offOver /\ landAfter = "open"

FollowLanding ==
    /\ landing' = "seeking"
    /\ localPaused' = TRUE
    /\ rate' = "normal"
    /\ nudgeAvg' = AvgNull
    /\ nudgeOver' = FALSE
    /\ nudgeResting' = FALSE
    /\ nudgeNow' = FALSE
    /\ offOver' = FALSE
    /\ landAfter' = "away"
    /\ returned' = FALSE
    /\ landRepeated' = (landRepeated \/ ~returned)
    /\ nudgedLand' = (nudgedLand \/ canRate \/ Abs(drift) <= 50)
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relanded, relandCount, promptOpen, stayBase,
                   inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland, offStuck>>

\* startLanding: no offset landing until this one has brought the device back.
OffsetLanding ==
    /\ offOver' = FALSE
    /\ landAfter' = "away"
    /\ returned' = FALSE
    /\ UNCHANGED <<landRepeated, offStuck, nudgedLand>>

Init ==
    /\ roomPhase = "playing"
    /\ gate = "normal"
    /\ solo = FALSE
    /\ canRate \in BOOLEAN
    /\ localPaused = FALSE
    /\ rate = "normal"
    /\ drift = 0
    /\ landing = "none"
    /\ relanded = FALSE
    /\ relandCount = 0
    /\ nudgeAvg = AvgNull
    /\ nudgeOver = FALSE
    /\ nudgeResting = FALSE
    /\ nudgeNow = FALSE
    /\ promptOpen = FALSE
    /\ stayBase = 0
    /\ inSyncSent = FALSE
    /\ keyEpoch = 1
    /\ pausedMissed = FALSE
    /\ rateFlipped = FALSE
    /\ smallReland = FALSE
    /\ offOver = FALSE
    /\ landAfter = "open"
    /\ returned = TRUE
    /\ landRepeated = FALSE
    /\ offStuck = FALSE
    /\ nudgedLand = FALSE
    /\ steps = 0

\* Pure controller nudge() helper (controller.ts:175-210)
\* Uses smoothed drift (nextAvg) for rate choice, holds one steady rate while nudging, and stops + rests when
\* Abs(d) < RATE_STOP (2) OR drift crosses zero (preventing direct fast<->slow flip).
NudgeUpdate(d, curRate, cRate, avg, over, resting, nowFlag) ==
    IF ~cRate
    THEN <<"normal", AvgNull, FALSE, FALSE, FALSE>>
    ELSE LET nextAvg == SmoothAvg(avg, d)
             des == DesiredRate(nextAvg)
             crossed == (curRate = "fast" /\ d <= 0) \/ (curRate = "slow" /\ d >= 0)
         IN IF curRate # "normal"
            THEN IF Abs(d) < 2 \/ crossed \* RATE_STOP (20ms) or zero-crossing
                 THEN <<"normal", AvgNull, FALSE, TRUE, FALSE>>
                 ELSE <<curRate, nextAvg, over, resting, nowFlag>> \* hold steady rate
            ELSE IF nowFlag
                 THEN IF Abs(d) >= 2 /\ des # "normal"
                      THEN <<des, nextAvg, over, resting, FALSE>>
                      ELSE <<curRate, nextAvg, over, resting, FALSE>>
                 ELSE IF Abs(nextAvg) <= 10 \* RATE_START (100ms)
                      THEN <<curRate, nextAvg, FALSE, resting, FALSE>>
                      ELSE IF ~over
                           THEN <<curRate, nextAvg, TRUE, resting, FALSE>>
                           ELSE IF resting
                                THEN <<curRate, nextAvg, over, resting, FALSE>>
                                ELSE <<des, nextAvg, FALSE, resting, FALSE>>

\* Controller step() (controller.ts)
ControllerStep ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ IF roomPhase # "playing"
       THEN /\ landing' = "none"
            /\ localPaused' = TRUE
            /\ rate' = "normal"
            /\ drift' = 0
            /\ nudgeAvg' = AvgNull
            /\ nudgeOver' = FALSE
            /\ nudgeResting' = FALSE
            /\ nudgeNow' = FALSE
            /\ promptOpen' = FALSE
            /\ UNCHANGED <<roomPhase, gate, solo, canRate, relanded, relandCount, stayBase,
                           inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
            /\ UNCHANGED offset
       ELSE IF landing # "none"
            THEN IF landing = "played"
                 THEN IF ~localPaused
                      THEN /\ landing' = "none"
                           /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, drift, relanded,
                                          relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow,
                                          promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                           /\ UNCHANGED offset
                      ELSE \* PLAY_GRACE fallback: re-seek with doubled lead
                           /\ landing' = "seeking"
                           /\ rate' = "normal"
                           /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, relanded,
                                          relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow,
                                          promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                           /\ UNCHANGED offset
                 ELSE \* landing = "seeking" -> ready to playAt
                      /\ landing' = "played"
                      /\ localPaused' = FALSE
                      /\ drift' \in {-60, -15, 0, 15, 60}
                      /\ UNCHANGED <<roomPhase, gate, solo, canRate, rate, relanded,
                                     relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow,
                                     promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                      /\ UNCHANGED offset
            ELSE \* Normal playing step
                 LET absD == Abs(drift)
                 IN CASE gate = "joining" ->
                         IF localPaused \/ absD > 50
                         THEN /\ landing' = "seeking"
                              /\ localPaused' = TRUE
                              /\ rate' = "normal"
                              /\ nudgeAvg' = AvgNull
                              /\ nudgeOver' = FALSE
                              /\ nudgeResting' = FALSE
                              /\ nudgeNow' = FALSE
                              /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relanded, relandCount,
                                             promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                              /\ OffsetLanding
                         ELSE LET res == NudgeUpdate(drift, rate, canRate, nudgeAvg, nudgeOver, nudgeResting, nudgeNow)
                                  flipped == (rate = "fast" /\ res[1] = "slow") \/ (rate = "slow" /\ res[1] = "fast")
                              IN /\ rate' = res[1]
                                 /\ rateFlipped' = (rateFlipped \/ flipped)
                                 /\ nudgeAvg' = res[2]
                                 /\ nudgeOver' = res[3]
                                 /\ nudgeResting' = res[4]
                                 /\ nudgeNow' = res[5]
                                 /\ inSyncSent' = TRUE
                                 /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, landing,
                                                relanded, relandCount, promptOpen, stayBase, keyEpoch, pausedMissed, smallReland>>
                                 /\ OffsetStep
                      [] gate = "catch_up" ->
                         IF localPaused
                         THEN IF absD <= 50
                              THEN \* Already within READY_TOL: reset rate and immediate playAt without landing seek
                                   /\ localPaused' = FALSE
                                   /\ rate' = "normal"
                                   /\ nudgeAvg' = AvgNull
                                   /\ nudgeOver' = FALSE
                                   /\ nudgeResting' = FALSE
                                   /\ nudgeNow' = FALSE
                                   /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, landing, relanded,
                                                  relandCount, promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                   /\ OffsetStep
                              ELSE /\ landing' = "seeking"
                                   /\ localPaused' = TRUE
                                   /\ rate' = "normal"
                                   /\ nudgeAvg' = AvgNull
                                   /\ nudgeOver' = FALSE
                                   /\ nudgeResting' = FALSE
                                   /\ nudgeNow' = FALSE
                                   /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relanded, relandCount,
                                                  promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                   /\ OffsetLanding
                         ELSE IF absD >= 200
                         THEN /\ landing' = "seeking"
                              /\ localPaused' = TRUE
                              /\ rate' = "normal"
                              /\ nudgeAvg' = AvgNull
                              /\ nudgeOver' = FALSE
                              /\ nudgeResting' = FALSE
                              /\ nudgeNow' = FALSE
                              /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relanded, relandCount,
                                             promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                              /\ OffsetLanding
                         ELSE IF FollowLands THEN FollowLanding
                         ELSE LET res == NudgeUpdate(drift, rate, canRate, nudgeAvg, nudgeOver, nudgeResting, nudgeNow)
                                  flipped == (rate = "fast" /\ res[1] = "slow") \/ (rate = "slow" /\ res[1] = "fast")
                              IN /\ rate' = res[1]
                                 /\ rateFlipped' = (rateFlipped \/ flipped)
                                 /\ nudgeAvg' = res[2]
                                 /\ nudgeOver' = res[3]
                                 /\ nudgeResting' = res[4]
                                 /\ nudgeNow' = res[5]
                                 /\ pausedMissed' = (pausedMissed \/ localPaused)
                                 /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, landing,
                                                relanded, relandCount, promptOpen, stayBase, inSyncSent, keyEpoch, smallReland>>
                                 /\ OffsetStep
                      [] OTHER -> \* gate = "normal"
                         IF localPaused
                         THEN IF absD <= 50
                              THEN \* Already within READY_TOL: reset rate and immediate playAt without landing seek
                                   /\ localPaused' = FALSE
                                   /\ rate' = "normal"
                                   /\ nudgeAvg' = AvgNull
                                   /\ nudgeOver' = FALSE
                                   /\ nudgeResting' = FALSE
                                   /\ nudgeNow' = FALSE
                                   /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, landing, relanded,
                                                  relandCount, promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                   /\ OffsetStep
                              ELSE /\ landing' = "seeking"
                                   /\ localPaused' = TRUE
                                   /\ rate' = "normal"
                                   /\ promptOpen' = FALSE
                                   /\ nudgeAvg' = AvgNull
                                   /\ nudgeOver' = FALSE
                                   /\ nudgeResting' = FALSE
                                   /\ nudgeNow' = FALSE
                                   /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relanded, relandCount,
                                                  stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                   /\ OffsetLanding
                         ELSE IF solo
                         THEN \* Sole watching member: never rate-nudge, never re-land, never prompt; moss re-anchors via report.
                              /\ rate' = "normal"
                              /\ promptOpen' = FALSE
                              /\ stayBase' = 0
                              /\ nudgeAvg' = AvgNull
                              /\ nudgeOver' = FALSE
                              /\ nudgeResting' = FALSE
                              /\ nudgeNow' = FALSE
                              /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, landing,
                                             relanded, relandCount, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                              /\ OffsetStep
                         ELSE IF promptOpen
                         THEN IF absD < 200
                              THEN /\ promptOpen' = FALSE
                                   /\ stayBase' = 0
                                   /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, drift, landing,
                                                  relanded, relandCount, nudgeAvg, nudgeOver, nudgeResting,
                                                  nudgeNow, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                   /\ OffsetStep
                              ELSE \/ ( /\ promptOpen' = FALSE
                                        /\ landing' = "seeking"
                                        /\ localPaused' = TRUE
                                        /\ rate' = "normal"
                                        /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relanded, relandCount,
                                                       nudgeAvg, nudgeOver, nudgeResting, nudgeNow,
                                                       stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                        /\ OffsetLanding)
                                   \/ ( /\ promptOpen' = FALSE
                                        /\ stayBase' = absD
                                        /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, drift, landing,
                                                       relanded, relandCount, nudgeAvg, nudgeOver, nudgeResting,
                                                       nudgeNow, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                        /\ OffsetStep)
                         ELSE IF absD < 200
                              THEN IF FollowLands THEN FollowLanding
                                   ELSE LET res == NudgeUpdate(drift, rate, canRate, nudgeAvg, nudgeOver, nudgeResting, nudgeNow)
                                       flipped == (rate = "fast" /\ res[1] = "slow") \/ (rate = "slow" /\ res[1] = "fast")
                                   IN /\ rate' = res[1]
                                      /\ rateFlipped' = (rateFlipped \/ flipped)
                                      /\ nudgeAvg' = res[2]
                                      /\ nudgeOver' = res[3]
                                      /\ nudgeResting' = res[4]
                                      /\ nudgeNow' = res[5]
                                      /\ stayBase' = 0
                                      /\ pausedMissed' = (pausedMissed \/ localPaused)
                                      /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, landing,
                                                     relanded, relandCount, promptOpen, inSyncSent, keyEpoch, smallReland>>
                                      /\ OffsetStep
                              ELSE IF relanded /\ stayBase = 0
                                   THEN /\ landing' = "seeking"
                                        /\ localPaused' = TRUE
                                        /\ rate' = "normal"
                                        /\ relanded' = TRUE
                                        /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, relandCount,
                                                       nudgeAvg, nudgeOver, nudgeResting, nudgeNow,
                                                       promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                        /\ OffsetLanding
                                   ELSE IF stayBase # 0 /\ absD <= stayBase
                                        THEN /\ rate' = "normal"
                                             /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, landing,
                                                            relanded, relandCount, nudgeAvg, nudgeOver, nudgeResting,
                                                            nudgeNow, promptOpen, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                             /\ OffsetStep
                                        ELSE /\ rate' = "normal"
                                             /\ promptOpen' = TRUE
                                             /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, drift, landing,
                                                            relanded, relandCount, nudgeAvg, nudgeOver, nudgeResting,
                                                            nudgeNow, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                                             /\ OffsetStep

\* Start residual check after playAt (controller.ts:317-333)
\* Only errors > NUDGE_LIMIT (50) trigger a pause+seek re-land; smaller errors (<= 50) nudge when canRate else accept.
StartResidualCheck(res) ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ roomPhase = "playing"
    /\ landing = "none"
    /\ ~localPaused
    /\ ~(solo /\ gate = "normal")
    /\ IF ~relanded /\ Abs(res) > 50
       THEN /\ landing' = "seeking"
            /\ localPaused' = TRUE
            /\ rate' = "normal"
            /\ relanded' = TRUE
            /\ relandCount' = IF relandCount < 2 THEN relandCount + 1 ELSE 2
            /\ promptOpen' = FALSE
            /\ smallReland' = (smallReland \/ Abs(res) <= 50)
            /\ UNCHANGED <<roomPhase, gate, solo, canRate, drift, nudgeAvg, nudgeOver, nudgeResting,
                           nudgeNow, stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped>>
            /\ OffsetLanding
       ELSE IF canRate /\ Abs(res) > 10
            THEN /\ nudgeNow' = TRUE
                 /\ drift' = res
                 /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, landing, relanded,
                                relandCount, nudgeAvg, nudgeOver, nudgeResting, promptOpen,
                                stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                 /\ UNCHANGED offset
            ELSE UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, drift, landing, relanded,
                             relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen,
                             stayBase, inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                 /\ UNCHANGED offset

\* Driver.checkRateJump (driver.ts): engine clock jumped >= 150ms on playbackRate change -> disables rateOk.
RateJumpDetected ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ roomPhase = "playing"
    /\ ~localPaused
    /\ landing = "none"
    /\ canRate
    /\ rate # "normal"
    /\ canRate' = FALSE
    /\ rate' = "normal"
    /\ drift' = 60
    /\ UNCHANGED <<roomPhase, gate, solo, localPaused, landing, relanded, relandCount,
                   nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase,
                   inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* Physical playback effect of active nudge rate (moves drift toward 0)
RateProgress ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ roomPhase = "playing"
    /\ ~localPaused
    /\ rate # "normal"
    /\ drift' = StepTowardZero(drift)
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, landing, relanded, relandCount,
                   nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase, inSyncSent,
                   keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* Solo watcher sends report -> moss re-anchors room timeline to solo watcher (drift -> 0)
SoloReportReanchor ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ roomPhase = "playing"
    /\ gate = "normal"
    /\ solo
    /\ ~localPaused
    /\ landing = "none"
    /\ drift # 0
    /\ drift' = 0
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, landing, relanded, relandCount,
                   nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase, inSyncSent,
                   keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* External pause (e.g., missed anchor during seek, or browser paused element)
ExternalPause ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ roomPhase = "playing"
    /\ landing = "none"
    /\ ~localPaused
    /\ localPaused' = TRUE
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, rate, drift, landing, relanded, relandCount,
                   nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase, inSyncSent,
                   keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* Network stall or external drift spike (including zero-crossing overshoot spike)
DriftSpike(d) ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ roomPhase = "playing"
    /\ landing = "none"
    /\ drift # d
    /\ drift' = d
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, landing, relanded, relandCount,
                   nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase, inSyncSent,
                   keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* User toggles "Smooth catch-up" pref (RoomSettings.tsx)
ToggleNudgePref ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ canRate' = ~canRate
    /\ UNCHANGED <<roomPhase, gate, solo, localPaused, rate, drift, landing, relanded, relandCount,
                   nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase, inSyncSent,
                   keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* A second watcher joins or leaves (Driver.handle('members') updates solo and runs step synchronously)
ToggleSolo ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ solo' = ~solo
    /\ IF ~solo
       THEN /\ promptOpen' = FALSE
            /\ IF gate = "normal" /\ roomPhase = "playing" /\ ~localPaused /\ landing = "none"
               THEN /\ rate' = "normal"
                    /\ stayBase' = 0
                    /\ nudgeAvg' = AvgNull
                    /\ nudgeOver' = FALSE
                    /\ nudgeResting' = FALSE
                    /\ nudgeNow' = FALSE
                    /\ UNCHANGED <<roomPhase, gate, canRate, localPaused, drift, landing, relanded, relandCount,
                                   inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
                    /\ UNCHANGED offset
               ELSE UNCHANGED <<roomPhase, gate, canRate, localPaused, rate, drift, landing, relanded, relandCount,
                                nudgeAvg, nudgeOver, nudgeResting, nudgeNow, stayBase, inSyncSent,
                                keyEpoch, pausedMissed, rateFlipped, smallReland>>
                    /\ UNCHANGED offset
       ELSE UNCHANGED <<roomPhase, gate, canRate, localPaused, rate, drift, landing, relanded, relandCount,
                       nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase, inSyncSent,
                       keyEpoch, pausedMissed, rateFlipped, smallReland>>
            /\ UNCHANGED offset

\* Room pauses or seeks (new keyEpoch resets relanded, prompt, nudge, landing, inSyncSent)
RoomChangeKey(newP) ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ keyEpoch < 2
    /\ keyEpoch' = keyEpoch + 1
    /\ roomPhase' = newP
    /\ landing' = "none"
    /\ relanded' = FALSE
    /\ relandCount' = 0
    /\ promptOpen' = FALSE
    /\ stayBase' = 0
    /\ inSyncSent' = FALSE
    /\ nudgeAvg' = AvgNull
    /\ nudgeOver' = FALSE
    /\ nudgeResting' = FALSE
    /\ nudgeNow' = FALSE
    /\ UNCHANGED <<gate, solo, canRate, localPaused, rate, drift, pausedMissed, rateFlipped, smallReland>>
    /\ offOver' = FALSE
    /\ landAfter' = "open"
    /\ returned' = TRUE
    /\ UNCHANGED <<landRepeated, offStuck, nudgedLand>>

\* Nudge rest timer expires
RestExpire ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ nudgeResting
    /\ nudgeResting' = FALSE
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, drift, landing, relanded,
                   relandCount, nudgeAvg, nudgeOver, nudgeNow, promptOpen, stayBase,
                   inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

\* OFFSET_REST runs out
OffsetRestExpire ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ landAfter = "rest"
    /\ landAfter' = "open"
    /\ UNCHANGED <<roomPhase, gate, solo, canRate, localPaused, rate, drift, landing, relanded,
                   relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow, promptOpen, stayBase,
                   inSyncSent, keyEpoch, pausedMissed, rateFlipped, smallReland,
                   offOver, returned, landRepeated, offStuck, nudgedLand>>

\* Gate changes between normal, joining, catch_up (Driver.handle runs step synchronously -> closes DriftPrompt, resets solo rate)
ChangeGate(g) ==
    /\ steps < MaxSteps
    /\ steps' = steps + 1
    /\ gate # g
    /\ gate' = g
    /\ inSyncSent' = IF g # "joining" THEN FALSE ELSE inSyncSent
    /\ promptOpen' = IF g # "normal" THEN FALSE ELSE promptOpen
    /\ rate' = IF g = "normal" /\ solo /\ roomPhase = "playing" /\ ~localPaused /\ landing = "none" THEN "normal" ELSE rate
    /\ UNCHANGED <<roomPhase, solo, canRate, localPaused, drift, landing, relanded,
                   relandCount, nudgeAvg, nudgeOver, nudgeResting, nudgeNow,
                   stayBase, keyEpoch, pausedMissed, rateFlipped, smallReland>>
    /\ UNCHANGED offset

Done ==
    /\ steps = MaxSteps
    /\ UNCHANGED vars

Next ==
    \/ ControllerStep
    \/ StartResidualCheck(15) \/ StartResidualCheck(60) \/ StartResidualCheck(-60)
    \/ RateJumpDetected
    \/ RateProgress
    \/ SoloReportReanchor
    \/ ExternalPause
    \/ DriftSpike(15) \/ DriftSpike(-15) \/ DriftSpike(60) \/ DriftSpike(250) \/ DriftSpike(0)
    \/ ToggleNudgePref
    \/ ToggleSolo
    \/ RoomChangeKey("paused") \/ RoomChangeKey("playing")
    \/ RestExpire
    \/ OffsetRestExpire
    \/ ChangeGate("normal") \/ ChangeGate("joining") \/ ChangeGate("catch_up")
    \/ Done

Spec == Init /\ [][Next]_vars

\* ---- Invariants ----

TypeOK ==
    /\ roomPhase \in {"playing", "paused", "waiting", "ended"}
    /\ gate \in {"normal", "joining", "catch_up"}
    /\ solo \in BOOLEAN
    /\ canRate \in BOOLEAN
    /\ rate \in {"slow", "normal", "fast"}
    /\ drift \in DriftValues
    /\ landing \in {"none", "seeking", "played"}
    /\ relandCount \in 0..2
    /\ landAfter \in {"open", "away", "rest"}

\* 1. Within one key epoch, startResidualMs causes at most one re-land.
NoDoubleReland ==
    relandCount <= 1

\* 2. While landing, playback rate is never left skewed (always reset to normal on landing).
RateNormalDuringLanding ==
    (landing # "none") => (rate = "normal")

\* 3. A DriftPrompt only opens in normal gate while playing and NOT solo.
PromptOnlyInNormalPlaying ==
    promptOpen => (gate = "normal" /\ roomPhase = "playing" /\ ~solo)

\* 4. A room key change resets inSyncSent for joining clients so they can re-sync if an earlier in_sync missed Playing.
InSyncResetsOnRoomChange ==
    (gate = "joining" /\ roomPhase # "playing") => ~inSyncSent

\* 5. A solo watching member in normal gate while playing never runs a skewed playback rate or drift prompt.
SoloNeverNudgesOrPrompts ==
    (solo /\ gate = "normal" /\ roomPhase = "playing" /\ ~localPaused /\ landing = "none")
        => (rate = "normal" /\ ~promptOpen)

\* 6. Playback rate never flips directly from fast to slow (or slow to fast) across zero without stopping at normal.
NoRateFlipWithoutNormal ==
    ~rateFlipped

\* 7. A local paused player while roomPhase = "playing" is always recovered by ControllerStep (never left paused).
PausedPlayerRecoversOnStep ==
    ~pausedMissed

\* 8. Start residuals <= NUDGE_LIMIT (500ms) never trigger a disruptive pause+seek re-land (even when canRate = FALSE).
NoSmallStartReland ==
    ~smallReland

\* 9. A landing that missed is never repeated for the offset it left: no seek storm.
NoRepeatedOffsetLanding ==
    ~landRepeated

\* 10. An offset above READY_TOL on a device that cannot be nudged is landed once it is confirmed, unless the rest
\*     after the last landing still runs: it never stays between READY_TOL and HARD_SEEK for good.
OffsetIsLanded ==
    ~offStuck

\* 11. Only a device that cannot be nudged lands for an offset below HARD_SEEK, and only above READY_TOL.
NudgedDeviceNeverLandsForOffset ==
    ~nudgedLand

=============================================================================
