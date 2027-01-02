import { useContext, useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState, type ReactNode, type Ref, type RefObject, type UIEvent } from 'react'
import { createPortal } from 'react-dom'
import { BackIcon, CloseIcon } from '../icons'
import { ModalLayer, topModal, useOverlayRoot } from './ModalLayer'
import { useScrollLock } from '../hooks/useScrollLock'
import { afterTransition } from '../motion/afterTransition'
import { swallowNextClick } from '../gesture/swallowNextClick'
import { CloseDrawer } from './closeDrawer'
import { pageTakes, pageTouch, takePull, type PagePull, type PageTouch } from '../gesture/pagePull'
import { browserMoved, onLeave } from '../shell/layerHistory'
import { sheetMotion, type SheetAxis } from './sheetMotion'
import { useUnsaved } from './unsaved'
import './Drawer.css'

/** How far (px) a finger may move on the backdrop and still count as a tap. */
const TAP_SLOP = 6

/** The Cancel of a form in a `Drawer` or a `Preview`: it closes the panel as its X does, so a bottom sheet slides out and
    changes that are not saved are asked about. Put it in the panel's `footer`. */
export function DrawerCancel({ children = 'Cancel', disabled }: { children?: ReactNode; disabled?: boolean }) {
  return <button className="btn" type="button" disabled={disabled} onClick={useContext(CloseDrawer)}>{children}</button>
}

interface DrawerProps {
  title: string
  onClose: () => void
  /** True while the panel holds changes that are not saved (`useChanged`). Then every way out asks "Discard your changes?"
      first: the X, `DrawerCancel`, the backdrop, Escape, a drag down, a link and a reload. Give false while the
      changes are being saved, so that the form can close or go on to another page itself. */
  unsaved?: boolean
  children: ReactNode
  className?: string
  /** "side" (the default) is a panel on the right; "modal" is a wide panel in the middle of the window; "bottom" is a
      phone sheet that rises from the bottom edge, under a grab bar and an iOS-style header: the close X (or `back`) on
      the left, the title in the middle, `actions` on the right. It closes when it is dragged down: by its grab bar, its
      header, or its body while the body is scrolled to the top. "page" is for touch screens: it takes
      the whole screen and comes in from the right over the page below, which stays where it was. A round Back at the top left and a swipe to
      the right close it: from the left edge, or from anywhere that does not move sideways itself (`gesture/pagePull.ts`). */
  variant?: 'side' | 'modal' | 'bottom' | 'page'
  /** A short line under the title that says what the panel is for (side and modal panels). It also describes the
      dialog to a screen reader. */
  description?: ReactNode
  /** Buttons pinned under the scrolling body (for example Cancel and Save). */
  footer?: ReactNode
  /** A back arrow in place of the X (a view inside the drawer goes back to the one before). The bottom sheet shows it on
      the left of its header; the side and modal panels show it before the title. Escape and the backdrop still call
      `onClose`: a caller that shows a view passes an `onClose` that goes back. With `head="float"` it is a round button at the
      top left, and the X stays. */
  back?: { label: string; onBack: () => void; /** Going back drops the changes too, so it asks about `unsaved` first. */ asks?: boolean }
  /** What Escape (and the Android back gesture) does in place of `onClose`: go back one view. The X, the backdrop and a drag
      down still close. */
  onEscape?: () => void
  /** The view's actions in the header: at the right of a bottom sheet's header (the Watch Party room's Settings), before the
      close X of a side or modal panel (the season details' Previous and Next), and round at the top right of a page or a floating sheet (a title's "…"). */
  actions?: ReactNode
  /** "float" draws no header row: the content runs to the top edge (a picture) and the controls float over it. A bottom
      sheet gets a grab pill and a round X at its top left (a title page in a sheet); a side or modal panel gets its
      `actions` and a round X at its top right (the season details). The title stays the dialog's name. */
  head?: 'row' | 'float'
  /** With `head="float"`: a bottom sheet has its X at the top right too, for a panel whose top left is for `back`. */
  closeEnd?: boolean
  /** False: the sheet is in place at once, with no slide in (a picture that grows into it supplies the motion). */
  enter?: boolean
  /** Bottom sheet. False: a press on the X, the backdrop or Escape calls `onClose` at once, and the caller supplies the motion (a title
      that shrinks back into its card). Otherwise the sheet slides out first. */
  exit?: boolean
  /** Bottom sheet. Called with true when it stands in its place with no finger on it, and with false when that ends: another sheet can
      take its place only while it rests. */
  onRest?: (resting: boolean) => void
  /** The panel and its backdrop fade in, and fade out before `onClose` is called. Only for a caller whose `onClose`
      always closes: one that refuses would leave the panel invisible. */
  fade?: boolean
  /** The panel has an address of its own: see `ModalLayer`. */
  addressed?: boolean
  address?: string
  /** Page, `addressed`. Back in the browser leaves the route for the address `hash`: true when the page slides out for it first. */
  leavesFor?: (hash: string) => boolean
  /** Called with the scrolling body, for content that follows its scroll. */
  bodyRef?: Ref<HTMLDivElement>
}

/** A glass panel on the right, or with `variant="modal"` a wide one in the middle. It is a native modal dialog: the page
    behind is inert and focus stays inside. Escape and the backdrop close it; focus goes in on open and back to whatever
    opened it on close. */
export function Drawer({ title, onClose: onClosed, unsaved = false, children, className, variant = 'side', description, footer, back, onEscape, actions, head: headKind = 'row', closeEnd = false, enter = true, exit = true, onRest, fade = false, addressed, address, leavesFor, bodyRef }: DrawerProps) {
  const panel = useRef<HTMLDivElement>(null)
  const press = useRef<{ x: number; y: number; moved: boolean } | null>(null)
  const [leaving, setLeaving] = useState(false)
  const bottom = variant === 'bottom'
  const page = variant === 'page'
  const slides = bottom || page
  const root = useOverlayRoot()
  const { leave, question } = useUnsaved(unsaved)
  const sheetOut = useRef<(done?: () => void) => void>(undefined)
  const sheet = useSheet(panel, onClosed, () => leave(() => sheetOut.current?.()), unsaved, bottom ? 'y' : page ? 'x' : null, root, enter, onRest)
  useEffect(() => { sheetOut.current = sheet.leave })
  const onClose = () => leave(() => {
    if (fade) setLeaving(true)
    else if (slides && exit) sheet.leave()
    else onClosed()
  })
  const leaves = useEffectEvent((hash: string) => !!leavesFor?.(hash) && !panel.current?.hasAttribute('data-closing') && !!topModal()?.contains(panel.current))
  useEffect(() => {
    if (page && addressed) return onLeave((hash, left) => { if (!leaves(hash)) return false; sheetOut.current?.(left); return true })
  }, [page, addressed])
  const onBack = back?.asks ? () => leave(back.onBack) : back?.onBack
  const closed = useRef(onClosed)
  useEffect(() => { closed.current = onClosed })
  useEffect(() => {
    if (leaving && panel.current) return afterTransition(panel.current, 'opacity', () => closed.current())
  }, [leaving])
  const titleId = useId()
  const descId = useId()
  const sub = description && !slides ? <p id={descId} className="drawer-sub">{description}</p> : null
  // The page behind a bottom sheet or a modal does not scroll while it is open (nested ones count).
  useScrollLock(variant !== 'side')
  // A hairline under the title row once the body scrolls.
  const head = useRef<HTMLElement>(null)
  const onBodyScroll = (event: UIEvent<HTMLDivElement>) => head.current?.toggleAttribute('data-scrolled', event.currentTarget.scrollTop > 0)

  return createPortal(
    <CloseDrawer value={onClose}>
    <ModalLayer
      className={`drawer-layer${fade ? ' drawer-fade' : ''}${leaving ? ' drawer-leaving' : ''}`}
      labelledBy={titleId}
      describedBy={sub ? descId : undefined}
      onClose={onEscape ?? onClose}
      addressed={addressed}
      address={address}
      initialFocus={() => panel.current?.querySelector<HTMLElement>('[data-autofocus]') ?? panel.current}
    >
      {/* The backdrop is a pointer shortcut; Escape and the close button are the keyboard paths. */}
      {/* Only a tap that starts and ends on it closes: a drag (one that moved, or that began on the sheet) does not. */}
      <div className="drawer-backdrop" data-press="none" aria-hidden="true"
        onPointerDown={(e) => { press.current = { x: e.clientX, y: e.clientY, moved: false } }}
        onPointerMove={(e) => { const p = press.current; if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > TAP_SLOP) p.moved = true }}
        onClick={() => { const p = press.current; press.current = null; if (p && !p.moved && !page) onClose() }} />
      <div
        ref={panel}
        className={`drawer list-page${variant === 'modal' ? ' drawer-modal' : ''}${bottom ? ' drawer-bottom' : ''}${page ? ' drawer-page' : ''}${headKind === 'float' ? ' drawer-float' : ''}${className ? ` ${className}` : ''}`}
        data-enter={enter ? undefined : 'none'}
        data-closing={leaving || undefined}
        tabIndex={-1}
        data-material="sheet"
      >
        {bottom && <div className="drawer-grab" aria-hidden="true"><i /></div>}
        {page ? (
          <header ref={head} className="drawer-head--float">
            <button type="button" className="icon-btn drawer-back drawer-float-x" data-material="control" aria-label="Back" onClick={onClose}><BackIcon /></button>
            <h1 id={titleId} className="sr">{title}</h1>
            {actions && <span className="drawer-float-end">{actions}</span>}
          </header>
        ) : bottom && headKind === 'float' && !closeEnd ? (
          <header ref={head} className="drawer-head--float">
            <button type="button" className="icon-btn drawer-close drawer-float-x" data-material="control" aria-label="Close" onClick={onClose}><CloseIcon /></button>
            <h1 id={titleId} className="sr">{title}</h1>
            {actions && <span className="drawer-float-end">{actions}</span>}
          </header>
        ) : bottom && headKind !== 'float' ? (
          <header ref={head} className="drawer-head drawer-head--sheet">
            <span className="drawer-head-side">
              {back
                ? <button type="button" className="icon-btn drawer-back" aria-label={back.label} onClick={onBack}><BackIcon /></button>
                : <button type="button" className="icon-btn drawer-close" aria-label="Close" onClick={onClose}><CloseIcon /></button>}
            </span>
            <h1 id={titleId} className="drawer-title">{title}</h1>
            <span className="drawer-head-side drawer-head-end">{actions}</span>
          </header>
        ) : headKind === 'float' ? (
          <header ref={head} className="drawer-head--float drawer-head--float-end">
            <h1 id={titleId} className="sr">{title}</h1>
            {back && <button type="button" className="icon-btn drawer-back drawer-float-x" data-material="control" aria-label={back.label} onClick={onBack}><BackIcon /></button>}
            {actions}
            <button type="button" className="icon-btn drawer-close drawer-float-x" data-material="control" aria-label="Close" onClick={onClose}><CloseIcon /></button>
          </header>
        ) : back ? (
          <header ref={head} className="drawer-head drawer-head--back">
            <button type="button" className="icon-btn drawer-back" aria-label={back.label} onClick={onBack}><BackIcon /></button>
            <div className="drawer-heading"><h1 id={titleId} className="drawer-title">{title}</h1>{sub}</div>
          </header>
        ) : (
          <header ref={head} className="drawer-head">
            <div className="drawer-heading"><h1 id={titleId} className="drawer-title">{title}</h1>{sub}</div>
            <span className="drawer-head-end">
              {actions}
              <button type="button" className="icon-btn drawer-close" aria-label="Close" onClick={onClose}>
                <CloseIcon />
              </button>
            </span>
          </header>
        )}
        <div ref={bodyRef} className="drawer-body" onScroll={onBodyScroll}>{children}</div>
        {footer && <footer className="drawer-foot">{footer}</footer>}
      </div>
      {question}
    </ModalLayer>
    </CloseDrawer>,
    root,
  )
}

/** Past this share of its height a drag down closes the sheet. */
export const SHEET_CLOSE_SHARE = 0.3
/** A release faster than this (px per ms, downwards) closes the sheet, however short the drag. */
export const SHEET_CLOSE_VELOCITY = 0.5
/** How far a finger moves before the sheet decides whether it is a drag or a scroll (px). */
const SHEET_SLOP = 6

/** Whether a drag down by `dy` px, let go at `velocity` px/ms, closes a sheet `height` px tall. Otherwise it springs
    back. */
export function sheetCloses(dy: number, height: number, velocity: number): boolean {
  if (dy <= 0) return false
  return dy >= height * SHEET_CLOSE_SHARE || (dy >= 12 && velocity >= SHEET_CLOSE_VELOCITY)
}

/** Whether a drag that starts here moves the sheet: always from the grab bar or the header, and from the
    body only downwards while the body is scrolled to its top, so a body that is scrolled down keeps scrolling. */
export function sheetTakesDrag(fromGrab: boolean, bodyTop: number, dy: number): boolean {
  return fromGrab || (bodyTop <= 0 && dy > 0)
}

/** How a pull upwards gives: the sheet follows a quarter of it. */
const damped = (dy: number) => (dy > 0 ? dy : dy / 4)

/** The movement of a bottom sheet (`y`) or a page (`x`): it comes in, follows a finger on its way out (the other way a sheet gives a little), and slides out. A release past 30% of its
    size or on a fast flick slides it out at the finger's speed and closes it, otherwise it springs back. A finger can take it in the
    middle of a movement. Under reduced motion it does not slide, and a page fades. `leave` is the way out for the X, the backdrop and Escape. */
function useSheet(panel: RefObject<HTMLDivElement | null>, onClose: () => void, ask: () => void, unsaved: boolean, axis: SheetAxis | null, root: HTMLElement, enter: boolean, onRest?: (resting: boolean) => void): { leave: (done?: () => void) => void } {
  const latest = useRef({ onClose, ask, unsaved })
  useEffect(() => { latest.current = { onClose, ask, unsaved } })
  const out = useRef<(done?: () => void) => void>(undefined)
  const pulled = useRef<PagePull | null>(null)
  const comeIn = useEffectEvent(() => enter)
  const rested = useEffectEvent((resting: boolean) => onRest?.(resting))
  useLayoutEffect(() => {
    const el = panel.current
    if (!el || !axis) return
    const sideways = axis === 'x'
    // A page that still comes in does not lie under a finger at the left edge yet: the swipe counts on its whole layer.
    const host = (sideways && el.parentElement) || el
    const sheet = sheetMotion(el, el.parentElement?.querySelector<HTMLElement>(':scope > .drawer-backdrop') ?? null, axis)
    let live = true
    let start: { y: number; grab: boolean; top: number; from: number; touch: PageTouch | null } | null = null
    let taking: boolean | null = null
    let last = { y: 0, t: 0 }
    let v = 0
    let leaving = false
    let cancelSwallow = () => {}
    let cancelLeave = () => {}
    let gone = new AbortController()
    let standing = false
    let resting = false
    const tellRest = () => {
      const now = standing && !start && !leaving
      if (now === resting) return
      resting = now
      rested(now)
    }
    /** It stands once this movement to its place ends. One that is stopped (a finger takes hold) fails. */
    const arrives = (movement: Promise<unknown>) => { void movement.then(() => { if (live) { standing = true; tellRest() } }, () => undefined) }
    const pull = sideways ? (pulled.current ??= takePull()) : null
    if (pull && !pull.done) follow(pull)
    else arrives(comeIn() && !(sideways && browserMoved()) ? sheet.enter() : Promise.resolve())
    const body = () => el.querySelector<HTMLElement>('.drawer-body')
    const size = () => (sideways ? el.offsetWidth : el.offsetHeight)
    const percent = (px: number) => (px / (size() || 1)) * 100
    const leave = (speed = 0, done = () => latest.current.onClose()) => {
      if (leaving) return
      leaving = true
      tellRest()
      el.setAttribute('data-closing', '')
      if (sideways && browserMoved()) return done()
      cancelLeave = sheet.leave(speed, done)
    }
    out.current = (done) => leave(0, done)
    /** It comes in under a finger that is on the page below (`usePageForward`). */
    function follow(by: PagePull) {
      sheet.put(by.at)
      by.follow = sheet.put
      by.release = (opens, speed) => { if (!live) return; if (opens) arrives(sheet.settle(speed)); else leave(speed) }
    }
    const begin = (y: number, target: EventTarget | null, t: number, touch: PageTouch | null = null) => {
      if (leaving) return
      start = { touch, y, grab: target instanceof Element && !!target.closest('.drawer-grab, .drawer-head'), top: body()?.scrollTop ?? 0, from: 0 }
      tellRest()
      taking = null
      last = { y, t }
      v = 0
    }
    const move = (y: number, t: number, across = 0): boolean => {
      if (!start) return false
      if (taking === null) {
        const dy = y - start.y
        if (start.touch) taking = pageTakes(start.touch, y, across, 'right')
        else if (Math.abs(dy) < SHEET_SLOP) return false
        else taking = sheetTakesDrag(start.grab, Math.min(start.top, body()?.scrollTop ?? 0), dy)
        if (taking) {
          // From here, so the sheet does not jump by the slop.
          start.y = y
          standing = false
          start.from = sheet.hold()
          el.setAttribute('data-dragging', '')
        }
      }
      if (!taking) return false
      if (t > last.t) v = 0.8 * ((y - last.y) / (t - last.t)) + 0.2 * v
      last = { y, t }
      sheet.put(sideways ? Math.max(0, start.from + percent(y - start.y)) : start.from + percent(damped(y - start.y)))
      return true
    }
    const end = (y: number, t: number, cancelled = false) => {
      const s = start
      const took = taking
      start = null
      taking = null
      if (!s || !took) return tellRest()
      cancelSwallow = swallowNextClick(el)
      el.removeAttribute('data-dragging')
      const still = t - last.t > 80
      const speed = still ? 0 : v
      const dy = y - s.y + (s.from / 100) * size()
      const closes = !cancelled && sheetCloses(dy, size(), speed)
      if (closes && !latest.current.unsaved) return leave(percent(speed * 1000))
      arrives(sheet.settle(percent(speed * 1000)))
      // It stands in its place again while it asks about the changes.
      if (closes) latest.current.ask()
    }
    const along = (p: Touch) => (sideways ? p.clientX : p.clientY)
    // Touch: native listeners, so a drag the sheet takes can stop the body from scrolling (preventDefault).
    const touchStart = (e: TouchEvent) => {
      // A second finger ends the drag: the sheet goes back to its place.
      if (e.touches.length !== 1) return end(last.y, e.timeStamp, true)
      // A dialog over the page is inside its layer.
      if (sideways && !(e.target instanceof Element && e.target.closest('dialog') === host)) return
      const touch = e.touches[0]!
      begin(along(touch), e.target, e.timeStamp, sideways ? pageTouch(touch, 'left', e.target, el) : null)
      // The events of a touch go to the element it began on, also after that one left the page (a skeleton whose data came), and then
      // they do not pass the sheet.
      const on = e.target
      gone.abort()
      gone = new AbortController()
      const { signal } = gone
      const ifGone = (act: (event: TouchEvent) => void) => (event: Event) => { if (!(on instanceof Node && host.contains(on))) act(event as TouchEvent) }
      on?.addEventListener('touchmove', ifGone(touchMove), { passive: false, signal })
      on?.addEventListener('touchend', ifGone(touchEnd), { signal })
      on?.addEventListener('touchcancel', ifGone(touchEnd), { signal })
    }
    const touchMove = (e: TouchEvent) => {
      const p = e.touches[0]
      if (!p || !move(along(p), e.timeStamp, p.clientY)) return
      if (e.cancelable) e.preventDefault()
      // The page has the swipe: a row under the finger does not take it as well.
      if (sideways) e.stopPropagation()
    }
    const touchEnd = (e: TouchEvent) => { const p = e.changedTouches[0]; end(p ? along(p) : last.y, e.timeStamp, e.type === 'touchcancel') }
    // A mouse drags by the grab bar only.
    const down = (e: PointerEvent) => {
      if (sideways || e.pointerType !== 'mouse' || e.button !== 0 || !(e.target instanceof Element) || !e.target.closest('.drawer-grab, .drawer-head') || e.target.closest('button')) return
      begin(e.clientY, e.target, e.timeStamp)
    }
    const pmove = (e: PointerEvent) => {
      if (e.pointerType !== 'mouse') return
      // The button was let go outside the sheet before this was a drag.
      if (!(e.buttons & 1)) return end(last.y, e.timeStamp, true)
      // Only a drag holds the pointer, never a press: a captured pointer sends its click to the sheet, not to the link under it.
      if (move(e.clientY, e.timeStamp) && !el.hasPointerCapture?.(e.pointerId)) el.setPointerCapture?.(e.pointerId)
    }
    const up = (e: PointerEvent) => { if (e.pointerType === 'mouse') end(e.clientY, e.timeStamp, e.type === 'pointercancel') }
    host.addEventListener('touchstart', touchStart, { passive: true })
    // A page looks first (capture), so that a row under the finger at the edge does not take the swipe.
    host.addEventListener('touchmove', touchMove, { passive: false, capture: sideways })
    host.addEventListener('touchend', touchEnd)
    host.addEventListener('touchcancel', touchEnd)
    el.addEventListener('pointerdown', down)
    el.addEventListener('pointermove', pmove)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
    return () => {
      host.removeEventListener('touchstart', touchStart)
      host.removeEventListener('touchmove', touchMove, { capture: sideways })
      host.removeEventListener('touchend', touchEnd)
      host.removeEventListener('touchcancel', touchEnd)
      el.removeEventListener('pointerdown', down)
      el.removeEventListener('pointermove', pmove)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
      gone.abort()
      cancelSwallow()
      cancelLeave()
      live = false
      out.current = undefined
    }
    // A sheet that opens together with the one under it moves from the page into that one's dialog, and React then makes a new panel.
  }, [panel, axis, root])
  return { leave: (done) => out.current?.(done) }
}
