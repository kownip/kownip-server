// Swiping the Home hero at phone width: the page follows the finger, snaps to the next or previous page past a quarter of
// the width or on a fast flick, and stretches like a rubber band at the first and last page.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { afterTransition, swallowNextClick } from '@kow/shared'

/** Past this share of the width a release turns the page. */
export const SWIPE_THRESHOLD = 0.25
/** A release faster than this (px per ms) turns the page, however short the drag. */
export const FLICK_VELOCITY = 0.5
/** A flick must still move this far (px), so a tap with a twitch is not a flick. */
export const FLICK_MIN = 12
/** How far the finger moves before the gesture picks an axis (px). */
export const AXIS_SLOP = 10
/** The rubber band's stiffness: lower stretches less. */
const RUBBER = 0.55

export interface Neighbours { hasPrevious: boolean; hasNext: boolean }

/** The axis a drag takes once it is past the slop: `x` only when it is mostly sideways, else `y` (the page scrolls). */
export function swipeAxis(dx: number, dy: number, slop = AXIS_SLOP): 'x' | 'y' | null {
  if (Math.hypot(dx, dy) < slop) return null
  return Math.abs(dx) > Math.abs(dy) * 1.2 ? 'x' : 'y'
}

/** A drag of `dx` past an end, damped: it moves less the further it goes and never reaches `width`. */
export function rubberBand(dx: number, width: number): number {
  if (!width) return 0
  const d = Math.abs(dx)
  return Math.sign(dx) * (1 - 1 / ((d * RUBBER) / width + 1)) * width
}

/** Where the page sits for a finger at `dx`: with the finger where there is a page to go to, damped where there is none.
    A negative `dx` (the finger moves left) brings the next page in. */
export function dragOffset(dx: number, width: number, { hasPrevious, hasNext }: Neighbours): number {
  const open = dx < 0 ? hasNext : hasPrevious
  return open ? Math.max(-width, Math.min(width, dx)) : rubberBand(dx, width)
}

/** What a release does: 1 shows the next page, -1 the previous one, 0 springs back. `velocity` is px per ms, negative to
    the left. */
export function swipeStep({ dx, width, velocity, hasPrevious, hasNext }: { dx: number; width: number; velocity: number } & Neighbours): -1 | 0 | 1 {
  if (!width || dx === 0) return 0
  const direction = dx < 0 ? 1 : -1
  if (direction === 1 ? !hasNext : !hasPrevious) return 0
  const far = Math.abs(dx) >= width * SWIPE_THRESHOLD
  const flick = Math.abs(dx) >= FLICK_MIN && Math.abs(velocity) >= FLICK_VELOCITY && Math.sign(velocity) === Math.sign(dx)
  return far || flick ? direction : 0
}

interface Options extends Neighbours {
  enabled: boolean
  /** Changes when the shown page changes: the page then rests at 0 again. */
  pageKey: string
  onStep: (direction: number) => void
  /** True while a finger (or the mouse) holds the hero. */
  onHold?: (held: boolean) => void
}

/** Drives `--hero-drag` (and `data-hero-dragging` while the finger is down) on the hero, which PhoneHero.css turns into the
    track of pages (`.ph-track`) following the finger. Returns `turn(direction)`, which slides a page out the same way, for the
    auto-advance; it answers false, and does nothing, while a finger holds the page or the page already turns. */
export function useHeroSwipe(heroRef: RefObject<HTMLElement | null>, { enabled, hasPrevious, hasNext, pageKey, onStep, onHold }: Options) {
  const live = useRef({ hasPrevious, hasNext, onStep, onHold })
  useLayoutEffect(() => { live.current = { hasPrevious, hasNext, onStep, onHold } })
  const turning = useRef(false)
  const holding = useRef(false)
  /** Counts the finished turns: the page goes back to 0 after each one, also when the step showed the same page again. */
  const [turns, setTurns] = useState(0)
  const cancelTurn = useRef(() => {})
  const cancelSwallow = useRef(() => {})

  const turn = useCallback((direction: number) => {
    const el = heroRef.current
    if (!el || turning.current || holding.current) return false
    const track = el.querySelector<HTMLElement>('.ph-track')
    if (!track) return false
    turning.current = true
    el.removeAttribute('data-hero-dragging')
    el.setAttribute('data-hero-turning', '')
    el.style.setProperty('--hero-drag', `${-direction * el.offsetWidth}px`)
    cancelTurn.current = afterTransition(track, 'translate', () => { live.current.onStep(direction); setTurns((n) => n + 1) })
    return true
  }, [heroRef])

  // A new page has taken the place of the one that slid out: put it back at 0 with no slide.
  useLayoutEffect(() => {
    const el = heroRef.current
    turning.current = false
    el?.removeAttribute('data-hero-turning')
    if (!el || !el.style.getPropertyValue('--hero-drag')) return
    el.setAttribute('data-hero-dragging', '')
    el.style.removeProperty('--hero-drag')
    void el.offsetWidth
    const frame = requestAnimationFrame(() => el.removeAttribute('data-hero-dragging'))
    return () => { cancelAnimationFrame(frame); el.removeAttribute('data-hero-dragging') }
  }, [heroRef, pageKey, turns])

  useEffect(() => {
    const el = heroRef.current
    if (!el || !enabled) return
    let start: { id: number; x: number; y: number; t: number } | null = null
    let axis: 'x' | 'y' | null = null
    let last = { x: 0, t: 0 }
    let velocity = 0

    const reset = () => {
      if (start) live.current.onHold?.(false)
      start = null
      axis = null
      holding.current = false
    }
    /** The drag is over with no release that says where to: the page goes back to its place. iOS can take a touch away
        (a system gesture, another app) and send no `pointerup` and no `pointercancel`. */
    const drop = () => {
      const dragged = axis === 'x'
      reset()
      if (!dragged) return
      el.removeAttribute('data-hero-dragging')
      el.style.removeProperty('--hero-drag')
    }
    const down = (event: PointerEvent) => {
      // One primary pointer at a time: a new one says that the last one is gone.
      if (start && event.isPrimary) drop()
      if (start || turning.current || !event.isPrimary || (event.pointerType === 'mouse' && event.button !== 0)) return
      start = { id: event.pointerId, x: event.clientX, y: event.clientY, t: event.timeStamp }
      last = { x: event.clientX, t: event.timeStamp }
      velocity = 0
      axis = null
      holding.current = true
      live.current.onHold?.(true)
    }
    const move = (event: PointerEvent) => {
      if (!start || event.pointerId !== start.id) return
      const dx = event.clientX - start.x
      const dy = event.clientY - start.y
      if (!axis) {
        axis = swipeAxis(dx, dy)
        if (axis === 'y') { reset(); return }
        if (axis !== 'x') return
        el.setPointerCapture?.(event.pointerId)
        el.setAttribute('data-hero-dragging', '')
      }
      const dt = event.timeStamp - last.t
      if (dt > 0) velocity = 0.8 * ((event.clientX - last.x) / dt) + 0.2 * velocity
      last = { x: event.clientX, t: event.timeStamp }
      el.style.setProperty('--hero-drag', `${dragOffset(dx, el.offsetWidth, live.current)}px`)
      event.preventDefault()
    }
    const up = (event: PointerEvent) => {
      if (!start || event.pointerId !== start.id) return
      const dragged = axis === 'x'
      const dx = event.clientX - start.x
      // A finger that stopped before it let go is not a flick.
      const still = event.timeStamp - last.t > 80
      reset()
      if (!dragged) return
      cancelSwallow.current = swallowNextClick(el)
      el.removeAttribute('data-hero-dragging')
      const step = event.type === 'pointercancel' ? 0 : swipeStep({ dx, width: el.offsetWidth, velocity: still ? 0 : velocity, ...live.current })
      if (step) turn(step)
      else el.style.removeProperty('--hero-drag')
    }
    const nativeDrag = (event: DragEvent) => event.preventDefault()
    // The last finger left the screen. After a normal release there is nothing left to drop.
    const lifted = (event: TouchEvent) => { if (event.touches.length === 0) drop() }
    // A touch starts captured by what is under the finger, which loses it when the drag takes it: not the end of the drag.
    const uncaptured = (event: PointerEvent) => { if (event.target === el) drop() }
    const hidden = () => { if (document.hidden) drop() }
    el.addEventListener('pointerdown', down)
    el.addEventListener('pointermove', move)
    // On the window: a mouse may let go outside the hero before the drag captures it.
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
    el.addEventListener('lostpointercapture', uncaptured)
    window.addEventListener('touchend', lifted)
    window.addEventListener('touchcancel', lifted)
    window.addEventListener('blur', drop)
    document.addEventListener('visibilitychange', hidden)
    el.addEventListener('dragstart', nativeDrag)
    return () => {
      el.removeEventListener('pointerdown', down)
      el.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
      el.removeEventListener('lostpointercapture', uncaptured)
      window.removeEventListener('touchend', lifted)
      window.removeEventListener('touchcancel', lifted)
      window.removeEventListener('blur', drop)
      document.removeEventListener('visibilitychange', hidden)
      el.removeEventListener('dragstart', nativeDrag)
      el.removeAttribute('data-hero-dragging')
      el.style.removeProperty('--hero-drag')
      cancelTurn.current()
      turning.current = false
      holding.current = false
      el.removeAttribute('data-hero-turning')
      if (start) live.current.onHold?.(false)
    }
  }, [heroRef, enabled, pageKey, turn])

  // Not with the listeners above: under reduced motion the page changes before the click that ends the drag.
  useEffect(() => () => cancelSwallow.current(), [])

  return turn
}
