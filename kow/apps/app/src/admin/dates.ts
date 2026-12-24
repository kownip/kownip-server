/* Every date and time the portal shows. The words, the order and the clock (12 or 24 hours) are those of the browser's
   language, and the time zone is the browser's. Insights gives its own zone. No other file of the portal formats a date
   (eslint refuses it), so one event reads the same on every page. */

type Moment = string | Date

/** The browser's IANA time zone. */
export function browserZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
  } catch {
    return 'UTC'
  }
}

const formats = new Map<string, Intl.DateTimeFormat>()

/** The format of these parts in a zone; UTC when the browser does not know the zone. */
function format(options: Intl.DateTimeFormatOptions, tz?: string): Intl.DateTimeFormat {
  const key = `${tz ?? ''}|${JSON.stringify(options)}`
  let made = formats.get(key)
  if (!made) {
    try {
      made = new Intl.DateTimeFormat(undefined, { ...options, timeZone: tz })
    } catch {
      made = new Intl.DateTimeFormat(undefined, { ...options, timeZone: 'UTC' })
    }
    formats.set(key, made)
  }
  return made
}

const CLOCK = { hour: 'numeric', minute: '2-digit' } as const
const SECONDS = { ...CLOCK, second: '2-digit' } as const
const SHORT_DAY = { month: 'short', day: 'numeric' } as const
const DAY = { ...SHORT_DAY, year: 'numeric' } as const

/** A writer of these parts. A text that is no date is shown as it is. */
const writer = (options: Intl.DateTimeFormatOptions) => (at: Moment, tz?: string): string => {
  const date = new Date(at)
  return Number.isNaN(date.getTime()) ? String(at) : format(options, tz).format(date)
}

/** "8:20 PM", or "20:20". */
export const clock = writer(CLOCK)
/** "8:20:05 PM". */
export const clockSeconds = writer(SECONDS)
/** "Dec 3". */
export const shortDay = writer(SHORT_DAY)
/** "Dec 3, 2026". */
export const dateText = writer(DAY)
/** "Thu, Dec 3, 2026". */
export const weekdayDate = writer({ weekday: 'short', ...DAY })
/** "Thu". */
export const weekday = writer({ weekday: 'short' })
/** "Thu 8:20 PM". */
export const weekdayClock = writer({ weekday: 'short', ...CLOCK })
/** "Dec 2026" and "December 2026". */
export const shortMonth = writer({ month: 'short', year: 'numeric' })
export const longMonth = writer({ month: 'long', year: 'numeric' })
/** "Dec 3, 8:20 PM". */
export const shortMoment = writer({ ...SHORT_DAY, ...CLOCK })
/** "Dec 3, 2026, 8:20 PM". */
export const momentText = writer({ ...DAY, ...CLOCK })
/** "Dec 3, 2026, 8:20:05 PM": for a log and for the hover text of a shorter time. */
export const momentSeconds = writer({ ...DAY, ...SECONDS })

/** "Dec 3", with the year when it is not this one. */
export const dayNear = (at: Moment, now: Date): string =>
  (new Date(at).getFullYear() === now.getFullYear() ? shortDay : dateText)(at)

/** How many calendar days `at` is before `now` in the browser's zone: 1 for yesterday, -1 for tomorrow. */
export function daysAgo(at: Moment, now: Date): number {
  const start = (d: Date) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate())
  return (start(now) - start(new Date(at))) / 86_400_000
}

const NEAR: Record<number, string> = { 0: 'Today', 1: 'Yesterday', [-1]: 'Tomorrow' }

/** "Today 8:20 PM", "Yesterday 10:10 PM", "Tomorrow 5:02 AM", "Dec 19, 10:30 AM", or with the year when it is not this one. */
export function when(at: Moment, now: Date = new Date()): string {
  const near = NEAR[daysAgo(at, now)]
  if (near) return `${near} ${clock(at)}`
  return (new Date(at).getFullYear() === now.getFullYear() ? shortMoment : momentText)(at)
}

/** An hour and minute of a day, with no date: "3:00 AM". */
export const timeOfDay = (hour: number, minute = 0): string => clock(new Date(Date.UTC(2026, 0, 1, hour, minute)), 'UTC')

const hourOnly = writer({ hour: 'numeric' })

/** A whole hour for an axis: "8 PM", or "20" on a 24-hour clock (some languages add a word to a lone hour). */
export function hourLabel(at: Moment, tz?: string): string {
  const parts = format(CLOCK, tz)
  if (parts.resolvedOptions().hour12) return hourOnly(at, tz)
  return parts.formatToParts(new Date(at)).find((p) => p.type === 'hour')?.value ?? ''
}
