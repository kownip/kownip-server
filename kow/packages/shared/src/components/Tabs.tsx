import { useLayoutEffect, useRef, useState, type ComponentType, type KeyboardEvent } from 'react'
import type { IconProps } from '../icons/Icon'
import { flushSync } from 'react-dom'
import { useMagnifier } from '../hooks/useMagnifier'
import { reducedMotion } from '../motion/reducedMotion'
import './Tabs.css'

/** `count`: a number after the label while it is above zero (the open warnings of a page). */
export interface TabItem { id: string; label: string; icon?: ComponentType<IconProps>; count?: number }

/** Dragging across the bar with a mouse scrubs the magnifier (see useMagnifier). */
const SLOP = 4

/** How long the capsule takes to widen or narrow when tabs come or go. */
const GLIDE_MS = 560

/** Tabs for the areas of one page: a row of text tabs that scrolls sideways when it is too wide. The page
    renders the panel and gives it `role="tabpanel"` with `id={tabPanelId(id)}`. Arrows, Home and End move the focus
    and do not choose (manual activation); Enter or Space chooses. At the first and last tab the arrows do nothing here,
    so a bar around the tabs can take the focus on (SettingsTabs). */
export const tabPanelId = (id: string) => `tabpanel-${id}`

/** `onPreview`: while the capsule is dragged across the bar (press and hold, then move), the id of the tab it is over, and
    `undefined` when the gesture ends, just before `onChange` for the tab it was released on.
    `bare`: no capsule of its own (fill, border, margin), for a bar that sits inside a tab strip someone else draws. */
export function Tabs({ label, tabs, value, onChange, onPreview, bare }: { label: string; tabs: TabItem[]; value: string; onChange: (id: string) => void; onPreview?: (id: string | undefined) => void; bare?: boolean }) {
  const place = useRef<() => void>(() => undefined)
  const tabEls = (bar: HTMLElement) => Array.from(bar.querySelectorAll<HTMLElement>('[role="tab"]'))
  const list = useRef<HTMLDivElement>(null)
  const magnifier = useMagnifier(list, {
    items: tabEls,
    prefix: 'tab',
    stretchMax: 0.1,
    current: (bar) => bar.querySelector<HTMLElement>('[aria-selected="true"]') ?? undefined,
    gesture: (event) => (event.pointerType === 'touch' ? null : { vertical: false, slop: SLOP }),
    onPreview: (tab) => onPreview?.(tab?.dataset.tab),
    onPick: (tab) => {
      if (tab.dataset.tab && tab.dataset.tab !== value) onChange(tab.dataset.tab)
      else place.current()
    },
    onCancel: () => place.current(),
  })
  // One capsule slides under the chosen tab, as in the phone tab bar. It is measured, so it follows
  // wrapping, fonts and resizes, and it is placed without a slide the first time.
  useLayoutEffect(() => {
    const bar = list.current
    if (!bar) return
    const place_ = () => {
      const tab = bar.querySelector<HTMLElement>('[aria-selected="true"]')
      // While the lens is being dragged it owns these variables (a preview re-renders the page, and this runs again).
      if (!tab || bar.hasAttribute('data-scrub')) return
      bar.style.setProperty('--tab-x', `${tab.offsetLeft}px`)
      bar.style.setProperty('--tab-w', `${tab.offsetWidth}px`)
      requestAnimationFrame(() => bar.setAttribute('data-ready', ''))
    }
    place.current = place_
    place_()
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(place_)
    observer?.observe(bar)
    void document.fonts?.ready.then(place_)
    return () => observer?.disconnect()
  }, [value, tabs])

  // When tabs come or go (the Advanced switch on Settings), the capsule's width eases and the others glide to
  // their new places, in step with the sliding pill. New tabs are already in place with their text; the row is
  // clipped to the capsule while it moves, so the text is uncovered as the edge passes, like a reel pulled out.
  // The laid-out positions are kept per id. A second change mid-glide starts from what is on screen (laid-out
  // place plus the glide's offset, the bar's animated width), not from the earlier layout, so nothing snaps.
  // A tab that leaves stays as a ghost where it was, for the length of the glide, so the capsule winds back over it.
  const seen = useRef<{ tabs: TabItem[]; left: Map<string, number>; widths: Map<string, number>; width: number; flight: Animation[] }>(
    { tabs: [], left: new Map(), widths: new Map(), width: 0, flight: [] },
  )
  const [ghosts, setGhosts] = useState<{ id: string; label: string; left: number; width: number }[]>([])
  const ids = tabs.map((t) => t.id).join('|')
  useLayoutEffect(() => {
    const bar = list.current
    if (!bar) return
    const before = seen.current
    const els = tabEls(bar)
    const shown = new Map<string, number>()
    for (const el of els) {
      const id = el.dataset.tab ?? ''
      const at = before.left.get(id)
      const glide = typeof DOMMatrixReadOnly === 'function' ? new DOMMatrixReadOnly(getComputedStyle(el).transform).m41 : 0
      if (at !== undefined) shown.set(id, at + glide)
    }
    // Only a glide still running shows a width other than the laid-out one; a finished one would hand back the new layout.
    const gliding = before.flight.some((animation) => animation.playState === 'running' || animation.pending)
    const shownWidth = gliding ? bar.getBoundingClientRect().width : before.width
    for (const animation of before.flight) animation.cancel()
    bar.style.removeProperty('overflow')

    const left = new Map<string, number>()
    const widths = new Map<string, number>()
    const width = bar.offsetWidth
    const flight: Animation[] = []
    let leaving: typeof ghosts = []
    const calm = reducedMotion()
    const ease = { duration: GLIDE_MS, easing: 'cubic-bezier(0.25, 0.8, 0.25, 1)', fill: 'backwards' as const }
    for (const el of els) {
      const id = el.dataset.tab ?? ''
      left.set(id, el.offsetLeft)
      widths.set(id, el.offsetWidth)
      if (calm || before.left.size === 0 || typeof el.animate !== 'function') continue
      const from = shown.get(id)
      if (from !== undefined && from !== el.offsetLeft) {
        flight.push(el.animate([{ transform: `translateX(${from - el.offsetLeft}px)` }, { transform: 'none' }], ease))
      }
    }
    if (!calm && shownWidth > 0 && shownWidth !== width && typeof bar.animate === 'function') {
      const reel = bar.animate([{ width: `${shownWidth}px` }, { width: `${width}px` }], ease)
      bar.style.overflow = 'hidden'
      // Only the latest glide lets go of the clip and the ghosts; a cancelled one must not undo the next one's.
      reel.onfinish = () => {
        if (!seen.current.flight.includes(reel)) return
        // The ghosts go first, in a render of their own: released while they are still there, they would show for a frame.
        flushSync(() => setGhosts([]))
        bar.style.removeProperty('overflow')
      }
      flight.push(reel)
      const now = new Set(ids.split('|'))
      leaving = before.tabs
        .filter((t) => !now.has(t.id) && before.left.has(t.id))
        .map((t) => ({ id: t.id, label: t.label, left: before.left.get(t.id) ?? 0, width: before.widths.get(t.id) ?? 0 }))
    }
    setGhosts(leaving)
    seen.current = { tabs: ids ? ids.split('|').map((id) => ({ id, label: Array.from(els.find((el) => el.dataset.tab === id)?.childNodes ?? []).find((node) => node.nodeType === Node.TEXT_NODE)?.textContent ?? '' })) : [], left, widths, width, flight }
  }, [ids])

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const at = tabs.findIndex((t) => t.id === event.currentTarget.dataset.tab)
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key]
    const next = to === undefined ? undefined : tabs[to]
    if (!next) return
    event.preventDefault()
    list.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(next.id)}"]`)?.focus()
  }

  return (
    <div className="kow-tabs" role="tablist" aria-label={label} ref={list} data-material={bare ? undefined : 'control'} data-bare={bare || undefined}
      {...magnifier}
    >
      <span className="kow-tab-pill" aria-hidden="true" />
      {tabs.map((tab) => (
        <button
          key={tab.id}
          type="button"
          role="tab"
          data-tab={tab.id}
          id={`tab-${tab.id}`}
          aria-selected={tab.id === value}
          aria-controls={tabPanelId(tab.id)}
          tabIndex={tab.id === value ? 0 : -1}
          onClick={() => onChange(tab.id)}
          onKeyDown={onKeyDown}
        >
          {tab.label}
          {!!tab.count && <span className="kow-tab-count">{tab.count}</span>}
        </button>
      ))}
      {ghosts.map((ghost) => (
        <span key={ghost.id} className="kow-ghost" aria-hidden="true" style={{ left: ghost.left, width: ghost.width }}>{ghost.label}</span>
      ))}
    </div>
  )
}
