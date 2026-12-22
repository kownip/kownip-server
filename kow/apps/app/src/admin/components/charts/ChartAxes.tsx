import type { ReactNode } from 'react'
import { CHAR_W, MARK, labelStep } from './chartScale'

/** Where the plot sits in its drawing, and the pixel of a value. */
export interface PlotArea { width: number; height: number; left: number; right: number; top: number; plotW: number; plotH: number; labelDrop: number; y: (value: number) => number }

/** The plot area of a chart with a value axis at the left and category labels under it: the axis is as wide as its
    longest label. `compact` leaves less air over and under it. `extraTop` adds room over the marks, for what is drawn above them. */
export function plotArea({ width, height, axis, labels, right, compact, extraTop = 0 }: { width: number; height: number; axis: number[]; labels: string[]; right: number; compact?: boolean; extraTop?: number }): PlotArea {
  const air = compact ? MARK.compact : MARK
  const top = air.top + extraTop
  const left = Math.max(...labels.map((t) => t.length)) * CHAR_W + MARK.axisGap
  const plotW = Math.max(1, width - left - right)
  const plotH = Math.max(1, height - top - air.bottom)
  const max = axis.at(-1) || 1
  return { width, height, left, right, top, plotW, plotH, labelDrop: air.labelDrop, y: (v) => top + plotH - (v / max) * plotH }
}

/** The grid: a hairline and a label per round value, the baseline a little stronger. */
export function ValueAxis({ area, axis, labels }: { area: PlotArea; axis: number[]; labels: string[] }) {
  return axis.map((t, i) => (
    <g key={t}>
      <line className={i === 0 ? 'chart-base' : 'chart-grid'} x1={area.left} x2={area.width - area.right} y1={area.y(t)} y2={area.y(t)} />
      <text className="chart-tick" x={area.left - MARK.axisGap / 2} y={area.y(t)} dy="0.32em" textAnchor="end">{labels[i]}</text>
    </g>
  ))
}

/** The labels under the plot, every `step`th of them, as many as fit without touching. The first and the last stay
    inside the drawing, which moves them towards their neighbours, so the step is checked where the labels really are. */
export function CategoryAxis({ area, items, at }: { area: PlotArea; items: { key: string; label: string }[]; at: (index: number) => number }): ReactNode {
  const half = (i: number) => ((items[i]?.label.length ?? 0) * CHAR_W) / 2
  const x = (i: number) => Math.min(area.width - area.right - half(i), Math.max(area.left + half(i), at(i)))
  const everyNth = (step: number) => Array.from({ length: Math.ceil(items.length / step) }, (_, n) => n * step)
  const clear = (shown: number[]) => shown.every((i, n) => n === 0 || x(i) - half(i) - (x(shown[n - 1]!) + half(shown[n - 1]!)) >= MARK.labelGap)
  let step = labelStep(items.length, area.plotW)
  while (!clear(everyNth(step))) step += 1
  return everyNth(step).map((i) => <text key={items[i]!.key} className="chart-tick" x={x(i)} y={area.height - area.labelDrop} textAnchor="middle">{items[i]!.label}</text>)
}
