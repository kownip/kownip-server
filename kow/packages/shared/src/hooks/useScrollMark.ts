import { useCallback, useEffect, useRef, type UIEvent } from 'react'

/** How long the mark stays after the last scroll event. */
export const SCROLL_MARK_MS = 800

/**
 * Marks a list with `data-scrolling` while it scrolls, and for 800 ms after the last scroll event. Put the returned handler
 * on the list's `onScroll`. CSS shows the list's scrollbar only while the mark is there (`scrollbar-color`, see
 * `.hm-results` in HomePage.css and `.qb-row` in QueueBar.css). The attribute is set on the element itself, so the
 * scroll does not render the component again.
 */
export function useScrollMark(): (e: UIEvent<HTMLElement>) => void {
  const timer = useRef(0)
  const list = useRef<HTMLElement | null>(null)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return useCallback((e) => {
    const el = e.currentTarget
    list.current = el
    el.dataset.scrolling = ''
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => { delete list.current?.dataset.scrolling }, SCROLL_MARK_MS)
  }, [])
}
