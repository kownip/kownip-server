import { type ReactNode } from 'react'
import { CategoryAxis, ValueAxis, plotArea } from './ChartAxes'
import { ChartFrame, ChartTip, NO_RECORD, Plot, pointerIn, tipText, usePlotFocus, usePlotSize, type ChartSeries, type TipRow } from './ChartFrame'
import { MARK, columnPath, niceTicks, tickCount, type Ticks } from './chartScale'

/** One column: its short label under the axis, its full name in the tooltip and the table, a value per series, and
    lines that only the tooltip and the table show (figures in another unit). `failed` counts what went wrong in it: a
    mark over the column, not a part of its height or its total. `values` is null when there is no record: the column keeps
    its place, and nothing is drawn there. */
export interface Column { key: string; label: string; long: string; values: number[] | null; failed?: number; extra?: TipRow[] }

const FAILED: ChartSeries = { id: 'failed', name: 'Failed', color: 'failed' }

/** Room at the right of the last column. */
const RIGHT = 4

/** Columns over time, stacked when there are two series or more. Each column grows from one baseline, square there and
    rounded at its top. `format` writes a value in words (tooltip, table); `tick` writes the axis labels, from `ticks`
    (round values up to the largest column). `compact` is for a small box such as a widget: see ChartFrame. */
export function ColumnChart({ label, category, series, columns, format, tick = format, ticks = niceTicks, empty, controls, compact }: {
  label: string
  /** One category in the singular, capitalised: "Day", "Week". The table's first header; lower-cased for the keys hint. */
  category: string
  series: ChartSeries[]
  columns: Column[]
  format: (value: number) => string
  tick?: (value: number) => string
  ticks?: Ticks
  /** Said in place of the drawing when every recorded value is 0. */
  empty: string
  controls?: ReactNode
  compact?: boolean
}) {
  const { box, width, height } = usePlotSize()
  const focus = usePlotFocus(columns.length)
  const totals = columns.map((c) => c.values?.reduce((a, b) => a + b, 0) ?? 0)
  const stacked = series.length > 1
  const failures = columns.some((c) => (c.failed ?? 0) > 0)
  const axis = ticks(Math.max(0, ...totals), tickCount(height, compact))
  const tickLabels = axis.map(tick)
  const area = plotArea({ width, height, axis, labels: tickLabels, right: RIGHT, compact, extraTop: failures ? MARK.failedRoom : 0 })
  const { left, plotW, plotH, top, y } = area
  const band = plotW / Math.max(1, columns.length)
  const dense = band < MARK.slot
  const seam = dense ? 0 : MARK.gap / 2
  const barW = dense ? band : Math.min(MARK.column, band - Math.min(MARK.gap * 3, band * 0.3))
  const middle = (i: number) => left + i * band + band / 2

  const tipRows = ({ values, ...c }: Column, total: number): TipRow[] | null => values && [
    ...series.map((s, i) => ({ name: s.name, value: format(values[i] ?? 0), color: s.color })),
    ...(stacked ? [{ name: 'Total', value: format(total) }] : []),
    ...(failures ? [{ name: FAILED.name, value: format(c.failed ?? 0), color: FAILED.color }] : []),
    ...(c.extra ?? []),
  ]
  const active = focus.active === undefined ? undefined : columns[focus.active]
  const activeRows = active ? tipRows(active, totals[focus.active ?? 0] ?? 0) : null

  // The lines only the tooltip shows become columns of the table, in the order they first appear.
  const extras = [...new Set(columns.flatMap((c) => (c.extra ?? []).map((e) => e.name)))]
  const figures = [...series.map((s) => s.name), ...(stacked ? ['Total'] : []), ...(failures ? [FAILED.name] : []), ...extras]
  const table = {
    head: [category, ...figures],
    rows: columns.map(({ values, ...c }, i) => ({
      key: c.key,
      cells: [
        c.long,
        ...(values
          ? [
              ...series.map((_, s) => format(values[s] ?? 0)),
              ...(stacked ? [format(totals[i] ?? 0)] : []),
              ...(failures ? [format(c.failed ?? 0)] : []),
              ...extras.map((name) => c.extra?.find((e) => e.name === name)?.value ?? '—'),
            ]
          : figures.map(() => NO_RECORD)),
      ],
    })),
  }
  const nothing = totals.every((t) => t === 0) && !failures

  return (
    <ChartFrame label={label} series={failures ? [...series, FAILED] : series} controls={controls} compact={compact} table={table} empty={nothing ? empty : undefined}>
      <Plot
        label={label}
        category={category.toLowerCase()}
        box={box}
        focus={focus}
        live={active ? tipText(active.long, activeRows) : undefined}
        onPointer={(e) => {
          const { x } = pointerIn(e)
          return x < left ? undefined : Math.floor((x - left) / band)
        }}
      >
        <svg width={width} height={height} aria-hidden="true">
          <ValueAxis area={area} axis={axis} labels={tickLabels} />
          {focus.active !== undefined && <rect className="chart-band" x={left + focus.active * band} y={top} width={band} height={plotH} />}
          <g className="chart-cols" data-dense={dense || undefined}>
            {columns.map((c, i) => {
              const x = left + i * band + (band - barW) / 2
              let base = 0
              const parts = series.map((s, si) => {
                const v = c.values?.[si] ?? 0
                const from = base
                base += v
                return { s, v, from, to: base }
              }).filter((p) => p.v > 0)
              return (
                <g key={c.key}>
                  {parts.map((p, pi) => {
                    const last = pi === parts.length - 1
                    const y0 = y(p.from) - (pi > 0 ? seam : 0)
                    const y1 = y(p.to) + (last ? 0 : seam)
                    const h = Math.max(last ? 1 : 0, y0 - y1)
                    return last
                      ? <path key={p.s.id} data-c={p.s.color} d={columnPath(x, y0 - h, barW, h, dense ? 0 : undefined)} />
                      : <rect key={p.s.id} data-c={p.s.color} x={x} y={y1} width={barW} height={h} />
                  })}
                </g>
              )
            })}
          </g>
          {failures && columns.map((c, i) => (c.failed ?? 0) > 0 && (
            <path key={c.key} className="chart-failed" data-c={FAILED.color} d={diamond(middle(i), y(totals[i] ?? 0) - MARK.failedRoom / 2 - MARK.gap, MARK.failed)} />
          ))}
          <CategoryAxis area={area} items={columns} at={middle} />
        </svg>
        {active && focus.active !== undefined && (
          <ChartTip x={middle(focus.active)} width={width} title={active.long} rows={activeRows} />
        )}
      </Plot>
    </ChartFrame>
  )
}

/** A diamond around a point: the shape says "failed" to a person who does not see its colour. */
const diamond = (x: number, y: number, r: number) => `M${x},${y - r}L${x + r},${y}L${x},${y + r}L${x - r},${y}Z`
