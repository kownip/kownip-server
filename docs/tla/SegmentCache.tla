---------------------------- MODULE SegmentCache ----------------------------
(***************************************************************************)
(* The Usenet segment cache (infinidysk-stream, crates/stream/src/cache.rs) *)
(* for one article. Articles do not interact, so one is enough.            *)
(*                                                                         *)
(* Shared state, as in the code:                                           *)
(*   memory   the body is in the memory tier (its own lock, not inflight) *)
(*   entry    the in-flight map's entry for the article (0 = none), read   *)
(*            and written only under the `inflight` mutex                  *)
(*   flights  each fetch: queued -> sent -> inserted -> gone; sent -> gone *)
(*            on failure; queued -> gone when every reader dropped it      *)
(*                                                                         *)
(* A reader (`Cache::body`) checks memory without a lock, then takes the   *)
(* lock and joins the entry or starts a fetch (`Cache::start`).  The fetch *)
(* asks the provider once its request is on a connection (`Send`, the      *)
(* request's `Stage::Pipeline`). It inserts the body into memory, then its *)
(* `Landing` drop takes the lock and removes the entry: two separate steps. *)
(*                                                                         *)
(* Fixed = FALSE models the code before the fix; Fixed = TRUE models the   *)
(* fix: the lookup under the lock checks memory again before it starts a   *)
(* fetch.                                                                  *)
(*                                                                         *)
(* KeepSent = TRUE models the readers' cancel (`SegmentReader::cancel` in  *)
(* reader/mod.rs): a reader lets go of a fetch only before its request is  *)
(* on a connection; one already sent finishes and lands. KeepSent = FALSE  *)
(* is the code before U21: the readers dropped a sent fetch too, its entry *)
(* went, and the connection read the reply anyway (`Drain`: the body sink  *)
(* put it in memory later), so a reader that came meanwhile asked again.   *)
(* The model takes a reader's check of the stage and its abort as one step *)
(* with the request's move onto a connection; in the code a task running   *)
(* on another thread at that moment can still hand its request over.       *)
(*                                                                         *)
(* The disk (reader/disk/) is a second level below the memory, and `disk`  *)
(* says whether an article can be read back from it, or from its writer's  *)
(* queue. A fetch looks there first (`Look`): a hit goes back into memory  *)
(* and asks nobody; one that is damaged or too slow is asked for (`Lose`). *)
(* SaveAt = "arrival" is the code: an article is offered to the disk       *)
(* before it goes into memory, so it is never in neither level. A full     *)
(* queue or disk drops it (the FALSE choice in `Insert`). "eviction" is    *)
(* the design that was measured and not taken: an article is saved once    *)
(* the memory lets go of it, and a reader that comes between the two       *)
(* finds it nowhere. "never" is a server without the disk level.           *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Readers, Fixed, KeepSent, SaveAt, MaxEvictions

Gens == 1..Cardinality(Readers)   \* each reader starts at most one fetch

VARIABLES
    pc,         \* reader -> "start" | "miss" | "done"
    memory,     \* BOOLEAN
    disk,       \* BOOLEAN
    saving,     \* SaveAt = "eviction" only: out of memory, not on the disk yet
    entry,      \* 0 or the generation of the fetch the map holds
    flights,    \* generation -> "unused" | "new" | "reading" | "queued" | "sent"
                \*   | "draining" | "inserted" | "gone"
    gen,        \* the last generation handed out
    allowed,    \* a new fetch is legitimate: never fetched, or evicted from
                \* both levels, lost on the disk or failed since the last good
                \* fetch
    double,     \* the provider was asked while it was not allowed
    evictions

vars == <<pc, memory, disk, saving, entry, flights, gen, allowed, double, evictions>>

TypeOK ==
    /\ pc \in [Readers -> {"start", "miss", "done"}]
    /\ memory \in BOOLEAN
    /\ disk \in BOOLEAN
    /\ saving \in BOOLEAN
    /\ entry \in 0..Cardinality(Readers)
    /\ flights \in [Gens -> {"unused", "new", "reading", "queued", "sent",
                          "draining", "inserted", "gone"}]
    /\ gen \in 0..Cardinality(Readers)
    /\ allowed \in BOOLEAN
    /\ double \in BOOLEAN
    /\ evictions \in 0..MaxEvictions

Init ==
    /\ pc = [r \in Readers |-> "start"]
    /\ memory = FALSE
    /\ disk = FALSE
    /\ saving = FALSE
    /\ entry = 0
    /\ flights = [g \in Gens |-> "unused"]
    /\ gen = 0
    /\ allowed = TRUE
    /\ double = FALSE
    /\ evictions = 0

\* `body`: the lock-free memory check.
Check(r) ==
    /\ pc[r] = "start"
    /\ pc' = [pc EXCEPT ![r] = IF memory THEN "done" ELSE "miss"]
    /\ UNCHANGED <<memory, disk, saving, entry, flights, gen, allowed, double, evictions>>

\* `start`, all under the inflight mutex: join the entry, or (fix only)
\* take the body another fetch put in memory since Check, or start a fetch.
Lookup(r) ==
    /\ pc[r] = "miss"
    /\ pc' = [pc EXCEPT ![r] = "done"]
    /\ IF entry # 0 \/ (Fixed /\ memory)
         THEN UNCHANGED <<entry, flights, gen, allowed, double>>
         ELSE /\ gen' = gen + 1
                /\ entry' = gen + 1
                /\ flights' = [flights EXCEPT ![gen + 1] = "new"]
                /\ UNCHANGED <<allowed, double>>
    /\ UNCHANGED <<memory, disk, saving, evictions>>

\* The fetch looks for the article on the disk before it asks for a connection.
Look(g) ==
    /\ flights[g] = "new"
    /\ flights' = [flights EXCEPT ![g] = IF disk THEN "reading" ELSE "queued"]
    /\ UNCHANGED <<pc, memory, disk, saving, entry, gen, allowed, double, evictions>>

\* The disk gave the article back. A read keeps the file it reads open, so an
\* eviction from the disk meanwhile takes nothing from it.
Read(g) ==
    /\ flights[g] = "reading"
    /\ flights' = [flights EXCEPT ![g] = "inserted"]
    /\ memory' = TRUE
    /\ UNCHANGED <<pc, disk, saving, entry, gen, allowed, double, evictions>>

\* The article on the disk is damaged (and forgotten), or the disk is too slow
\* (and may still have it): the provider is asked.
Lose(g) ==
    /\ flights[g] = "reading"
    /\ flights' = [flights EXCEPT ![g] = "queued"]
    /\ disk' \in {disk, FALSE}
    /\ allowed' = TRUE
    /\ UNCHANGED <<pc, memory, saving, entry, gen, double, evictions>>

\* The request goes onto a provider connection: the provider is asked.
Send(g) ==
    /\ flights[g] = "queued"
    /\ flights' = [flights EXCEPT ![g] = "sent"]
    /\ double' = (double \/ ~allowed)
    /\ allowed' = FALSE
    /\ UNCHANGED <<pc, memory, disk, saving, entry, gen, evictions>>

\* The provider answered and the body goes to the disk's writer, which may drop
\* it, and then into memory. Between the two the fetch
\* is still "sent": readers that leave do not drop it (`asked` in the reader counts
\* `Stage::Done`).
Insert(g) ==
    /\ flights[g] = "sent"
    /\ flights' = [flights EXCEPT ![g] = "inserted"]
    /\ memory' = TRUE
    /\ disk' \in IF SaveAt = "arrival" THEN {TRUE, disk} ELSE {disk}
    /\ UNCHANGED <<pc, saving, entry, gen, allowed, double, evictions>>

\* The `Landing` drop: the entry goes, if it is still this fetch's.
Land(g) ==
    /\ flights[g] = "inserted"
    /\ flights' = [flights EXCEPT ![g] = "gone"]
    /\ entry' = IF entry = g THEN 0 ELSE entry
    /\ UNCHANGED <<pc, memory, disk, saving, gen, allowed, double, evictions>>

\* The provider failed: nothing is inserted.
Fail(g) ==
    /\ flights[g] = "sent"
    /\ flights' = [flights EXCEPT ![g] = "gone"]
    /\ entry' = IF entry = g THEN 0 ELSE entry
    /\ allowed' = TRUE
    /\ UNCHANGED <<pc, memory, disk, saving, gen, double, evictions>>

\* Every reader dropped the fetch: one not yet sent goes without asking the
\* provider; before U21 a sent one went too, its reply still on the way.
Drop(g) ==
    \/ /\ flights[g] \in {"new", "reading", "queued"}
       /\ flights' = [flights EXCEPT ![g] = "gone"]
       /\ entry' = IF entry = g THEN 0 ELSE entry
       /\ UNCHANGED <<pc, memory, disk, saving, gen, allowed, double, evictions>>
    \/ /\ ~KeepSent
       /\ flights[g] = "sent"
       /\ flights' = [flights EXCEPT ![g] = "draining"]
       /\ entry' = IF entry = g THEN 0 ELSE entry
       /\ UNCHANGED <<pc, memory, disk, saving, gen, allowed, double, evictions>>

\* The connection read the dropped fetch's reply; the body sink kept it.
Drain(g) ==
    /\ flights[g] = "draining"
    /\ flights' = [flights EXCEPT ![g] = "gone"]
    /\ memory' = TRUE
    /\ UNCHANGED <<pc, disk, saving, entry, gen, allowed, double, evictions>>

\* The memory bound evicts the body (a disable's clear is the same step).
Evict ==
    /\ memory
    /\ evictions < MaxEvictions
    /\ memory' = FALSE
    /\ saving' = (saving \/ (SaveAt = "eviction" /\ ~disk))
    /\ allowed' = (allowed \/ (~disk /\ SaveAt # "eviction"))
    /\ evictions' = evictions + 1
    /\ UNCHANGED <<pc, disk, entry, flights, gen, double>>

\* SaveAt = "eviction": the body the memory let go of reaches the disk.
Save ==
    /\ saving
    /\ saving' = FALSE
    /\ disk' = TRUE
    /\ UNCHANGED <<pc, memory, entry, flights, gen, allowed, double, evictions>>

\* The disk's bound evicts the article (a smaller limit, a full volume and a write
\* error are the same step).
EvictDisk ==
    /\ disk
    /\ evictions < MaxEvictions
    /\ disk' = FALSE
    /\ allowed' = (allowed \/ ~memory)
    /\ evictions' = evictions + 1
    /\ UNCHANGED <<pc, memory, saving, entry, flights, gen, double>>

Next ==
    \/ \E r \in Readers : Check(r) \/ Lookup(r)
    \/ \E g \in Gens : Look(g) \/ Read(g) \/ Lose(g)
    \/ \E g \in Gens : Send(g) \/ Insert(g) \/ Land(g) \/ Fail(g) \/ Drop(g) \/ Drain(g)
    \/ Evict \/ Save \/ EvictDisk

Spec == Init /\ [][Next]_vars

\* While either level has the body, the provider is asked for the article once: no
\* second request unless both let go of it, the disk lost it or the provider failed.
FetchedOnce == ~double

\* At most one fetch of the article is in flight at a time, one that reads the disk
\* included: many readers cause one disk read.
OneInFlight ==
    Cardinality({g \in Gens : flights[g] \in {"new", "reading", "queued", "sent", "draining", "inserted"}}) <= 1

=============================================================================
