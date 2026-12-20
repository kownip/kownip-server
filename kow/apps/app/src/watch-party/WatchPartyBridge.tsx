// Ties the page to the room: the player follows the room's title when this device watches it, a join notice asks when it
// does not. A member's page enters the room by itself (WatchPartyRoot), so there is no "member, not entered" state.
import { createContext, useCallback, useContext, useEffect, useEffectEvent, useMemo, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { CloseIcon, WatchPartyIcon, announce, usePhoneLayout } from '@kow/shared'
import { useOpenItem, useRawPlay } from '../player/context'
import { WATCH_PARTY_KEYS, currentWatchPartyRoom, useCurrentWatchPartyRoom } from '../queries/watchParty'
import { findMe, hostOf, isHostLike, namesOf, sameId, shortTitle, titleParts } from './roster'
import { useWatchParty } from './useWatchParty'
import { useWatchPartySession } from './session'
import './WatchPartyBridge.css'

/** The room's title while this device does not show it. The pill shows it with a Join button. `by`: who started it, set
    only when it started while this person was in the room (the pill then says "Sam started Heat"). */
export interface JoinNotice { item: string; title: string; by: string | null }

export interface NoticeApi {
  notice: JoinNotice | null
  /** Opens the room's player. */
  join(): void
}

/** Exported for tests; the app reads it through `useJoinNotice`. */
export const NoticeContext = createContext<NoticeApi>({ notice: null, join: () => {} })

/** The join notice of the room, for the Watch Party pill. */
export const useJoinNotice = (): NoticeApi => useContext(NoticeContext)

const SWIPE_X_DISMISS = 72
const SWIPE_Y_DISMISS = 44
const SWIPE_SLOP = 6

function MobileJoinNotice({ notice, onJoin, onDismiss }: { notice: JoinNotice; onJoin: () => void; onDismiss: () => void }) {
  const drag = useRef<{ id: number; sx: number; sy: number; axis: 'x' | 'y' | null } | null>(null)
  const [offset, setOffset] = useState<{ x: number; y: number } | null>(null)

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if ((e.target as Element | null)?.closest('button')) return
    drag.current = { id: e.pointerId, sx: e.clientX, sy: e.clientY, axis: null }
    e.currentTarget.setPointerCapture?.(e.pointerId)
  }
  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current
    if (!d || d.id !== e.pointerId) return
    const dx = e.clientX - d.sx
    const dy = e.clientY - d.sy
    if (!d.axis) {
      if (Math.hypot(dx, dy) < SWIPE_SLOP) return
      d.axis = Math.abs(dx) >= Math.abs(dy) ? 'x' : 'y'
    }
    if (d.axis === 'x') setOffset({ x: dx, y: 0 })
    else setOffset({ x: 0, y: dy < 0 ? dy : dy * 0.25 })
  }
  const end = (e: ReactPointerEvent<HTMLDivElement>, cancelled = false) => {
    const d = drag.current
    if (!d || d.id !== e.pointerId) return
    drag.current = null
    const dx = e.clientX - d.sx
    const dy = e.clientY - d.sy
    const dismissed = !cancelled && (
      (d.axis === 'x' && Math.abs(dx) >= SWIPE_X_DISMISS) ||
      (d.axis === 'y' && dy <= -SWIPE_Y_DISMISS)
    )
    setOffset(null)
    if (dismissed) onDismiss()
  }

  const progress = offset ? Math.min(1, Math.max(Math.abs(offset.x) / (SWIPE_X_DISMISS * 1.4), Math.max(0, -offset.y) / (SWIPE_Y_DISMISS * 1.4))) : 0
  const style: CSSProperties | undefined = offset
    ? { transform: `translate3d(${offset.x}px, ${offset.y}px, 0)`, opacity: Math.max(0.2, 1 - progress * 0.8) }
    : undefined

  return (
    <div
      className="wp-mob-notice"
      role="status"
      aria-live="polite"
      data-material="toast"
      data-dragging={offset ? '' : undefined}
      style={style}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={(e) => end(e, false)}
      onPointerCancel={(e) => end(e, true)}
    >
      <div className="wp-mob-notice-top">
        <span className="wp-mob-notice-icon" aria-hidden="true"><WatchPartyIcon /></span>
        <span className="wp-mob-notice-body">
          <span className="wp-mob-notice-sub">{notice.by ? `${notice.by} started playing` : 'Now playing in room'}</span>
          <span className="wp-mob-notice-title">{shortTitle(titleParts(notice.title))}</span>
        </span>
        <button type="button" className="icon-btn wp-mob-notice-dismiss" aria-label="Dismiss" onClick={onDismiss}><CloseIcon /></button>
      </div>
      <button type="button" className="btn primary wp-mob-notice-join" onClick={onJoin}>Join</button>
    </div>
  )
}

/** Opens or switches the player on a new room title only when:
    - this user is the host or acting host (their own Play set the title), or
    - this device already shows the room's player (the room's previous title, in the corner or on the player page), or
    - it is the first title since the person joined the room (a code, an invite link, a room in the list). A room the page
      entered by itself (a reload, a sign-in) never opens a player for its first title: the join notice asks.
    In every other case the pill offers Join. It offers Join at any time this device does not show the room's title (the
    person closed the player, or never opened it). A room with no title opens nothing.
    Wrap the routes in it, so the pill can read the notice. */
export function WatchPartyBridge({ children }: { children?: ReactNode }) {
  const watchParty = useWatchParty()
  const play = useRawPlay()
  const openItem = useOpenItem()
  const client = useQueryClient()
  const roomSession = useWatchPartySession()
  const autoEntered = !!roomSession.entered?.auto
  const room = watchParty?.room ?? null
  const item = room?.item_id != null ? String(room.item_id) : null
  const hostLike = !!room && !!watchParty && isHostLike(room, findMe(watchParty))
  const ownPlay = !!room && !!watchParty && sameId(room.changed_by_device, watchParty.memberId)
  const phone = usePhoneLayout()
  // Who started the current title, when it started while this page was in the room.
  const [started, setStarted] = useState<JoinNotice | null>(null)
  // A title this page opens by itself: no Join until the player shows it (else the pill offers Join for a moment).
  const [opening, setOpening] = useState<string | null>(null)
  // Read only: the fetch on each title change below fills it, and the pill keeps it fresh.
  const current = useCurrentWatchPartyRoom(false)
  // `play` is a new function on every render of the player host (a join page that goes home re-renders it), so it is read
  // from a ref: an effect that depended on it would open the title again on each of them.
  const playRef = useRef(play)
  useEffect(() => { playRef.current = play })

  // The room's title (null for none, undefined outside a room) and whether this page opens it by itself. Settled in the
  // render that brings the title, with who is the host and what the player shows in that render.
  const place = room ? item : undefined
  const [turn, setTurn] = useState<{ place: string | null | undefined; auto: boolean; asked: boolean; alreadyOpen: boolean; claims: boolean }>({ place: undefined, auto: false, asked: false, alreadyOpen: false, claims: false })
  if (place !== turn.place) {
    const prev = turn.place
    const alreadyOpen = !!place && openItem === place
    // A room the page entered by itself drives nothing until the person joins: only this device's own Play opens a player.
    // If this tab already shows the room's title (e.g. a reload on /watch/:id), neither open it again nor offer Join.
    const auto = !!place && !alreadyOpen && (autoEntered ? prev !== undefined && ownPlay
      : prev === undefined || (hostLike && ownPlay) || (prev !== null && openItem === prev))
    // This device's own Play set the room to the title this tab already shows: that is a join, as `play` would make it.
    // Without the claim the open player stays the person's own: it never sends `here`, and its Close leaves the title in
    // the room for everyone.
    const claims = alreadyOpen && autoEntered && prev !== undefined && ownPlay
    // The person asked for this title here: they just joined, or it is their own Play. A title that follows the last one
    // does not take the place from another device.
    const asked = prev === undefined || ownPlay
    setTurn({ place, auto, asked, alreadyOpen, claims })
    setStarted(null)
    setOpening(auto ? place : null)
  }
  const starter = useEffectEvent((): string | null => {
    if (!watchParty?.room) return 'The host'
    if (sameId(watchParty.room.changed_by, watchParty.userId)) return null
    return namesOf([watchParty.room.changed_by ?? ''], watchParty.members)[0] ?? hostOf(watchParty.room, watchParty.members)?.name ?? 'The host'
  })
  const claimRoom = roomSession.claim
  useEffect(() => {
    const { place: id, auto, asked, alreadyOpen, claims } = turn
    if (!id) return
    if (claims) claimRoom()
    let live = true
    const by = starter()
    // No retry, even when moss does not answer: the player waits for this, and it opens without the title's name.
    void client.fetchQuery({ queryKey: WATCH_PARTY_KEYS.current, queryFn: currentWatchPartyRoom, staleTime: 0, retry: false }).catch(() => null).then((cur) => {
      if (!live || alreadyOpen) return
      const title = cur?.item?.title ?? ''
      if (auto) playRef.current({ id, title, auto: !asked })
      else setStarted({ item: id, title, by })
    })
    return () => { live = false }
  }, [turn, client, claimRoom])

  // The person opened the room's title some other way (the Now Playing card): "Sam started Heat" is answered.
  // (A room entered by itself keeps it: the open player of that title is the person's own until they join.)
  if (started && openItem === started.item && !autoEntered) setStarted(null)
  if (opening && openItem === opening) setOpening(null)

  const ref = current.data?.item && item && sameId(current.data.item.id, item) ? current.data.item : undefined
  const title = started?.item === item ? started.title : ref?.title
  const away = !!item && opening !== item && (openItem !== item || (autoEntered && started?.item === item))
  const notice = useMemo<JoinNotice | null>(
    () => (away && title ? { item: item!, title, by: started?.item === item ? started.by : null } : null),
    [away, item, title, started],
  )

  const join = useCallback((id: string, name: string) => {
    setStarted(null)
    setOpening(id)
    playRef.current({ id, title: name })
  }, [])
  const api = useMemo<NoticeApi>(() => ({ notice, join: () => { if (notice) join(notice.item, notice.title) } }), [notice, join])

  // The person started to watch on another device, so the player here closed (PlayerProvider). Say why, and offer the
  // way back: it is the same Join as the pill's, for the title the room has at that time.
  const watchHere = useRef(() => {})
  useEffect(() => { watchHere.current = () => { if (item) join(item, title ?? '') } })
  const takenOver = watchParty?.takenOver ?? 0
  const lastTakenOver = useRef(takenOver)
  useEffect(() => {
    const prev = lastTakenOver.current
    lastTakenOver.current = takenOver
    if (takenOver > prev) announce('You are watching on another device.', { action: { label: 'Watch here', onClick: () => watchHere.current() } })
  }, [takenOver])
  const showMobileBanner = phone && !!notice && started?.item === notice.item
  return (
    <NoticeContext.Provider value={api}>
      {children}
      {showMobileBanner && <MobileJoinNotice notice={notice} onJoin={api.join} onDismiss={() => setStarted(null)} />}
    </NoticeContext.Provider>
  )
}

