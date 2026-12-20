import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { CSSProperties, ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { reducedMotion } from '../motion/reducedMotion'
import { tokenMs } from '../motion/time'
import { useOverlayRoot } from './ModalLayer'
import { TipShape } from './TipShape'
import './Spotlight.css'

const CARD = 320
const EDGE = 12
const ARROW = 22
/** Between the target and the card. */
const GAP = 22
/** The least height of a card that gives up height for the target: the title, some lines that scroll, and the button. */
const LEAST = 160
interface Place {
  left: number
  top: number
  width: number
  side: 'above' | 'below'
  /** The arrow's distance from the card's left edge: under the target's centre, kept off the corners. */
  arrow: number
  /** The card lies over the target, so it has no arrow. */
  over: boolean
  /** The card's height, when the window is too small for all of it and the target. Its words scroll. */
  cap?: number
}

/** Where the card goes in a window `view` px tall: below the target, or above it when only that side has the room. With
    room on neither side, `scroll` is how far the page must scroll down to make it below. The target stays in view, under a
    top bar of `bar` px. `cap` is the card's height when the window is too small for both. `top` always keeps the card in
    the window; `over` says that it lies on the target. */
export function cardPlace(box: { top: number; bottom: number }, height: number, view: number, bar = 0): { side: Place['side']; top: number; scroll: number; over: boolean; cap?: number } {
  const below = box.bottom + GAP
  const end = view - EDGE
  if (below + height <= end) return { side: 'below', top: below, scroll: 0, over: false }
  const above = box.top - GAP - height
  if (above > EDGE) return { side: 'above', top: above, scroll: 0, over: false }
  const highest = bar + EDGE
  const room = Math.max(LEAST, end - (highest + box.bottom - box.top + GAP))
  const cap = room < height ? room : undefined
  const past = below + (cap ?? height) - end
  return {
    side: 'below', top: Math.max(EDGE, Math.min(below, below - past)), cap, over: past > GAP,
    scroll: Math.max(0, Math.ceil(Math.min(past, box.top - highest))),
  }
}

/** The box inside `root` that scrolls `el` up and down: the nearest one that has something to scroll, else the outermost
    one that could (a page shorter than the window). */
function scrollerOf(el: HTMLElement, root: HTMLElement): HTMLElement | null {
  let outer: HTMLElement | null = null
  for (let at = el.parentElement; at && at !== root; at = at.parentElement) {
    if (!/auto|scroll/.test(getComputedStyle(at).overflowY)) continue
    if (at.scrollHeight > at.clientHeight) return at
    outer = at
  }
  return outer ?? (root === document.body ? document.documentElement : null)
}

const ROOM = 'spotlight-room'

/** A scroller that a spotlight made longer, and the space it had at its end before (px). */
interface Room { scroller: HTMLElement; before: number }

const endSpace = (scroller: HTMLElement) => parseFloat(getComputedStyle(scroller).paddingBottom) || 0

/** Makes `scroller` longer at its end when it cannot scroll `by` px from where it is. `had` is what an earlier call gave. */
function giveRoom(scroller: HTMLElement, by: number, had: Room | null): Room | null {
  const missing = by - (scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop)
  if (missing <= 0) return had
  // The last spotlight's room may still be closing.
  for (const a of scroller.getAnimations?.() ?? []) if (a.id === ROOM) a.cancel()
  const space = endSpace(scroller)
  // One more px: the heights above are rounded.
  scroller.style.paddingBottom = `${space + by - (scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop) + 1}px`
  return had ?? { scroller, before: space }
}

/** Takes the room back. The end of the page slides down to its place, because the browser keeps the scroll position inside a
    page that gets shorter. A person who scrolled back up sees no movement. */
function takeRoom({ scroller, before }: Room) {
  if (!reducedMotion() && typeof scroller.animate === 'function') {
    const now = endSpace(scroller)
    // Stop where nothing is left to scroll: what a page shorter than the window loses after that does not show.
    const end = Math.max(before, now - (scroller.scrollHeight - scroller.clientHeight))
    const easing = getComputedStyle(document.documentElement).getPropertyValue('--ease-in-out').trim() || undefined
    // Start it before the room goes, or the page jumps first.
    scroller.animate([{ paddingBottom: `${now}px` }, { paddingBottom: `${end}px` }], { id: ROOM, duration: tokenMs('--dur-slow'), easing })
  }
  scroller.style.paddingBottom = ''
}

/** A spotlight on one element: the page falls into a soft vignette around it, and a tip-material card
    beside it says what it is, with an arrow pointing at it. The card sits below the target, or above when there is
    no room; with room on neither side the page scrolls to make it, and a page that is too short gets longer until the
    spotlight closes. In a window too small for both, the card gets lower and its words scroll. Any key, a click on the dimmed page, or the button calls `onClose` (and focus goes back to where it was); Escape and Enter are swallowed so
    they close only the spotlight, not what is under it. A click inside it is marked `data-spotlight`, so a popover under it does not take it for a click outside. `target` must be stable (a `useCallback`): it finds the
    element to light, and returns null when there is nothing to light. The caller decides whether it shows. `mark` also gives the target the keyboard-focus outline while the tip shows. */
export function Spotlight({ target, label, title, children, action = 'Got it', overlay, mark = false, animateCard = true, onClose }: { target: () => HTMLElement | null; label: string; title: string; children: ReactNode; action?: string; overlay?: ReactNode; mark?: boolean; animateCard?: boolean; onClose: () => void }) {
  const [box, setBox] = useState<DOMRect>()
  const [place, setPlace] = useState<Place>()
  const card = useRef<HTMLDivElement>(null)
  const words = useRef<HTMLParagraphElement>(null)
  const mayScroll = useRef(false)
  const room = useRef<Room>(null)
  // Inside a modal dialog (a Preview), the page outside it is inert: draw the spotlight in the dialog.
  const root = useOverlayRoot()
  useLayoutEffect(() => {
    const measure = () => setBox(target()?.getBoundingClientRect())
    const fit = () => { mayScroll.current = true; measure() }
    // The spotlight scrolls the page to make room until the person scrolls; after that the page is theirs.
    const theirs = () => { mayScroll.current = false }
    fit()
    // Content that arrives late, over or around the target, moves it.
    const watch = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(measure)
    const el = target()
    for (const part of [el, el && scrollerOf(el, root)?.firstElementChild]) if (part) watch?.observe(part)
    const quiet = { capture: true, passive: true }
    window.addEventListener('resize', fit)
    // What the target sits in may still scroll, slide or unfold into place.
    for (const type of ['scroll', 'transitionend', 'animationend']) window.addEventListener(type, measure, quiet)
    for (const type of ['wheel', 'touchmove', 'pointerdown']) window.addEventListener(type, theirs, quiet)
    return () => {
      watch?.disconnect()
      window.removeEventListener('resize', fit)
      for (const type of ['scroll', 'transitionend', 'animationend']) window.removeEventListener(type, measure, { capture: true })
      for (const type of ['wheel', 'touchmove', 'pointerdown']) window.removeEventListener(type, theirs, { capture: true })
    }
  }, [target, root])
  useLayoutEffect(() => {
    if (!box) return
    const width = Math.min(CARD, window.innerWidth - EDGE * 2)
    // The height of the whole card, also while its words scroll.
    const height = (card.current?.offsetHeight ?? 0) + (words.current ? words.current.scrollHeight - words.current.clientHeight : 0)
    const centre = box.left + box.width / 2
    const left = Math.max(EDGE, Math.min(centre - width / 2, window.innerWidth - width - EDGE))
    const bar = root === document.body ? document.querySelector<HTMLElement>('.ph-bar')?.offsetHeight : 0
    const { scroll, ...at } = cardPlace(box, height, window.innerHeight, bar)
    setPlace({ left, width, ...at, arrow: Math.max(ARROW, Math.min(centre - left, width - ARROW)) })
    const el = scroll > 0 && mayScroll.current ? target() : null
    const scroller = el && scrollerOf(el, root)
    if (!scroller) return
    // A dialog is as tall as its content, so only the page gets more room.
    if (root === document.body) room.current = giveRoom(scroller, scroll, room.current)
    const from = scroller.scrollTop
    scroller.scrollTo?.({ top: from + scroll, behavior: 'instant' })
    // Measure again before the browser paints, so the card does not show in the wrong place first.
    if (scroller.scrollTop !== from) setBox(el.getBoundingClientRect())
  }, [box, target, root])
  useLayoutEffect(() => () => {
    if (room.current) takeRoom(room.current)
    room.current = null
  }, [])
  useEffect(() => {
    if (!mark) return
    const el = target()
    el?.setAttribute('data-spot-target', '')
    return () => el?.removeAttribute('data-spot-target')
  }, [mark, target])
  // Closing hands focus back to what had it (the search field, say), so typing carries on where it was.
  useEffect(() => {
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null
    return () => {
      const now = document.activeElement
      if (before?.isConnected && (!now || now === document.body || now.closest('.spot'))) before.focus({ preventScroll: true })
    }
  }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' || e.key === 'Enter') { e.preventDefault(); e.stopPropagation() }
      onClose()
    }
    document.addEventListener('keydown', onKey, true)
    return () => document.removeEventListener('keydown', onKey, true)
  }, [onClose])
  if (!box) return null
  const vars = { '--x': `${box.left + box.width / 2}px`, '--y': `${box.top + box.height / 2}px`, '--rx': `${box.width / 2 + 520}px`, '--ry': `${box.height / 2 + 380}px` } as CSSProperties
  return createPortal(
    <div className="spot" data-spotlight role="dialog" aria-label={label} style={vars}>
      <button type="button" className="spot-dim" tabIndex={-1} aria-label="Close tip" onClick={onClose} />
      {overlay}
      <div
        ref={card} className="spot-card" data-static={!animateCard || undefined} data-side={place?.side ?? 'below'} data-capped={place?.cap !== undefined || undefined}
        style={{ left: place?.left, top: place?.top ?? box.bottom + GAP, width: place?.width ?? Math.min(CARD, window.innerWidth - EDGE * 2), maxHeight: place?.cap, visibility: place ? undefined : 'hidden' }}
      >
        <TipShape side={place?.side ?? 'below'} arrow={place?.arrow ?? ARROW} size={place?.over ? 0 : 10} />
        <b>{title}</b>
        <p ref={words}>{children}</p>
        <button type="button" className="btn primary" onClick={onClose}>{action}</button>
      </div>
    </div>,
    root,
  )
}
