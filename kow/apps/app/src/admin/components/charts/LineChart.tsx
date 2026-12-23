import { useId, type ReactNode } from 'react'
import { CategoryAxis, ValueAxis, plotArea } from './ChartAxes'
import { ChartFrame, ChartTip, NO_RECORD, Plot, pointerIn, tipText, usePlotFocus, usePlotSize, type ChartSeries, type TipRow } from './ChartFrame'
import { MARK, niceTicks, tickCount, type Ticks } from './chartScale'

/** One point on the lines: its short label under the axis, its full name in the tooltip and the table, and a value
    per series. `values` is null when there is no record: the point keeps its place, and the line breaks there. */
export interface LinePoint { key: string; label: string; long: string; values: number[] | null }

/** A point that has a record: its index on the axis and its values. */
interface Recorded { i: number; values: number[] }

/** The recorded points, cut into runs of direct neighbours. Each run is one unbroken piece of the line. */
function runsOf(points: LinePoint[]): Recorded[][] {
  const runs: Recorded[][] = []
  points.forEach(({ values }, i) => {
    if (!values) return
    const run = runs.at(-1)
    if (run?.at(-1)?.i === i - 1) run.push({ i, values })
    else runs.push([{ i, values }])
  })
  return runs
}

/** Room at the right for the last point's dot and its ring. */
const RIGHT = MARK.dot * 2

/** Lines over time, one per series (at most two), with a faint wash under a single line. A hairline follows the pointer
    to the nearest point, and the tooltip lists every series there. A dot marks the last recorded point, and a recorded
    point with no recorded neighbour, which has no line to show it. `compact` is for a small box such as a widget: see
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
  const axis = ticks(Math.max(0, ...points.flatMap((p) => p.values ?? [])), tickCount(height, compact))
  const tickLabels = axis.map(tick)
  const area = plotArea({ width, height, axis, labels: tickLabels, right: RIGHT, compact })
  const { left, plotW, plotH, top, y } = area
  const gap = points.length > 1 ? plotW / (points.length - 1) : 0
  const x = (i: number) => (points.length > 1 ? left + i * gap : left + plotW / 2)

  const rowsOf = ({ values }: LinePoint): TipRow[] | null => values && series.map((s, i) => ({ name: s.name, value: format(values[i] ?? 0), color: s.color }))
  const active = focus.active === undefined ? undefined : points[focus.active]
  const table = {
    head: [category, ...series.map((s) => s.name)],
    rows: points.map((p) => ({ key: p.key, cells: [p.long, ...series.map((_, i) => (p.values ? format(p.values[i] ?? 0) : NO_RECORD))] })),
  }
  const runs = runsOf(points)
  const nothing = runs.flat().every((p) => p.values.every((v) => v === 0))
  const last = runs.at(-1)?.at(-1)
  const dots = runs.flatMap((run) => run.filter((p) => run.length === 1 || p === last || p.i === focus.active))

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
            const lines = runs.map((run) => run.map((p, n) => `${n === 0 ? 'M' : 'L'}${x(p.i)},${y(p.values[si] ?? 0)}`).join(''))
            const under = runs.map((run, r) => `${lines[r]}L${x(run.at(-1)!.i)},${y(0)}L${x(run[0]!.i)},${y(0)}Z`)
            return (
              <g key={s.id} className="chart-series" data-c={s.color}>
                {series.length === 1 && points.length > 1 && (
                  <>
                    <linearGradient id={wash} x1="0" y1="0" x2="0" y2="1">
                      <stop className="chart-wash-top" offset="0" />
                      <stop className="chart-wash-end" offset="1" />
                    </linearGradient>
                    <path fill={`url(#${wash})`} d={under.join('')} />
                  </>
                )}
                <path className="chart-line" d={lines.join('')} />
                {dots.map((p) => <circle key={p.i} className="chart-dot" cx={x(p.i)} cy={y(p.values[si] ?? 0)} r={MARK.dot} />)}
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
