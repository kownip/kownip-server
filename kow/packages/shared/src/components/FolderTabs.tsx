import { createContext, useId, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from 'react'
import { flushSync } from 'react-dom'
import { reducedMotion } from '../motion/reducedMotion'
import { glide, glideAt, SPRING, springAt, springTime } from '../motion/spring'
import { tabPanelId, type TabItem } from './Tabs'
import './FolderTabs.css'

/** The height of the tab row (`--folder-tab-h` in FolderTabs.css). */
const TAB_H = 48
/** The outer corners (`--radius-panel`). */
const RADIUS = 16
/** The inward curves where the open tab meets the panel. */
const FLARE = 12

/** The width of a closed tab that shows only its icon (`--folder-closed-w`): the usual one, and the least a finger needs. */
const CLOSED_W = 54
const CLOSED_MIN = 44
/** The width the open tab asks for beside its icon-only neighbours, so its label is whole. */
const OPEN_W = 136
/** On a small phone the closed tabs give up width to the open one. */
export const closedWidth = (w: number, count: number) => (w ? Math.min(CLOSED_W, Math.max(CLOSED_MIN, Math.floor((w - OPEN_W) / (count - 1)))) : CLOSED_W)
/** Up to this many tabs share the width and show their labels. */
const LABELLED = 3
/** The most tabs a folder holds, when each has an icon. With more, a closed tab is too small for a finger. */
const MOST = 5

/** Whether a phone can draw these tabs as a folder: up to three by their labels, up to five when each has an icon. */
export const folderFits = (tabs: TabItem[]) => tabs.length <= LABELLED || (tabs.length <= MOST && tabs.every((t) => t.icon))

const NO_LABELS: readonly string[] = []
/** The labels of the folder around the content, so a section that repeats one can hide its title (SettingsSection). */
export const FolderLabels = createContext(NO_LABELS)

/** Where the tabs of a row begin, in its own pixels. The layout decides their widths (FolderTabs.css). */
const starts = (row: HTMLElement) => Array.from(row.children, (tab) => (tab as HTMLElement).offsetLeft)
/** The two sides of tab `index`, on half pixels, so a 1px line is sharp. */
function tabSides(row: HTMLElement, index: number): [number, number] {
  const at = starts(row)
  return [at[index]! + 0.5, (at[index + 1] ?? row.offsetWidth) - 0.5]
}

/** The outline of a panel `w` by `h` with a tab on it from `x0` to `x1`, as one closed path. The tab can stand anywhere: near
    a side of the panel the two curves between them shrink, and at the side they are gone and the two share one line. */
export function folderPath(w: number, h: number, x0: number, x1: number): string {
  const [L, T, R, B, Y] = [0.5, 0.5, w - 0.5, h - 0.5, TAB_H - 0.5]
  const a = Math.max(L, x0)
  const b = Math.min(R, x1)
  const left = Math.min(1, (a - L) / (RADIUS + FLARE))
  const right = Math.min(1, (R - b) / (RADIUS + FLARE))
  const out = (r: number, x: number, y: number) => `A${r},${r} 0 0 1 ${x},${y}`
  const inward = (r: number, x: number, y: number) => `A${r},${r} 0 0 0 ${x},${y}`
  return [
    `M${L},${B - RADIUS} V${Y + RADIUS * left} ${out(RADIUS * left, L + RADIUS * left, Y)}`,
    `H${a - FLARE * left} ${inward(FLARE * left, a, Y - FLARE * left)}`,
    `V${T + RADIUS} ${out(RADIUS, a + RADIUS, T)} H${b - RADIUS} ${out(RADIUS, b, T + RADIUS)}`,
    `V${Y - FLARE * right} ${inward(FLARE * right, b + FLARE * right, Y)}`,
    `H${R - RADIUS * right} ${out(RADIUS * right, R, Y + RADIUS * right)}`,
    `V${B - RADIUS} ${out(RADIUS, R - RADIUS, B)} H${L + RADIUS} ${out(RADIUS, L, B - RADIUS)} Z`,
  ].join(' ')
}

/** A slide of the open tab: how far its two sides were from their places at `start`, and their speed. */
interface Slide { start: number; from: number[]; speed: number[] }
const slideAt = ({ start, from, speed }: Slide) => {
  const t = Math.max(0, performance.now() - start) / 1000
  return from.map((x, i) => springAt(x, speed[i]!, t, SPRING.travel))
}

/** Folder tabs, for a settings page on a phone: the open tab and the panel under it are one shape with one
    outline. The shape is an SVG path, so its curves are smooth at every pixel density, and it has the colours of the
    `panel` material. A new choice slides the tab along the panel on the `travel` spring
    (MOTION.md), and the icons glide with it; a script draws each frame, because Safari cannot animate a path in CSS.
    Up to three tabs share the width, and a label that needs more than its share gets it. More than three tabs show
    their icons, and only the open one shows its label too (see folderFits).
    The page renders the panel in `children`, with `role="tabpanel"` and `id={tabPanelId(id)}`. Keys are those of `Tabs`:
    arrows, Home and End move the focus; Enter or Space chooses. `onKeyDown` hears the keys that this row does not use.
    With `off` (a wide screen, where the page has other tabs) only the content is drawn, in the same place of the tree: a turn of
    the phone then keeps what the content holds (typed text, an open dialog). Do not leave the component out instead. */
export function FolderTabs({ label, tabs, value, onChange, onKeyDown, off = false, children }: {
  label: string
  tabs: TabItem[]
  value: string
  onChange: (id: string) => void
  onKeyDown?: (event: KeyboardEvent<HTMLDivElement>) => void
  off?: boolean
  children: ReactNode
}) {
  const lit = useId()
  const icons = tabs.length > LABELLED
  const block = useRef<HTMLDivElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const [box, setBox] = useState({ w: 0, h: 0, tabs: '' })
  useLayoutEffect(() => {
    if (off) return
    const el = block.current!
    const measure = () => {
      const now = { w: el.offsetWidth, h: el.offsetHeight, tabs: starts(list.current!).join() }
      setBox((old) => (old.w === now.w && old.h === now.h && old.tabs === now.tabs ? old : now))
    }
    measure()
    // The observer runs before the paint. Flushing there keeps the outline on the panel while its height changes.
    const watcher = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(() => flushSync(measure))
    for (const part of [el, ...list.current!.children]) watcher?.observe(part) // a tab's width changes with its font and its label
    return () => watcher?.disconnect()
  }, [off, tabs.length])

  const shape = useRef<SVGSVGElement>(null)
  const index = Math.max(0, tabs.findIndex((t) => t.id === value))
  /** What the last drawing showed: the open tab, its place, and a slide that still runs. */
  const drawn = useRef<{ value: string; sides: [number, number]; slide?: Slide }>(undefined)
  useLayoutEffect(() => {
    if (off) drawn.current = undefined
    if (off || !box.w) return
    const [x0, x1] = tabSides(list.current!, index)
    const before = drawn.current
    let slide = before?.slide
    if (before && before.value !== value) {
      // From where the tab is on the screen now, with its speed: a tap during a slide has no jump.
      const now = slide && slideAt(slide)
      const from = [x0, x1].map((x, i) => before.sides[i]! + (now?.[i]!.x ?? 0) - x)
      slide = reducedMotion() ? undefined : { start: performance.now(), from, speed: now?.map((n) => n.v) ?? [0, 0] }
    }
    drawn.current = { value, sides: [x0, x1], slide }
    let frame = 0
    const draw = () => {
      const now = slide && slideAt(slide)
      const d = folderPath(box.w, box.h, x0 + (now?.[0]!.x ?? 0), x1 + (now?.[1]!.x ?? 0))
      for (const path of shape.current?.querySelectorAll('path') ?? []) path.setAttribute('d', d)
      if (!slide) return
      if (performance.now() - slide.start < 1000 * Math.max(...slide.from.map((x, i) => springTime(x, slide!.speed[i]!, SPRING.travel)))) {
        frame = requestAnimationFrame(draw)
      } else {
        slide = undefined
        drawn.current = { value, sides: [x0, x1] }
        draw()
      }
    }
    draw()
    return () => cancelAnimationFrame(frame)
  }, [off, box, value, index])

  // With icons the open tab is the wide one, so a choice moves the other tabs: each icon glides from where it was.
  const places = useRef(new Map<string, number>())
  useLayoutEffect(() => {
    const row = list.current
    if (!row || !icons) { places.current.clear(); return }
    const left = row.getBoundingClientRect().left
    for (const tab of row.querySelectorAll<HTMLElement>('[role="tab"]')) {
      const id = tab.dataset.tab!
      const { from: [off = 0], speed } = glideAt(tab, 1)
      const place = tab.querySelector('svg')!.getBoundingClientRect().left - left - off
      const old = places.current.get(id)
      places.current.set(id, place)
      if (old !== undefined && old !== place) glide(tab, { from: [old + off - place], speed, spring: SPRING.travel, frame: ([x]) => ({ translate: `${x}px` }) })
    }
  }, [off, value, icons, tabs.length])

  const move = (event: KeyboardEvent<HTMLButtonElement>, at: number) => {
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key]
    const next = to === undefined ? undefined : list.current?.querySelectorAll<HTMLElement>('[role="tab"]')[to]
    if (!next) return
    event.preventDefault()
    next.focus()
  }

  return (
    <div className={off ? 'kow-folder-off' : 'kow-folder'} data-icons={(!off && icons) || undefined} style={off || !icons ? undefined : { '--folder-closed-w': `${closedWidth(box.w, tabs.length)}px` } as CSSProperties} ref={block}>
      {!off && box.w > 0 && (
        <svg className="kow-folder-shape" aria-hidden="true" ref={shape}>
          {/* The line is lit at the top of the open tab, as a panel's top edge is. */}
          <linearGradient id={lit} gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2={TAB_H}>
            <stop offset="0" style={{ stopColor: 'var(--mat-panel-edge)' }} />
            <stop offset="1" style={{ stopColor: 'var(--mat-panel-line)' }} />
          </linearGradient>
          <path className="kow-folder-base" />
          <path className="kow-folder-fill" stroke={`url(#${lit})`} />
        </svg>
      )}
      {!off && <div role="presentation" onKeyDown={onKeyDown}>
        <div className="kow-folder-tabs" role="tablist" aria-label={label} ref={list}>
          {tabs.map((tab, i) => (
            <button key={tab.id} type="button" role="tab" id={`tab-${tab.id}`} data-tab={tab.id} aria-controls={tabPanelId(tab.id)}
              aria-selected={tab.id === value} data-invalid={tab.invalid || undefined} aria-label={tab.invalid ? `${tab.label}, has an error` : undefined} tabIndex={tab.id === value ? 0 : -1} onClick={() => onChange(tab.id)} onKeyDown={(e) => move(e, i)}>
              {icons && tab.icon && <tab.icon />}
              <span className="kow-folder-label">{tab.label}</span>
              {!!tab.count && <span className="kow-tab-count">{tab.count}</span>}
            </button>
          ))}
        </div>
      </div>}
      <div className={off ? undefined : 'kow-folder-body'}><FolderLabels value={off ? NO_LABELS : tabs.map((t) => t.label)}>{children}</FolderLabels></div>
    </div>
  )
}
