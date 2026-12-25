/* The figures of the dashboard's charts and lists: the ranges of its widgets, the metrics history cut into slots, and how
   a rate, a stream and a watched title are written. */
import type { Dashboard as DashboardData, LibraryCounts } from '../../api/queries/jobs'
import type { Library } from '../../api/queries/libraries'
import type { MetricsHistory, MetricsSample } from '../../api/queries/metrics'
import { clock as clockOf, hourLabel, weekday } from '../../dates'

/** The ranges of the playback and egress widgets. The first two read the metrics history (the last 24 hours at most); the
    others read the daily record of the insights. */
export const LIVE_RANGES = ['1h', '24h', '7d', '30d'] as const
export type LiveRange = (typeof LIVE_RANGES)[number]
export const LIVE_LABEL: Record<LiveRange, string> = { '1h': '1h', '24h': '24h', '7d': '7d', '30d': '30d' }
/** The range as the widget's title says it: "Egress · last 24 h". */
export const LIVE_TITLE: Record<LiveRange, string> = { '1h': 'last hour', '24h': 'last 24 h', '7d': 'last 7 d', '30d': 'last 30 d' }

/** The ranges of the rankings (top titles, most active people), which read the insights. */
export const RANK_RANGES = ['7d', '30d', '90d', '1y', 'all'] as const
export type RankRange = (typeof RANK_RANGES)[number]
export const RANK_LABEL: Record<RankRange, string> = { '7d': '7d', '30d': '30d', '90d': '90d', '1y': '1y', all: 'All' }
export const RANK_TITLE: Record<RankRange, string> = { '7d': 'last 7 d', '30d': 'last 30 d', '90d': 'last 90 d', '1y': 'last year', all: 'all time' }
/** The range inside a sentence: "Nobody played a title in the last 7 days." */
export const RANK_SENTENCE: Record<RankRange, string> = {
  '7d': 'the last 7 days', '30d': 'the last 30 days', '90d': 'the last 90 days', '1y': 'the last year', all: 'the recorded history',
}

const trim = (v: number) => (v < 10 ? Number(v.toFixed(1)) : Math.round(v)).toLocaleString()

/** Megabits per second, from the bytes per second the metrics count. */
export const megabits = (bytesPerS: number) => (bytesPerS * 8) / 1e6

/** A send speed in bits, as network speeds are written: "227 Mbps". Zero is "0 Mbps". */
export function formatRate(bytesPerS: number): string {
  const bits = bytesPerS * 8
  if (bits >= 1e9) return `${trim(bits / 1e9)} Gbps`
  if (bits >= 1e6 || bits === 0) return `${trim(bits / 1e6)} Mbps`
  if (bits >= 1e3) return `${Math.round(bits / 1e3).toLocaleString()} kbps`
  return `${Math.round(bits)} bps`
}

/** A value of the egress chart, which is drawn in Mbps, in the unit that fits it: "227 Mbps", "122 kbps". */
export const formatMbps = (mbps: number) => formatRate((mbps * 1e6) / 8)
/** An axis label of the egress chart: the number alone, the card's title gives the unit. */
export const mbpsTick = (mbps: number) => String(Number(mbps.toFixed(2)))

/** One slot of the metrics history: `per` samples in a row, with the time the slot covers. A `null` sample is a bucket the
    sampler missed (it is not running, or the reading failed, or the server was not up yet). */
export interface Slot { start: Date; end: Date; samples: (MetricsSample | null)[] }

/** The history cut into slots of `per` samples. A missing sample has no time, so every time is counted back from the last
    sample that was taken (or from `now` when none was). */
export function slotsOf(history: MetricsHistory, per: number, now: Date): Slot[] {
  const { samples, step_s } = history
  const last = samples.findLastIndex((s) => s !== null)
  const anchor = last >= 0 ? new Date(samples[last]?.time ?? now) : now
  const anchorAt = last >= 0 ? last : samples.length - 1
  const endOf = (i: number) => new Date(anchor.getTime() + (i - anchorAt) * step_s * 1000)
  const slots: Slot[] = []
  for (let i = 0; i < samples.length; i += per) {
    const part = samples.slice(i, i + per)
    const end = endOf(i + part.length - 1)
    slots.push({ start: new Date(end.getTime() - part.length * step_s * 1000), end, samples: part })
  }
  return slots
}

/** The most streams open at once in a slot, and how many of them transcoded. A sample is the average of its bucket, so a
    fraction means a session was open for part of it: it counts as one. */
export function peakStreams(slot: Slot): { direct: number; transcode: number } {
  let streams = 0
  let transcode = 0
  for (const s of slot.samples) {
    streams = Math.max(streams, Math.ceil(s?.streams ?? 0))
    transcode = Math.max(transcode, Math.ceil(s?.transcodes ?? 0))
  }
  return { direct: Math.max(0, streams - transcode), transcode }
}

/** The mean send speed of a slot, in bytes per second. A missing sample counts as 0. */
export const meanBytesPerS = (slot: Slot) =>
  slot.samples.length === 0 ? 0 : slot.samples.reduce((n, s) => n + (s?.net.out_bytes_per_s ?? 0), 0) / slot.samples.length

/** A history as the shape beside a figure: the most streams open at once, or the mean send speed, per slot of `per` samples. */
export const streamShape = (history: MetricsHistory, per: number, now: Date) => slotsOf(history, per, now).map((s) => { const p = peakStreams(s); return p.direct + p.transcode })
export const egressShape = (history: MetricsHistory, per: number, now: Date) => slotsOf(history, per, now).map(meanBytesPerS)

/** What a history sent in all, in bytes, and its fastest bucket, in bytes per second. */
export function egressOf(history: MetricsHistory): { bytes: number; peak: number } {
  let bytes = 0
  let peak = 0
  for (const s of history.samples) {
    if (!s) continue
    bytes += s.net.out_bytes_per_s * history.step_s
    peak = Math.max(peak, s.net.out_bytes_per_s)
  }
  return { bytes, peak }
}

/** The send speed now: the newest sample taken, in bytes per second, or undefined when none was taken. */
export const egressNow = (history: MetricsHistory): number | undefined => history.samples.findLast((s) => s !== null)?.net.out_bytes_per_s

/** The label under a column: "2 PM", or "2:30 PM" for slots shorter than an hour. */
export const slotLabel = (slot: Slot, minutes: boolean) => (minutes ? clockOf : hourLabel)(slot.start)
/** The slot in the tooltip and the table: "Mon 2:00 PM – 3:00 PM". */
export const slotName = (slot: Slot) =>
  `${weekday(slot.start)} ${clockOf(slot.start)} – ${clockOf(slot.end)}`

/** "Heat (1995)" or "Lost S1E1". */
export function streamTitle(item: NonNullable<DashboardData['streams']>['items'][number]['item']): string {
  if (item.kind === 'movie') return item.year ? `${item.title} (${item.year})` : item.title
  const se = item.season !== undefined && item.episode !== undefined ? ` S${item.season}E${item.episode}` : ''
  return `${item.series_title ?? item.title}${se}`
}

export type Watch = NonNullable<DashboardData['watching']>['items'][number]

/** A position as h:mm:ss or m:ss. */
export function clock(ms: number): string {
  const s = Math.floor(ms / 1000)
  const h = Math.floor(s / 3600)
  const mm = String(Math.floor((s % 3600) / 60)).padStart(h > 0 ? 2 : 1, '0')
  const ss = String(s % 60).padStart(2, '0')
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`
}

/** "Lost S1E1 · Pilot". */
export function episodeTitle(item: Watch['item']): string {
  if (item.kind === 'movie') return item.year ? `${item.title} (${item.year})` : item.title
  const se = item.season !== undefined && item.episode !== undefined ? ` S${item.season}E${item.episode}` : ''
  return `${item.series_title ?? item.title}${se}${item.series_title && item.title ? ` · ${item.title}` : ''}`
}

/** "12 movies · 14 files" or "3 series · 40 episodes · 41 files". */
export function countsLine(kind: Library['kind'], c: LibraryCounts): string {
  const n = (v: number, one: string, many: string) => `${v.toLocaleString()} ${v === 1 ? one : many}`
  return kind === 'movies'
    ? `${n(c.movies, 'movie', 'movies')} · ${n(c.files, 'file', 'files')}`
    : `${c.series.toLocaleString()} series · ${n(c.episodes, 'episode', 'episodes')} · ${n(c.files, 'file', 'files')}`
}
