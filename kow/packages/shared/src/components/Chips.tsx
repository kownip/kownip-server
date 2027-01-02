import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { createPortal } from 'react-dom'
import type { TabItem } from './Tabs'
import './Chips.css'

/** A peek is "about half" when this share of the cut chip shows: from PEEK_MIN to 1 - PEEK_MIN. */
const PEEK_MIN = 0.3
/** How far the chips' side padding may move from its CSS value to bring a chip to the edge at its middle. */
const PAD_RANGE = [0.7, 1.6] as const

/** The side padding that makes the right edge of the scroller fall about halfway through a chip, so the row reads as one
    that scrolls. `widths` are the chips' widths at padding `pad`, `room` the scroller's width less its start padding,
    `gap` the space between chips. Returns `pad` when everything fits or a chip already shows about half, and otherwise
    the workable padding nearest to `pad` (or `pad` when there is none). */
export function peekPad(widths: number[], room: number, gap: number, pad: number): number {
  const total = widths.reduce((sum, w) => sum + w, 0) + gap * (widths.length - 1)
  if (total <= room) return pad
  let start = 0
  for (const w of widths) {
    if (start + w > room) {
      const shown = (room - start) / w
      if (shown >= PEEK_MIN && shown <= 1 - PEEK_MIN) return pad
      break
    }
    start += w + gap
  }
  // With padding p, chip i is text_i + 2p wide. Its middle is on the edge when
  // sum(text before k) + k * (2p + gap) + text_k / 2 + p = room.
  const text = widths.map((w) => w - 2 * pad)
  let best = pad
  let bestCost = Infinity
  let before = 0
  for (const [k, t] of text.entries()) {
    const p = (room - before - k * gap - t / 2) / (2 * k + 1)
    const cost = Math.abs(p - pad)
    if (k > 0 && p >= pad * PAD_RANGE[0] && p <= pad * PAD_RANGE[1] && cost < bestCost) { best = p; bestCost = cost }
    before += t
  }
  return best
}

/** Small pills in one row that scrolls sideways: a phone's way to switch between the areas of a page. It is a tablist
    (the page renders the panel with `role="tabpanel"` and `id={tabPanelId(id)}`, as for `Tabs`). When the row overflows,
    the chips' padding is tuned so the last chip in view is cut about in half. Arrows, Home and End move the focus
    and do not choose; Enter or Space chooses (as Tabs). With `sticky`
    the row sticks under the top bar once scrolled to it (`data-stuck` while it does), with no fill: the page content
    goes out of view under its divider. A mask on the scroller would also hide the row, so while stuck the row moves to
    a fixed layer at the same place, outside the scroller (`.kow-chips-float`), and the app is marked
    `data-chips-stuck` for the scroller's mask (Shell.css). */
export function Chips({ label, tabs, value, onChange, sticky = false }: { label: string; tabs: TabItem[]; value: string; onChange: (id: string) => void; sticky?: boolean }) {
  const row = useRef<HTMLDivElement>(null)
  const bar = useRef<HTMLDivElement>(null)
  const sentinel = useRef<HTMLSpanElement>(null)
  const [stuck, setStuck] = useState(false)
  const scrollLeft = useRef(0)
  const focused = useRef<string | undefined>(undefined)

  // Stuck means the bar sits lower than where the page puts it. A 0-height sentinel after the bar marks where the bar
  // ends at rest (its bottom plus its bottom margin), in block and grid layout alike. Any element may
  // scroll (the canvas, or the window), and scroll events do not bubble, so listen on the window in the capture phase.
  useEffect(() => {
    if (!sticky) return
    let frame = 0
    const check = () => {
      frame = 0
      const barEl = bar.current
      const mark = sentinel.current
      if (!barEl || !mark) return
      const end = barEl.getBoundingClientRect().bottom + (parseFloat(getComputedStyle(barEl).marginBottom) || 0)
      const active = document.activeElement
      focused.current = active instanceof HTMLElement && row.current?.contains(active) ? active.dataset.tab : undefined
      setStuck(end - mark.getBoundingClientRect().top > 0.5)
    }
    const onScroll = () => { if (!frame) frame = requestAnimationFrame(check) }
    check()
    window.addEventListener('scroll', onScroll, { capture: true, passive: true })
    window.addEventListener('resize', onScroll)
    return () => {
      window.removeEventListener('scroll', onScroll, { capture: true })
      window.removeEventListener('resize', onScroll)
      if (frame) cancelAnimationFrame(frame)
    }
  }, [sticky])

  // While stuck: the app gets the mark and the row's height for the scroller's mask, and the bar left in the page keeps
  // the row's height so nothing moves.
  const [height, setHeight] = useState(0)
  const [host, setHost] = useState<HTMLElement | null>(null)
  useLayoutEffect(() => {
    const barEl = bar.current
    if (!sticky || !barEl) return
    const app = barEl.closest<HTMLElement>('.app') ?? document.body
    setHost(app)
    if (!stuck) { setHeight(barEl.offsetHeight); return }
    app.setAttribute('data-chips-stuck', '')
    app.style.setProperty('--chips-h', `${barEl.offsetHeight}px`)
    return () => { app.removeAttribute('data-chips-stuck'); app.style.removeProperty('--chips-h') }
  }, [sticky, stuck])

  // The row is a new element after it moves: keep its sideways scroll and the focused chip.
  useLayoutEffect(() => {
    const el = row.current
    if (!sticky || !el) return
    el.scrollLeft = scrollLeft.current
    if (focused.current) el.querySelector<HTMLElement>(`[data-tab="${CSS.escape(focused.current)}"]`)?.focus({ preventScroll: true })
    focused.current = undefined
  }, [sticky, stuck])

  useLayoutEffect(() => {
    const el = row.current
    if (!el) return
    const fit = () => {
      // The row is shorter while it is measured, and the browser then moves its scroll position back.
      const at = el.scrollLeft
      el.style.removeProperty('--chip-pad')
      const chips = Array.from(el.querySelectorAll<HTMLElement>('[role="tab"]'))
      const first = chips[0]
      if (!first) return
      const style = getComputedStyle(el)
      const gap = parseFloat(style.columnGap) || 0
      const pad = parseFloat(getComputedStyle(first).paddingLeft) || 0
      const room = el.clientWidth - (parseFloat(style.paddingLeft) || 0)
      if (room <= 0 || pad <= 0) return
      const p = peekPad(chips.map((c) => c.offsetWidth), room, gap, pad)
      if (p !== pad) el.style.setProperty('--chip-pad', `${p}px`)
      el.scrollLeft = at
    }
    fit()
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(fit)
    observer?.observe(el)
    void document.fonts?.ready.then(fit)
    return () => observer?.disconnect()
  }, [tabs, stuck])

  // Keep the chosen chip in view (without moving the page).
  useLayoutEffect(() => {
    const el = row.current
    const chip = el?.querySelector<HTMLElement>('[aria-selected="true"]')
    if (!el || !chip) return
    const pad = parseFloat(getComputedStyle(el).paddingLeft) || 0
    if (chip.offsetLeft - pad < el.scrollLeft) el.scrollLeft = chip.offsetLeft - pad
    else if (chip.offsetLeft + chip.offsetWidth > el.scrollLeft + el.clientWidth) el.scrollLeft = chip.offsetLeft + chip.offsetWidth - el.clientWidth + pad
  }, [value])

  // Manual activation, as Tabs: the arrows move the focus, Enter or Space chooses.
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const at = tabs.findIndex((t) => t.id === event.currentTarget.dataset.tab)
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key]
    const next = to === undefined ? undefined : tabs[to]
    if (!next) return
    event.preventDefault()
    const chip = row.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(next.id)}"]`)
    chip?.focus({ preventScroll: true })
    chip?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
  }

  const list = (
    <div className="kow-chips" role="tablist" aria-label={label} ref={row}
      onScroll={sticky ? (e) => { scrollLeft.current = e.currentTarget.scrollLeft } : undefined}>
      {tabs.map((tab) => (
        <button
          key={tab.id}
          type="button"
          role="tab"
          className="kow-chip"
          data-material="control"
          data-tab={tab.id}
          id={`tab-${tab.id}`}
          aria-selected={tab.id === value}
          aria-controls={`tabpanel-${tab.id}`} /* tabPanelId; Tabs imports this file */
          tabIndex={tab.id === value ? 0 : -1}
          onClick={() => { if (tab.id !== value) onChange(tab.id) }}
          onKeyDown={onKeyDown}
        >
          {tab.label}
          {!!tab.count && <span className="kow-tab-count">{tab.count}</span>}
        </button>
      ))}
    </div>
  )
  if (!sticky) return list
  return (
    <>
      <div className="kow-chips-bar" data-stuck={stuck ? '' : undefined} ref={bar} style={stuck ? { height } : undefined}>{!stuck && list}</div>
      <span className="kow-chips-mark" ref={sentinel} aria-hidden="true" />
      {stuck && host && createPortal(<div className="kow-chips-float">{list}</div>, host)}
    </>
  )
}
