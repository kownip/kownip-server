/* The numbers and the arithmetic the charts share: the sizes of the marks, a value axis with round ticks, and which
   category labels fit along the bottom. */

/** The sizes the SVG is drawn with, in pixels. `radius`, `gap` and `line` repeat `--radius-mark`, `--chart-gap` and
    `--chart-line-w`, because a path needs numbers; a test keeps them equal. */
export const MARK = {
  /** A column's rounded top. */
  radius: 4,
  /** Between two touching marks. */
  gap: 2,
  line: 2,
  /** The widest a column gets: a thin mark, the rest of its slot is air. */
  column: 24,
  /** The narrowest slot that still keeps two columns apart. In a narrower one the columns touch. */
  slot: 4,
  dot: 4,
  /** Over the plot, so the top label and a dot at the top are not cut. */
  top: 10,
  /** Under the plot: the category labels, and how far their baseline is from the bottom. */
  bottom: 22,
  labelDrop: 6,
  /** The same three in a compact chart: just the labels and the dot, so the marks get the height. */
  compact: { top: 6, bottom: 16, labelDrop: 3 },
  /** Room for the labels of the value axis beside their text. */
  axisGap: 16,
  /** The least air between two category labels. */
  labelGap: 8,
  /** The mark of failed work over a column: its half height and the room it takes. */
  failed: 4,
  failedRoom: 12,
} as const

/** The width of one character of an axis label (`--fs-2xs`, Inter with digits of one width). */
export const CHAR_W = 6.5

/** The height one step of the value axis needs, so a small chart gets few labels. */
const TICK_H = 32

/** How many steps the value axis of a plot this tall gets: 4 at the usual height, 3 in a widget, 2 at least. */
export function tickCount(height: number, compact = false): number {
  const { top, bottom } = compact ? MARK.compact : MARK
  return Math.max(2, Math.min(4, Math.floor((height - top - bottom) / TICK_H)))
}

export type Ticks = (max: number, count?: number) => number[]

/** Round tick values from 0 up to at least `max`: steps of 1, 2 or 5 times a power of ten, about `count` of them. The
    last tick is the top of the axis. With `max` 0 the axis is 0 to 1, so a flat chart still has a scale. */
export function niceTicks(max: number, count = 4): number[] {
  if (!(max > 0)) return [0, 1]
  const raw = max / count
  const power = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw) ?? 10 * power
  const ticks: number[] = []
  for (let v = 0; v < max + step / 2; v += step) ticks.push(v)
  if ((ticks.at(-1) ?? 0) < max) ticks.push(ticks.length * step)
  return ticks
}

/** Round ticks for a duration in milliseconds, on whole hours (or whole minutes under two hours). */
export function durationTicks(maxMs: number, count = 4): number[] {
  const unit = maxMs >= 2 * 3_600_000 ? 3_600_000 : 60_000
  return niceTicks(maxMs / unit, count).map((t) => t * unit)
}

/** Round ticks for bytes or bytes per second, in powers of 1024 (1 GB, 2 GB, …), so the labels that formatBytes writes
    are round too. */
export function byteTicks(max: number, count?: number): number[] {
  const unit = 1024 ** Math.max(0, Math.floor(Math.log(Math.max(1, max)) / Math.log(1024)))
  return niceTicks(max / unit, count).map((t) => t * unit)
}

/** Which of `n` categories get a label along an axis `width` pixels wide, so the labels do not touch: every `step`th,
    counted from the first. */
export function labelStep(n: number, width: number, minGap = 72): number {
  if (n <= 1) return 1
  const fits = Math.max(2, Math.floor(width / minGap))
  return Math.max(1, Math.ceil(n / fits))
}

/** A column's outline: square at the baseline, its top corners rounded by up to `radius`. */
export function columnPath(x: number, y: number, w: number, h: number, radius: number = MARK.radius): string {
  if (h <= 0 || w <= 0) return ''
  const r = Math.min(radius, w / 2, h)
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`
}
