--------------------------- MODULE SharedTranscode ---------------------------
(* Several viewers of one transcoding stream share its ffmpeg runs and its     *)
(* segment cache (crates/vod/src/transcode/session.rs, store.rs). One action   *)
(* is one hold of the manager lock, one step of ffmpeg, or one step of an      *)
(* upload. `Bug` puts one fault back; "none" is the code.                      *)
EXTENDS Integers, FiniteSets

CONSTANTS
  Viewers,      \* each asks for one segment
  Seeker,       \* those of Viewers that are one viewer who seeks: its requests at several places
  Inits,        \* those of Viewers that ask for the init segment first, then for a segment
  Segs,         \* segments 0..Segs-1; all of them exist in the file
  MaxRuns,      \* runs ever started; the next start is refused (ERR_BUSY)
  MaxFails,     \* source reads and launches that fail
  MaxReplans,   \* MAX_REPLANS
  Bug           \* "none", "unwatched", "endsfinished", "seekwaited", "nojoin", "leakreserve",
                \* "releasewaited", "releaseshared", "releasefile", "noleave", "pausewaited",
                \* "noresume", "seekkeeps", "seekshared", "initstops", "initholds"

VARIABLES cache, run, viewer, fails, badStop,
  init,         \* [made, twice]: the init segment is in the init cache; a segment that a
                \* run for the init was about to make took a second run
  stopped,      \* viewers who stopped watching (moss's session ended)
  tookRun,      \* a release stopped a run that another viewer uses
  onDemand      \* the source is downloaded as it is read; never changes
rel == <<stopped, tookRun>>
vars == <<cache, run, viewer, fails, badStop, init, stopped, tookRun, onDemand>>

Runs == 1..MaxRuns
Ks == 0..(Segs - 1)
None == -1
Gap == 2
Max(a, b) == IF a > b THEN a ELSE b
\* The viewer a request names.
Who(v) == IF v \in Seeker THEN CHOOSE x \in Seeker : TRUE ELSE v
Names == {Who(v) : v \in Viewers}

NoRun == [state |-> "free", start |-> 0, next |-> 0, sent |-> 0, put |-> None,
          stopping |-> FALSE, reason |-> "", broken |-> FALSE, buf |-> FALSE,
          gaveUp |-> FALSE, held |-> None, heldCut |-> FALSE, used |-> FALSE,
          paused |-> FALSE,
          forInit |-> FALSE,   \* RunFields::init_only: an init request started it
          init |-> FALSE,      \* RunFields::init_ok
          by |-> {}]     \* RunFields::viewers: who asked for a segment it covers and
                         \* did not start another run since (RunUse::moved)

Init ==
  /\ cache = [k \in Ks |-> "none"]
  /\ run = [r \in Runs |-> NoRun]
  /\ viewer \in {f \in [Viewers -> UNION {{[pc |-> "plan", k |-> k, r |-> 0, replans |-> 0, res |-> "",
        init |-> i,      \* its request is for the init; `k` is where it begins to play
        after |-> 0]     \* the run that made its init and is about to make `k`
        : k \in Ks} : i \in BOOLEAN}] : \A v \in Viewers : f[v].init = (v \in Inits)}
  /\ fails = 0
  /\ badStop = FALSE
  /\ init = [made |-> FALSE, twice |-> FALSE]
  /\ stopped = {} /\ tookRun = FALSE
  /\ onDemand \in BOOLEAN

Waiting(r) == {v \in Viewers : viewer[v].r = r /\ viewer[v].pc \in {"launch", "wait"}}
SegWaiting(r) == {v \in Waiting(r) : ~viewer[v].init}
\* In the stream's run list: `stop_locked` and `forget_locked` take a run out.
Listed(r) == run[r].state \in {"launching", "running", "exited"} /\ ~run[r].stopping
Alive(r) == run[r].state \in {"launching", "running", "exited"}

\* `reaching_locked`: the rate is known once the run has finished a segment.
Reaches(r, k) ==
  /\ Listed(r)
  /\ run[r].start <= k /\ run[r].next <= k /\ k - run[r].next <= Gap
  /\ (run[r].next > run[r].start \/ k = run[r].start)
  /\ ~(Bug = "nojoin" /\ run[r].state = "launching")

Finish(v, res) == viewer' = [viewer EXCEPT ![v].pc = "done", ![v].r = 0, ![v].res = res]

\* The player has the init: it asks for a segment, where it began or elsewhere, or goes away.
\* `r` is the run it waited on.
AfterInit(v, r) ==
  \/ Finish(v, "left")
  \/ \E k \in Ks : viewer' = [viewer EXCEPT ![v] = [@ EXCEPT !.pc = "plan", !.r = 0,
       !.replans = 0, !.init = FALSE, !.k = k,
       !.after = IF r # 0 /\ run[r].forInit /\ run[r].start = k THEN r ELSE 0]]

(* --- Manager::segment: plan_locked and start_locked ------------------------ *)
Plan(v) ==
  LET k == viewer[v].k
      marked == [r \in Runs |->
        IF Listed(r) /\ run[r].start <= k /\ k <= run[r].next + Gap
        THEN [run[r] EXCEPT !.used = TRUE, !.by = @ \cup {Who(v)},
                \* resume_locked; what a run is further ahead of is in the cache.
                !.paused = @ /\ (run[r].next - k > 1 \/ Bug = "noresume")] ELSE run[r]]
      spare(r) == marked[r].used \/ (Waiting(r) # {} /\ Bug # "seekwaited")
      seek == {r \in Runs : Listed(r) /\ ~spare(r)}
      swept == [r \in Runs |-> IF r \in seek
                 THEN [marked[r] EXCEPT !.stopping = TRUE, !.reason = "seek"]
                 \* pause_locked: nobody waits, and the rest of the lead is downloaded.
                 ELSE IF onDemand /\ Listed(r) /\ run[r].state = "running"
                         /\ (Waiting(r) = {} \/ Bug = "pausewaited")
                 THEN [marked[r] EXCEPT !.paused = TRUE] ELSE marked[r]]
      ending == {r \in Runs : Alive(r) /\ swept[r].stopping}
      \* move_locked: the viewer leaves the runs it used, and each one that
      \* nobody else uses stops. The new run does not wait for its end.
      here == {r \in Runs : Listed(r) /\ Who(v) \in swept[r].by}
      others(r) == swept[r].by \ ({Who(v)} \cup stopped)
      \* Its own wait for the init goes on with the new run.
      alone == {r \in here : (IF Bug = "initholds" THEN Waiting(r) ELSE SegWaiting(r)) = {}
                          /\ Bug # "seekkeeps"
                          /\ (others(r) = {} \/ Bug = "seekshared")}
      moved == [r \in Runs |->
        IF r \in alone THEN [swept[r] EXCEPT !.by = @ \ {Who(v)}, !.stopping = TRUE, !.reason = "seek"]
        ELSE IF r \in here THEN [swept[r] EXCEPT !.by = @ \ {Who(v)}] ELSE swept[r]]
      free == {r \in Runs : run[r].state = "free"}
  IN
  /\ viewer[v].pc = "plan" /\ ~viewer[v].init
  /\ IF cache[k] # "none" THEN
       /\ Finish(v, cache[k]) /\ run' = marked /\ UNCHANGED <<badStop, init>>
     ELSE IF \E r \in Runs : Reaches(r, k) THEN
       /\ \E r \in Runs : Reaches(r, k)
            /\ viewer' = [viewer EXCEPT ![v].pc = "wait", ![v].r = r]
       /\ run' = marked /\ UNCHANGED <<badStop, init>>
     ELSE
       /\ badStop' = (badStop \/ (\E r \in seek : Waiting(r) # {})
                       \/ (ending = {} /\ \E r \in alone : others(r) # {}))
       /\ IF ending # {} THEN
            /\ run' = swept
            /\ \E r \in ending : viewer' = [viewer EXCEPT ![v].pc = "busy", ![v].r = r]
            /\ UNCHANGED init
          ELSE IF free = {} THEN
            Finish(v, "busy") /\ run' = moved /\ UNCHANGED init
          ELSE LET r == CHOOSE x \in free : \A y \in free : x <= y IN
            /\ run' = [moved EXCEPT ![r] = [NoRun EXCEPT !.state = "launching",
                         !.start = k, !.next = k, !.sent = k, !.by = {Who(v)}]]
            /\ viewer' = [viewer EXCEPT ![v].pc = "launch", ![v].r = r]
            /\ init' = [init EXCEPT !.twice = @ \/
                 (viewer[v].after # 0 /\ run[viewer[v].after].reason = "init")]
  /\ UNCHANGED <<cache, fails>>

(* --- Manager::init: init_plan_locked and start_locked ----------------------- *)
\* It joins the viewer's own run, or else the first of the stream; all make the same init.
PlanInit(v) ==
  LET listed == {r \in Runs : Listed(r)}
      own == {r \in listed : Who(v) \in run[r].by}
      first(S) == CHOOSE x \in S : \A y \in S : x <= y
      ending == {r \in Runs : Alive(r) /\ run[r].stopping}
      free == {r \in Runs : run[r].state = "free"}
  IN
  /\ viewer[v].pc = "plan" /\ viewer[v].init
  /\ IF init.made THEN AfterInit(v, 0) /\ UNCHANGED run
     ELSE IF listed # {} THEN
       LET r == first(IF own # {} THEN own ELSE listed) IN
         /\ run' = [run EXCEPT ![r].by = @ \cup {Who(v)}]
         /\ viewer' = [viewer EXCEPT ![v].pc = "wait", ![v].r = r]
     ELSE IF ending # {} THEN
       /\ \E r \in ending : viewer' = [viewer EXCEPT ![v].pc = "busy", ![v].r = r]
       /\ UNCHANGED run
     ELSE IF free = {} THEN Finish(v, "busy") /\ UNCHANGED run
     ELSE LET r == first(free)  k == viewer[v].k IN
       /\ run' = [run EXCEPT ![r] = [NoRun EXCEPT !.state = "launching", !.forInit = TRUE,
                    !.start = k, !.next = k, !.sent = k, !.by = {Who(v)}]]
       /\ viewer' = [viewer EXCEPT ![v].pc = "launch", ![v].r = r]
  /\ UNCHANGED <<cache, fails, badStop, init>>

(* --- Manager::launch: outside the lock; abandon undoes a failed one -------- *)
Launched(v) ==
  /\ viewer[v].pc = "launch"
  /\ run' = [run EXCEPT ![viewer[v].r].state = "running"]
  /\ viewer' = [viewer EXCEPT ![v].pc = "wait"]
  /\ UNCHANGED <<cache, fails, badStop, init>>

LaunchFails(v) ==
  /\ viewer[v].pc = "launch" /\ fails < MaxFails
  /\ fails' = fails + 1
  /\ run' = IF Bug = "leakreserve" THEN run
            ELSE [run EXCEPT ![viewer[v].r].state = "ended", ![viewer[v].r].reason = "start_failed"]
  /\ Finish(v, "error")
  /\ UNCHANGED <<cache, badStop, init>>

(* --- ffmpeg and the loopback ------------------------------------------------ *)
Encoding(r) == run[r].state = "running" /\ ~run[r].stopping /\ ~run[r].gaveUp /\ run[r].put = None
               /\ ~run[r].paused

\* A read of the source fails. ffmpeg may still hold the input of one segment.
SourceFails(r) ==
  /\ run[r].state = "running" /\ ~run[r].gaveUp /\ ~run[r].broken
  /\ run[r].sent < Segs /\ fails < MaxFails
  /\ fails' = fails + 1
  /\ \E b \in BOOLEAN : run' = [run EXCEPT ![r].broken = TRUE, ![r].buf = b]
  /\ UNCHANGED <<cache, viewer, badStop, init>>

\* ffmpeg's retry gets the bytes.
SourceHeals(r) ==
  /\ run[r].broken /\ run[r].state = "running" /\ ~run[r].gaveUp /\ ~run[r].paused
  /\ run' = [run EXCEPT ![r].broken = FALSE]
  /\ UNCHANGED <<cache, viewer, fails, badStop, init>>

Commit(r, k, kind, rest) ==
  /\ cache' = IF cache[k] = "none" THEN [cache EXCEPT ![k] = kind] ELSE cache
  /\ run' = [run EXCEPT ![r] = [rest EXCEPT !.put = k]]

\* init_upload: ffmpeg writes the init just before its first segment.
InitUpload(r) ==
  /\ Encoding(r) /\ Inits # {} /\ ~run[r].init
  /\ ~run[r].broken \/ run[r].buf
  /\ init' = [init EXCEPT !.made = TRUE]
  /\ LET unused == run[r].forInit /\ ~run[r].used /\ SegWaiting(r) = {} IN
     run' = [run EXCEPT ![r].init = TRUE,
       ![r].stopping = @ \/ (Bug = "initstops" /\ unused),
       ![r].reason = IF Bug = "initstops" /\ unused THEN "init" ELSE @]
  /\ UNCHANGED <<cache, viewer, fails, badStop>>

\* reap: a run that only the init was asked of stops INIT_GRACE after that. A player that
\* wants a segment of it asks sooner.
ReapInit(r) ==
  /\ Listed(r) /\ run[r].forInit /\ run[r].init /\ ~run[r].used /\ Waiting(r) = {}
  /\ \A v \in Viewers : viewer[v].after = r => viewer[v].pc # "plan"
  /\ run' = [run EXCEPT ![r].stopping = TRUE, ![r].reason = "init"]
  /\ UNCHANGED <<cache, viewer, fails, badStop, init>>

\* segment_upload, start of the next upload: ffmpeg went on, so `held` is whole.
CommitHeld(r) ==
  /\ Encoding(r) /\ run[r].held # None /\ run[r].sent < Segs
  /\ Commit(r, run[r].held, IF run[r].heldCut THEN "cut" ELSE "whole", [run[r] EXCEPT !.held = None])
  /\ UNCHANGED <<viewer, fails, badStop, init>>

\* segment_upload, end of the body: commit, or hold it when the source is broken.
Upload(r, cut) ==
  LET k == run[r].sent
      rest == [run[r] EXCEPT !.sent = k + 1, !.buf = FALSE, !.gaveUp = cut]
  IN
  /\ Encoding(r) /\ run[r].held = None /\ k < Segs
  /\ Inits = {} \/ run[r].init
  /\ IF cut THEN run[r].broken /\ ~run[r].buf ELSE ~run[r].broken \/ run[r].buf
  /\ IF run[r].broken /\ Bug # "unwatched"
     THEN run' = [run EXCEPT ![r] = [rest EXCEPT !.held = k, !.heldCut = cut]] /\ UNCHANGED cache
     ELSE Commit(r, k, IF cut THEN "cut" ELSE "whole", rest)
  /\ UNCHANGED <<viewer, fails, badStop, init>>

\* The input broke off exactly between two segments.
GivesUp(r) ==
  /\ Encoding(r) /\ run[r].broken /\ ~run[r].buf
  /\ run' = [run EXCEPT ![r].gaveUp = TRUE]
  /\ UNCHANGED <<cache, viewer, fails, badStop, init>>

\* segment_done_locked, after the segment is already visible in the cache.
SegmentDone(r) ==
  /\ run[r].put # None
  /\ LET n == Max(run[r].next, run[r].put + 1)
         merged == ~run[r].stopping /\ n < Segs /\ cache[n] # "none"
     IN run' = [run EXCEPT ![r] = [@ EXCEPT !.next = n, !.put = None,
                  !.stopping = @ \/ merged, !.reason = IF merged THEN "merged" ELSE @]]
  /\ UNCHANGED <<cache, viewer, fails, badStop, init>>

Exits(r) ==
  /\ run[r].state = "running" /\ run[r].put = None
  /\ run[r].stopping \/ (~run[r].paused /\ (run[r].gaveUp \/ run[r].sent = Segs))
  /\ run' = [run EXCEPT ![r].state = "exited"]
  /\ UNCHANGED <<cache, viewer, fails, badStop, init>>

(* --- supervise: no upload is in flight any more ----------------------------- *)
SuperviseHeld(r) ==
  /\ run[r].state = "exited" /\ run[r].put = None /\ run[r].held # None
  /\ IF run[r].broken \/ run[r].stopping
     THEN run' = [run EXCEPT ![r].held = None] /\ UNCHANGED cache
     ELSE Commit(r, run[r].held, "whole", [run[r] EXCEPT !.held = None])
  /\ UNCHANGED <<viewer, fails, badStop, init>>

Supervise(r) ==
  /\ run[r].state = "exited" /\ run[r].put = None /\ run[r].held = None
  /\ run' = [run EXCEPT ![r] = [@ EXCEPT !.state = "ended",
       !.reason = IF run[r].stopping THEN @
                  ELSE IF run[r].broken /\ run[r].next < Segs
                          /\ Bug \notin {"unwatched", "endsfinished"} THEN "source"
                  ELSE "finished"]]
  /\ UNCHANGED <<cache, viewer, fails, badStop, init>>

(* --- await_segment ----------------------------------------------------------- *)
\* `leave`: the last wait on a run that every viewer has left stops the run.
\* The code decides again under the manager lock, so this is one step.
AfterWait(v, r, rest) ==
  IF Listed(r) /\ Waiting(r) = {v} /\ rest.by \subseteq stopped /\ Bug # "noleave"
  THEN [rest EXCEPT !.stopping = TRUE, !.reason = "released"] ELSE rest

Answer(v) ==
  LET r == viewer[v].r  k == viewer[v].k IN
  /\ viewer[v].pc = "wait" /\ ~viewer[v].init /\ cache[k] # "none"
  /\ Finish(v, cache[k])
  /\ run' = [run EXCEPT ![r] = AfterWait(v, r, [run[r] EXCEPT !.used = TRUE])]
  /\ UNCHANGED <<cache, fails, badStop, init>>

\* await_init: from the init cache, whichever run made it.
AnswerInit(v) ==
  LET r == viewer[v].r IN
  /\ viewer[v].pc = "wait" /\ viewer[v].init /\ init.made
  /\ AfterInit(v, r)
  /\ run' = [run EXCEPT ![r] = AfterWait(v, r, @)]
  /\ UNCHANGED <<cache, fails, badStop, init>>

RunEnded(v) ==
  LET r == viewer[v].r  k == viewer[v].k IN
  /\ viewer[v].pc = "wait" /\ run[r].state = "ended"
  /\ IF viewer[v].init THEN ~init.made ELSE cache[k] = "none"
  /\ IF run[r].reason = "start_failed" THEN Finish(v, "error")
     ELSE IF ~viewer[v].init /\ run[r].reason = "finished" /\ k >= run[r].next THEN Finish(v, "pastend")
     ELSE IF viewer[v].replans = MaxReplans THEN Finish(v, "timeout")
     ELSE viewer' = [viewer EXCEPT ![v].pc = "plan", ![v].r = 0, ![v].replans = @ + 1]
  /\ UNCHANGED <<cache, run, fails, badStop, init>>

NotBusy(v) ==
  /\ viewer[v].pc = "busy" /\ run[viewer[v].r].state = "ended"
  /\ viewer' = [viewer EXCEPT ![v].pc = "plan", ![v].r = 0]
  /\ UNCHANGED <<cache, run, fails, badStop, init>>

Leaves(v) ==
  /\ viewer[v].pc \in {"wait", "busy"}
  /\ Finish(v, "left")
  /\ run' = IF viewer[v].pc = "busy" THEN run
            ELSE [run EXCEPT ![viewer[v].r] = AfterWait(v, viewer[v].r, @)]
  /\ UNCHANGED <<cache, fails, badStop, init>>

(* --- Manager::release: the viewer v stopped, moss ended its session ------- *)
\* Any time, also while its request waits (a closed tab: the stop can arrive
\* before the end of the request).
Stop(v) ==
  LET gone == stopped \cup {v}
      shared(r) == run[r].by \ gone # {}
      out == {r \in Runs :
        /\ Listed(r) /\ v \in run[r].by
        /\ ~shared(r) \/ Bug = "releaseshared"
        /\ Waiting(r) = {} \/ Bug = "releasewaited"
        \* The rule before: only when nobody plays the file, whatever its run.
        /\ Bug # "releasefile" \/ gone = Names}
  IN
  /\ v \notin stopped
  /\ stopped' = gone
  /\ badStop' = (badStop \/ \E r \in out : Waiting(r) # {})
  /\ tookRun' = (tookRun \/ \E r \in out : shared(r))
  /\ run' = [r \in Runs |-> IF r \in out
               THEN [run[r] EXCEPT !.stopping = TRUE, !.reason = "released"] ELSE run[r]]
  /\ UNCHANGED <<cache, viewer, fails, init>>

Over == (\A v \in Viewers : viewer[v].pc = "done") /\ UNCHANGED vars

RunStep(r) ==
  \/ SourceHeals(r) \/ InitUpload(r) \/ CommitHeld(r) \/ Upload(r, FALSE) \/ Upload(r, TRUE) \/ GivesUp(r)
  \/ SegmentDone(r) \/ Exits(r) \/ SuperviseHeld(r) \/ Supervise(r)
ViewerStep(v) == Plan(v) \/ PlanInit(v) \/ Launched(v) \/ Answer(v) \/ AnswerInit(v) \/ RunEnded(v) \/ NotBusy(v)

Step ==
  \/ \E r \in Runs : RunStep(r) \/ SourceFails(r) \/ ReapInit(r)
  \/ \E v \in Viewers : ViewerStep(v) \/ LaunchFails(v) \/ Leaves(v)

Next == (((Step /\ UNCHANGED rel) \/ \E v \in Names : Stop(v)) /\ UNCHANGED onDemand) \/ Over

Spec == Init /\ [][Next]_vars
        /\ \A r \in Runs : WF_vars(RunStep(r) /\ UNCHANGED rel /\ UNCHANGED onDemand)
        /\ \A v \in Viewers : WF_vars(ViewerStep(v) /\ UNCHANGED rel /\ UNCHANGED onDemand)

(* --- What must hold ----------------------------------------------------------- *)
\* The cache every viewer reads never holds a segment cut by a failed read.
NoCutSegmentCached == \A k \in Ks : cache[k] # "cut"
\* No viewer is told that the file ends before a segment it has (404).
NoFalsePastEnd == \A v \in Viewers : viewer[v].res # "pastend"
\* A viewer's seek, or moss's release, never stops a run that a viewer waits on, and a
\* seek never stops a run that another viewer uses.
SeekSparesWaiters == ~badStop
\* A viewer who stops never takes the run of another viewer along.
ReleaseSparesUsers == ~tookRun
\* A run ends when every viewer that used it has stopped or plays another place: it
\* encodes for nobody, and a viewer who seeks does not collect ffmpegs.
NobodysRunStops == \A r \in Runs :
  Listed(r) /\ run[r].state = "running" /\ Waiting(r) = {} => ~(run[r].by \subseteq stopped)
\* The run that made the init also makes the segment that is asked for next.
InitRunServes == ~init.twice
\* A viewer's wait for the init keeps no second ffmpeg at the place it left.
InitWaitMoves == \A r \in Runs :
  Listed(r) /\ run[r].by = {} => SegWaiting(r) # {}
\* Viewers at one position share one run.
OneRunPerPosition == \A a, b \in Runs :
  a # b /\ Listed(a) /\ Listed(b) => run[a].start # run[b].start
\* Every request ends.
EveryRequestEnds == \A v \in Viewers : <>(viewer[v].pc = "done")
=============================================================================
