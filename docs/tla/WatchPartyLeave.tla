------------------------- MODULE WatchPartyLeave -------------------------
(***************************************************************************)
(* The page leaves a Watch Party room (Leave, End, removed, the room       *)
(* ended) and its player stays open and plays on its own.                  *)
(*                                                                         *)
(* Promise: a picture that is paused in the room stays paused, and a room  *)
(* that plays leaves the picture playing. That holds in every moment: in   *)
(* the warm-up, before the driver moved the element to the room's state,   *)
(* while the person's own press waits for moss, and behind the loading     *)
(* screen.                                                                 *)
(*                                                                         *)
(* Models kow/apps/app/src/watch-party/driver.ts: `release`, `runStep`     *)
(* (one step brings the element to the room's state), `startProbe`,        *)
(* `endProbe`, `userPlay`, `userPause`; player/controller/                 *)
(* PlayerController.ts: `attachSync`, `hold`, `resume`                     *)
(* (`resumeAfterHold`); player/PlayerHost.tsx: the two effects on `intro`  *)
(* and `sync`, which run again when the room goes.                         *)
(*                                                                         *)
(* `Release` FALSE is the code before `release`: the room let go of the    *)
(* element and nothing told the controller, whose flag still said "play"   *)
(* from the first load. It must break `LeavingStartsNothing`.              *)
(* Time, positions and the browser's refusal of a play are not modelled.   *)
(* The end of the room is no phase: `Room::handle` sends no last State when *)
(* the room is over, so the device leaves from the phase it knew.          *)
(***************************************************************************)
EXTENDS Naturals

CONSTANT Release
MaxSteps == 9

VARIABLES
    room,     \* the room's phase as this device knows it: "playing" | "paused" | "waiting"
    paused,   \* el.paused
    probing,  \* the warm-up plays the element
    hold,     \* the person's press was sent and not answered (holdUntil)
    intro,    \* the loading screen covers the picture
    resumes,  \* PlayerController.resumeAfterHold
    inRoom,   \* the driver has the element
    due,      \* the page's effects must run: the room went
    want,     \* after leaving: whether the picture must play
    steps
vars == <<room, paused, probing, hold, intro, resumes, inRoom, due, want, steps>>

Init ==
    /\ room \in {"playing", "paused", "waiting"}
    /\ paused = TRUE /\ probing = FALSE /\ hold = FALSE
    /\ intro = TRUE
    /\ resumes = TRUE    \* the first stream plays when the loading screen ends
    /\ inRoom = TRUE /\ due = FALSE /\ want = FALSE /\ steps = 0

Rest == UNCHANGED <<inRoom, due, want>>

RoomChange ==
    /\ inRoom /\ room' \in {"playing", "paused", "waiting"} \ {room}
    /\ hold' = FALSE     \* an answer, or another member's command
    /\ UNCHANGED <<paused, probing, intro, resumes>> /\ Rest
DriverStep ==
    /\ inRoom /\ ~probing /\ ~hold
    /\ paused' = (room # "playing")
    /\ UNCHANGED <<room, probing, hold, intro, resumes>> /\ Rest
StartProbe ==
    /\ inRoom /\ ~probing /\ ~hold /\ paused
    /\ probing' = TRUE /\ paused' = FALSE
    /\ UNCHANGED <<room, hold, intro, resumes>> /\ Rest
EndProbe ==
    /\ inRoom /\ probing
    /\ probing' = FALSE /\ paused' = TRUE
    /\ UNCHANGED <<room, hold, intro, resumes>> /\ Rest
UserPause ==
    /\ inRoom /\ ~intro /\ room = "playing"
    /\ hold' = TRUE /\ probing' = FALSE /\ paused' = TRUE
    /\ UNCHANGED <<room, intro, resumes>> /\ Rest
UserPlay ==              \* alone in the room: the element starts at once
    /\ inRoom /\ ~intro /\ room = "paused"
    /\ hold' = TRUE /\ probing' = FALSE /\ paused' = FALSE
    /\ UNCHANGED <<room, intro, resumes>> /\ Rest
IntroEnds ==             \* in a room resume() cannot play: the room decides
    /\ inRoom /\ intro
    /\ intro' = FALSE
    /\ UNCHANGED <<room, paused, probing, hold, resumes>> /\ Rest

Plays == IF hold /\ ~probing THEN ~paused ELSE room = "playing"
Leave ==
    /\ inRoom /\ inRoom' = FALSE /\ due' = TRUE /\ want' = Plays
    /\ probing' = FALSE /\ hold' = FALSE
    /\ IF Release THEN paused' = ~Plays /\ resumes' = Plays
                  ELSE UNCHANGED <<paused, resumes>>
    /\ UNCHANGED <<room, intro>>

\* The effects run without the room: hold() behind the loading screen, resume() after it.
HoldAgain ==
    /\ ~inRoom /\ due /\ intro
    /\ resumes' = ~paused /\ paused' = TRUE /\ intro' = FALSE
    /\ UNCHANGED <<room, probing, hold, inRoom, due, want>>
ResumeAgain ==
    /\ ~inRoom /\ due /\ ~intro
    /\ due' = FALSE /\ paused' = (paused /\ ~resumes)
    /\ UNCHANGED <<room, probing, hold, intro, resumes, inRoom, want>>

Next ==
    \/ /\ steps < MaxSteps /\ steps' = steps + 1
       /\ \/ RoomChange \/ DriverStep \/ StartProbe \/ EndProbe \/ UserPause \/ UserPlay \/ IntroEnds
    \/ steps' = steps /\ (Leave \/ HoldAgain \/ ResumeAgain)
Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ room \in {"playing", "paused", "waiting"}
    /\ {paused, probing, hold, intro, resumes, inRoom, due, want} \subseteq BOOLEAN
    /\ steps \in 0..MaxSteps

AtRest == ~inRoom /\ ~due
\* A picture that the room had paused never starts.
LeavingStartsNothing == (AtRest /\ ~want) => paused
\* A room that plays leaves the picture playing.
LeavingStopsNothing == (AtRest /\ want) => ~paused
=============================================================================
