// The scenes of the hero, one after another. The bar of a scene fills while it shows (Reel.css), and the end of that animation
// asks for the next one: so a paused animation is a paused reel, and reduced motion, which stops animations, leaves one scene.
// A scene never fades in before its picture is there, and one that fails is left out.
import { useEffect, useEffectEvent, useReducer, useState, type RefObject } from 'react'
import { PAGE_EDGE } from '@kow/shared'

type State = {
  shown?: string
  /** It lies under the scene that fades in over it. */
  under?: string
  loaded: readonly string[]
  failed: readonly string[]
  /** The bar that was pressed: its scene is next. */
  want?: string
  /** The time of the shown scene is over. */
  due: boolean
  /** A person chose the scene: it stays. */
  held: boolean
}
type Action = { loaded: string } | { failed: string } | { choose: string } | { step: 1 | -1 } | { type: 'over' | 'faded' }

const START: State = { loaded: [], failed: [], due: false, held: false }

export type Reel = {
  /** The scenes that can be shown. */
  scenes: readonly string[]
  shown?: string
  under?: string
  /** The one that loads, unseen. */
  next?: string
  held: boolean
  onLoaded: (url: string) => void
  onFailed: (url: string) => void
  onOver: () => void
  onFaded: () => void
  choose: (url: string) => void
  /** To the scene beside this one, after a swipe. The reel goes on from there. */
  step: (way: 1 | -1) => void
}

/** `placed`: the first picture is on the screen already (the card that was clicked became it), so it does not wait and does not fade in. */
export function useReel(all: readonly string[], placed = false): Reel {
  const live = (s: State) => all.filter((url) => !s.failed.includes(url))
  const nextOf = (s: State): string | undefined => {
    if (s.want) return s.want
    const scenes = live(s)
    const next = scenes[(scenes.indexOf(s.shown ?? '') + 1) % scenes.length]
    return next === s.shown ? undefined : next
  }
  /** The next scene comes once it is asked for and there. */
  const settle = (s: State): State => {
    const next = nextOf(s)
    if (!next || !s.loaded.includes(next) || (s.shown && live(s).includes(s.shown) && !s.due && !s.want)) return s
    return { ...s, shown: next, under: s.shown, want: undefined, due: false }
  }
  const [state, dispatch] = useReducer((s: State, a: Action): State => {
    if ('loaded' in a) return settle({ ...s, loaded: [...s.loaded, a.loaded] })
    if ('failed' in a) return settle({ ...s, failed: [...s.failed, a.failed], want: s.want === a.failed ? undefined : s.want })
    // A press on the bar of the scene that is held lets the reel go on.
    if ('choose' in a) return a.choose === s.shown ? { ...s, want: undefined, due: false, held: !s.held } : settle({ ...s, want: a.choose, held: true })
    if ('step' in a) {
      const scenes = live(s)
      const beside = scenes[(scenes.indexOf(s.shown ?? '') + a.step + scenes.length) % scenes.length]
      return !beside || beside === s.shown ? s : settle({ ...s, want: beside, held: false })
    }
    return a.type === 'over' ? settle({ ...s, due: true }) : { ...s, under: undefined }
  }, START, (start) => (placed && all[0] ? { ...start, shown: all[0], loaded: [all[0]] } : start))
  return {
    scenes: live(state), shown: state.shown, under: state.under, next: nextOf(state), held: state.held,
    onLoaded: (loaded) => dispatch({ loaded }), onFailed: (failed) => dispatch({ failed }),
    onOver: () => dispatch({ type: 'over' }), onFaded: () => dispatch({ type: 'faded' }), choose: (choose) => dispatch({ choose }), step: (step) => dispatch({ step }),
  }
}

/** How far a finger moves sideways before its swipe changes the scene (px). */
const SWIPE = 40

/** A swipe over the pictures, and only there, goes to the scene beside this one. A swipe from the edge of the window is the page's own. */
export function useReelSwipe(element: RefObject<HTMLElement | null>, step: Reel['step'], on: boolean) {
  const go = useEffectEvent(step)
  useEffect(() => {
    const el = element.current
    if (!el || !on) return
    let from: { x: number; y: number } | null = null
    const down = (e: TouchEvent) => { const t = e.touches[0]; from = t && e.touches.length === 1 && t.clientX > PAGE_EDGE ? { x: t.clientX, y: t.clientY } : null }
    const up = (e: TouchEvent) => {
      const t = e.changedTouches[0]
      if (!from || !t) return
      const dx = t.clientX - from.x
      const dy = Math.abs(t.clientY - from.y)
      from = null
      if (Math.abs(dx) > SWIPE && Math.abs(dx) > dy * 1.5) go(dx < 0 ? 1 : -1)
    }
    el.addEventListener('touchstart', down, { passive: true })
    el.addEventListener('touchend', up)
    return () => { el.removeEventListener('touchstart', down); el.removeEventListener('touchend', up) }
  }, [element, on])
}

/** Whether a person can see the element: the tab is in front, and some of the element is on the screen. */
export function useSeen(element: RefObject<HTMLElement | null>): boolean {
  const [front, setFront] = useState(() => !document.hidden)
  const [inView, setInView] = useState(true)
  useEffect(() => {
    const turned = () => setFront(!document.hidden)
    document.addEventListener('visibilitychange', turned)
    return () => document.removeEventListener('visibilitychange', turned)
  }, [])
  useEffect(() => {
    const el = element.current
    if (!el || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(([entry]) => setInView(entry!.isIntersecting))
    observer.observe(el)
    return () => observer.disconnect()
  }, [element])
  return front && inView
}
