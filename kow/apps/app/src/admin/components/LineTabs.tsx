import { useLayoutEffect, useRef, type KeyboardEvent, type ReactNode } from 'react'
import { glide, glideAt, scrollBehavior, SPRING } from '@kow/shared'
import './LineTabs.css'

/** `count`: a number after the label while it is above zero (the open warnings of a downloader), as the shared Tabs show it. */
export interface LineTab { id: string; label: string; count?: number }

/** The width of the fade at an edge that hides tabs (--space-lg in LineTabs.css). */
const FADE = 24

/** The ids that tie a tab to its panel. The page gives its panel `role="tabpanel"`, `id={panel}` and
    `aria-labelledby={tab}`. */
export const lineTabIds = (prefix: string, id: string) => ({ tab: `${prefix}-tab-${id}`, panel: `${prefix}-panel-${id}` })

/** A choice that was just made: the tab it goes to, where the line was, and how far the bar was scrolled. The line slides from
    there. It is kept outside the component because a tab can open another page (SectionNav), which draws a new bar. */
interface Leaving { to: string; left: number; width: number; speed: number[]; scroll: number }
const leaving = new Map<string, Leaving>()
const openLine = (bar: HTMLElement) => bar.querySelector<HTMLElement>('[aria-selected="true"] > .line-tabs-line')

/** Tabs that switch the view of a page of data (Insights): text tabs on a hairline, with a line under the open tab.
    They are not the capsule tabs of a settings page, so the page does not read as settings.
    - Arrows, Home and End move the focus and do not choose (manual activation, as in the shared Tabs); Enter or Space
      chooses.
    - When the tabs do not fit, the bar scrolls sideways, the edges that hide tabs fade out, and the open tab is kept
      in view.
    - The line slides to a new tab on the `travel` spring (MOTION.md). */
export function LineTabs({ label, prefix, tabs, value, onChange, end }: {
  label: string
  /** Prefix of the tab and panel ids (lineTabIds). */
  prefix: string
  tabs: LineTab[]
  value: string
  onChange: (id: string) => void
  /** A page's own control at the far right of the bar, on the same hairline (Releases' Reset all). Null while there is
      none; leave it out on a page that never has one. */
  end?: ReactNode
}) {
  const bar = useRef<HTMLDivElement>(null)

  const bars = `${prefix} ${label}`
  const choose = (id: string) => {
    const el = bar.current
    const line = el && openLine(el)
    if (line && id !== value) {
      const { from: [x = 0, w = 0], speed } = glideAt(line)
      leaving.set(bars, { to: id, left: line.parentElement!.offsetLeft + x, width: line.offsetWidth + w, speed, scroll: el.scrollLeft })
    }
    onChange(id)
  }

  // The line starts where the last choice left it. This runs before the effect below, which scrolls the open tab into view.
  useLayoutEffect(() => {
    const el = bar.current
    const last = leaving.get(bars)
    const line = el && openLine(el)
    if (!line || last?.to !== value) return
    leaving.delete(bars)
    el.scrollLeft = last.scroll
    const width = line.offsetWidth
    glide(line, {
      from: [last.left - line.parentElement!.offsetLeft, last.width - width], speed: last.speed, spring: SPRING.travel,
      frame: ([x = 0, w = 0]) => ({ transform: `translateX(${x}px) scaleX(${(width + w) / width})` }),
    })
  }, [bars, value])

  // The edges that hide tabs are marked for the fade, and the open tab is scrolled into view.
  useLayoutEffect(() => {
    const el = bar.current
    if (!el) return
    const edges = () => {
      const start = el.scrollLeft > 1
      const end = el.scrollLeft + el.clientWidth < el.scrollWidth - 1
      el.toggleAttribute('data-edge-start', start)
      el.toggleAttribute('data-edge-end', end)
    }
    edges()
    const tab = el.querySelector<HTMLElement>('[aria-selected="true"]')
    if (tab && (tab.offsetLeft < el.scrollLeft + FADE || tab.offsetLeft + tab.offsetWidth > el.scrollLeft + el.clientWidth - FADE)) {
      el.scrollTo?.({ left: tab.offsetLeft - (el.clientWidth - tab.offsetWidth) / 2, behavior: scrollBehavior() })
    }
    el.addEventListener('scroll', edges, { passive: true })
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(edges)
    observer?.observe(el)
    void document.fonts?.ready.then(edges)
    return () => {
      el.removeEventListener('scroll', edges)
      observer?.disconnect()
    }
  }, [value, tabs])

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const at = tabs.findIndex((t) => t.id === event.currentTarget.dataset.tab)
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key]
    const next = to === undefined ? undefined : tabs[to]
    if (!next) return
    event.preventDefault()
    bar.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(next.id)}"]`)?.focus()
  }

  const strip = (
    <div className="line-tabs" role="tablist" aria-label={label} ref={bar}>
      {tabs.map((tab) => {
        const ids = lineTabIds(prefix, tab.id)
        return (
          <button
            key={tab.id}
            type="button"
            role="tab"
            data-tab={tab.id}
            id={ids.tab}
            aria-selected={tab.id === value}
            aria-controls={ids.panel}
            tabIndex={tab.id === value ? 0 : -1}
            onClick={() => choose(tab.id)}
            onKeyDown={onKeyDown}
          >
            {tab.label}
            {!!tab.count && <span className="kow-tab-count">{tab.count}</span>}
            <span className="line-tabs-line" aria-hidden="true" />
          </button>
        )
      })}
    </div>
  )
  // A page that passes `end` always gets the row, even while its control is not there yet, so the bar is not drawn
  // again when the control appears.
  return end !== undefined ? <div className="line-tabs-row">{strip}<div className="line-tabs-end">{end}</div></div> : strip
}
