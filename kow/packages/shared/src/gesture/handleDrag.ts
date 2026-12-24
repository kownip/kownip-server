import { useEffect, useEffectEvent, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { everyFrame } from '../time/everyFrame'

/** How near to the edge of the scroller a drag scrolls it, and the most it scrolls in a frame (px). */
const EDGE = 72
const EDGE_STEP = 14

/** The element that scrolls `el`: the nearest one with room to scroll, else the page. */
export function scrollerOf(el: HTMLElement): HTMLElement {
  for (let at = el.parentElement; at; at = at.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(at).overflowY) && at.scrollHeight > at.clientHeight) return at
  }
  return document.documentElement
}

/** Scrolls a scroller while something is held near its top or bottom edge: faster nearer to the edge. `y` is the pointer in
    the window. With `list`, it stops when that end of the list is well in view, so the list does not leave the pointer behind.
    Call it once a frame. Says whether it scrolled. */
export function scrollAtEdge(scroller: HTMLElement, y: number, list?: HTMLElement | null): boolean {
  const page = scroller === document.documentElement
  const { top, bottom } = page ? { top: 0, bottom: window.innerHeight } : scroller.getBoundingClientRect()
  const pull = y < top + EDGE ? (y - top - EDGE) / EDGE : y > bottom - EDGE ? (y - bottom + EDGE) / EDGE : 0
  if (pull === 0) return false
  const box = list?.getBoundingClientRect()
  if (box && (pull < 0 ? box.top >= top + 2 * EDGE : box.bottom <= bottom - 2 * EDGE)) return false
  scroller.scrollBy({ top: Math.max(-1, Math.min(1, pull)) * EDGE_STEP, behavior: 'instant' })
  return true
}

export interface Point { x: number; y: number }

/** Dragging an item of a list by its handle, with a mouse, a pen or a finger. Give the handle `touch-action: none`: then a
    finger on it drags, and a finger anywhere else on the list scrolls the page.

    Spread `handle(item)` on the button. While an item is held, `onMove` runs once a frame (the page can scroll under a pointer
    that rests near an edge). `onEnd` runs once: `dropped` is false when Escape or the browser ends the drag. One pointer
    drags; a second one does nothing. */
export function useHandleDrag<T>({ onStart, onMove, onEnd, scroller = scrollerOf, list }: {
  onStart?: (item: T, at: Point) => void
  onMove: (item: T, at: Point) => void
  onEnd: (item: T, at: Point, dropped: boolean) => void
  /** What scrolls while the pointer is near its edge. */
  scroller?: (handle: HTMLElement) => HTMLElement | null
  /** The list, when it is not the scroller itself: the scroll stops at its ends. */
  list?: () => HTMLElement | null
}) {
  const [held, setHeld] = useState<T>()
  const press = useRef<{ item: T; id: number; handle: HTMLElement; scroller: HTMLElement | null } & Point>(undefined)

  const end = (dropped: boolean) => {
    const p = press.current
    if (!p) return
    press.current = undefined
    if (p.handle.hasPointerCapture?.(p.id)) p.handle.releasePointerCapture(p.id)
    setHeld(undefined)
    onEnd(p.item, p, dropped)
  }
  const giveUp = useEffectEvent(() => end(false))
  const step = useEffectEvent(() => {
    const p = press.current
    if (!p) return
    if (p.scroller) scrollAtEdge(p.scroller, p.y, list?.())
    onMove(p.item, p)
  })

  const dragging = held !== undefined
  useEffect(() => {
    if (!dragging) return
    const stop = everyFrame(() => { step(); return true })
    // Escape puts the item back, and does not also close the dialog that the list is in.
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      giveUp()
    }
    window.addEventListener('keydown', onKeyDown, true)
    return () => { stop(); window.removeEventListener('keydown', onKeyDown, true) }
  }, [dragging])

  const mine = (event: ReactPointerEvent) => (press.current?.id === event.pointerId ? press.current : undefined)
  const track = (event: ReactPointerEvent) => {
    const p = mine(event)
    if (p) { p.x = event.clientX; p.y = event.clientY }
    return p
  }
  const handle = (item: T) => ({
    onPointerDown: (event: ReactPointerEvent<HTMLElement>) => {
      if (event.button !== 0 || press.current) return
      const el = event.currentTarget
      el.setPointerCapture?.(event.pointerId)
      press.current = { item, id: event.pointerId, handle: el, scroller: scroller(el), x: event.clientX, y: event.clientY }
      setHeld(item)
      onStart?.(item, press.current)
    },
    onPointerMove: (event: ReactPointerEvent) => { track(event) },
    onPointerUp: (event: ReactPointerEvent) => { if (track(event)) end(true) },
    onPointerCancel: (event: ReactPointerEvent) => { if (mine(event)) end(false) },
    onLostPointerCapture: (event: ReactPointerEvent) => { if (mine(event)) end(false) },
  })
  return { held, handle }
}
