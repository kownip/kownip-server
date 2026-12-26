------------------------ MODULE WatchPartyRemoval ------------------------
(***************************************************************************)
(* The host removes a person from a Watch Party room.                      *)
(*                                                                         *)
(* Promise: the person stays out, by code, by link and from the list, also *)
(* after a restart of the server, until the host invites them again (or    *)
(* shares the title with them); then they may come back at once. A person  *)
(* who left by themselves is not shut out.                                 *)
(*                                                                         *)
(* Models crates/playback/src/watch_party/room.rs: `kick`, `let_in`        *)
(* (`invite`, `share`), `uninvite`, `join_decision`, `list_entry`, `leave`,*)
(* `save`, `restore`; actor.rs: `fingerprint` (a removal is saved);        *)
(* store.rs: the table `watch_party_removed`. The access to the title is   *)
(* open here, so that only the removal can keep a person out.              *)
(* `Fault` plants one broken rule; each must break its invariant.          *)
(***************************************************************************)
EXTENDS Naturals

CONSTANT Fault
Guests == {"g", "n"}
Paths == {"code", "link", "list"}
MaxSteps == 8

VARIABLES
    access,   \* "open" | "closed" | "hidden"
    members, invited, removed,
    saved,    \* the removed users in the database
    out,      \* the promise: whom the host removed and has not invited since
    steps
vars == <<access, members, invited, removed, saved, out, steps>>

Init ==
    /\ access \in {"open", "closed", "hidden"}
    /\ members = {} /\ invited = {} /\ removed = {} /\ saved = {} /\ out = {} /\ steps = 0

\* The actor saves the room after each event that changes what it saves.
Keep == saved' = IF Fault = "not_saved" THEN saved ELSE removed'

Listed(u) ==
    /\ u \notin removed \/ Fault = "still_listed"
    /\ access # "hidden" \/ u \in members \cup invited
MayJoin(u, path) ==
    /\ u \notin removed \/ (path = "code" /\ Fault = "code_lets_in")
    /\ \/ path = "code" \/ u \in invited \/ access = "open"
    /\ path = "list" => Listed(u)

Join(u) ==
    /\ u \notin members /\ \E path \in Paths : MayJoin(u, path)
    /\ members' = members \cup {u}
    /\ UNCHANGED <<invited, removed, saved, out>>
Leave(u) == u \in members /\ members' = members \ {u} /\ UNCHANGED <<invited, removed, saved, out>>
Kick(u) ==
    /\ u \in members
    /\ members' = members \ {u} /\ invited' = invited \ {u}
    /\ removed' = removed \cup {u} /\ out' = out \cup {u} /\ Keep
Invite(u) ==
    /\ invited' = invited \cup {u} /\ out' = out \ {u}
    /\ removed' = IF Fault = "invite_forgets" THEN removed ELSE removed \ {u}
    /\ Keep /\ UNCHANGED members
Uninvite(u) == invited' = invited \ {u} /\ UNCHANGED <<members, removed, saved, out>>
Restart == members' = {} /\ removed' = saved /\ UNCHANGED <<invited, saved, out>>

Next ==
    /\ steps < MaxSteps /\ steps' = steps + 1 /\ access' = access
    /\ \/ \E u \in Guests : Join(u) \/ Leave(u) \/ Kick(u) \/ Invite(u) \/ Uninvite(u)
       \/ Restart
Spec == Init /\ [][Next]_vars

TypeOK == members \cup invited \cup removed \cup saved \cup out \subseteq Guests
\* Who was removed is never in the room.
RemovedStaysOut == members \cap out = {}
\* Nor does the room show itself to them.
RemovedSeesNoRoom == \A u \in out : ~Listed(u)
\* The host's invite lets them in, and nobody else is shut out.
OnlyTheRemovedAreOut == \A u \in Guests \ out : MayJoin(u, "code")
=============================================================================
