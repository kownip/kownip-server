------------------------ MODULE SegmentCacheEviction ------------------------
(***************************************************************************)
(* What the Usenet segment cache (crates/usenet/src/reader/cache.rs) lets  *)
(* go of when it is full, while two readers play one file: a leader (a     *)
(* transcode's ffmpeg) and a trailer (the remux) at most Gap articles      *)
(* behind, which may step back Back articles (it re-reads the start of a   *)
(* segment the last one read past). A third reader read near the start     *)
(* and stopped: a probe or an index read, whose window stays scheduled,    *)
(* or the stream a seek left behind, which claims as far as StaleUntil.    *)
(* Once told that the player left (`stop_ahead`), such a stream claims     *)
(* nothing (Stale = 0), but may still reach what it was expected to read:  *)
(* the seek may be another viewer's start, and then it reads on.           *)
(* OldPlace is how many articles ahead of it the memory holds when the     *)
(* play starts after a seek, which are N+1..N+OldPlace here. The new place *)
(* is further along the same file, so the stopped reader reaches it too,   *)
(* further away. The trailer comes there later (`Arrive`): a new ffmpeg    *)
(* opens the file first, and until then no reader claims what the leader   *)
(* read. OldFirst = TRUE is the code: what was used since the reader       *)
(* stopped is not its own, and goes after all it reaches. OldFirst = FALSE *)
(* is the code before: the furthest went first, which is the new place.    *)
(* The trailer may also be a second viewer who starts later, when the      *)
(* leader has read Join articles: more than the memory holds, if           *)
(* Join > Cap. Twice is how many articles may be fetched twice then.       *)
(* A seek starts a new ffmpeg, which opens the file again: the opener      *)
(* reads articles 1..Opened once more, at any time after the trailer did.  *)
(*                                                                         *)
(* Articles are 1..N; a reader's pos is the next article it reads. A read  *)
(* of an article in memory is a hit; any other read fetches it from the    *)
(* provider and keeps it, letting go of one article first when memory      *)
(* holds Cap. `order` is memory, least recently used first.                *)
(*                                                                         *)
(* Policy "readers" is the code (`Memory::evict`, `next_read`,             *)
(* `SegmentReader::{set_pos,step_back}`): a reader claims the articles     *)
(* from as far behind its pos as it has stepped back before (`back`; not   *)
(* with ClaimBack = FALSE) to the end of its window, or as far again as    *)
(* it has read in order since its window last reset (`run`), whichever is  *)
(* further; with Reach = FALSE every reader claims the whole file after    *)
(* it. A step back keeps the window. The victim is the least recently      *)
(* used article no reader claims or may reach; else, of those no reader    *)
(* claims, the one that a reader before it, at most Follow articles away,  *)
(* reaches last (Follow = 0: the code before, without this rank); else     *)
(* the one the claiming readers reach last. What opened the file (1..Opened; not with KeepHead = FALSE)       *)
(* counts as at most OpenedAt articles ahead of a reader (PROBE_BYTES in   *)
(* the code). With OpenedAt > N (the code before) it goes before all the   *)
(* claimed ones.                                                           *)
(* Policy "blind" is the quick_cache it replaced, cut down to what         *)
(* matters here: once full, a new article enters a probation area (one     *)
(* article) and is the first to go unless it was read again.               *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS N, Cap, Gap, Back, MaxBacks, Window, Stale, StaleUntil, Learned, Opened,
          Policy, Reach, ClaimBack, KeepHead, OpenedAt, Follow, Join, Twice, OldPlace, OldFirst

Articles == 1..N
OldArticles == N + 1..N + OldPlace
Max(a, b) == IF a > b THEN a ELSE b

VARIABLES
    pos,       \* "lead" / "trail" -> next article to read (N + 1: done)
    landed,    \* where the trailer's last step back landed (1: none yet)
    win,       \* the first article past the trailer's window
    back,      \* how far behind its pos the trailer claims: its longest step back
    opener,    \* articles of the head the opener has read
    arrived,   \* the trailer has come to the place the player plays
    order,     \* memory, least recently used first
    reread,    \* articles read again since they were kept (blind only)
    fetches,   \* article -> provider fetches
    backs      \* step-backs so far

vars == <<pos, landed, win, back, opener, arrived, order, reread, fetches, backs>>

InMemory == {order[i] : i \in 1..Len(order)}

\* The articles each reader claims: [from, until).
ClaimOf ==
    LET leadFrom == pos["lead"]
        trailAt == pos["trail"]
        trailFrom == IF ClaimBack /\ trailAt > back THEN trailAt - back ELSE trailAt
        \* Both have read in order from article 1; a step back keeps the run.
        leadUntil == IF Reach THEN Max(leadFrom + Window, 2 * leadFrom - 1) ELSE N + 1
        trailUntil == IF Reach
                        THEN Max(win, 2 * trailAt - 1)
                        ELSE N + 1
    IN [lead |-> <<leadFrom, leadUntil>>, trail |-> <<trailFrom, trailUntil>>]

Claims ==
    {ClaimOf["lead"]} \cup (IF arrived THEN {ClaimOf["trail"]} ELSE {})
        \cup (IF Stale > 0 THEN {<<Stale, IF Reach THEN StaleUntil ELSE N + 1>>} ELSE {})

Claimed(a) == IF a > N THEN {} ELSE {c \in Claims : c[1] <= a /\ a < c[2]}

\* How far ahead a claimed article, or one that opened the file, counts.
Distance(a) ==
    LET ahead == {a - c[1] : c \in Claimed(a)}
                 \cup (IF KeepHead /\ a <= Opened THEN {OpenedAt} ELSE {})
    IN CHOOSE d \in ahead : \A e \in ahead : d <= e

\* The viewers' readers that may reach an article (the leader's and the trailer's claims),
\* and how far it is ahead of the nearest. The third reader has not read since the start: when
\* the memory is full for the first time, a whole memory came in since, so it reaches nothing.
Before(a) ==
    IF a > N THEN {}
    ELSE {c \in {ClaimOf["lead"]} \cup (IF arrived THEN {ClaimOf["trail"]} ELSE {}) :
            c[1] <= a /\ a - c[1] <= Follow}

\* The stopped reader reaches the old place, and before the fix the new one behind it.
Stopped(a) == OldPlace > 0 /\ (a > N \/ ~OldFirst)
StoppedAt(a) == IF a > N THEN a - N ELSE OldPlace + a

Reached(a) == LET ahead == {a - c[1] : c \in Before(a)}
                           \cup (IF Stopped(a) THEN {StoppedAt(a)} ELSE {})
              IN CHOOSE d \in ahead : \A e \in ahead : d <= e

IndexOf(a) == CHOOSE i \in 1..Len(order) : order[i] = a

Victim ==
    IF Policy = "blind"
      THEN LET cold == {a \in InMemory : a \notin reread}
           IN IF cold # {}
                \* The probation area: the newest article not read again.
                THEN CHOOSE a \in cold : \A b \in cold : IndexOf(b) <= IndexOf(a)
                ELSE order[1]
      ELSE LET free == {a \in InMemory : Claimed(a) = {} /\ ~(KeepHead /\ a <= Opened)}
               \* Everything in the new place was used since the reader stopped.
               old == {a \in free : OldFirst /\ a > N}
               unread == {a \in free : (Follow = 0 \/ Before(a) = {}) /\ ~Stopped(a)}
           IN IF old # {}
                THEN CHOOSE a \in old : \A b \in old : b <= a
              ELSE IF unread # {}
                THEN CHOOSE a \in unread : \A b \in unread : IndexOf(a) <= IndexOf(b)
              ELSE IF free # {}
                THEN CHOOSE a \in free :
                        \A b \in free :
                            \/ Reached(b) < Reached(a)
                            \/ Reached(b) = Reached(a) /\ IndexOf(a) <= IndexOf(b)
                ELSE CHOOSE a \in InMemory :
                        \A b \in InMemory :
                            \/ Distance(b) < Distance(a)
                            \/ Distance(b) = Distance(a) /\ IndexOf(a) <= IndexOf(b)

Remove(s, a) == SelectSeq(s, LAMBDA x : x # a)

\* Read article a: a hit moves it to most recent, a miss fetches and keeps it.
Read(a) ==
    IF a \in InMemory
      THEN /\ order' = Append(Remove(order, a), a)
           /\ reread' = reread \cup {a}
           /\ UNCHANGED fetches
      ELSE /\ fetches' = [fetches EXCEPT ![a] = @ + 1]
           /\ reread' = reread \ {a}
           /\ order' = Append(IF Len(order) = Cap THEN Remove(order, Victim) ELSE order, a)

Init ==
    /\ pos = [r \in {"lead", "trail"} |-> 1]
    /\ landed = 1
    /\ win = 1 + Window
    /\ back = Learned
    /\ opener = 0
    /\ arrived = (OldPlace = 0)
    /\ order = [i \in 1..OldPlace |-> N + i]
    /\ reread = {}
    /\ fetches = [a \in Articles |-> 0]
    /\ backs = 0

Lead ==
    /\ pos["lead"] <= N
    /\ pos["lead"] - pos["trail"] < Gap
    /\ Read(pos["lead"])
    /\ pos' = [pos EXCEPT !["lead"] = @ + 1]
    /\ UNCHANGED <<landed, win, back, opener, arrived, backs>>

Arrive ==
    /\ ~arrived
    /\ arrived' = TRUE
    /\ UNCHANGED <<pos, landed, win, back, opener, order, reread, fetches, backs>>

Trail ==
    /\ arrived
    /\ pos["trail"] < pos["lead"]
    /\ pos["trail"] > 1 \/ pos["lead"] > Join
    /\ Read(pos["trail"])
    /\ pos' = [pos EXCEPT !["trail"] = @ + 1]
    /\ win' = Max(win, pos["trail"] + 1 + Window)
    /\ UNCHANGED <<landed, back, opener, arrived, backs>>

\* The remux re-reads the last Back articles of what it read since it last stepped
\* back (it reads a whole segment between two steps back); its window stays.
StepBack ==
    /\ backs < MaxBacks
    /\ pos["trail"] - landed > Back
    /\ pos' = [pos EXCEPT !["trail"] = @ - Back]
    /\ landed' = pos["trail"] - Back
    /\ back' = Max(back, Back)
    /\ backs' = backs + 1
    /\ UNCHANGED <<win, opener, arrived, order, reread, fetches>>

\* A new ffmpeg reads the head again.
Open ==
    /\ opener < Opened
    /\ pos["trail"] > Opened
    /\ Read(opener + 1)
    /\ opener' = opener + 1
    /\ UNCHANGED <<pos, landed, win, back, arrived, backs>>

Next == Lead \/ Arrive \/ Trail \/ StepBack \/ Open

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ pos \in [{"lead", "trail"} -> 1..N + 1]
    /\ landed \in 1..N
    /\ win \in 1..N + 1 + Window
    /\ back \in 0..N
    /\ opener \in 0..Opened
    /\ arrived \in BOOLEAN
    /\ InMemory \subseteq Articles \cup OldArticles
    /\ fetches \in [Articles -> 0..3]

\* Never more than Cap articles kept.
WithinBound == Len(order) <= Cap

\* The readers fetch each article once over the whole play.
FetchedOnce == \A a \in Articles : fetches[a] <= 1

\* A second viewer finds a part of what the first one read, also when the memory does not
\* hold all of it: at most Twice articles are fetched twice.
Shared == Cardinality({a \in Articles : fetches[a] > 1}) <= Twice

=============================================================================
