// The sideways gestures of pages that lie in a row (Home, a title, an episode): which swipe is theirs, and the swipe to the left that brings
// back the page that was just left. The swipe to the right that closes a page is in Drawer.tsx (`variant="page"`).
import { useEffect, useEffectEvent } from 'react'
import { flushSync } from 'react-dom'
import { topModal } from '../components/ModalLayer'
import { swallowNextClick } from './swallowNextClick'

/** From the edge to here (px) a sideways swipe belongs to the pages, whatever lies under the finger. */
export const PAGE_EDGE = 32
/** How far a finger moves before its direction counts (px). */
export const PAGE_SLOP = 8

/** True when something between `target` and `page` moves sideways itself: a row that scrolls, or one that is marked `data-sideways`. */
function movesSideways(target: EventTarget | null, page: Element | null): boolean {
  for (let el = target instanceof Element ? target : null; el && el !== page; el = el.parentElement) {
    if (el.matches('[data-sideways], input, textarea, select')) return true
    if (el.scrollWidth > el.clientWidth + 1 && /^(auto|scroll)$/.test(getComputedStyle(el).overflowX)) return true
  }
  return false
}

/** Where a touch began, for the question whether it moves a page: `edge` is how far it is from the edge that the swipe comes from. */
export interface PageTouch { x: number; y: number; edge: boolean; free: boolean }
export const pageTouch = (touch: { clientX: number; clientY: number }, from: 'left' | 'right', target: EventTarget | null, page: Element | null): PageTouch => {
  const edge = (from === 'left' ? touch.clientX : window.innerWidth - touch.clientX) <= PAGE_EDGE
  return { x: touch.clientX, y: touch.clientY, edge, free: edge || !movesSideways(target, page) }
}

/** Whether the page takes the swipe: null while it is too short to tell. From the edge a sideways move is enough. Elsewhere it must be
    clearly sideways, because most fingers there scroll. */
export function pageTakes(start: PageTouch, x: number, y: number, to: 'left' | 'right'): boolean | null {
  const dx = to === 'right' ? x - start.x : start.x - x
  const dy = Math.abs(y - start.y)
  if (Math.max(Math.abs(dx), dy) < PAGE_SLOP) return null
  return start.free && dx > dy * (start.edge ? 1 : 2)
}

/** A page that comes in under a finger. The gesture makes it, and the `Drawer` that opens next takes it (`takePull`): it gets the place and
    the end of the swipe. */
export interface PagePull {
  /** Where the page is now, in percent of its width from its place. */
  at: number
  follow?: (at: number) => void
  /** The finger is gone: the page comes in (`opens`) or goes back out, at `speed` (percent per second). */
  release?: (opens: boolean, speed: number) => void
  done?: boolean
}
let waiting: PagePull | null = null
export function takePull(): PagePull | null {
  const pull = waiting
  waiting = null
  return pull
}

/** Past this share of the width, or faster than this (px per ms), the page that is pulled comes in. */
const OPEN_SHARE = 0.3
const OPEN_VELOCITY = 0.5

/** A swipe to the left opens the page that was just left (`open`), which follows the finger. `open` is undefined when there is none. `page` is the
    element that the swipe is made on, or null for the window while no dialog is open. `open` must put a `Drawer variant="page"` on the screen. */
export function usePageForward(page: () => HTMLElement | null, open: (() => void) | undefined) {
  const on = !!open
  const find = useEffectEvent(page)
  const begin = useEffectEvent(() => open?.())
  useEffect(() => {
    if (!on) return
    const host = find()
    const el: HTMLElement | Document = host ?? document
    let start: PageTouch | null = null
    let pull: PagePull | null = null
    let last = { x: 0, t: 0 }
    let v = 0
    const end = (opens: boolean) => {
      const held = pull
      start = null
      pull = null
      if (held) held.done = true
      held?.release?.(opens, (v * 1000 * 100) / window.innerWidth)
    }
    const down = (event: Event) => {
      const e = event as TouchEvent
      if (pull) return end(false)
      const touch = e.touches[0]
      start = null
      if (e.touches.length !== 1 || !touch) return
      if (!host && (topModal() || (e.target instanceof Element && e.target.closest('.pl')))) return
      start = pageTouch(touch, 'right', e.target, host)
      last = { x: touch.clientX, t: e.timeStamp }
      v = 0
      watch(e.target)
    }
    const move = (event: Event) => {
      const e = event as TouchEvent
      const touch = e.touches[0]
      if (!start || !touch) return
      if (!pull) {
        const takes = pageTakes(start, touch.clientX, touch.clientY, 'left')
        if (takes === null) return
        if (!takes) { start = null; return }
        start.x = touch.clientX
        pull = waiting = { at: 100 }
        flushSync(begin)
        // Nothing came to take it: the page is gone.
        if (waiting) { waiting = null; pull = null; start = null; return }
      }
      if (e.cancelable) e.preventDefault()
      e.stopPropagation()
      if (e.timeStamp > last.t) v = 0.8 * ((touch.clientX - last.x) / (e.timeStamp - last.t)) + 0.2 * v
      last = { x: touch.clientX, t: e.timeStamp }
      pull.at = 100 - Math.min(100, Math.max(0, ((start.x - touch.clientX) / window.innerWidth) * 100))
      pull.follow?.(pull.at)
    }
    const up = (event: Event) => {
      const e = event as TouchEvent
      if (!pull) { start = null; return }
      if (e.target instanceof HTMLElement) swallowNextClick(e.target)
      if (e.timeStamp - last.t > 80) v = 0
      end(e.type !== 'touchcancel' && (100 - pull.at >= OPEN_SHARE * 100 || v <= -OPEN_VELOCITY) && v < OPEN_VELOCITY)
    }
    // The touch goes on to the element that it began on, also when that one left the page.
    let gone = new AbortController()
    const watch = (target: EventTarget | null) => {
      gone.abort()
      gone = new AbortController()
      const { signal } = gone
      const ifGone = (act: (event: Event) => void) => (event: Event) => { if (!(target instanceof Node && el.contains(target))) act(event) }
      target?.addEventListener('touchmove', ifGone(move), { passive: false, signal })
      target?.addEventListener('touchend', ifGone(up), { signal })
      target?.addEventListener('touchcancel', ifGone(up), { signal })
    }
    // In the capture phase, so that a row under the finger does not take the swipe first.
    el.addEventListener('touchstart', down, { passive: true, capture: true })
    el.addEventListener('touchmove', move, { passive: false, capture: true })
    el.addEventListener('touchend', up, { capture: true })
    el.addEventListener('touchcancel', up, { capture: true })
    return () => {
      // The page that opens under the finger turns this off: the finger keeps its page to the end.
      const stop = () => {
        gone.abort()
        el.removeEventListener('touchstart', down, { capture: true })
        el.removeEventListener('touchmove', move, { capture: true })
        el.removeEventListener('touchend', up, { capture: true })
        el.removeEventListener('touchcancel', up, { capture: true })
      }
      if (!pull) return stop()
      const held = pull
      const release = held.release
      held.release = (opens, speed) => { stop(); release?.(opens, speed) }
    }
  }, [on])
}
