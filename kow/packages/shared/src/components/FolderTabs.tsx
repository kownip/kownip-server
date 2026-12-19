import { createContext, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { flushSync } from 'react-dom'
import { tabPanelId, type TabItem } from './Tabs'
import './FolderTabs.css'

/** The height of the tab row (`--folder-tab-h` in FolderTabs.css). */
const TAB_H = 48
/** The outer corners (`--radius-panel`). */
const RADIUS = 16
/** The inward curves where the open tab meets the panel. */
const FLARE = 12

/** The width of a closed tab that shows only its icon (`--folder-closed-w`). */
const CLOSED_W = 54
/** Up to this many tabs share the width and show their labels. */
const LABELLED = 3
/** The most tabs a folder holds, when each has an icon. With more, a closed tab is too small for a finger. */
const MOST = 5

/** Whether a phone can draw these tabs as a folder: up to three by their labels, up to five when each has an icon. */
export const folderFits = (tabs: TabItem[]) => tabs.length <= LABELLED || (tabs.length <= MOST && tabs.every((t) => t.icon))

/** The labels of the folder around the content, so a section that repeats one can hide its title (SettingsSection). */
export const FolderLabels = createContext<readonly string[]>([])

/** The outline of a panel `w` by `h` with tab `index` of `count` standing on it, as one closed path. The tabs
    are equal, or with `closed` each tab but the open one has that width. It runs
    on half pixels, so a 1px line is sharp. The first and last tabs share the panel's side, so they curve on one side only. */
export function folderPath(w: number, h: number, count: number, index: number, closed?: number): string {
  const [L, T, R, B, Y] = [0.5, 0.5, w - 0.5, h - 0.5, TAB_H - 0.5]
  const first = index === 0
  const last = index === count - 1
  const x0 = first ? L : (closed ? closed * index : Math.round((w * index) / count)) + 0.5
  const x1 = last ? R : (closed ? w - closed * (count - 1 - index) : Math.round((w * (index + 1)) / count)) - 0.5
  const out = (x: number, y: number) => `A${RADIUS},${RADIUS} 0 0 1 ${x},${y}`
  const inward = (x: number, y: number) => `A${FLARE},${FLARE} 0 0 0 ${x},${y}`
  return [
    `M${L},${B - RADIUS}`,
    first ? '' : `V${Y + RADIUS} ${out(L + RADIUS, Y)} H${x0 - FLARE} ${inward(x0, Y - FLARE)}`,
    `V${T + RADIUS} ${out(x0 + RADIUS, T)} H${x1 - RADIUS} ${out(x1, T + RADIUS)}`,
    last ? '' : `V${Y - FLARE} ${inward(x1 + FLARE, Y)} H${R - RADIUS} ${out(R, Y + RADIUS)}`,
    `V${B - RADIUS} ${out(R - RADIUS, B)} H${L + RADIUS} ${out(L, B - RADIUS)} Z`,
  ].filter(Boolean).join(' ')
}

/** Folder tabs, for a settings page on a phone: the open tab and the panel under it are one shape with one
    outline. The shape is an SVG path, so its curves are smooth at every pixel density, and it has the colours of the
    `panel` material. Only the whole block is measured. Each tab has its own shape, and a new choice fades from one to
    the other: nothing slides.
    More than three tabs show their icons, and only the open one shows its label too (see folderFits).
    The page renders the panel in `children`, with `role="tabpanel"` and `id={tabPanelId(id)}`. Keys are those of `Tabs`:
    arrows, Home and End move the focus; Enter or Space chooses. `onKeyDown` hears the keys that this row does not use. */
export function FolderTabs({ label, tabs, value, onChange, onKeyDown, children }: {
  label: string
  tabs: TabItem[]
  value: string
  onChange: (id: string) => void
  onKeyDown?: (event: KeyboardEvent<HTMLDivElement>) => void
  children: ReactNode
}) {
  const lit = useId()
  const icons = tabs.length > LABELLED
  const block = useRef<HTMLDivElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const [box, setBox] = useState({ w: 0, h: 0 })
  useLayoutEffect(() => {
    const el = block.current!
    const measure = () => setBox((old) => (old.w === el.offsetWidth && old.h === el.offsetHeight ? old : { w: el.offsetWidth, h: el.offsetHeight }))
    measure()
    // The observer runs before the paint. Flushing there keeps the outline on the panel while its height changes.
    const watcher = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(() => flushSync(measure))
    watcher?.observe(el)
    return () => watcher?.disconnect()
  }, [])

  const move = (event: KeyboardEvent<HTMLButtonElement>, at: number) => {
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key]
    const next = to === undefined ? undefined : list.current?.querySelectorAll<HTMLElement>('[role="tab"]')[to]
    if (!next) return
    event.preventDefault()
    next.focus()
  }

  return (
    <div className="kow-folder" data-icons={icons || undefined} ref={block}>
      {box.w > 0 && (
        <svg className="kow-folder-shape" aria-hidden="true">
          {/* The line is lit at the top of the open tab, as a panel's top edge is. */}
          <linearGradient id={lit} gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2={TAB_H}>
            <stop offset="0" style={{ stopColor: 'var(--mat-panel-edge)' }} />
            <stop offset="1" style={{ stopColor: 'var(--mat-panel-line)' }} />
          </linearGradient>
          {tabs.map((tab, i) => {
            const d = folderPath(box.w, box.h, tabs.length, i, icons ? CLOSED_W : undefined)
            return (
              <g key={tab.id} data-open={tab.id === value ? '' : undefined}>
                <path className="kow-folder-base" d={d} />
                <path className="kow-folder-fill" d={d} stroke={`url(#${lit})`} />
              </g>
            )
          })}
        </svg>
      )}
      <div role="presentation" onKeyDown={onKeyDown}>
        <div className="kow-folder-tabs" role="tablist" aria-label={label} ref={list}>
          {tabs.map((tab, i) => (
            <button key={tab.id} type="button" role="tab" id={`tab-${tab.id}`} data-tab={tab.id} aria-controls={tabPanelId(tab.id)}
              aria-selected={tab.id === value} tabIndex={tab.id === value ? 0 : -1} onClick={() => onChange(tab.id)} onKeyDown={(e) => move(e, i)}>
              {icons && tab.icon && <tab.icon />}
              <span className="kow-folder-label">{tab.label}</span>
              {!!tab.count && <span className="kow-tab-count">{tab.count}</span>}
            </button>
          ))}
        </div>
      </div>
      <div className="kow-folder-body"><FolderLabels value={tabs.map((t) => t.label)}>{children}</FolderLabels></div>
    </div>
  )
}
