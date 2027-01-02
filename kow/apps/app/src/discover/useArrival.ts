// The rows of a Discover page fly in one by one when the page has loaded (`data-arrive` in DiscoverPage.css).
import { useLayoutEffect, type RefObject } from 'react'

/** `--stagger-step` in ms: the time from one row to the next. */
const STEP = 120
/** Who scrolls fast past many rows waits for this many at most. */
const MOST_WAITING = 3

/** The rows that came in since the app was opened. Each stands there at once from then on: after another tab, or in the other view. */
const arrived = new Set<string>()

/** When the next row may start. */
let free = 0

/** One for all rows, as the browser tells several observers in any order. */
let observer: IntersectionObserver | undefined
const onScreen = (entries: IntersectionObserverEntry[]) => {
  const rows = entries.filter((entry) => entry.isIntersecting).map((entry) => entry.target as HTMLElement)
  rows.sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1))
  const now = performance.now()
  for (const row of rows) {
    observer?.unobserve(row)
    const start = Math.min(Math.max(now, free), now + MOST_WAITING * STEP)
    free = start + STEP
    row.style.setProperty('--dv-wait', String((start - now) / STEP))
    row.setAttribute('data-arrive', 'now')
  }
}

/** Hides a row that is new on the `page` until it is on the screen, and then lets it fly in, after the one before it. */
export function useArrival(row: RefObject<HTMLElement | null>, page: string, id: string): void {
  useLayoutEffect(() => {
    const el = row.current
    const key = `${page} ${id}`
    if (!el || arrived.has(key) || typeof IntersectionObserver === 'undefined') return
    const show = () => { el.removeAttribute('data-arrive'); el.style.removeProperty('--dv-wait') }
    // Its pictures have animations too, whose end comes by here.
    const end = (event: AnimationEvent) => { if (event.target === el) { arrived.add(key); show() } }
    observer ??= new IntersectionObserver(onScreen, { rootMargin: '0px 0px -8% 0px' })
    el.setAttribute('data-arrive', 'later')
    el.addEventListener('animationend', end)
    observer.observe(el)
    return () => { observer?.unobserve(el); el.removeEventListener('animationend', end); show() }
  }, [row, page, id])
}
