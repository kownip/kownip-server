---------------------- MODULE WatchPartyMembership -----------------------
(***************************************************************************)
(* Watch Party room membership, host inheritance, disconnect/return,    *)
(* title transitions (set_item, up_next, room passes), restore, and        *)
(* mid-show auto_next settings changes.                                    *)
(*                                                                         *)
(* Models crates/playback/src/watch_party/room.rs and                  *)
(* crates/playback/src/watch_party/actor.rs (Actor::next_events,        *)
(* Actor::next_item_of, Actor::run for a restored ended room).             *)
(*                                                                         *)
(* What follows a title is the first suggestion of Deps::suggest           *)
(* (catalog_deps.rs): a title that is not the current one and that the     *)
(* host (Snapshot.host, not the acting host) has own access to; or none    *)
(* (the host finished it, it has no file). The queue is empty here; it is  *)
(* in WatchPartyQueue.                                                  *)
(*                                                                         *)
(* An account (user) may have several devices in the room. It has one      *)
(* place: at most one of its devices watches (Room::here). The host and    *)
(* the acting host are accounts, and the join order is the order of the    *)
(* accounts (Room::people). The frames between two devices of one account, *)
(* and what a change of device does to a gate, are in WatchPartyPlace.     *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANT Evicts     \* a `here` stops the device of the account that watches. FALSE: WatchPartyMembershipTwoPlaces.cfg

Users == {"u1", "u2", "u3"}
Devices == {"u1a", "u1b", "u2a", "u3a"}

DeviceUser(d) ==
    CASE d = "u1a" -> "u1"
      [] d = "u1b" -> "u1"
      [] d = "u2a" -> "u2"
      [] d = "u3a" -> "u3"

\* Ground-truth library own_access:
\* - u1 owns ep1 and ep2
\* - u2 owns ep1 only (lacks ep2, so HostSetItemEp2 and the suggestions test partial access)
\* - u3 owns neither (joins via room pass)
TrueOwnAccess(u, it) ==
    CASE it = "none" -> TRUE
      [] u = "u1" -> TRUE
      [] u = "u2" -> (it = "ep1")
      [] u = "u3" -> FALSE

MaxMembers == 3
Items == {"none", "ep1", "ep2"}
Phases == {"idle", "paused", "playing", "waiting", "ended"}
Conns == {"none", "connected", "away"}
UpNextStates == {"none", "prompt", "countdown"}

VARIABLES
    host,               \* current host UserId
    actingHost,         \* UserId in Users \cup {"none"}
    item,               \* current item in Items
    phase,              \* current Phase
    over,               \* BOOLEAN: Out::Ended emitted
    conn,               \* [Devices -> Conns]
    watching,           \* [Devices -> BOOLEAN]
    memberOwnAccess,    \* [Devices -> BOOLEAN] (Room's cached Member.own_access)
    passes,             \* subset of Users holding a room pass for current item
    nextPasses,         \* subset of Users queued for next_passes
    joinOrder,          \* Sequence of active Users in join order (distinct)
    hostGoneElapsed,    \* BOOLEAN: >= HANDOFF_DELAY since last host device disconnected
    actingGoneElapsed,  \* BOOLEAN: >= HANDOFF_DELAY since actingHost disconnected
    upNext,             \* "none" | "prompt" | "countdown"
    upNextNoAccess,     \* subset of Users in up_next.item.no_access
    upNextItem,         \* up_next.item.item_id, "none" when upNext = "none"
    pendingItem,        \* "none" | "ep2"
    pendingBy,          \* Devices \cup {"none"}
    pendingNoAccess,    \* subset of Users in pending_item.item.no_access
    autoNext,           \* settings.auto_next
    restoredOnce,       \* bound Room::restore to at most once
    steps               \* 0..MaxSteps (bounds model depth)

vars == <<
    host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
    passes, nextPasses, joinOrder, hostGoneElapsed, actingGoneElapsed,
    upNext, upNextNoAccess, upNextItem, pendingItem, pendingBy, pendingNoAccess,
    autoNext, restoredOnce, steps
>>

ActiveDevices == {d \in Devices : conn[d] # "none"}
ActiveUsers == {DeviceUser(d) : d \in ActiveDevices}
ConnectedDevices == {d \in Devices : conn[d] = "connected"}
ActingHostGone == ~\E d \in ConnectedDevices : DeviceUser(d) = actingHost
HostHasConnectedDevice == \E d \in ConnectedDevices : DeviceUser(d) = host

\* Earliest owner (connectedOnly \in BOOLEAN), matching Room::earliest_owner
EarliestOwner(connectedOnly) ==
    LET matches == {i \in 1..Len(joinOrder) :
            /\ joinOrder[i] # host
            /\ \E d \in ActiveDevices :
                   /\ DeviceUser(d) = joinOrder[i]
                   /\ memberOwnAccess[d]
                   /\ (~connectedOnly \/ conn[d] = "connected")}
    IN IF matches = {} THEN "none"
       ELSE joinOrder[CHOOSE i \in matches : \A j \in matches : i <= j]

\* Room::update_acting and Room::first_qualifying
UpdateActing(h, aHost, c, w, mAccess, jOrder, hGone, aGone) ==
    IF \E d \in Devices : c[d] = "connected" /\ DeviceUser(d) = h
    THEN "none"
    ELSE
        LET quals == {i \in 1..Len(jOrder) :
                /\ jOrder[i] # h
                /\ \E d \in Devices : DeviceUser(d) = jOrder[i] /\ c[d] = "connected" /\ mAccess[d]}
            firstQ == IF quals = {} THEN "none"
                      ELSE LET wq == {i \in quals : \E d \in Devices : DeviceUser(d) = jOrder[i] /\ c[d] = "connected" /\ w[d]}
                               pool == IF wq # {} THEN wq ELSE quals
                           IN jOrder[CHOOSE i \in pool : \A j \in pool : i <= j]
            own == \E d \in Devices : DeviceUser(d) = aHost /\ c[d] # "none" /\ mAccess[d]
            here == \E d \in Devices : DeviceUser(d) = aHost /\ c[d] = "connected"
        IN IF aHost = "none"
           THEN IF hGone THEN firstQ ELSE "none"
           ELSE IF own /\ (here \/ ~aGone) THEN aHost
                ELSE firstQ

\* Deps::suggest as Actor::next_events asks it (limit 1): the title that
\* follows `cur`, or "none". Any title but the current one that the host owns
\* may come first; "none" when the host finished every such title.
NextChoices(h, cur) == {t \in Items \ {"none", cur} : TrueOwnAccess(h, t)} \cup {"none"}

\* Room::advance_to for a suggestion (queue_entry None) after
\* Actor::next_item_of: `deciding` is the acting host's user, else the host;
\* `users` are the room's users (no_access). Returns what up_next becomes and
\* whether the room ends (Out::Ended "host_no_access").
Advance(t, ph, auto, h, aHost, users) ==
    LET deciding == IF aHost # "none" THEN aHost ELSE h
        noAcc == {u \in users : ~TrueOwnAccess(u, t)}
    IN IF t = "none" \/ ph # "ended" \/ ~auto
       THEN [kind |-> "none", item |-> "none", noAcc |-> {}, over |-> FALSE]
       ELSE IF ~TrueOwnAccess(deciding, t) \/ h \in noAcc
       THEN [kind |-> "none", item |-> "none", noAcc |-> {}, over |-> aHost = "none"]
       ELSE IF noAcc = {}
       THEN [kind |-> "countdown", item |-> t, noAcc |-> {}, over |-> FALSE]
       ELSE [kind |-> "prompt", item |-> t, noAcc |-> noAcc, over |-> FALSE]

RemoveUsersFromSeq(seq, rem) ==
    SelectSeq(seq, LAMBDA u : u \notin rem)

Init ==
    /\ host = "u1"
    /\ actingHost = "none"
    /\ item = "ep1"
    /\ phase = "waiting"
    /\ over = FALSE
    /\ conn = [d \in Devices |-> IF d = "u1a" THEN "connected" ELSE "none"]
    /\ watching = [d \in Devices |-> IF d = "u1a" THEN TRUE ELSE FALSE]
    /\ memberOwnAccess = [d \in Devices |-> IF d = "u1a" THEN TRUE ELSE FALSE]
    /\ passes = {}
    /\ nextPasses = {}
    /\ joinOrder = <<"u1">>
    /\ hostGoneElapsed = FALSE
    /\ actingGoneElapsed = FALSE
    /\ upNext = "none"
    /\ upNextNoAccess = {}
    /\ upNextItem = "none"
    /\ pendingItem = "none"
    /\ pendingBy = "none"
    /\ pendingNoAccess = {}
    /\ autoNext = TRUE
    /\ restoredOnce = FALSE
    /\ steps = 0

\* ---- Actions ----

\* Device d connects (Room::join + Actor::connect). It does not watch until it says `here`, and it never takes the place.
\* The Away devices of the account go: the new one stands for them.
JoinDevice(d) ==
    /\ ~over
    /\ conn[d] # "connected"
    /\ LET u == DeviceUser(d)
           isMember == u \in ActiveUsers
           own == TrueOwnAccess(u, item)
           allowed == (isMember \/ Cardinality(ActiveUsers) < MaxMembers)
                      /\ (item = "none" \/ own \/ u \in passes)
           stale == {x \in Devices : DeviceUser(x) = u /\ x # d /\ conn[x] = "away"}
           newSeq == IF isMember THEN joinOrder ELSE Append(joinOrder, u)
           newConn == [x \in Devices |-> IF x = d THEN "connected" ELSE IF x \in stale THEN "none" ELSE conn[x]]
           newWatch == [x \in Devices |-> IF x = d \/ x \in stale THEN FALSE ELSE watching[x]]
           newOwn == [x \in Devices |-> IF x = d THEN own ELSE IF x \in stale THEN FALSE ELSE memberOwnAccess[x]]
           newHostGone == IF u = host THEN FALSE ELSE hostGoneElapsed
           newActingGone == IF u = actingHost THEN FALSE ELSE actingGoneElapsed
           newActing == UpdateActing(host, actingHost, newConn, newWatch, newOwn, newSeq, newHostGone, newActingGone)
           newActiveUsers == ActiveUsers \cup {u}
       IN /\ allowed
          /\ conn' = newConn
          /\ watching' = newWatch
          /\ memberOwnAccess' = newOwn
          /\ joinOrder' = newSeq
          /\ hostGoneElapsed' = newHostGone
          /\ actingHost' = newActing
          /\ actingGoneElapsed' = IF newActing # actingHost THEN FALSE ELSE newActingGone
          \* New user joining re-evaluates pending_item (Actor::connect, take_pending_item)
          /\ IF ~isMember /\ pendingItem # "none"
             THEN /\ pendingNoAccess' = {x \in newActiveUsers : ~TrueOwnAccess(x, pendingItem)}
                  /\ UNCHANGED <<pendingItem, pendingBy>>
             ELSE UNCHANGED <<pendingItem, pendingBy, pendingNoAccess>>
          \* and up_next: Room::join drops it and asks Out::NeedNext; the actor
          \* runs Actor::next_events (a new suggestion) and Room::advance_to
          \* before it reads the next message.
          /\ IF ~isMember /\ upNext # "none"
             THEN \E t \in NextChoices(host, item) :
                  LET r == Advance(t, phase, autoNext, host, newActing, newActiveUsers)
                  IN /\ nextPasses' = {}
                     /\ upNext' = r.kind
                     /\ upNextItem' = r.item
                     /\ upNextNoAccess' = r.noAcc
                     /\ over' = r.over
             ELSE UNCHANGED <<upNext, upNextNoAccess, upNextItem, nextPasses, over>>
          /\ UNCHANGED <<host, item, phase, passes, autoNext, restoredOnce>>

\* Device d starts to watch (Room::here). A `here` the person did not ask for (`auto`) takes no place from a connected
\* device. Both devices change in one step, so a room that plays goes on.
HereDevice(d, auto) ==
    /\ ~over
    /\ conn[d] = "connected"
    /\ ~watching[d]
    /\ LET mine == {x \in Devices : DeviceUser(x) = DeviceUser(d) /\ x # d}
       IN /\ auto => ~\E x \in mine : conn[x] = "connected" /\ watching[x]
          /\ watching' = [x \in Devices |-> IF x = d THEN TRUE ELSE IF Evicts /\ x \in mine THEN FALSE ELSE watching[x]]
    /\ UNCHANGED <<host, actingHost, item, phase, over, conn, memberOwnAccess, passes, nextPasses,
                   joinOrder, hostGoneElapsed, actingGoneElapsed, upNext, upNextNoAccess, pendingItem,
                   pendingBy, pendingNoAccess, autoNext, restoredOnce>>

\* Host shares current item with u3 so u3 can join (Room::share / share_decision)
HostShareCurrentToU3 ==
    /\ ~over
    /\ item # "none"
    /\ ("u1a" \in ConnectedDevices \/ "u1b" \in ConnectedDevices \/ \E d \in ConnectedDevices : DeviceUser(d) = actingHost)
    /\ "u3" \notin passes
    /\ passes' = passes \cup {"u3"}
    /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                   nextPasses, joinOrder, hostGoneElapsed, actingGoneElapsed,
                   upNext, upNextNoAccess, pendingItem, pendingBy, pendingNoAccess,
                   autoNext, restoredOnce>>

\* Device d disconnects (Event::Disconnect). A room that only it watches plays on until StopWaiting (Room::wait_for_return).
DisconnectDevice(d) ==
    /\ ~over
    /\ conn[d] = "connected"
    /\ LET newConn == [conn EXCEPT ![d] = "away"]
           newActing == UpdateActing(host, actingHost, newConn, watching, memberOwnAccess, joinOrder, hostGoneElapsed, actingGoneElapsed)
       IN /\ conn' = newConn
          /\ actingHost' = newActing
          /\ phase' = phase
          /\ actingGoneElapsed' = IF newActing # actingHost THEN FALSE ELSE actingGoneElapsed
          /\ UNCHANGED <<host, item, over, watching, memberOwnAccess, passes, nextPasses,
                         joinOrder, hostGoneElapsed, upNext, upNextNoAccess, pendingItem,
                         pendingBy, pendingNoAccess, autoNext, restoredOnce>>

\* Room::stop_waiting: the time is over or somebody did something. Here it may come at any moment; WatchPartyReturn has
\* the rules.
StopWaiting ==
    /\ ~over /\ phase = "playing"
    /\ ~\E x \in Devices : conn[x] = "connected" /\ watching[x]
    /\ phase' = "paused"
    /\ UNCHANGED <<host, actingHost, item, over, conn, watching, memberOwnAccess, passes, nextPasses,
                   joinOrder, hostGoneElapsed, actingGoneElapsed, upNext, upNextNoAccess, pendingItem,
                   pendingBy, pendingNoAccess, autoNext, restoredOnce>>

\* HANDOFF_DELAY passes (Room::tick -> update_acting)
HandoffTick ==
    /\ ~over
    /\ \/ (~HostHasConnectedDevice /\ ~hostGoneElapsed /\ hostGoneElapsed' = TRUE /\ UNCHANGED actingGoneElapsed)
       \/ (actingHost # "none" /\ ActingHostGone /\ ~actingGoneElapsed /\ actingGoneElapsed' = TRUE /\ UNCHANGED hostGoneElapsed)
    /\ actingHost' = UpdateActing(host, actingHost, conn, watching, memberOwnAccess, joinOrder, hostGoneElapsed', actingGoneElapsed')
    /\ UNCHANGED <<host, item, phase, over, conn, watching, memberOwnAccess,
                   passes, nextPasses, joinOrder,
                   upNext, upNextNoAccess, pendingItem, pendingBy, pendingNoAccess,
                   autoNext, restoredOnce>>

\* User u leaves via Command::Leave (Room::user_leaves)
UserLeave(u) ==
    /\ ~over
    /\ u \in ActiveUsers
    /\ LET rem == {d \in Devices : DeviceUser(d) = u}
           newConn == [d \in Devices |-> IF d \in rem THEN "none" ELSE conn[d]]
           newWatch == [d \in Devices |-> IF d \in rem THEN FALSE ELSE watching[d]]
           newOwn == [d \in Devices |-> IF d \in rem THEN FALSE ELSE memberOwnAccess[d]]
           newSeq == RemoveUsersFromSeq(joinOrder, {u})
       IN IF u # host
          THEN LET clearedActing == IF actingHost = u THEN "none" ELSE actingHost
                   newActing == UpdateActing(host, clearedActing, newConn, newWatch, newOwn, newSeq, hostGoneElapsed, actingGoneElapsed)
                   anyWatching == \E x \in Devices : newConn[x] = "connected" /\ newWatch[x]
               IN /\ conn' = newConn
                  /\ watching' = newWatch
                  /\ memberOwnAccess' = newOwn
                  /\ joinOrder' = newSeq
                  /\ actingHost' = newActing
                  /\ phase' = IF phase = "playing" /\ ~anyWatching THEN "paused" ELSE phase
                  /\ UNCHANGED <<host, item, over, passes, nextPasses,
                                 hostGoneElapsed, actingGoneElapsed, upNext, upNextNoAccess,
                                 pendingItem, pendingBy, pendingNoAccess,
                                 autoNext, restoredOnce>>
          ELSE
            LET succ == IF actingHost # "none" THEN actingHost
                        ELSE LET eConn == EarliestOwner(TRUE)
                             IN IF eConn # "none" THEN eConn ELSE EarliestOwner(FALSE)
            IN IF succ = "none"
               THEN /\ conn' = newConn
                    /\ watching' = newWatch
                    /\ memberOwnAccess' = newOwn
                    /\ joinOrder' = newSeq
                    /\ actingHost' = "none"
                    /\ phase' = "ended"
                    /\ over' = TRUE
                    /\ UNCHANGED <<host, item, passes, nextPasses,
                                   hostGoneElapsed, actingGoneElapsed, upNext, upNextNoAccess,
                                   pendingItem, pendingBy, pendingNoAccess,
                                   autoNext, restoredOnce>>
               ELSE LET newHostGone == IF \E x \in Devices : newConn[x] = "connected" /\ DeviceUser(x) = succ
                                       THEN FALSE ELSE TRUE
                        newActing == UpdateActing(succ, "none", newConn, newWatch, newOwn, newSeq, newHostGone, FALSE)
                        anyWatching == \E x \in Devices : newConn[x] = "connected" /\ newWatch[x]
                    IN /\ host' = succ
                       /\ conn' = newConn
                       /\ watching' = newWatch
                       /\ memberOwnAccess' = newOwn
                       /\ joinOrder' = newSeq
                       /\ hostGoneElapsed' = newHostGone
                       /\ actingGoneElapsed' = FALSE
                       /\ actingHost' = newActing
                       /\ phase' = IF phase = "playing" /\ ~anyWatching THEN "paused" ELSE phase
                       /\ pendingItem' = "none"
                       /\ pendingBy' = "none"
                       /\ pendingNoAccess' = {}
                       /\ IF upNext = "prompt" \/ succ \in upNextNoAccess
                          THEN /\ upNext' = "none"
                               /\ upNextNoAccess' = {}
                               /\ nextPasses' = {}
                          ELSE UNCHANGED <<upNext, upNextNoAccess, nextPasses>>
                       /\ UNCHANGED <<item, over, passes, autoNext, restoredOnce>>

\* Host transfers host permanently to another user with own_access (Room::transfer)
TransferHost(targetUser) ==
    /\ ~over
    /\ HostHasConnectedDevice
    /\ targetUser \in ActiveUsers
    /\ targetUser # host
    /\ \E d \in Devices : conn[d] # "none" /\ DeviceUser(d) = targetUser /\ memberOwnAccess[d]
    /\ LET newHostGone == IF \E x \in Devices : conn[x] = "connected" /\ DeviceUser(x) = targetUser
                          THEN FALSE ELSE TRUE
           newActing == UpdateActing(targetUser, "none", conn, watching, memberOwnAccess, joinOrder, newHostGone, FALSE)
       IN /\ host' = targetUser
          /\ hostGoneElapsed' = newHostGone
          /\ actingGoneElapsed' = FALSE
          /\ actingHost' = newActing
          /\ pendingItem' = "none"
          /\ pendingBy' = "none"
          /\ pendingNoAccess' = {}
          /\ IF upNext = "prompt" \/ targetUser \in upNextNoAccess
             THEN /\ upNext' = "none"
                  /\ upNextNoAccess' = {}
                  /\ nextPasses' = {}
             ELSE UNCHANGED <<upNext, upNextNoAccess, nextPasses>>
          /\ UNCHANGED <<item, phase, over, conn, watching, memberOwnAccess, passes,
                         joinOrder, autoNext, restoredOnce>>

\* Playback starts
StartPlaying ==
    /\ ~over
    /\ phase \in {"waiting", "paused"}
    /\ \E d \in ConnectedDevices : watching[d]
    /\ phase' = "playing"
    /\ UNCHANGED <<host, actingHost, item, over, conn, watching, memberOwnAccess,
                   passes, nextPasses, joinOrder, hostGoneElapsed, actingGoneElapsed,
                   upNext, upNextNoAccess, pendingItem, pendingBy, pendingNoAccess,
                   autoNext, restoredOnce>>

\* Item ends -> Room::end_item (Out::NeedNext), then Actor::next_events with
\* an empty queue (the queue is WatchPartyQueue): the first suggestion of
\* Deps::suggest, which only holds titles the host owns, then Room::advance_to.
\* No suggestion leaves the room ended with no up_next.
EndItemAndNextCandidate ==
    /\ ~over
    /\ phase = "playing"
    /\ \E d \in ConnectedDevices : watching[d]    \* Room::ends_at: not while the room waits for its only watcher
    /\ item # "none"
    /\ pendingItem' = "none"
    /\ pendingBy' = "none"
    /\ pendingNoAccess' = {}
    /\ phase' = "ended"
    /\ \E t \in NextChoices(host, item) :
        LET r == Advance(t, "ended", autoNext, host, actingHost, ActiveUsers)
        IN /\ upNext' = r.kind
           /\ upNextItem' = r.item
           /\ upNextNoAccess' = r.noAcc
           /\ over' = r.over
    /\ UNCHANGED <<host, actingHost, item, conn, watching, memberOwnAccess, passes, nextPasses,
                   joinOrder, hostGoneElapsed, actingGoneElapsed, autoNext, restoredOnce>>

\* Host picks ep2 via SetItem
HostSetItemEp2 ==
    /\ ~over
    /\ item = "ep1"
    /\ \E d \in ConnectedDevices :
           /\ (DeviceUser(d) \in {host, actingHost})
           /\ TrueOwnAccess(DeviceUser(d), "ep2")
           /\ TrueOwnAccess(host, "ep2")
           /\ LET noAcc == {u \in ActiveUsers : ~TrueOwnAccess(u, "ep2")}
              IN IF noAcc = {}
                 THEN LET newOwn == [x \in Devices |-> IF conn[x] # "none" THEN TrueOwnAccess(DeviceUser(x), "ep2") ELSE FALSE]
                          newActing == UpdateActing(host, actingHost, conn, watching, newOwn, joinOrder, hostGoneElapsed, actingGoneElapsed)
                      IN /\ item' = "ep2"
                         /\ phase' = "waiting"
                         /\ passes' = {}
                         /\ nextPasses' = {}
                         /\ upNext' = "none"
                         /\ upNextNoAccess' = {}
                         /\ pendingItem' = "none"
                         /\ pendingBy' = "none"
                         /\ pendingNoAccess' = {}
                         /\ memberOwnAccess' = newOwn
                         /\ actingHost' = newActing
                         /\ UNCHANGED <<host, over, conn, watching, joinOrder, hostGoneElapsed, actingGoneElapsed, autoNext, restoredOnce>>
                 ELSE /\ pendingItem' = "ep2"
                      /\ pendingBy' = d
                      /\ pendingNoAccess' = noAcc
                      /\ upNext' = "none"
                      /\ upNextNoAccess' = {}
                      /\ nextPasses' = {}
                      /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                                     passes, joinOrder, hostGoneElapsed, actingGoneElapsed,
                                     autoNext, restoredOnce>>

\* Host answers NextDecision
NextDecision(choice) ==
    /\ ~over
    /\ \E d \in ConnectedDevices : (DeviceUser(d) \in {host, actingHost})
    /\ IF pendingItem # "none"
       THEN IF choice = "stop" \/ (choice = "without" /\ host \in pendingNoAccess)
            THEN /\ pendingItem' = "none"
                 /\ pendingBy' = "none"
                 /\ pendingNoAccess' = {}
                 /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                                passes, nextPasses, joinOrder, hostGoneElapsed, actingGoneElapsed,
                                upNext, upNextNoAccess, autoNext, restoredOnce>>
            ELSE LET newPasses == IF choice = "share" THEN pendingNoAccess ELSE {}
                     kicked == IF choice = "without" THEN pendingNoAccess ELSE {}
                     rem == {x \in Devices : DeviceUser(x) \in kicked}
                     newConn == [x \in Devices |-> IF x \in rem THEN "none" ELSE conn[x]]
                     newWatch == [x \in Devices |-> IF x \in rem THEN FALSE ELSE watching[x]]
                     newSeq == RemoveUsersFromSeq(joinOrder, {DeviceUser(x) : x \in rem})
                     newOwn == [x \in Devices |-> IF newConn[x] # "none" THEN (DeviceUser(x) \notin pendingNoAccess) ELSE FALSE]
                     clearedActing == IF actingHost \in {DeviceUser(x) : x \in rem} THEN "none" ELSE actingHost
                     newActing == UpdateActing(host, clearedActing, newConn, newWatch, newOwn, newSeq, hostGoneElapsed, actingGoneElapsed)
                 IN /\ item' = pendingItem
                    /\ phase' = "waiting"
                    /\ passes' = newPasses
                    /\ nextPasses' = {}
                    /\ upNext' = "none"
                    /\ upNextNoAccess' = {}
                    /\ pendingItem' = "none"
                    /\ pendingBy' = "none"
                    /\ pendingNoAccess' = {}
                    /\ conn' = newConn
                    /\ watching' = newWatch
                    /\ memberOwnAccess' = newOwn
                    /\ joinOrder' = newSeq
                    /\ actingHost' = newActing
                    /\ UNCHANGED <<host, over, hostGoneElapsed, actingGoneElapsed, autoNext, restoredOnce>>
       ELSE /\ phase = "ended"
            /\ upNext = "prompt"
            /\ CASE choice = "stop" ->
                    /\ upNext' = "none"
                    /\ upNextNoAccess' = {}
                    /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                                   passes, nextPasses, joinOrder, hostGoneElapsed, actingGoneElapsed,
                                   pendingItem, pendingBy, pendingNoAccess, autoNext, restoredOnce>>
                 [] choice = "share" ->
                    /\ upNext' = "countdown"
                    /\ nextPasses' = nextPasses \cup upNextNoAccess
                    /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                                   passes, joinOrder, hostGoneElapsed, actingGoneElapsed, upNextNoAccess,
                                   pendingItem, pendingBy, pendingNoAccess, autoNext, restoredOnce>>
                 [] choice = "without" ->
                    IF host \in upNextNoAccess
                    THEN /\ upNext' = "none"
                         /\ upNextNoAccess' = {}
                         /\ nextPasses' = {}
                         /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                                        passes, joinOrder, hostGoneElapsed, actingGoneElapsed,
                                        pendingItem, pendingBy, pendingNoAccess, autoNext, restoredOnce>>
                    ELSE LET rem == {x \in Devices : DeviceUser(x) \in upNextNoAccess}
                             newConn == [x \in Devices |-> IF x \in rem THEN "none" ELSE conn[x]]
                             newWatch == [x \in Devices |-> IF x \in rem THEN FALSE ELSE watching[x]]
                             newOwn == [x \in Devices |-> IF x \in rem THEN FALSE ELSE memberOwnAccess[x]]
                             newSeq == RemoveUsersFromSeq(joinOrder, {DeviceUser(x) : x \in rem})
                             clearedActing == IF actingHost \in {DeviceUser(x) : x \in rem} THEN "none" ELSE actingHost
                             newActing == UpdateActing(host, clearedActing, newConn, newWatch, newOwn, newSeq, hostGoneElapsed, actingGoneElapsed)
                         IN /\ upNext' = "countdown"
                            /\ conn' = newConn
                            /\ watching' = newWatch
                            /\ memberOwnAccess' = newOwn
                            /\ joinOrder' = newSeq
                            /\ actingHost' = newActing
                            /\ UNCHANGED <<host, item, phase, over, passes, nextPasses,
                                           hostGoneElapsed, actingGoneElapsed, upNextNoAccess,
                                           pendingItem, pendingBy, pendingNoAccess, autoNext, restoredOnce>>

\* Switch to up_next item on countdown expiry or NextNow (Room::switch_item)
SwitchItem ==
    /\ ~over
    /\ phase = "ended"
    /\ autoNext
    /\ upNext = "countdown"
    /\ LET newOwn == [x \in Devices |-> IF conn[x] # "none" THEN (DeviceUser(x) \notin upNextNoAccess) ELSE FALSE]
           newActing == UpdateActing(host, actingHost, conn, watching, newOwn, joinOrder, hostGoneElapsed, actingGoneElapsed)
       IN /\ item' = upNextItem
          /\ phase' = "waiting"
          /\ passes' = nextPasses
          /\ nextPasses' = {}
          /\ upNext' = "none"
          /\ upNextNoAccess' = {}
          /\ pendingItem' = "none"
          /\ pendingBy' = "none"
          /\ pendingNoAccess' = {}
          /\ memberOwnAccess' = newOwn
          /\ actingHost' = newActing
          /\ UNCHANGED <<host, over, conn, watching, joinOrder, hostGoneElapsed, actingGoneElapsed,
                         autoNext, restoredOnce>>

\* Host changes auto_next midway (Room::set_settings)
ToggleAutoNext ==
    /\ ~over
    /\ \E d \in ConnectedDevices : (DeviceUser(d) \in {host, actingHost})
    /\ autoNext' = ~autoNext
    /\ IF ~autoNext'
       THEN /\ upNext' = "none"
            /\ upNextNoAccess' = {}
            /\ nextPasses' = {}
       ELSE UNCHANGED <<upNext, upNextNoAccess, nextPasses>>
    /\ UNCHANGED <<host, actingHost, item, phase, over, conn, watching, memberOwnAccess,
                   passes, joinOrder, hostGoneElapsed, actingGoneElapsed,
                   pendingItem, pendingBy, pendingNoAccess, restoredOnce>>

\* Room::restore after server restart: own_access = !passes.contains(user).
\* A room restored Ended gets Work::NeedNext at once (Actor::run): a new
\* suggestion and Room::advance_to, before the actor reads a message.
RestoreRoom ==
    /\ ~over
    /\ ~restoredOnce
    /\ ActiveDevices # {}
    /\ restoredOnce' = TRUE
    /\ LET repOf(u) == CHOOSE d \in ActiveDevices : DeviceUser(d) = u
           kept == {repOf(u) : u \in ActiveUsers}
           newConn == [d \in Devices |-> IF d \in kept THEN "away" ELSE "none"]
       IN /\ conn' = newConn
          /\ watching' = [d \in Devices |-> FALSE]
          /\ memberOwnAccess' = [d \in Devices |-> IF d \in kept THEN (DeviceUser(d) \notin passes) ELSE FALSE]
          /\ UNCHANGED joinOrder
          /\ actingHost' = "none"
          /\ hostGoneElapsed' = TRUE
          /\ actingGoneElapsed' = FALSE
          /\ phase' = IF item = "none" THEN "idle" ELSE IF phase = "ended" THEN "ended" ELSE "paused"
          /\ \E t \in NextChoices(host, item) :
              LET r == Advance(t, phase', autoNext, host, "none", ActiveUsers)
              IN /\ upNext' = r.kind
                 /\ upNextItem' = r.item
                 /\ upNextNoAccess' = r.noAcc
                 /\ over' = r.over
          /\ nextPasses' = {}
          /\ pendingItem' = "none"
          /\ pendingBy' = "none"
          /\ pendingNoAccess' = {}
          /\ UNCHANGED <<host, item, passes, autoNext>>

MaxSteps == 8

\* Every action but the ones that set up_next from a suggestion keeps its
\* title, and forgets it with up_next.
KeepUpNextItem == upNextItem' = IF upNext' = "none" THEN "none" ELSE upNextItem

Done ==
    /\ (over \/ steps = MaxSteps)
    /\ UNCHANGED vars

StepJoinU1a == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ JoinDevice("u1a")
StepJoinU1b == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ JoinDevice("u1b")
StepJoinU2a == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ JoinDevice("u2a")
StepJoinU3a == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ JoinDevice("u3a")
StepHere == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ (\E d \in Devices, auto \in BOOLEAN : HereDevice(d, auto)) /\ KeepUpNextItem
StepShareU3 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ HostShareCurrentToU3 /\ KeepUpNextItem
StepDiscU1a == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ DisconnectDevice("u1a") /\ KeepUpNextItem
StepDiscU1b == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ DisconnectDevice("u1b") /\ KeepUpNextItem
StepDiscU2a == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ DisconnectDevice("u2a") /\ KeepUpNextItem
StepDiscU3a == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ DisconnectDevice("u3a") /\ KeepUpNextItem
StepStopWaiting == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ StopWaiting /\ KeepUpNextItem
StepHandoffTick == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ HandoffTick /\ KeepUpNextItem
StepLeaveU1 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ UserLeave("u1") /\ KeepUpNextItem
StepLeaveU2 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ UserLeave("u2") /\ KeepUpNextItem
StepLeaveU3 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ UserLeave("u3") /\ KeepUpNextItem
StepTransferU2 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ TransferHost("u2") /\ KeepUpNextItem
StepTransferU3 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ TransferHost("u3") /\ KeepUpNextItem
StepStartPlaying == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ StartPlaying /\ KeepUpNextItem
StepEndItem == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ EndItemAndNextCandidate
StepSetItemEp2 == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ HostSetItemEp2 /\ KeepUpNextItem
StepDecideShare == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ NextDecision("share") /\ KeepUpNextItem
StepDecideWithout == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ NextDecision("without") /\ KeepUpNextItem
StepDecideStop == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ NextDecision("stop") /\ KeepUpNextItem
StepSwitchItem == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ SwitchItem /\ KeepUpNextItem
StepToggleAutoNext == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ ToggleAutoNext /\ KeepUpNextItem
StepRestoreRoom == ~over /\ steps < MaxSteps /\ steps' = steps + 1 /\ RestoreRoom

Next ==
    \/ StepJoinU1a \/ StepJoinU1b \/ StepJoinU2a \/ StepJoinU3a
    \/ StepHere
    \/ StepShareU3
    \/ StepDiscU1a \/ StepDiscU1b \/ StepDiscU2a \/ StepDiscU3a
    \/ StepStopWaiting
    \/ StepHandoffTick
    \/ StepLeaveU1 \/ StepLeaveU2 \/ StepLeaveU3
    \/ StepTransferU2 \/ StepTransferU3
    \/ StepStartPlaying
    \/ StepEndItem
    \/ StepSetItemEp2
    \/ StepDecideShare \/ StepDecideWithout \/ StepDecideStop
    \/ StepSwitchItem
    \/ StepToggleAutoNext
    \/ StepRestoreRoom
    \/ Done

Spec == Init /\ [][Next]_vars

\* ---- Invariants ----

TypeOK ==
    /\ host \in Users
    /\ actingHost \in Users \cup {"none"}
    /\ item \in Items
    /\ phase \in Phases
    /\ over \in BOOLEAN
    /\ conn \in [Devices -> Conns]
    /\ watching \in [Devices -> BOOLEAN]
    /\ memberOwnAccess \in [Devices -> BOOLEAN]
    /\ passes \subseteq Users
    /\ nextPasses \subseteq Users
    /\ hostGoneElapsed \in BOOLEAN
    /\ actingGoneElapsed \in BOOLEAN
    /\ upNext \in UpNextStates
    /\ pendingItem \in {"none", "ep2"}
    /\ upNextItem \in Items
    /\ (upNextItem = "none") = (upNext = "none")
    /\ autoNext \in BOOLEAN

HostIsValidMember ==
    ~over =>
        /\ host \in ActiveUsers
        /\ (actingHost # "none" =>
                /\ actingHost \in ActiveUsers
                /\ actingHost # host
                /\ \E d \in ActiveDevices : DeviceUser(d) = actingHost /\ memberOwnAccess[d])
        \* Every account has one entry in the member list, in the join order.
        /\ {joinOrder[i] : i \in 1..Len(joinOrder)} = ActiveUsers
        /\ Len(joinOrder) = Cardinality(ActiveUsers)

\* An account watches on one device at most, also after a return, a removal and a restore.
OnePlacePerUser ==
    \A d, e \in Devices : (watching[d] /\ watching[e] /\ DeviceUser(d) = DeviceUser(e)) => d = e

ActingClearedWhenHostPresent ==
    HostHasConnectedDevice => (actingHost = "none")

HostAlwaysHasTrueAccess ==
    (~over /\ item # "none") => TrueOwnAccess(host, item)

EveryMemberAuthorized ==
    (~over /\ item # "none") =>
        \A u \in ActiveUsers : TrueOwnAccess(u, item) \/ (u \in passes)

AutoNextOffNoSwitch ==
    (~over /\ ~autoNext) => (upNext = "none")

AtMostOneItemPrompt ==
    ~(pendingItem # "none" /\ upNext = "prompt")

NoStalePendingAfterSwitch ==
    (item = "ep2") => (pendingItem = "none")

=============================================================================
