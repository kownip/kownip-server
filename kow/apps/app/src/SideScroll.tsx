import { useEffect, useLayoutEffect, useRef, useState, type HTMLAttributes } from 'react'
import { BackIcon, ChevronIcon, scrollBehavior } from '@kow/shared'
import './SideScroll.css'

/** The part of its width that a press moves the list by, so that a tile cut off at the edge is whole after it. */
const STEP = 0.8

/** How far each list was scrolled, by the history entry it is on (`scrollId`, routeScroll.tsx) and its name: Back finds it as it was. */
const left = new Map<string, number>()
const keyOf = (name: string) => `${(history.state as { scrollId?: string } | null)?.scrollId ?? ''} ${name}`

/** A list that scrolls sideways without a scroll bar. A mouse has no sideways wheel, so a button shows at each end that has more: while
    the pointer is over the list, and with the keyboard's focus. `name` is what the list is of. */
export function SideScroll({ name, children, ...list }: HTMLAttributes<HTMLUListElement> & { name: string }) {
  const scroller = useRef<HTMLUListElement>(null)
  const [more, setMore] = useState({ before: false, after: false })
  const look = () => {
    const el = scroller.current
    if (!el) return
    const before = el.scrollLeft > 1
    const after = el.scrollLeft + el.clientWidth < el.scrollWidth - 1
    setMore((known) => (known.before === before && known.after === after ? known : { before, after }))
  }
  // A new page gets its mark in the layout effects of the route, so the key is read after them.
  const key = useRef('')
  useLayoutEffect(() => { const el = scroller.current; const at = left.get(keyOf(name)); if (el && at) el.scrollLeft = at }, [name])
  useEffect(() => { key.current = keyOf(name) }, [name])
  const onScroll = () => { look(); if (key.current && scroller.current) left.set(key.current, scroller.current.scrollLeft) }
  useEffect(() => {
    look()
    if (!scroller.current || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(look)
    observer.observe(scroller.current)
    return () => observer.disconnect()
  }, [children])
  const step = (way: 1 | -1) => scroller.current?.scrollBy({ left: way * STEP * scroller.current.clientWidth, behavior: scrollBehavior() })
  // At an end a button is gone, except while it has the focus, which would be lost.
  const button = (way: 1 | -1, there: boolean) => (
    <button type="button" className="icon-btn side-step" data-material="control" data-end={way === 1 ? 'after' : 'before'}
      aria-label={`${way === 1 ? 'Next' : 'Previous'} in ${name}`} aria-disabled={!there} onClick={() => there && step(way)}>
      {way === 1 ? <ChevronIcon /> : <BackIcon />}
    </button>
  )
  return (
    <div className="side-scroll">
      {button(-1, more.before)}
      <ul {...list} ref={scroller} onScroll={onScroll}>{children}</ul>
      {button(1, more.after)}
    </div>
  )
}
