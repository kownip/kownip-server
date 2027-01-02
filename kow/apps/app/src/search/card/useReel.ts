// The scenes of the hero, one after another. The bar of a scene fills while it shows (Reel.css), and the end of that animation
// asks for the next one: so a paused animation is a paused reel, and reduced motion, which stops animations, leaves one scene.
// A scene never fades in before its picture is there, and one that fails is left out.
import { useEffect, useReducer, useState, type RefObject } from 'react'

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
type Action = { loaded: string } | { failed: string } | { choose: string } | { type: 'over' | 'faded' }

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
}

export function useReel(all: readonly string[]): Reel {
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
    if (!next || !s.loaded.includes(next) || (s.shown && !s.due && !s.want)) return s
    return { ...s, shown: next, under: s.shown, want: undefined, due: false }
  }
  const [state, dispatch] = useReducer((s: State, a: Action): State => {
    if ('loaded' in a) return settle({ ...s, loaded: [...s.loaded, a.loaded] })
    if ('failed' in a) return settle({ ...s, failed: [...s.failed, a.failed], want: s.want === a.failed ? undefined : s.want })
    // A press on the bar of the scene that is held lets the reel go on.
    if ('choose' in a) return a.choose === s.shown ? { ...s, want: undefined, due: false, held: !s.held } : settle({ ...s, want: a.choose, held: true })
    return a.type === 'over' ? settle({ ...s, due: true }) : { ...s, under: undefined }
  }, START)
  return {
    scenes: live(state), shown: state.shown, under: state.under, next: nextOf(state), held: state.held,
    onLoaded: (loaded) => dispatch({ loaded }), onFailed: (failed) => dispatch({ failed }),
    onOver: () => dispatch({ type: 'over' }), onFaded: () => dispatch({ type: 'faded' }), choose: (choose) => dispatch({ choose }),
  }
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
