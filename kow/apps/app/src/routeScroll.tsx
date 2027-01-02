// Where a page is scrolled to when the route changes, for every page: a new one starts at its top, and Back or Forward
// returns to the position it was left at, with the focus on the link or the tile that was pressed there.
import { useEffect, useLayoutEffect, useRef } from 'react'
import type { Location } from 'react-router'

/** A page scrolls the window, or the Shell's canvas. */
const canvas = () => document.querySelector('.canvas')

/** How to find a link or a tile (`data-place`) again on a page that was drawn anew: one title can be in several rows, so its turn among them counts. */
function placeOf(target: EventTarget | null) {
  const el = target instanceof Element && target.closest('main a[href], main [data-place]')
  if (!el) return undefined
  const [name, value] = el.hasAttribute('data-place') ? ['data-place', el.getAttribute('data-place')] : ['href', el.getAttribute('href')]
  const query = `main [${name}="${CSS.escape(value!)}"]`
  return { query, turn: [...document.querySelectorAll(query)].indexOf(el) }
}
type Place = ReturnType<typeof placeOf>

/** The mark of the history entry now shown, kept in its state, and whether the entry had it already (it has been here
    before). The router's own key does not tell: every plain `#/` link makes an entry with the key "default". */
function mark() {
  const state = history.state as { scrollId?: string } | null
  if (state?.scrollId) return { id: state.scrollId, seen: true }
  const id = Math.random().toString(36).slice(2)
  history.replaceState({ ...state, scrollId: id }, '')
  return { id, seen: false }
}

/** Render it before the routes: its effect then runs before a page's own, so a page that scrolls to something on it
    (a series to its episode) has the last word. `at` is the location the routes show (under a title sheet, the page
    below it, which does not move). */
export function RouteScroll({ at }: { at: Location }) {
  const shown = useRef({ at, id: '' })
  const saved = useRef(new Map<string, { window: number; canvas: number }>())
  const pressed = useRef(new Map<string, Place>())

  useEffect(() => {
    const before = history.scrollRestoration
    history.scrollRestoration = 'manual'
    const save = () => {
      // A scroll lock (a sheet, a menu) pins the page at zero: that is not where the person is.
      if (document.documentElement.hasAttribute('data-scroll-locked')) return
      saved.current.set(shown.current.id, { window: window.scrollY, canvas: canvas()?.scrollTop ?? 0 })
    }
    const press = (e: MouseEvent) => { pressed.current.set(shown.current.id, placeOf(e.target)) }
    document.addEventListener('scroll', save, { capture: true, passive: true })
    document.addEventListener('click', press, { capture: true })
    return () => { document.removeEventListener('scroll', save, { capture: true }); document.removeEventListener('click', press, { capture: true }); history.scrollRestoration = before }
  }, [])

  useLayoutEffect(() => {
    const from = shown.current
    if (from.id && from.at.key === at.key && from.at.pathname === at.pathname) return
    const { id, seen } = mark()
    shown.current = { at, id }
    if (!from.id) return
    const back = seen ? saved.current.get(id) : undefined
    // A change of the query alone (a tab, a search as it is typed) stays where it is, and its entry starts with that position.
    // A link to another page that only the query names says `fromTop`.
    const fromTop = (at.state as { fromTop?: boolean } | null)?.fromTop
    if (!back && !fromTop && from.at.pathname === at.pathname) {
      const kept = saved.current.get(from.id)
      if (kept) saved.current.set(id, kept)
      return
    }
    const to = () => {
      const el = canvas()
      if (el) el.scrollTop = back?.canvas ?? 0
      window.scrollTo(0, back?.window ?? 0)
    }
    // Back waits for the page's own effects: the Shell's canvas is a scroll container only after the Shell has marked
    // the document. It is still before the paint.
    if (back) queueMicrotask(to)
    else to()
    const place = seen ? pressed.current.get(id) : undefined
    // A page that puts the focus somewhere itself (Home) has done so by then.
    if (place) queueMicrotask(() => { if (document.activeElement === document.body) document.querySelectorAll<HTMLElement>(place.query)[place.turn]?.focus({ preventScroll: true }) })
  }, [at])

  return null
}
