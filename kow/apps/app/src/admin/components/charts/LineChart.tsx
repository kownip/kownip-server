import { useId, type ReactNode } from 'react'
import { CategoryAxis, ValueAxis, plotArea } from './ChartAxes'
import { ChartFrame, ChartTip, Plot, pointerIn, tipText, usePlotFocus, usePlotSize, type ChartSeries, type TipRow } from './ChartFrame'
import { MARK, niceTicks, tickCount, type Ticks } from './chartScale'

/** One point on the lines: its short label under the axis, its full name in the tooltip and the table, and a value
    per series. */
export interface LinePoint { key: string; label: string; long: string; values: number[] }

/** Room at the right for the last point's dot and its ring. */
const RIGHT = MARK.dot * 2

/** Lines over time, one per series (at most two), with a faint wash under a single line. A hairline follows the pointer
    to the nearest point, and the tooltip lists every series there. `compact` is for a small box such as a widget: see
    ChartFrame. */
export function LineChart({ label, category, series, points, format, tick = format, ticks = niceTicks, empty, controls, compact }: {
  label: string
  category: string
  series: ChartSeries[]
  points: LinePoint[]
  format: (value: number) => string
  tick?: (value: number) => string
  ticks?: Ticks
  empty: string
  controls?: ReactNode
  compact?: boolean
}) {
  const wash = useId()
  const { box, width, height } = usePlotSize()
  const focus = usePlotFocus(points.length)
  const axis = ticks(Math.max(0, ...points.flatMap((p) => p.values)), tickCount(height, compact))
  const tickLabels = axis.map(tick)
  const area = plotArea({ width, height, axis, labels: tickLabels, right: RIGHT, compact })
  const { left, plotW, plotH, top, y } = area
  const gap = points.length > 1 ? plotW / (points.length - 1) : 0
  const x = (i: number) => (points.length > 1 ? left + i * gap : left + plotW / 2)

  const rowsOf = (p: LinePoint): TipRow[] => series.map((s, i) => ({ name: s.name, value: format(p.values[i] ?? 0), color: s.color }))
  const active = focus.active === undefined ? undefined : points[focus.active]
  const table = {
    head: [category, ...series.map((s) => s.name)],
    rows: points.map((p) => ({ key: p.key, cells: [p.long, ...series.map((_, i) => format(p.values[i] ?? 0))] })),
  }
  const nothing = points.every((p) => p.values.every((v) => v === 0))
  const lastIndex = points.length - 1

  return (
    <ChartFrame label={label} series={series} keys="line" controls={controls} compact={compact} table={table} empty={nothing ? empty : undefined}>
      <Plot
        label={label}
        category={category.toLowerCase()}
        box={box}
        focus={focus}
        live={active ? tipText(active.long, rowsOf(active)) : undefined}
        onPointer={(e) => {
          const px = pointerIn(e).x
          if (points.length === 0 || px < left - gap / 2) return undefined
          return points.length > 1 ? Math.round((px - left) / gap) : 0
        }}
      >
        <svg width={width} height={height} aria-hidden="true">
          <ValueAxis area={area} axis={axis} labels={tickLabels} />
          {active && <line className="chart-cross" x1={x(focus.active ?? 0)} x2={x(focus.active ?? 0)} y1={top} y2={top + plotH} />}
          {series.map((s, si) => {
            const line = points.map((p, i) => `${i === 0 ? 'M' : 'L'}${x(i)},${y(p.values[si] ?? 0)}`).join('')
            return (
              <g key={s.id} className="chart-series" data-c={s.color}>
                {series.length === 1 && points.length > 1 && (
                  <>
                    <linearGradient id={wash} x1="0" y1="0" x2="0" y2="1">
                      <stop className="chart-wash-top" offset="0" />
                      <stop className="chart-wash-end" offset="1" />
                    </linearGradient>
                    <path fill={`url(#${wash})`} d={`${line}L${x(lastIndex)},${y(0)}L${x(0)},${y(0)}Z`} />
                  </>
                )}
                <path className="chart-line" d={line} />
                {[lastIndex, ...(focus.active !== undefined && focus.active !== lastIndex ? [focus.active] : [])].map((i) => {
                  const p = points[i]
                  return p ? <circle key={i} className="chart-dot" cx={x(i)} cy={y(p.values[si] ?? 0)} r={MARK.dot} /> : null
                })}
              </g>
            )
          })}
          <CategoryAxis area={area} items={points} at={x} />
        </svg>
        {active && <ChartTip x={x(focus.active ?? 0)} width={width} title={active.long} rows={rowsOf(active)} />}
      </Plot>
    </ChartFrame>
  )
}
