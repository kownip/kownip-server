import { useLayoutEffect, useState, type KeyboardEvent, type PointerEvent, type ReactNode, type Ref } from 'react'
import { ChevronIcon } from '@kow/shared'
import type { ChartColor } from './chartColors'
import './Charts.css'

/* The parts every chart shares: the figure with its legend and its table, the tooltip, the plot's size, and how a
   pointer or the keyboard picks a value. The charts themselves (ColumnChart, LineChart, Heatmap) only draw. */

export interface ChartSeries { id: string; name: string; color: ChartColor }

/** A line of the tooltip: a value, and the series it belongs to (with its colour key) or a plain name. */
export interface TipRow { name: string; value: string; color?: ChartColor }

/** What the tooltip, the live line and the table say for a category with no record (`values: null`). It is unknown, so it is
    never written as 0. */
export const NO_RECORD = 'No record'

/** The table a chart can be read as: a header row and one row per category, every cell already in words. */
export interface ChartTable { head: string[]; rows: { key: string; cells: string[] }[] }

/** The size of the plot box. CSS gives it its height (`--chart-h`) and the panel its width; the drawing follows both.
    Without a layout (tests) it is a plain 640 by 200. `box` is the plot's ref: a chart with nothing to draw has no plot,
    so the measuring follows the element and not the chart. */
export function usePlotSize(): { box: (el: HTMLElement | null) => void; width: number; height: number } {
  const [el, box] = useState<HTMLElement | null>(null)
  const [size, setSize] = useState({ width: 640, height: 200 })
  useLayoutEffect(() => {
    if (!el) return
    const measure = () => {
      const width = Math.round(el.clientWidth)
      const height = Math.round(el.clientHeight)
      if (width > 0 && height > 0) setSize((s) => (s.width === width && s.height === height ? s : { width, height }))
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [el])
  return { box, ...size }
}

/** Which value is picked, and how: by a pointer over the plot, or by the arrow keys while the plot has the focus.
    `columns` makes it a grid (the heatmap): up and down move by a row. A value picked by the keyboard is also read out. */
export function usePlotFocus(count: number, columns?: number) {
  const [active, setActive] = useState<number>()
  const [keyboard, setKeyboard] = useState(false)
  const pick = (index: number | undefined, byKeys: boolean) => {
    setKeyboard(byKeys)
    setActive(index === undefined || count === 0 ? undefined : Math.max(0, Math.min(count - 1, index)))
  }
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (count === 0) return
    const at = active ?? -1
    const row = columns ?? count
    const moves: Record<string, number> = {
      ArrowRight: at + 1,
      ArrowLeft: at < 0 ? count - 1 : at - 1,
      Home: columns ? at - (at % columns) : 0,
      End: columns ? at - (at % columns) + columns - 1 : count - 1,
      ...(columns ? { ArrowDown: at < 0 ? 0 : at + row, ArrowUp: at < 0 ? 0 : at - row } : {}),
    }
    if (event.key === 'Escape') {
      if (active !== undefined) { event.preventDefault(); pick(undefined, true) }
      return
    }
    const to = moves[event.key]
    if (to === undefined || to < 0 || to >= count) return
    event.preventDefault()
    pick(to, true)
  }
  return {
    active,
    keyboard,
    pick,
    keys: { onKeyDown, onBlur: () => pick(undefined, false) },
  }
}

/** The pointer's position in the plot box, for a chart to turn into a category. */
export function pointerIn(event: PointerEvent<HTMLElement>): { x: number; y: number } {
  const box = event.currentTarget.getBoundingClientRect()
  return { x: event.clientX - box.left, y: event.clientY - box.top }
}

/** The tooltip of the picked value: the category over its values. It sits beside `x`, on the side with more room, so
    it never covers the mark it describes. It repeats what the table holds, so it is hidden from screen readers; the
    keyboard's pick is read out by the plot's live line instead. `rows` is null for a category with no record. */
export function ChartTip({ x, width, side, title, rows }: { title: string; rows: TipRow[] | null } & (
  | { x: number; width: number; side?: undefined }
  /** Inside a positioned mark (a heatmap cell): beside it, at that side. */
  | { side: 'left' | 'right'; x?: undefined; width?: undefined }
)) {
  const style = x === undefined || width === undefined ? undefined : x > width / 2 ? { right: Math.max(0, width - x + 12) } : { left: Math.max(0, x + 12) }
  return (
    <div className="chart-tip" data-material="tip" data-side={side} aria-hidden="true" style={style}>
      <span className="chart-tip-title">{title}</span>
      {rows === null && <span className="chart-tip-row">{NO_RECORD}</span>}
      {rows?.map((row) => (
        <span key={row.name} className="chart-tip-row">
          <span className="chart-tip-value">{row.value}</span>
          {row.color && <ChartKey color={row.color} />}
          <span className="chart-tip-name">{row.name}</span>
        </span>
      ))}
    </div>
  )
}

/** The tooltip's words for the live line: "Mon, Dec 1: 12 movies, 4 episodes", "Tue, Dec 2: No record". */
export const tipText = (title: string, rows: TipRow[] | null) => `${title}: ${rows?.map((r) => `${r.name} ${r.value}`).join(', ') ?? NO_RECORD}`

/** The box the drawing goes in. It takes the focus, so the arrow keys can read the values one by one. */
export function Plot({ label, category, box, focus, live, onPointer, children }: {
  label: string
  /** What one step of the arrow keys moves over, in the singular: "day", "hour". */
  category: string
  box: Ref<HTMLDivElement>
  focus: ReturnType<typeof usePlotFocus>
  /** What the picked value says, for the live line. */
  live: string | undefined
  /** The category under the pointer, or undefined off the marks. */
  onPointer: (event: PointerEvent<HTMLDivElement>) => number | undefined
  children: ReactNode
}) {
  return (
    <div
      ref={box}
      className="chart-plot"
      role="group"
      // eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- the plot takes the focus so the arrow keys can read its values
      tabIndex={0}
      aria-label={`${label}. The arrow keys read each ${category}.`}
      onPointerMove={(e) => focus.pick(onPointer(e), false)}
      onPointerDown={(e) => focus.pick(onPointer(e), false)}
      onPointerLeave={() => { if (!focus.keyboard) focus.pick(undefined, false) }}
      {...focus.keys}
    >
      {children}
      <p className="chart-sr" aria-live="polite">{focus.keyboard && live ? live : ''}</p>
    </div>
  )
}

/** The colour key of a series: a small square, a short line for a line chart, a diamond for failed work. Decoration: the
    name beside it says what it is. */
export function ChartKey({ color }: { color: ChartColor }) {
  return <i className="chart-swatch" data-c={color} aria-hidden="true" />
}

/** A chart as a figure: its controls and legend over the drawing, and under it the same numbers as a table. The legend
    shows for two series or more; one series is named by the section it sits in. `empty` replaces the drawing when the
    range has nothing to draw. `compact` is for a small box such as a widget: the drawing fills the height it is given
    (`--chart-h-min` at least) with few axis labels, and the legend and the table are there for screen readers only, so
    the tooltip and the arrow keys name the series. `keys` is the shape of the legend's colour keys. */
export function ChartFrame({ label, series, controls, table, empty, className, compact, keys, children }: {
  label: string
  series?: ChartSeries[]
  controls?: ReactNode
  table: ChartTable
  empty?: string
  className?: string
  compact?: boolean
  keys?: 'line'
  children: ReactNode
}) {
  const legend = series && series.length > 1 ? series : undefined
  return (
    <figure className={className ? `chart ${className}` : 'chart'} aria-label={label} data-compact={compact || undefined} data-keys={keys}>
      {(controls || legend) && (
        <div className={controls || !compact ? 'chart-head' : 'chart-sr'}>
          {controls && <div className="chart-controls">{controls}</div>}
          {legend && (
            <ul className={compact ? 'chart-sr' : 'chart-legend'} aria-label="Legend">
              {legend.map((s) => (
                <li key={s.id}><ChartKey color={s.color} />{s.name}</li>
              ))}
            </ul>
          )}
        </div>
      )}
      {empty ? <p className="chart-empty">{empty}</p> : children}
      {!empty && (compact ? <div className="chart-sr"><NumbersTable label={label} table={table} /></div> : <ChartTableView label={label} table={table} />)}
    </figure>
  )
}

/** The numbers behind a chart, folded under it. */
function ChartTableView({ label, table }: { label: string; table: ChartTable }) {
  return (
    <details className="chart-table">
      <summary><ChevronIcon />Show the numbers</summary>
      {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- a scrolling region must be reachable by keyboard */}
      <div className="chart-table-scroll" tabIndex={0} role="region" aria-label={`${label}, as a table`}>
        <NumbersTable label={label} table={table} />
      </div>
    </details>
  )
}

function NumbersTable({ label, table }: { label: string; table: ChartTable }) {
  return (
    <table>
      <caption className="chart-sr">{label}</caption>
      <thead>
        <tr>{table.head.map((h, i) => <th key={h} scope="col" data-num={i > 0 || undefined}>{h}</th>)}</tr>
      </thead>
      <tbody>
        {table.rows.map((row) => (
          <tr key={row.key}>
            {row.cells.map((cell, i) => (i === 0 ? <th key={i} scope="row">{cell}</th> : <td key={i}>{cell}</td>))}
          </tr>
        ))}
      </tbody>
    </table>
  )
}
