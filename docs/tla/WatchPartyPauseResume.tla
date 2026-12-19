--------------------- MODULE WatchPartyPauseResume ----------------------
(***************************************************************************)
(* One device (a phone that cannot change its rate, or one that can)      *)
(* through repeated room pause -> wait -> play cycles.                     *)
(*                                                                         *)
(* Promise: after the room pauses and plays again, the device does not     *)
(* jump around. It seeks only while the room is paused and the picture has *)
(* stopped (PAUSE_SETTLE), at most once to start, and never while it is    *)
(* steady and playing, with one exception: a device that cannot change its *)
(* rate and stays more than READY_TOL off lands once for it. A landing     *)
(* that misses is not repeated.                                            *)
(*                                                                         *)
(* Models kow/apps/app/src/watch-party/controller.ts `step`: `pausedAt` *)
(* and `holdAtRoomPosition` (PAUSE_SETTLE, SETTLE), the                    *)
(* `serverNow < anchor` branch, `startLanding`, the                        *)
(* `startResidualMs > NUDGE_LIMIT` re-land with `relanded`, the            *)
(* paused-player recovery (`playAt` within READY_TOL), and the steady      *)
(* `abs < HARD_SEEK` branch (`follow`: the nudge, or the offset landing    *)
(* with `landAfter`).                                                      *)
(*                                                                         *)
(* Offset classes (|device position - room position|):                     *)
(*   zero  <= SETTLE (100 ms)   small <= NUDGE_LIMIT, READY_TOL (500 ms)   *)
(*   mid   < HARD_SEEK (2000 ms)     big   >= HARD_SEEK                    *)
(***************************************************************************)
EXTENDS Naturals

Offsets == {"zero", "small", "mid", "big"}
MaxCycles == 3
MaxSteps == 14

VARIABLES
    room,        \* "playing" | "paused"
    settle,      \* pausedAt: "none" | "fresh" (< PAUSE_SETTLE) | "settled"
    anchored,    \* serverNow >= room.anchor (only while room is playing)
    dev,         \* "playing" | "paused"
    off,         \* offset class of the device against the room position
    canRate,     \* Input.canRate: the element follows a playback rate
    landing,     \* "none" | "seeking"  (startLanding in flight)
    relanded,    \* State.relanded
    resPending,  \* a playAt start whose residual is not measured yet
    seeksPlay,   \* seeks the device made since the room last started playing
    seekFresh,   \* BAD: a seek ran while the pause was still fresh
    steadySeek,  \* BAD: a seek ran while steady and playing, below HARD_SEEK, and not for an offset above
                 \*      READY_TOL on a device that cannot change its rate
    landAfter,   \* State.landAfter: "open" | "away" (the last landing has not brought it back) | "rest"
    missedSeek,  \* BAD: an offset landing straight after a landing that missed
    clean,       \* no mid start residual and no drift spike since the room played
    settledAtPlay, \* the device was at the room position (zero) when the room played
    cycles,
    steps

vars == <<room, settle, anchored, dev, off, canRate, landing, relanded, resPending,
          seeksPlay, seekFresh, steadySeek, landAfter, missedSeek, clean, settledAtPlay, cycles, steps>>

Init ==
    /\ room = "paused"
    /\ settle = "settled"
    /\ anchored = FALSE
    /\ dev = "paused"
    /\ off = "zero"
    /\ canRate \in BOOLEAN
    /\ landing = "none"
    /\ relanded = FALSE
    /\ resPending = FALSE
    /\ seeksPlay = 0
    /\ seekFresh = FALSE
    /\ steadySeek = FALSE
    /\ landAfter = "open"
    /\ missedSeek = FALSE
    /\ clean = TRUE
    /\ settledAtPlay = FALSE
    /\ cycles = 0
    /\ steps = 0

Tick == /\ steps < MaxSteps /\ steps' = steps + 1

\* Room: Play -> Pause. `pausedAt` is set only when no landing was in flight (fromPlay).
RoomPause ==
    /\ Tick
    /\ room = "playing"
    /\ room' = "paused"
    /\ settle' = IF landing = "none" THEN "fresh" ELSE "none"
    /\ landing' = "none"
    /\ relanded' = FALSE
    /\ resPending' = FALSE
    /\ anchored' = FALSE
    /\ off' \in {"zero", "small", "mid"}   \* where the device stopped against the room's pause position
    /\ UNCHANGED <<dev, canRate, seeksPlay, seekFresh, steadySeek, clean, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

\* PAUSE_SETTLE elapses.
SettleElapses ==
    /\ Tick
    /\ room = "paused" /\ settle = "fresh"
    /\ settle' = "settled"
    /\ UNCHANGED <<room, anchored, dev, off, canRate, landing, relanded, resPending,
                   seeksPlay, seekFresh, steadySeek, clean, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

\* step(), room not playing: holdAtRoomPosition. Pause; seek only when the settle wait is over.
PausedStep ==
    /\ Tick
    /\ room = "paused"
    /\ dev = "playing" \/ off # "zero"
    /\ dev' = "paused"
    /\ IF off # "zero" /\ settle # "fresh"
       THEN off' = "zero"
       ELSE off' = off
    /\ seekFresh' = (seekFresh \/ (off # "zero" /\ settle = "fresh" /\ off' = "zero"))
    /\ UNCHANGED <<room, settle, anchored, canRate, landing, relanded, resPending,
                   seeksPlay, steadySeek, clean, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

\* Room: Pause -> Play with a future anchor. A new key clears pausedAt.
RoomPlay ==
    /\ Tick
    /\ room = "paused" /\ cycles < MaxCycles
    /\ dev = "paused"
    /\ room' = "playing"
    /\ settle' = "none"
    /\ anchored' = FALSE
    /\ relanded' = FALSE
    /\ landing' = "none"
    /\ resPending' = FALSE
    /\ seeksPlay' = 0
    /\ clean' = TRUE
    /\ settledAtPlay' = (off = "zero")
    /\ cycles' = cycles + 1
    /\ UNCHANGED <<dev, off, canRate, seekFresh, steadySeek>>
    /\ landAfter' = "open"
    /\ UNCHANGED missedSeek

\* step(), serverNow < anchor: holdAtRoomPosition (no wait: pausedAt is null), then playAt when settled.
PreAnchorStep ==
    /\ Tick
    /\ room = "playing" /\ ~anchored /\ dev = "paused" /\ ~resPending
    /\ IF off # "zero"
       THEN /\ off' = "zero"
            /\ seeksPlay' = seeksPlay + 1
            /\ UNCHANGED <<dev, resPending>>
       ELSE /\ dev' = "playing"
            /\ resPending' = TRUE
            /\ UNCHANGED <<off, seeksPlay>>
    /\ UNCHANGED <<room, settle, anchored, canRate, landing, relanded, seekFresh,
                   steadySeek, clean, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

AnchorPasses ==
    /\ Tick
    /\ room = "playing" /\ ~anchored
    /\ anchored' = TRUE
    /\ UNCHANGED <<room, settle, dev, off, canRate, landing, relanded, resPending,
                   seeksPlay, seekFresh, steadySeek, clean, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

\* step(), anchor passed, local.paused, no landing: playAt within READY_TOL, otherwise startLanding.
PausedAfterAnchor ==
    /\ Tick
    /\ room = "playing" /\ anchored /\ dev = "paused" /\ landing = "none" /\ ~resPending
    /\ IF off \in {"zero", "small"}
       THEN /\ dev' = "playing"
            /\ resPending' = TRUE
            /\ UNCHANGED <<landing, seeksPlay>>
       ELSE /\ landing' = "seeking"
            /\ seeksPlay' = seeksPlay + 1
            /\ UNCHANGED <<dev, resPending>>
    /\ UNCHANGED <<room, settle, anchored, off, canRate, relanded, seekFresh,
                   steadySeek, clean, settledAtPlay, cycles>>
    /\ landAfter' = IF landing' = "seeking" THEN "away" ELSE landAfter
    /\ UNCHANGED missedSeek

\* The landing seek finished and playAt fired: the device is at its target, its start is measured next.
LandingDone ==
    /\ Tick
    /\ room = "playing" /\ landing = "seeking"
    /\ landing' = "none"
    /\ dev' = "playing"
    /\ off' = "zero"
    /\ resPending' = TRUE
    /\ UNCHANGED <<room, settle, anchored, canRate, relanded, seeksPlay, seekFresh,
                   steadySeek, clean, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

\* Driver.readStart -> Input.startResidualMs, evaluated once per start.
StartMeasured(r) ==
    /\ Tick
    /\ room = "playing" /\ anchored /\ dev = "playing" /\ landing = "none" /\ resPending
    /\ resPending' = FALSE
    /\ IF r = "mid" /\ ~relanded           \* |residual| > NUDGE_LIMIT and not yet re-landed
       THEN /\ landing' = "seeking"
            /\ dev' = "paused"
            /\ relanded' = TRUE
            /\ seeksPlay' = seeksPlay + 1
            /\ clean' = (clean /\ r # "mid")
            /\ UNCHANGED off
       ELSE /\ off' = r                      \* <= NUDGE_LIMIT: accepted or nudged away, never a re-land
            /\ clean' = (clean /\ r # "mid")
            /\ UNCHANGED <<landing, dev, relanded, seeksPlay>>
    /\ UNCHANGED <<room, settle, anchored, canRate, seekFresh, steadySeek, settledAtPlay, cycles>>
    /\ landAfter' = IF landing' = "seeking" THEN "away" ELSE landAfter
    /\ UNCHANGED missedSeek

\* step(), normal gate, playing, steady: abs < HARD_SEEK nudges, or lands a device that cannot change its rate and is
\* more than READY_TOL off (the RELAND_CONFIRM wait is abstract); abs >= HARD_SEEK prompts or, after our own landing
\* (relanded), lands again.
OffsetLands == off = "mid" /\ ~canRate /\ landAfter = "open"

SteadyStep ==
    /\ Tick
    /\ room = "playing" /\ anchored /\ dev = "playing" /\ landing = "none" /\ ~resPending
    /\ IF OffsetLands \/ (off = "big" /\ relanded)
       THEN /\ landing' = "seeking"
            /\ dev' = "paused"
            /\ seeksPlay' = seeksPlay + 1
            /\ landAfter' = "away"
            /\ UNCHANGED off
       ELSE /\ off' = IF canRate /\ off \in {"small", "mid"} THEN "zero" ELSE off   \* nudge converges; big: DriftPrompt
            /\ landAfter' = IF off \in {"zero", "small"} /\ landAfter = "away" THEN "rest" ELSE landAfter
            /\ UNCHANGED <<landing, dev, seeksPlay>>
    /\ steadySeek' = (steadySeek \/ (landing' = "seeking" /\ off # "big" /\ ~(off = "mid" /\ ~canRate)))
    /\ missedSeek' = (missedSeek \/ (landing' = "seeking" /\ off # "big" /\ landAfter = "away"))
    /\ UNCHANGED <<room, settle, anchored, canRate, relanded, resPending, seekFresh,
                   clean, settledAtPlay, cycles>>

\* OFFSET_REST runs out.
OffsetRestOver ==
    /\ Tick
    /\ room = "playing" /\ landAfter = "rest"
    /\ landAfter' = "open"
    /\ UNCHANGED <<room, settle, anchored, dev, off, canRate, landing, relanded, resPending,
                   seeksPlay, seekFresh, steadySeek, missedSeek, clean, settledAtPlay, cycles>>

\* A network stall or decode hiccup moves a steady device far from the room.
DriftSpike ==
    /\ Tick
    /\ room = "playing" /\ anchored /\ dev = "playing" /\ landing = "none" /\ ~resPending
    /\ off # "big"
    /\ off' \in {"mid", "big"}
    /\ clean' = FALSE
    /\ UNCHANGED <<room, settle, anchored, dev, canRate, landing, relanded, resPending,
                   seeksPlay, seekFresh, steadySeek, settledAtPlay, cycles>>
    /\ UNCHANGED <<landAfter, missedSeek>>

Done == UNCHANGED vars

Next ==
    \/ RoomPause \/ SettleElapses \/ PausedStep \/ RoomPlay
    \/ PreAnchorStep \/ AnchorPasses \/ PausedAfterAnchor \/ LandingDone
    \/ StartMeasured("zero") \/ StartMeasured("small") \/ StartMeasured("mid")
    \/ SteadyStep \/ OffsetRestOver \/ DriftSpike
    \/ Done

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ room \in {"playing", "paused"}
    /\ settle \in {"none", "fresh", "settled"}
    /\ dev \in {"playing", "paused"}
    /\ off \in Offsets
    /\ landing \in {"none", "seeking"}
    /\ seeksPlay \in 0..4
    /\ landAfter \in {"open", "away", "rest"}

\* 1. A seek never runs while the pause is fresh: a quick pause and play moves nothing.
NoSeekWhilePauseFresh == ~seekFresh

\* 2. A steady, playing device below HARD_SEEK never seeks (only the rate may change), except one that cannot change
\*    its rate and is more than READY_TOL off.
NoSteadySeek == ~steadySeek

\* 2b. A landing that misses is not repeated for the offset it left.
NoSeekAfterMissedLanding == ~missedSeek

\* 3. Without a big start error or a drift spike, a play costs at most one seek.
CleanPlayAtMostOneSeek == clean => seeksPlay <= 1

\* 4. A device that paused and waited at the room position starts without any seek (the reported jumping case).
PausedAndWaitedStartsWithoutSeek == (settledAtPlay /\ clean) => seeksPlay = 0


=============================================================================
