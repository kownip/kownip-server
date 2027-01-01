import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react'
import { ChevronIcon, scrollBehavior } from '@kow/shared'

/** How far a mouse moves before a press on the track is a drag (px). */
const SLOP = 4

/** The sizes of a widget, one to a page. The track scrolls by itself (a swipe, a trackpad) and snaps to a page; the arrow
    keys, the two buttons, the dots and a mouse that drags it do the same. `at` is the page in view. */
export function SizeCarousel({ label, width, pages, at, onAt }: {
  label: string
  /** The width of the track. When it changes, the pages have new sizes. */
  width: number
  pages: readonly { key: string; name: string; content: ReactNode }[]
  at: number
  onAt: (at: number) => void
}) {
  const track = useRef<HTMLUListElement>(null)
  const [said, setSaid] = useState('')
  /** The page that a button or a key asked for, while the track is on its way: the next press counts from there. */
  const target = useRef<number | null>(null)
  const settled = useRef(at)
  const grab = useRef<{ id: number; x: number; from: number; moved: boolean } | null>(null)

  const leftOf = (n: number) => {
    const box = track.current
    const page = box?.children[n] as HTMLElement | undefined
    return box && page ? page.offsetLeft + page.offsetWidth / 2 - box.clientWidth / 2 : 0
  }
  const nearest = () => {
    const left = track.current?.scrollLeft ?? 0
    return pages.reduce((best, _, n) => (Math.abs(leftOf(n) - left) < Math.abs(leftOf(best) - left) ? n : best), 0)
  }
  const go = (n: number) => {
    const to = Math.max(0, Math.min(pages.length - 1, n))
    if (to === at && target.current === null) return
    target.current = to
    onAt(to)
    track.current?.scrollTo?.({ left: leftOf(to), behavior: scrollBehavior() })
  }

  // It opens on its page, and keeps it when the window changes. No movement: there is nothing to follow yet.
  const keep = useEffectEvent(() => { if (track.current) track.current.scrollLeft = leftOf(at) })
  useLayoutEffect(() => keep(), [width])

  const settle = useEffectEvent(() => {
    if (grab.current?.moved) return
    target.current = null
    const n = nearest()
    if (n !== at) onAt(n)
    if (n === settled.current) return
    settled.current = n
    setSaid(`Size ${n + 1} of ${pages.length}, ${pages[n]!.name}`)
  })
  const onScroll = useEffectEvent(() => {
    if (target.current !== null) return
    const n = nearest()
    if (n !== at) onAt(n)
  })
  useEffect(() => {
    const box = track.current
    if (!box) return
    let frame = 0
    let timer = 0
    const ends = 'onscrollend' in window
    const scrolled = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => onScroll())
      if (ends) return
      window.clearTimeout(timer)
      timer = window.setTimeout(() => settle(), 120)
    }
    const end = () => settle()
    box.addEventListener('scroll', scrolled, { passive: true })
    box.addEventListener('scrollend', end)
    return () => {
      cancelAnimationFrame(frame)
      window.clearTimeout(timer)
      box.removeEventListener('scroll', scrolled)
      box.removeEventListener('scrollend', end)
    }
  }, [])

  const onKeyDown = (event: KeyboardEvent) => {
    const from = target.current ?? at
    const to = { ArrowLeft: from - 1, ArrowRight: from + 1, Home: 0, End: pages.length - 1 }[event.key]
    if (to === undefined) return
    event.preventDefault()
    go(to)
  }

  // A finger scrolls the track by itself. A mouse has no such way, so it drags the track.
  const onPointerDown = (event: PointerEvent<HTMLElement>) => {
    if (event.pointerType !== 'mouse' || event.button !== 0 || pages.length < 2) return
    grab.current = { id: event.pointerId, x: event.clientX, from: event.currentTarget.scrollLeft, moved: false }
  }
  const onPointerMove = (event: PointerEvent<HTMLElement>) => {
    const g = grab.current
    if (!g || g.id !== event.pointerId) return
    if (!g.moved) {
      if (Math.abs(event.clientX - g.x) < SLOP) return
      g.moved = true
      target.current = null
      event.currentTarget.dataset.dragging = ''
      event.currentTarget.setPointerCapture?.(event.pointerId)
    }
    event.currentTarget.scrollLeft = g.from - (event.clientX - g.x) / (event.currentTarget.currentCSSZoom ?? 1)
  }
  const drop = useCallback((event: PointerEvent<HTMLElement>) => {
    const g = grab.current
    if (!g || g.id !== event.pointerId) return
    grab.current = null
    if (!g.moved) return
    const box = event.currentTarget
    const to = nearest()
    // A short pull is enough to go to the next page, as with a finger.
    const pulled = event.clientX - g.x
    const next = to === settled.current && Math.abs(pulled) > 40 ? to - Math.sign(pulled) : to
    target.current = Math.max(0, Math.min(pages.length - 1, next))
    onAt(target.current)
    box.scrollTo?.({ left: leftOf(target.current), behavior: scrollBehavior() })
    // Snapping comes back when the track rests; before that it would pull against this movement.
    const snap = () => { delete box.dataset.dragging }
    if ('onscrollend' in window) box.addEventListener('scrollend', snap, { once: true })
    window.setTimeout(snap, 600)
  }, [onAt, pages.length]) // eslint-disable-line react-hooks/exhaustive-deps -- the helpers only read refs

  const many = pages.length > 1
  return (
    <section className="dash-sizes" aria-roledescription="carousel" aria-label={label}>
      {many && (
        <div className="dash-sizes-steps">
          <button type="button" className="icon-btn" data-material="control" aria-label="Previous Size" aria-disabled={at === 0} onClick={() => go((target.current ?? at) - 1)}><ChevronIcon /></button>
          <button type="button" className="icon-btn" data-material="control" aria-label="Next Size" aria-disabled={at === pages.length - 1} onClick={() => go((target.current ?? at) + 1)}><ChevronIcon /></button>
        </div>
      )}
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- keys and a mouse scroll it; the buttons do the same */}
      <ul
        ref={track}
        className="dash-sizes-track"
        // eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- it scrolls, so the keyboard must reach it
        tabIndex={0}
        aria-label="Sizes"
        data-autofocus=""
        onKeyDown={onKeyDown}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={drop}
        onPointerCancel={drop}
      >
        {pages.map((page, n) => (
          <li key={page.key} aria-label={`Size ${n + 1} of ${pages.length}, ${page.name}`} data-current={n === at ? '' : undefined}>
            {page.content}
            <span className="dash-sizes-name" aria-hidden="true">{page.name}</span>
          </li>
        ))}
      </ul>
      {many && (
        <div className="dash-sizes-dots">
          {pages.map((page, n) => (
            <button key={page.key} type="button" aria-label={`Size ${n + 1} of ${pages.length}, ${page.name}`} aria-current={n === at ? 'true' : undefined} onClick={() => go(n)} />
          ))}
        </div>
      )}
      <p className="dash-sr" role="status">{said}</p>
    </section>
  )
}
