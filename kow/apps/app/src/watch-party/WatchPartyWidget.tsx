// The Watch Party button and its panel: the rooms to join, or the room this user is in. In a room the header button grows into a
// pill that shows what the room plays.
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type CSSProperties, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { useLocation, useNavigate } from 'react-router'
import { Avatar, BackIcon, CloseIcon, Drawer, Glass, SlidersIcon, WatchPartyIcon, PauseIcon, growFrom, slideTo, useMenuEntry, usePhone, usePhoneLayout, usePop, useTabletLayout } from '@kow/shared'
import { useJoinNotice } from './WatchPartyBridge'
import { readHeroScale } from '../cardSize'
import { WatchPartyPanel } from './WatchPartyViews'
import { MemberFaces } from './PlayerWatchParty'
import { PHASE_NAME, RoomStateIcon } from './RoomStateIcon'
import { SheetHeadContext, type SheetHead } from './views/sheetHead'
import { useRoomTitle, Still } from './roomTitle'
import { markOf, needsAttention, sameId, shortTitle, titleParts } from './roster'
import type { Member, Room } from './protocol'
import { useWatchPartyEnabled } from './enabled'
import { useWatchPartySession } from './session'
import { useWatchParty, type WatchParty } from './useWatchParty'
import './WatchPartyWidget.css'

/** `header` is the button beside the account menu (a pill in a room); where the side rail is a bottom bar it opens the Watch Party page. `player` is the glass pill
    in the player's top bar, whose panel opens downward inside the player so it stays visible in fullscreen. On a phone
    it opens the bottom sheet. Nothing while this user has Watch Party off (enabled.ts). */
export function WatchPartyWidget({ variant = 'header', onOpenChange }: { variant?: 'header' | 'player'; onOpenChange?: (open: boolean) => void }) {
  return useWatchPartyEnabled() ? <Widget variant={variant} onOpenChange={onOpenChange} /> : null
}

function Widget({ variant, onOpenChange }: { variant: 'header' | 'player'; onOpenChange?: (open: boolean) => void }) {
  const watchParty = useWatchParty()
  const session = useWatchPartySession()
  const phone = usePhone()
  const join = useJoinNotice()
  const [open, setOpen] = useState(false)
  const openChanged = useEffectEvent((next: boolean) => { onOpenChange?.(next) })
  useEffect(() => { openChanged(open) }, [open])
  const [at, setAt] = useState<CSSProperties>()
  const [host, setHost] = useState<Element | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const glass = useRef<HTMLElement>(null)
  const { present } = usePop(open, () => glass.current)
  // On a phone the panel is the shared bottom sheet, also in the player (a modal dialog: it draws over the player, and
  // over a player in fullscreen). On a tablet it stands beside its button, where the hand is, as the other lists of the player do.
  const phoneLayout = usePhoneLayout()
  const tablet = useTabletLayout()
  const narrow = variant === 'player' && phoneLayout && !tablet
  // An open one keeps its shape when the phone turns, and with it its page and what is typed there.
  const [sheet, setSheet] = useState(narrow)
  if (!open && sheet !== narrow) setSheet(narrow)

  const members = watchParty?.members ?? []
  const count = new Set(members.map((m) => String(m.user_id))).size
  const prompt = !!(watchParty?.joinPrompt || watchParty?.sharePrompt)
  const inRoom = !!watchParty?.room
  const needsYou = inRoom && !!join.notice
  const label = inRoom ? `Watch Party, ${count} ${count === 1 ? 'member' : 'members'}${prompt || needsYou ? ', needs you' : ''}` : session.entered ? 'Watch Party, Joining' : 'Watch Party'

  // The panel sits under (or, in the player, over) the button, measured when it opens and when the window changes.
  useLayoutEffect(() => {
    if (!open || sheet) return
    const place = () => {
      const r = trigger.current?.getBoundingClientRect()
      if (!r) return
      // In the player the panel goes into the player's root, not into the zoomed tools row (a zoomed ancestor would scale its
      // offsets), and the root is what goes fullscreen, so the panel stays visible there.
      // Right-aligned to the button, but never past the left edge: the panel is as wide as .wp-pop allows.
      // The panel is 380px at the window's scale (WatchPartyWidget.css); the player's panel keeps 380px.
      const width = 380 * (variant === 'player' ? 1 : readHeroScale())
      const edge = Math.min(Math.max(12, innerWidth - r.right), innerWidth - Math.min(width, innerWidth - 24) - 12)
      setHost(variant === 'player' ? trigger.current?.closest('.pl') ?? document.body : document.body)
      setAt({ right: edge, top: r.bottom + 8 })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [open, sheet, variant])

  // It grows out of its button, once it is in its place.
  useLayoutEffect(() => { if (open && panel.current && glass.current && trigger.current) growFrom(glass.current, trigger.current, panel.current.getBoundingClientRect()) }, [open, at])

  // The room's header, in the phone drawer and in the player's dropdown: each view hands up its title, Back and Settings
  // (WatchPartyViews, useSheetHead).
  const [head, setHead] = useState<SheetHead>({ title: 'Watch Party' })
  const roomPop = variant === 'player' && inRoom
  const close = () => setOpen(false)
  // Escape goes up one page in the room's dropdown, as in the drawer, then closes it.
  const up = () => {
    if (roomPop && head.back) return head.back()
    setOpen(false)
    trigger.current?.focus()
  }
  const escape = useEffectEvent(up)
  useMenuEntry(open && !sheet, () => panel.current, up)

  useEffect(() => {
    if (!open || sheet) return
    const away = (e: PointerEvent) => {
      const el = e.target as Element
      // A menu opened from the panel (a settings value, a member's actions) is drawn outside it: a press there is not outside.
      if (trigger.current?.contains(el) || panel.current?.contains(el) || el.closest('.confirm-layer, [role="menu"]')) return
      setOpen(false)
    }
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || document.querySelector('.confirm-layer, [role="menu"]')) return // Escape closes the menu first
      if ((e.target as Element | null)?.closest?.('[data-own-escape]')) return // a field that uses Escape to cancel (Join with code)
      e.stopPropagation()
      escape()
    }
    document.addEventListener('pointerdown', away)
    document.addEventListener('keydown', esc, true)
    return () => {
      document.removeEventListener('pointerdown', away)
      document.removeEventListener('keydown', esc, true)
    }
  }, [open, sheet])

  const content = <WatchPartyPanel onClose={close} variant={variant} sheet={sheet} />
  const settings = head.settings && <SettingsButton onClick={head.settings} focus={head.focusSettings} />
  const pop = (
    <div ref={panel} className="wp-pop" style={at} inert={!open}>
      {roomPop ? (
        <Glass ref={glass} role="menu" className="wp-glass wp-glass--room kow-pop" data-closing={open ? undefined : ''} aria-label="Watch Party">
          <header className="wp-pop-head">
            {head.back
              ? <button type="button" className="icon-btn" aria-label="Back" onClick={head.back}><BackIcon /></button>
              : <button type="button" className="icon-btn" aria-label="Close" onClick={() => { close(); trigger.current?.focus() }}><CloseIcon /></button>}
            <h2>{head.title}</h2>
            <span>{settings}</span>
          </header>
          <div className="wp-pop-body"><SheetHeadContext.Provider value={setHead}>{content}</SheetHeadContext.Provider></div>
        </Glass>
      ) : <Glass ref={glass} role="menu" className="wp-glass kow-pop" data-closing={open ? undefined : ''} aria-label="Watch Party">{content}</Glass>}
    </div>
  )
  const body = sheet
    ? open && (
      <Drawer variant="bottom" title={head.title} onClose={close} onEscape={head.back} className="wp-drawer"
        back={head.back ? { label: 'Back', onBack: head.back } : undefined}
        actions={settings}>
        <SheetHeadContext.Provider value={setHead}>{content}</SheetHeadContext.Provider>
      </Drawer>
    )
    : present && host && createPortal(pop, host)

  if (variant === 'player') {
    // In the player the pill shows member faces in a room, and the round Watch Party icon button otherwise.
    const room = watchParty?.room
    // The chip's mark and name say what the room does. The chip opens the panel; it does not play or pause.
    const name = room ? `${label}, ${PHASE_NAME[room.phase]}` : label
    return (
      <>
        {room ? (
          <button ref={trigger} type="button" className="kow-glass kow-glass--control pl-btn wp-btn wp-btn--player wp-player-pill"
            data-material="control" data-needs={prompt || needsYou || undefined} aria-label={name} title={name}
            aria-expanded={open} aria-haspopup="dialog" data-pulse={prompt || needsYou || undefined} onClick={() => setOpen(!open)}>
            <MemberFaces members={watchParty.members} room={room} />
            <RoomStateIcon phase={room.phase} />
          </button>
        ) : (
          <button ref={trigger} type="button" className="kow-glass kow-glass--control pl-btn wp-btn wp-btn--player" data-material="control"
            aria-label={label} title={label} aria-expanded={open} aria-haspopup="dialog"
            data-pulse={prompt || needsYou || undefined} onClick={() => setOpen(!open)}>
            <WatchPartyIcon />
          </button>
        )}
        {body}
      </>
    )
  }
  return (
    <>
      <Pill trigger={trigger} label={label} open={open} prompt={prompt} page={phone} onToggle={() => setOpen(!open)} />
      {body}
    </>
  )
}

/** Settings in the room's header. `focus`: the person came back from the settings, so it takes the focus as it appears. */
function SettingsButton({ onClick, focus }: { onClick: () => void; focus?: boolean }) {
  const button = useRef<HTMLButtonElement>(null)
  const take = useEffectEvent(() => { if (focus) button.current?.focus() })
  useEffect(() => { take() }, [])
  return <button ref={button} type="button" className="icon-btn" aria-label="Settings" onClick={onClick}><SlidersIcon /></button>
}

/* ---- the pill ---- */

type PillState = 'out' | 'idle' | 'playing' | 'paused'

const pillState = (room: Room | null | undefined): PillState => !room ? 'out' : room.item_id === null ? 'idle' : room.phase === 'playing' ? 'playing' : 'paused'

/** The people in the room, without this user. */
const others = ({ members, userId }: WatchParty): Member[] => members.filter((m) => !sameId(m.user_id, userId))

/** The width of `inner`, followed as it changes, so the pill can ease to it. Null before the first measure. */
function useWidth(inner: RefObject<HTMLElement | null>): number | null {
  const [w, setW] = useState<number | null>(null)
  useLayoutEffect(() => {
    const el = inner.current
    if (!el) return
    const read = () => setW(el.offsetWidth || null)
    read()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(read)
    ro.observe(el)
    return () => ro.disconnect()
  }, [inner])
  return w
}

/** How far the text overflows its box, in px; 0 when it fits. Measured again when the text or the box changes. */
function useOverflow(box: RefObject<HTMLElement | null>, text: RefObject<HTMLElement | null>, key: string): number {
  const [over, setOver] = useState(0)
  useLayoutEffect(() => {
    const b = box.current
    const t = text.current
    if (!b || !t) return
    const read = () => {
      const cs = getComputedStyle(b)
      const room = b.clientWidth - (parseFloat(cs.paddingLeft) || 0) - (parseFloat(cs.paddingRight) || 0)
      setOver(Math.max(0, Math.ceil(t.offsetWidth - room)))
    }
    read()
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(read)
    ro.observe(b)
    return () => ro.disconnect()
  }, [box, text, key])
  return over
}

function Pill({ trigger, label, open, page, prompt, onToggle }: { trigger: RefObject<HTMLButtonElement | null>; label: string; open: boolean; /** It opens the Watch Party page, not a panel. */ page: boolean; prompt: boolean; onToggle: () => void }) {
  const navigate = useNavigate()
  const here = useLocation().pathname === '/watch-party'
  const watchParty = useWatchParty()
  const join = useJoinNotice()
  const title = useRoomTitle()
  const room = watchParty?.room
  const state = pillState(room)
  const needsYou = !!room && !!join.notice
  const inner = useRef<HTMLSpanElement>(null)
  const box = useRef<HTMLSpanElement>(null)
  const marq = useRef<HTMLSpanElement>(null)
  const width = useWidth(inner)

  const text = !room ? '' : needsYou ? (join.notice!.by ? `${join.notice!.by} started ${noticeTitle(join.notice!.title)}` : noticeTitle(join.notice!.title))
    : state === 'idle' ? room.name : title.parts ? shortTitle(title.parts) : ''
  const measured = useOverflow(box, marq, text)
  const over = room && text ? measured : 0
  const people = room ? others(watchParty!) : []
  const shown = people.slice(0, 2)
  const style = { width: width ?? undefined, '--wp-shift': `${-over}px`, '--wp-marquee-n': Math.max(8, Math.round(over / 4)) } as CSSProperties

  return (
    <span className="wp-pill" data-material="control" data-state={state} data-needs={needsYou || undefined} data-marquee={over > 0 || undefined} style={style}>
      <span ref={inner} className="wp-pill-in">
        <button ref={trigger} type="button" className="icon-btn hm-round wp-btn" aria-label={label} aria-current={page && here ? 'page' : undefined} aria-expanded={page ? undefined : open} aria-haspopup={page ? undefined : 'dialog'}
          title={room && text ? text : undefined} data-pulse={prompt || undefined} onClick={() => { if (!page) onToggle(); else if (!here) void slideTo(navigate, '/watch-party', 'fade') }}>
          {!room ? <span key="out" className="wp-fade"><WatchPartyIcon /></span> : (
            <>
              <Still key={`still-${String(room.item_id)}`} srcs={state === 'idle' ? undefined : title.info?.posters} className="wp-still wp-fade" />
              <span key={`state-${state}`} className="wp-status wp-fade" aria-hidden="true">
                {state === 'playing' ? <span className="wp-bars"><i /><i /><i /></span> : state === 'paused' ? <PauseIcon /> : null}
              </span>
              <span ref={box} className="wp-txt">
                <span ref={marq} key={text} className="wp-marq wp-fade">{text}</span>
              </span>
              {shown.length > 0 && (
                <span className="wp-avs" aria-hidden="true">
                  {shown.map((m) => <span key={String(m.user_id)} className="wp-av" data-ring={needsAttention(markOf(m, room)) || undefined}><Avatar name={m.name} /></span>)}
                  {people.length > 2 && <span className="wp-more">+{people.length - 2}</span>}
                </span>
              )}
            </>
          )}
        </button>
        {needsYou && <button type="button" className="btn primary wp-pill-join wp-fade" onClick={join.join}>Join</button>}
      </span>
    </span>
  )
}

/** "SPY x FAMILY · S1 E4" for an episode, the title for a movie. */
const noticeTitle = (title: string): string => shortTitle(titleParts(title))
