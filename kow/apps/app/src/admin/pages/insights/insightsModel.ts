/* The Insights page's words and numbers: the ranges, the address, and how a figure, a duration, a share, a bucket and
   a title are written. */
import type { InsightsFilters, InsightsRange, InsightsSort, InsightsTitleRef } from '../../api/queries/insights'

export const RANGES = ['24h', '7d', '30d', '90d', '1y', 'all', 'custom'] as const
export type RangeId = (typeof RANGES)[number]
export const DEFAULT_RANGE = '30d' satisfies RangeId

/** The words on the range presets. */
export const RANGE_LABEL: Record<RangeId, string> = {
  '24h': '24 hours',
  '7d': '7 days',
  '30d': '30 days',
  '90d': '90 days',
  '1y': '1 year',
  all: 'All time',
  custom: 'Custom',
}

/** The words on the range menu and its button. A Custom range shows its days on the button instead. */
export const RANGE_MENU_LABEL: Record<RangeId, string> = {
  '24h': 'Last 24 hours',
  '7d': 'Last 7 days',
  '30d': 'Last 30 days',
  '90d': 'Last 90 days',
  '1y': 'Last 12 months',
  all: 'All time',
  custom: 'Custom range',
}

const DAY_MS = 86_400_000

/** The range in two to four characters, for the phone's range button: "24h", "30d", "1y", "All". A Custom range says how
    many days it holds ("12d"), or the nearest number of years from 1,000 days ("3y"); its dates are in the fields under
    the header. */
export function rangeShort(range: RangeId, fromDay: string, toDay: string): string {
  if (range === 'all') return 'All'
  if (range !== 'custom') return range
  const days = Math.abs(Date.parse(toDay) - Date.parse(fromDay)) / DAY_MS + 1
  return days < 1000 ? `${days}d` : `${Math.round(days / 365)}y`
}

/** Days back from today, today included. "All time" asks for ten years: moss refuses a range longer than 3660 days,
    and the API has no way to ask for the whole history. */
const RANGE_DAYS: Record<Exclude<RangeId, 'custom' | '24h'>, number> = { '7d': 7, '30d': 30, '90d': 90, '1y': 365, all: 3650 }

export const TABS = [
  { id: 'live', label: 'Live' },
  { id: 'playback', label: 'Playback' },
  { id: 'titles', label: 'Titles' },
  { id: 'library', label: 'Library' },
  { id: 'people', label: 'People' },
  { id: 'devices', label: 'Devices' },
  { id: 'bandwidth', label: 'Bandwidth' },
  { id: 'problems', label: 'Problems' },
] as const
export type TabId = (typeof TABS)[number]['id']
export const isTab = (id: string | null): id is TabId => TABS.some((t) => t.id === id)

export const SORTS: InsightsSort[] = ['plays', 'watch', 'viewers']
export const SORT_LABEL: Record<InsightsSort, string> = { plays: 'Plays', watch: 'Watch time', viewers: 'Viewers' }
export const isSort = (s: string | null): s is InsightsSort => SORTS.includes(s as InsightsSort)
export const isRange = (r: string | null): r is RangeId => RANGES.includes(r as RangeId)

/* ---- time zones and days ---- */

/** The browser's IANA time zone: the default zone that cuts the buckets and the hours of the week. */
export function browserZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
  } catch {
    return 'UTC'
  }
}

/** Whether the browser knows this IANA time zone. moss refuses a zone it does not know. */
export function isZone(tz: string | null): tz is string {
  if (!tz) return false
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: tz })
    return true
  } catch {
    return false
  }
}

/** Zones that many servers use, offered after the browser's zone and UTC. */
const COMMON_ZONES = [
  'America/Los_Angeles', 'America/Denver', 'America/Chicago', 'America/New_York', 'America/Toronto', 'America/Mexico_City',
  'America/Sao_Paulo', 'Europe/London', 'Europe/Lisbon', 'Europe/Paris', 'Europe/Berlin', 'Europe/Amsterdam', 'Europe/Madrid',
  'Europe/Rome', 'Europe/Stockholm', 'Europe/Helsinki', 'Europe/Istanbul', 'Europe/Moscow', 'Africa/Lagos', 'Africa/Johannesburg',
  'Asia/Dubai', 'Asia/Kolkata', 'Asia/Bangkok', 'Asia/Ho_Chi_Minh', 'Asia/Shanghai', 'Asia/Singapore', 'Asia/Seoul', 'Asia/Tokyo',
  'Australia/Perth', 'Australia/Sydney', 'Pacific/Auckland', 'Pacific/Honolulu',
]

/** Every zone the browser knows, when it can list them. */
function supportedZones(): string[] {
  const intl = Intl as typeof Intl & { supportedValuesOf?: (key: 'timeZone') => string[] }
  try {
    return intl.supportedValuesOf?.('timeZone') ?? []
  } catch {
    return []
  }
}

/** The zones of the Time zone menu: the common ones (those the browser knows), then every other zone the browser
    lists. The browser's zone and UTC come before them in the menu, so they are left out here. */
export function zoneChoices(browser: string): { common: string[]; other: string[] } {
  const all = supportedZones()
  const known = all.length > 0 ? new Set(all) : undefined
  const common = COMMON_ZONES.filter((z) => z !== browser && (!known || known.has(z)))
  const listed = new Set([browser, 'UTC', ...common])
  return { common, other: all.filter((z) => !listed.has(z)) }
}

/** A zone's name for a person: "America/Los Angeles". */
export const zoneName = (tz: string) => tz.replaceAll('_', ' ')
/** The place of a time zone ("New York" for America/New_York), for a button or a sentence; the menus use `zoneName`. */
export const zonePlace = (tz: string) => zoneName(tz).split('/').pop() ?? tz

type Day = { y: number; m: number; d: number }

const partsCache = new Map<string, Intl.DateTimeFormat>()
function partsIn(tz: string): Intl.DateTimeFormat {
  let f = partsCache.get(tz)
  if (!f) {
    f = new Intl.DateTimeFormat('en-US', { timeZone: tz, year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric', hourCycle: 'h23' })
    partsCache.set(tz, f)
  }
  return f
}

/** The wall clock of an instant in a zone, as the UTC time with the same numbers. */
function wallClock(at: number, tz: string): number {
  const p = Object.fromEntries(partsIn(tz).formatToParts(new Date(at)).map((x) => [x.type, Number(x.value)]))
  return Date.UTC(p.year!, p.month! - 1, p.day!, p.hour!, p.minute!, p.second!)
}

/** The calendar day of an instant in a zone. */
function dayIn(at: Date, tz: string): Day {
  const w = new Date(wallClock(at.getTime(), tz))
  return { y: w.getUTCFullYear(), m: w.getUTCMonth(), d: w.getUTCDate() }
}

/** The instant a calendar day starts in a zone (its midnight). `d` may run past the month; it rolls over. The zone's
    offset is read twice, so a day that starts next to a daylight saving change is right too. */
function midnight({ y, m, d }: Day, tz: string): Date {
  const wall = Date.UTC(y, m, d)
  let at = wall
  for (let i = 0; i < 2; i++) at = wall - (wallClock(at, tz) - at)
  return new Date(at)
}

/** A day as the address and a date field write it: "2026-12-01". */
export function dayText(at: Date, tz: string): string {
  const { y, m, d } = dayIn(at, tz)
  return `${String(y).padStart(4, '0')}-${String(m + 1).padStart(2, '0')}-${String(d).padStart(2, '0')}`
}

/** "2026-12-01" as a day, or null when it is not a real date. */
export function parseDay(text: string | null): Day | null {
  const m = text?.match(/^(\d{4})-(\d{2})-(\d{2})$/)
  if (!m) return null
  const day = { y: Number(m[1]), m: Number(m[2]) - 1, d: Number(m[3]) }
  const check = new Date(Date.UTC(day.y, day.m, day.d))
  return check.getUTCFullYear() === day.y && check.getUTCMonth() === day.m && check.getUTCDate() === day.d ? day : null
}

/* ---- ranges ---- */

const HOUR_MS = 3_600_000

/** The start of a preset range: midnight at the start of the first of its days, in the zone. It changes once a day, so
    the query stays the same while the page is open the same day. */
export function rangeStart(range: Exclude<RangeId, 'custom'>, now: Date, tz = browserZone()): string {
  // The last 24 hours start on the hour, 23 hours before the current one, so the query changes once an hour and moss
  // cuts whole hours.
  if (range === '24h') return new Date(Math.floor(now.getTime() / HOUR_MS) * HOUR_MS - 23 * HOUR_MS).toISOString()
  const today = dayIn(now, tz)
  return midnight({ ...today, d: today.d - (RANGE_DAYS[range] - 1) }, tz).toISOString()
}

/** The first and last day a Custom range opens with: the days of the range chosen before it (30 days after "All
    time"), up to today. */
export function customDefaults(range: RangeId, now: Date, tz: string): { from: string; to: string } {
  const preset = range === 'custom' || range === 'all' ? '30d' : range
  return { from: dayText(new Date(rangeStart(preset, now, tz)), tz), to: dayText(now, tz) }
}

/** A Custom range: from midnight at the start of the first day to the end of the last day, in the zone. When the last
    day has not ended, `to` is left out and moss ends the range now; so the query stays the same while the page is open.
    Days in the wrong order are swapped. */
export function customRange(fromDay: string, toDay: string, now: Date, tz: string): { from: string; to?: string } {
  let first = parseDay(fromDay)
  let last = parseDay(toDay)
  if (!first || !last) return { from: rangeStart('30d', now, tz) }
  if (Date.UTC(first.y, first.m, first.d) > Date.UTC(last.y, last.m, last.d)) [first, last] = [last, first]
  const end = midnight({ ...last, d: last.d + 1 }, tz)
  return { from: midnight(first, tz).toISOString(), ...(end.getTime() < now.getTime() ? { to: end.toISOString() } : {}) }
}

/** The view the filters choose: a preset, or Custom with its first and last day ("2026-12-01"). */
export interface RangeChoice { range: RangeId; from?: string; to?: string }

/** What every call sends for a range, the time zone and the filters. */
export function filtersOf(choice: RangeChoice, now: Date, libraryId: string | null, userId: string | null, tz = browserZone()): InsightsFilters {
  const span = choice.range === 'custom'
    ? customRange(choice.from ?? '', choice.to ?? '', now, tz)
    : { from: rangeStart(choice.range, now, tz) }
  return {
    ...span,
    tz,
    ...(libraryId ? { library_id: libraryId } : {}),
    ...(userId ? { user_id: userId } : {}),
  }
}

/* ---- figures in words ---- */

export const count = (n: number) => n.toLocaleString()

/** "1 play", "2 plays". */
export const plural = (n: number, one: string, many: string) => `${count(n)} ${n === 1 ? one : many}`

/** "3 h 20 min", "45 min", "20 s". Past 100 hours the minutes no longer matter: "1,204 h". */
export function formatDuration(ms: number): string {
  if (ms > 0 && ms < 59_500) return `${Math.max(1, Math.round(ms / 1000))} s`
  const minutes = Math.round(Math.max(0, ms) / 60_000)
  const h = Math.floor(minutes / 60)
  const m = minutes % 60
  if (h === 0) return `${m} min`
  if (h >= 100 || m === 0) return `${h.toLocaleString()} h`
  return `${h} h ${m} min`
}

/** An axis label for a duration: whole hours, or minutes under two hours. */
export function durationTick(ms: number): string {
  if (ms === 0) return '0'
  return ms >= 2 * 3_600_000 || ms % 3_600_000 === 0 ? `${Math.round(ms / 3_600_000).toLocaleString()} h` : `${Math.round(ms / 60_000)} min`
}

/** A share (0 to 1) as a percentage: "42%", "4.5%" under 10%, "Under 1%" for a share that is not 0. */
export function formatShare(share: number): string {
  if (!(share > 0)) return '0%'
  if (share < 0.01) return 'Under 1%'
  const pct = share * 100
  return `${pct < 10 ? (Math.round(pct * 10) / 10).toLocaleString() : Math.round(pct).toLocaleString()}%`
}

/** `part` of `whole` as a percentage, or a dash when the whole is 0 (there is nothing to take a share of). */
export const shareOf = (part: number, whole: number) => (whole > 0 ? formatShare(part / whole) : '—')

/** A compact count for an axis: 1,200 stays as it is; 12,000 is "12K". */
export function countTick(n: number): string {
  if (n >= 10_000) return `${(n / 1000).toLocaleString(undefined, { maximumFractionDigits: 1 })}K`
  return n.toLocaleString()
}

/* ---- dates ---- */

function zoned(tz: string, options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  try {
    return new Intl.DateTimeFormat(undefined, { ...options, timeZone: tz })
  } catch {
    return new Intl.DateTimeFormat(undefined, { ...options, timeZone: 'UTC' })
  }
}

/** A bucket's names: short under the axis ("14:00", "Dec 1", "Dec 2026"), long in the tooltip and the table
    ("Mon, Dec 1, 2026, 14:00–15:00", "Mon, Dec 1, 2026", "Week of Dec 1, 2026", "December 2026"). Cut in the range's
    time zone, as moss cut the bucket. */
export function bucketNames(range: Pick<InsightsRange, 'bucket' | 'tz'>) {
  const hour = zoned(range.tz, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
  const day = zoned(range.tz, { month: 'short', day: 'numeric' })
  const dayLong = zoned(range.tz, { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric' })
  const weekLong = zoned(range.tz, { month: 'short', day: 'numeric', year: 'numeric' })
  const month = zoned(range.tz, { month: 'short', year: 'numeric' })
  const monthLong = zoned(range.tz, { month: 'long', year: 'numeric' })
  return {
    short: (iso: string) => (range.bucket === 'hour' ? hour : range.bucket === 'month' ? month : day).format(new Date(iso)),
    long: (iso: string) => {
      const d = new Date(iso)
      if (range.bucket === 'hour') return `${dayLong.format(d)}, ${hour.format(d)}–${hour.format(new Date(d.getTime() + 3_600_000))}`
      if (range.bucket === 'day') return dayLong.format(d)
      if (range.bucket === 'week') return `Week of ${weekLong.format(d)}`
      return monthLong.format(d)
    },
  }
}

/** The word for one bucket, for a table header: "Hour", "Day", "Week", "Month". */
export const BUCKET_WORD = { hour: 'Hour', day: 'Day', week: 'Week', month: 'Month' } as const

/** A UTC day of the daily record ("2026-12-01"): "Dec 1" and "Mon, Dec 1, 2026". */
export const utcDay = {
  short: (day: string) => zoned('UTC', { month: 'short', day: 'numeric' }).format(new Date(`${day}T00:00:00Z`)),
  long: (day: string) => zoned('UTC', { weekday: 'short', month: 'short', day: 'numeric', year: 'numeric' }).format(new Date(`${day}T00:00:00Z`)),
}

/** The daily record as consecutive UTC days, from its first day to its last. moss sends no entry for a day on which the
    server never ran: that day has the record null, which is unknown and not 0. `records` is oldest first. */
export function everyUtcDay<T extends { day: string }>(records: T[]): { day: string; record: T | null }[] {
  const first = records[0]
  const last = records.at(-1)
  if (!first || !last) return []
  const byDay = new Map(records.map((r) => [r.day, r]))
  // A date with no time is read as UTC, where every day has 24 hours.
  const start = Date.parse(first.day)
  return Array.from({ length: (Date.parse(last.day) - start) / DAY_MS + 1 }, (_, i) => {
    const day = new Date(start + i * DAY_MS).toISOString().slice(0, 10)
    return { day, record: byDay.get(day) ?? null }
  })
}

/** A date for a sentence: "Dec 3, 2026". */
export const dateText = (iso: string, tz?: string) => zoned(tz ?? browserZone(), { month: 'short', day: 'numeric', year: 'numeric' }).format(new Date(iso))

/** A moment for a list: "Dec 3, 2026, 14:05". */
export const momentText = (iso: string, tz?: string) =>
  zoned(tz ?? browserZone(), { month: 'short', day: 'numeric', year: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(new Date(iso))

/** A moment as the two lines of a table cell, in a zone: the day ("Today", "Yesterday", "Dec 3, 2026") and the time
    ("14:05"). */
export function dayAndTime(iso: string, tz: string | undefined, now: Date = new Date()): { day: string; time: string } {
  const zone = tz ?? browserZone()
  const at = new Date(iso)
  const d = dayIn(at, zone)
  const today = dayIn(now, zone)
  const days = Math.round((Date.UTC(today.y, today.m, today.d) - Date.UTC(d.y, d.m, d.d)) / 86_400_000)
  const day = days === 0 ? 'Today' : days === 1 ? 'Yesterday' : dateText(iso, zone)
  return { day, time: zoned(zone, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(at) }
}

/** The days of the hour-of-week grid, Monday first, as moss sends them. */
export const WEEKDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'] as const
export const WEEKDAYS_SHORT = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'] as const
export const HOURS = Array.from({ length: 24 }, (_, h) => String(h).padStart(2, '0'))
/** "Monday 18:00–19:00". */
export const hourName = (day: number, hour: number) => `${WEEKDAYS[day]} ${HOURS[hour]}:00–${HOURS[(hour + 1) % 24]}:00`

/** One day of the daily peak record. */
export interface PeakDay { day: string; peak_streams: number; peak_transcodes: number }

/** Streams that did not transcode at the peak: the peak minus its transcodes (never below 0). */
export const directPeak = (d: PeakDay) => Math.max(0, d.peak_streams - d.peak_transcodes)

/* ---- history ---- */

/** Whether the range starts before the history does: those first days have no rows, so they read as empty. */
export function startsBeforeHistory(range: InsightsRange): boolean {
  return range.history_since !== null && new Date(range.from).getTime() < new Date(range.history_since).getTime()
}

/** For "All time", the buckets that end before the history begins say nothing (nothing was recorded): drop them, so the
    chart starts where the history does. `start` reads a bucket's start. Other ranges keep every bucket. */
export function sinceHistory<T>(items: T[], start: (item: T) => string, range: InsightsRange, all: boolean): T[] {
  if (!all || range.history_since === null) return items
  const since = new Date(range.history_since).getTime()
  const first = items.findIndex((_, i) => {
    const next = items[i + 1]
    return next === undefined || new Date(start(next)).getTime() > since
  })
  return first <= 0 ? items : items.slice(first)
}

/* ---- titles ---- */

/** "Heat (1995)", or the title alone when the year is unknown. */
export const titleText = (t: InsightsTitleRef) => (t.year > 0 ? `${t.title} (${t.year})` : t.title)
