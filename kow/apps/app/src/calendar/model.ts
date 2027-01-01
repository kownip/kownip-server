// The calendar's dates and releases, with no React and no requests.
// An air date has no time and no time zone. It stays a `Day` (text), and every sum goes through UTC, where each day has 24
// hours. `new Date('2026-12-25')` read back in local time is December 24 in the Americas, so nothing here does that.
import type { components } from '@kow/shared'

export type CalendarEpisode = components['schemas']['CalendarEpisode']
export type CalendarSeries = components['schemas']['CalendarSeries']
type Preference = components['schemas']['CalendarPreference']

/* ---- days ---- */

/** A calendar date as `YYYY-MM-DD`. Text order is date order. */
export type Day = string & { readonly __day: unique symbol }
/** 0 is Sunday, as `Date` counts. */
export type Weekday = 0 | 1 | 2 | 3 | 4 | 5 | 6
/** The first and the last day, both included. */
export interface DayRange { from: Day; to: Day }

const DAY_MS = 86_400_000
const utc = (day: Day) => Date.parse(`${day}T00:00:00Z`)
const fromUtc = (ms: number) => new Date(ms).toISOString().slice(0, 10) as Day

/** The date in `text`, or undefined when it is not one (`2026-02-30` is not). */
export function parseDay(text: string): Day | undefined {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(text)) return undefined
  const ms = Date.parse(`${text}T00:00:00Z`)
  return Number.isNaN(ms) || fromUtc(ms) !== text ? undefined : (text as Day)
}

/** The viewer's own date at `now`. */
export const localDay = (now: Date): Day => fromUtc(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()))

export const addDays = (day: Day, n: number): Day => fromUtc(utc(day) + n * DAY_MS)
/** How many days `to` is after `from` (negative when it is before). */
export const daysBetween = (from: Day, to: Day): number => Math.round((utc(to) - utc(from)) / DAY_MS)
export const weekdayOf = (day: Day): Weekday => new Date(utc(day)).getUTCDay() as Weekday
export const dayOfMonth = (day: Day): number => Number(day.slice(8))
export const monthOf = (day: Day): string => day.slice(0, 7)

const firstOfMonth = (day: Day) => `${monthOf(day)}-01` as Day
/** The first day of the month `n` months from the month of `day`. */
export function addMonths(day: Day, n: number): Day {
  return fromUtc(Date.UTC(Number(day.slice(0, 4)), Number(day.slice(5, 7)) - 1 + n, 1))
}

export const startOfWeek = (day: Day, first: Weekday): Day => addDays(day, -((weekdayOf(day) - first + 7) % 7))
export const inRange = (day: Day, { from, to }: DayRange): boolean => day >= from && day <= to
export const daysOf = ({ from, to }: DayRange): Day[] => Array.from({ length: daysBetween(from, to) + 1 }, (_, i) => addDays(from, i))
/** The days of a range of whole weeks, seven in a row. */
export function weeksOf(range: DayRange): Day[][] {
  const days = daysOf(range)
  return Array.from({ length: Math.ceil(days.length / 7) }, (_, i) => days.slice(i * 7, i * 7 + 7))
}

/* ---- the start of the week ---- */

export type WeekStart = NonNullable<Preference['weekStart']>

type WeekInfoLocale = Intl.Locale & { getWeekInfo?: () => { firstDay: number }; weekInfo?: { firstDay: number } }

/** The first day of the week. `auto` is the custom of the viewer's language; a browser that does not know it gives Sunday. */
export function firstWeekday(setting: WeekStart, language: string): Weekday {
  if (setting !== 'auto') return setting === 'monday' ? 1 : 0
  try {
    const locale = new Intl.Locale(language) as WeekInfoLocale
    const info = locale.getWeekInfo?.() ?? locale.weekInfo
    return ((info?.firstDay ?? 7) % 7) as Weekday // Intl counts Monday as 1 and Sunday as 7
  } catch {
    return 0
  }
}

/* ---- dates as text ---- */

const formats = new Map<string, Intl.DateTimeFormat>()
/** kow's text is English, so its dates are too. The zone is UTC because a `Day` is read as UTC. */
function format(day: Day, options: Intl.DateTimeFormatOptions): string {
  const key = JSON.stringify(options)
  let f = formats.get(key)
  if (!f) formats.set(key, (f = new Intl.DateTimeFormat('en-US', { ...options, timeZone: 'UTC' })))
  return f.format(utc(day))
}

export const monthName = (day: Day) => format(day, { month: 'long', year: 'numeric' })
/** "Friday, December 25" */
export const longDay = (day: Day) => format(day, { weekday: 'long', month: 'long', day: 'numeric' })
/** "Dec 25" */
export const shortDay = (day: Day) => format(day, { month: 'short', day: 'numeric' })
export const weekdayName = (day: Day, style: 'long' | 'short' | 'narrow') => format(day, { weekday: style })

/** "Dec 14 – 20, 2026". A month or a year that changes inside the range shows at both ends. */
export function rangeText({ from, to }: DayRange): string {
  const year = (day: Day) => day.slice(0, 4)
  if (year(from) !== year(to)) return `${shortDay(from)}, ${year(from)} – ${shortDay(to)}, ${year(to)}`
  return `${shortDay(from)} – ${monthOf(from) === monthOf(to) ? dayOfMonth(to) : shortDay(to)}, ${year(to)}`
}

/** "Today", "In 5 days", "3 weeks ago". */
export function relativeDay(day: Day, today: Day): string {
  const n = daysBetween(today, day)
  if (n === 0) return 'Today'
  if (n === 1) return 'Tomorrow'
  if (n === -1) return 'Yesterday'
  const far = Math.abs(n)
  const [count, unit] = far < 14 ? [far, 'day'] : far < 61 ? [Math.floor(far / 7), 'week'] : far < 365 ? [Math.floor(far / 30.4), 'month'] : [Math.floor(far / 365), 'year']
  const span = `${count} ${unit}${count === 1 ? '' : 's'}`
  return n > 0 ? `In ${span}` : `${span} ago`
}

/* ---- views ---- */

export type CalendarView = NonNullable<Preference['view']>

interface ViewRule {
  label: string
  /** The days that the view shows for a day in it. moss answers 100 days at most. */
  range: (anchor: Day, first: Weekday) => DayRange
  /** A day in the period `by` periods away. */
  step: (anchor: Day, by: number) => Day
  /** The name of the period. */
  title: (anchor: Day, first: Weekday) => string
  /** What the buttons move by: "Next month". */
  unit: string
  /** The period in a sentence that says it has nothing: "Nothing airs in December 2026." */
  within: (anchor: Day, first: Weekday) => string
}

const LIST_DAYS = 28

/** What each view shows and how it moves. Nothing else asks which view it is, except to draw it. */
export const VIEWS: Record<CalendarView, ViewRule> = {
  month: {
    label: 'Month',
    range: (anchor, first) => ({ from: startOfWeek(firstOfMonth(anchor), first), to: addDays(startOfWeek(addDays(addMonths(anchor, 1), -1), first), 6) }),
    step: addMonths,
    title: monthName,
    unit: 'month',
    within: (anchor) => `in ${monthName(anchor)}`,
  },
  week: {
    label: 'Week',
    range: (anchor, first) => { const from = startOfWeek(anchor, first); return { from, to: addDays(from, 6) } },
    step: (anchor, by) => addDays(anchor, by * 7),
    title: (anchor, first) => rangeText(VIEWS.week.range(anchor, first)),
    unit: 'week',
    within: (anchor, first) => `in the week of ${shortDay(VIEWS.week.range(anchor, first).from)}`,
  },
  // Four weeks that start on the day itself, so the list opens at today with nothing to scroll past.
  list: {
    label: 'List',
    range: (anchor) => ({ from: anchor, to: addDays(anchor, LIST_DAYS - 1) }),
    step: (anchor, by) => addDays(anchor, by * LIST_DAYS),
    title: (anchor, first) => rangeText(VIEWS.list.range(anchor, first)),
    unit: 'four weeks',
    within: (anchor) => `in the four weeks from ${shortDay(anchor)}`,
  },
}
export const VIEW_KEYS = Object.keys(VIEWS) as CalendarView[]

/** What the phone reads: the month of its grid and the month after it, so the list under the grid goes on past the month. */
export const phoneRange = (anchor: Day, first: Weekday): DayRange =>
  ({ from: VIEWS.month.range(anchor, first).from, to: VIEWS.month.range(addMonths(anchor, 1), first).to })

/** Where a view opens when another one showed `anchor`: at today when today was in view, else at the start of what was shown. */
export function anchorFor(from: CalendarView, anchor: Day, first: Weekday, today: Day): Day {
  const shown = from === 'month' ? { from: firstOfMonth(anchor), to: addDays(addMonths(anchor, 1), -1) } : VIEWS[from].range(anchor, first)
  return inRange(today, shown) ? today : shown.from
}

/* ---- releases ---- */

/** The episodes of one season of a series that air on one day. A season that comes out in one go is one release. */
export interface Release {
  key: string
  day: Day
  seriesId: string
  seriesTitle: string
  season: number
  /** By number; never empty. */
  episodes: CalendarEpisode[]
  /** How many of them have a file, and how many the viewer watched. */
  available: number
  watched: number
  /** Set when the release holds the first episode of a season. */
  premiere?: 'Series Premiere' | 'Season Premiere'
  poster?: string
  backdrop?: string
}

/** moss's episodes as releases, in moss's order (day, then series title). An episode with no usable date is left out. */
export function releasesOf(episodes: readonly CalendarEpisode[], { specials }: { specials: boolean }): Release[] {
  const groups = new Map<string, { day: Day; episodes: CalendarEpisode[] }>()
  for (const episode of episodes) {
    const day = parseDay(episode.air_date)
    if (!day || (!specials && episode.season_number === 0)) continue
    const key = `${day}:${episode.series_id}:${episode.season_number}`
    const group = groups.get(key)
    if (group) group.episodes.push(episode)
    else groups.set(key, { day, episodes: [episode] })
  }
  return [...groups].map(([key, group]) => {
    const list = group.episodes.toSorted((a, b) => a.number - b.number)
    const first = list[0]!
    return {
      key,
      day: group.day,
      seriesId: first.series_id,
      seriesTitle: first.series_title,
      season: first.season_number,
      episodes: list,
      available: list.filter((e) => e.available).length,
      watched: list.filter((e) => e.watched).length,
      premiere: first.number !== 1 || first.season_number === 0 ? undefined : first.season_number === 1 ? 'Series Premiere' : 'Season Premiere',
      poster: first.poster_url,
      backdrop: first.backdrop_url,
    }
  })
}

/** The releases of each day. A day with none is not in it. */
export function byDay(releases: readonly Release[]): ReadonlyMap<Day, Release[]> {
  const days = new Map<Day, Release[]>()
  for (const release of releases) {
    const day = days.get(release.day)
    if (day) day.push(release)
    else days.set(release.day, [release])
  }
  return days
}

/** Whether the viewer can act on a release: they watched all of it, all of it or part of it has a file, or it is still to come. */
export type ReleaseState = 'watched' | 'available' | 'partly' | 'none'
export function releaseState({ episodes, available, watched }: Release): ReleaseState {
  if (watched === episodes.length) return 'watched'
  if (available === episodes.length) return 'available'
  return available > 0 ? 'partly' : 'none'
}

/** The state in words, or undefined when there is nothing to say. */
export function stateText(release: Release): string | undefined {
  const state = releaseState(release)
  if (state === 'none') return undefined
  return state === 'watched' ? 'Watched' : state === 'available' ? 'Available' : `${release.available} of ${release.episodes.length} available`
}

const isRun = (numbers: number[]) => numbers.every((n, i) => i === 0 || n === numbers[i - 1]! + 1)

/** "S2 · E5", "S2 · E1–E10", "S2 · E1, E3", "Special 4". */
export function releaseCode({ season, episodes }: Pick<Release, 'season' | 'episodes'>): string {
  const numbers = episodes.map((e) => e.number)
  const [first, last] = [numbers[0]!, numbers[numbers.length - 1]!]
  if (season === 0) return numbers.length === 1 ? `Special ${first}` : `${numbers.length} specials`
  if (numbers.length === 1) return `S${season} · E${first}`
  if (isRun(numbers)) return `S${season} · E${first}–E${last}`
  return numbers.length === 2 ? `S${season} · E${first}, E${last}` : `S${season} · ${numbers.length} episodes`
}

/** The name of a release's only episode; a release of several has none. A title that only repeats the number says nothing. */
export function episodeTitle({ episodes }: Release): string | undefined {
  const only = episodes.length === 1 ? episodes[0]! : undefined
  return only && only.title && only.title !== `Episode ${only.number}` ? only.title : undefined
}

/** "Severance, season 2 episode 5, Friday December 25, available": the full name of a release that shows only a short code. */
export function releaseName(release: Release): string {
  const { season, episodes, day } = release
  const [first, last] = [episodes[0]!.number, episodes[episodes.length - 1]!.number]
  const what = episodes.length === 1 ? `episode ${first}` : `episodes ${first} to ${last}`
  const place = season === 0 ? (episodes.length === 1 ? `special ${first}` : `${episodes.length} specials`) : `season ${season} ${what}`
  return [release.seriesTitle, place, longDay(day).replace(',', ''), release.premiere?.toLowerCase(), stateText(release)?.toLowerCase()].filter(Boolean).join(', ')
}

/** The episode that Play starts: the first one with a file that the viewer did not watch. */
export const nextToPlay = ({ episodes }: Release): CalendarEpisode | undefined => episodes.find((e) => e.available && !e.watched)

/** The title page of the series with the release's episode in focus. */
export const releasePath = (release: Release): string => episodePath(nextToPlay(release) ?? release.episodes[0]!)
export const episodePath = ({ series_id, id }: Pick<CalendarEpisode, 'series_id' | 'id'>): string => `/title/${series_id}?episode=${encodeURIComponent(id)}`

/* ---- the next one ---- */

/** A series with an episode to come. */
export type UpcomingSeries = CalendarSeries & { next_episode: CalendarEpisode }
/** The series with an episode to come, nearest first (moss's order). A special counts only where specials show. */
export const upcoming = (series: readonly CalendarSeries[], { specials }: { specials: boolean }): UpcomingSeries[] =>
  series.filter((s): s is UpcomingSeries => !!s.next_episode && !!parseDay(s.next_episode.air_date) && (specials || s.next_episode.season_number > 0))
export const nextDay = (series: UpcomingSeries): Day => parseDay(series.next_episode.air_date)!

/** When a series comes back: "In 5 days · S2 · E5" (a narrow line breaks after the first dot, not before it). A series with no date says why. */
export function nextText({ next_episode: next, status }: Pick<CalendarSeries, 'next_episode' | 'status'>, today: Day): string {
  const when = nextWhen({ next_episode: next, status }, today)
  return next ? `${when}\u00a0· ${releaseCode({ season: next.season_number, episodes: [next] })}` : when
}

/** How far away that episode is, with no code: for a card too narrow for both. */
export function nextWhen({ next_episode: next, status }: Pick<CalendarSeries, 'next_episode' | 'status'>, today: Day): string {
  const day = next && parseDay(next.air_date)
  if (day) return relativeDay(day, today)
  return status === 'Ended' || status === 'Canceled' ? status : 'No Date Yet'
}

/** The heading of a day in a list. */
export function dayHeading(day: Day, today: Day): string {
  const near = daysBetween(today, day)
  if (near === 0 || near === 1) return relativeDay(day, today)
  return day.slice(0, 4) === today.slice(0, 4) ? longDay(day) : `${longDay(day)}, ${day.slice(0, 4)}`
}
/** What stands beside that heading: the date under a word, how far away it is under a date. */
export const dayNote = (day: Day, today: Day): string => (Math.abs(daysBetween(today, day)) < 2 && day >= today ? longDay(day) : relativeDay(day, today))
