// Which room this page is in. The socket opens when a room is entered and closes when it is left.
import { useQueryClient } from '@tanstack/react-query'
import { createContext, useCallback, useContext, useEffect, useEffectEvent, useMemo, useState, type ReactNode } from 'react'
import { useAuth } from '@kow/shared'
import { randomId } from '../randomId'
import { WATCH_PARTY_KEYS, watchPartySocketUrl, useCurrentWatchPartyRoom, useRefreshWatchPartyRooms } from '../queries/watchParty'
import { useWatchPartyEnabled } from './enabled'
import { forgetLeave, rememberLeave, useLeaves } from './leaves'
import { WatchPartyProvider } from './WatchPartyProvider'
import { useWatchParty, type WatchParty } from './useWatchParty'

export interface Entered {
  id: string
  /** The join code, for a room that is closed or hidden and not yet joined. */
  code?: string
  /** Entered by itself: the page loaded (or the user signed in) as a member of the room. The device connects as not
      watching, and the room's title does not open a player by itself. Also after another device of the person took
      their place (`release`). */
  auto?: boolean
}

export interface WatchPartySession {
  entered: Entered | null
  /** Open the room's socket. */
  enter(room: Entered): void
  /** The person opened the room's player (Join, Open player, a Play): a room entered by itself now drives this
      device's player. */
  claim(): void
  /** Another device took the person's place: the room drives no player here until the person joins again (`claim`). */
  release(): void
  /** Close it: the page plays on its own again. To give the membership up, send `leave` first and say `left`: moss then
      hears it also when that message got lost (leaves.ts). */
  exit(how?: 'left'): void
  /** What to tell the person after the room ended or removed them; null when nothing. */
  farewell: string | null
  clearFarewell(): void
}

/** Without a WatchPartyRoot (a bare component in a test) there is no room and entering does nothing. */
const none: WatchPartySession = { entered: null, enter: () => {}, claim: () => {}, release: () => {}, exit: () => {}, farewell: null, clearFarewell: () => {} }

export const SessionContext = createContext<WatchPartySession>(none)

export const useWatchPartySession = (): WatchPartySession => useContext(SessionContext)

const withLeft = ({ entered, left }: { entered: Entered | null; left: string[] }) => (entered && !left.includes(entered.id) ? [...left, entered.id] : left)

/** Keeps the page's room, above the player so the stream outlives the page. Wrap `PlayerProvider` in it.
    While this user has Watch Party off (enabled.ts) there is no room: the socket stays closed, moss is not asked for
    the user's room, and the session is `none`. The provider stays mounted with no address, so turning the feature on
    or off does not mount the page again. */
export function WatchPartyRoot({ children }: { children: ReactNode }) {
  const { state } = useAuth()
  const userId = state.status === 'signedIn' ? String(state.user.id) : null
  const on = useWatchPartyEnabled()
  // The room and the farewell belong to the user who made them. Another user (or nobody) sees none of it, in the
  // same render: a room never outlives its person, even if moss does not close the socket.
  // `left`: the rooms this user left or that ended. None is entered again by itself, also not one before the last: the
  // answer about the user's room can be from that time. Another room is, and one that the person enters is no longer left.
  const [own, setOwn] = useState<{ owner: string | null; entered: Entered | null; farewell: string | null; left: string[] }>({ owner: userId, entered: null, farewell: null, left: [] })
  const mine = own.owner === userId
  const entered = mine ? own.entered : null
  const farewell = mine ? own.farewell : null
  const queries = useQueryClient()
  useEffect(() => {
    if (own.owner === userId) return
    // eslint-disable-next-line react-hooks/set-state-in-effect -- the new user owns the state only together with the removals below: an earlier render would enter the room that the old user's cached answer names
    setOwn({ owner: userId, entered: null, farewell: null, left: [] })
    queries.removeQueries({ queryKey: WATCH_PARTY_KEYS.list })
    queries.removeQueries({ queryKey: WATCH_PARTY_KEYS.current })
    queries.removeQueries({ queryKey: WATCH_PARTY_KEYS.invitable })
  }, [own.owner, userId, queries])
  const refresh = useRefreshWatchPartyRooms()
  // Two open pages are two devices of the person in the room, also in one browser: the id lives as long as the page.
  const [device] = useState(randomId)
  const leaves = useLeaves(userId, on)
  const enter = useCallback((room: Entered) => {
    if (userId) forgetLeave(userId, room.id)
    setOwn((o) => ({ owner: userId, entered: room, farewell: null, left: o.owner === userId ? o.left.filter((id) => id !== room.id) : [] }))
  }, [userId])
  const claim = useCallback(() => setOwn((o) => (o.owner === userId && o.entered?.auto ? { ...o, entered: { ...o.entered, auto: false } } : o)), [userId])
  const release = useCallback(() => setOwn((o) => (o.owner === userId && o.entered && !o.entered.auto ? { ...o, entered: { ...o.entered, auto: true } } : o)), [userId])
  const room = entered?.id
  const exit = useCallback((how?: 'left') => {
    if (how === 'left' && userId && room) rememberLeave(userId, room)
    setOwn((o) => (o.owner === userId ? { ...o, entered: null, left: withLeft(o) } : o))
    void refresh()
  }, [refresh, userId, room])
  const say = useCallback((text: string) => setOwn((o) => (o.owner === userId ? { ...o, entered: null, farewell: text, left: withLeft(o) } : o)), [userId])

  // A member of a room is in it: the page enters it by itself while this user is signed in. Only asked while signed in
  // (a signed-out request gets a 401, and each 401 clears the cache), and only for the user who owns this state.
  const current = useCurrentWatchPartyRoom(on && !!userId && mine && !entered).data
  if (on && userId && mine && !entered && current && !own.left.includes(String(current.id)) && !(String(current.id) in leaves)) setOwn({ ...own, entered: { id: String(current.id), auto: true } })
  const clearFarewell = useCallback(() => setOwn((o) => ({ ...o, farewell: null })), [])
  const session = useMemo<WatchPartySession>(() => (on ? { entered, enter, claim, release, exit, farewell, clearFarewell } : none), [on, entered, enter, claim, release, exit, farewell, clearFarewell])
  const url = on && entered ? watchPartySocketUrl(entered.id, entered.code) : null
  return (
    <SessionContext.Provider value={session}>
      <WatchPartyProvider url={url} deviceId={device} onUnauthenticated={exit}>
        <Farewell onFarewell={(text) => { say(text); void refresh() }} />
        {children}
      </WatchPartyProvider>
    </SessionContext.Provider>
  )
}

/** Why this person is out of the room. moss names the reason (`removed`), or refuses a member who comes back (`need_share`). */
export function farewellText({ kind, reason }: NonNullable<WatchParty['closed']>): string {
  if (kind === 'ended') return 'The room ended.'
  switch (reason) {
    case 'no_access':
    case 'need_share': return 'The room went on with a title that you have no access to, so you are no longer in it.'
    case 'access_revoked': return 'You no longer have access to the title in the room, so you are no longer in it.'
    case 'sharing_off': return 'The title in the room can no longer be shared with you, so you are no longer in it.'
    case 'kicked':
    case 'removed': return 'The host removed you from the room. You can join again when the host invites you.'
    default: return 'You were removed from the room.'
  }
}

/** Ends the session when moss closes the room or removes this member. */
function Farewell({ onFarewell }: { onFarewell: (text: string) => void }) {
  const watchParty = useWatchParty()
  const closed = watchParty?.closed
  const say = useEffectEvent(onFarewell)
  useEffect(() => { if (closed) say(farewellText(closed)) }, [closed])
  return null
}
