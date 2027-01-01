import { describe, expect, it } from 'vitest'
import { episode } from './fixtures'
import {
  addDays, addMonths, anchorFor, byDay, daysBetween, daysOf, firstWeekday, localDay, longDay, nextToPlay, parseDay, phoneRange, rangeText, relativeDay, releaseCode,
  releaseName, releasePath, releasesOf, releaseState, startOfWeek, stateText, VIEWS, weekdayOf, weeksOf, type Day,
} from './model'

const day = (text: string): Day => parseDay(text)!
const all = { specials: true }

describe('days', () => {
  it('refuses text that is not a date', () => {
    expect(parseDay('2026-02-30')).toBeUndefined()
    expect(parseDay('2026-2-3')).toBeUndefined()
    expect(parseDay('')).toBeUndefined()
    expect(parseDay('2028-02-29')).toBe('2028-02-29')
  })
  // Run this file with TZ set to see that the zone changes nothing: npx vitest run src/calendar/model.test.ts
  it('keeps an air date on its own day in every time zone', () => {
    expect(longDay(day('2026-12-25'))).toBe('Friday, December 25')
    expect(weekdayOf(day('2026-12-25'))).toBe(5)
  })
  it('takes today from the viewer clock, not from UTC', () => {
    expect(localDay(new Date(2026, 11, 31, 23, 59))).toBe('2026-12-31')
    expect(localDay(new Date(2027, 0, 1, 0, 1))).toBe('2027-01-01')
  })
  it('counts over a clock change, a month end and a year end', () => {
    expect(addDays(day('2027-03-13'), 2)).toBe('2027-03-15') // the US clocks change on the 14th
    expect(daysBetween(day('2027-03-13'), day('2027-03-15'))).toBe(2)
    expect(addDays(day('2026-12-31'), 1)).toBe('2027-01-01')
    expect(addMonths(day('2026-12-31'), 1)).toBe('2027-01-01')
    expect(addMonths(day('2027-01-31'), -1)).toBe('2026-12-01')
    expect(addMonths(day('2027-01-31'), 1)).toBe('2027-02-01')
  })
  it('says how far away a day is', () => {
    const today = day('2026-12-19')
    const text = (n: number) => relativeDay(addDays(today, n), today)
    expect([0, 1, -1, 5, 13, 14, 60, 61, 364, 365, 800, -3].map(text)).toEqual([
      'Today', 'Tomorrow', 'Yesterday', 'In 5 days', 'In 13 days', 'In 2 weeks', 'In 8 weeks', 'In 2 months', 'In 11 months', 'In 1 year', 'In 2 years', '3 days ago',
    ])
  })
})

describe('the start of the week', () => {
  it('follows the setting, or the language', () => {
    expect(firstWeekday('monday', 'en-US')).toBe(1)
    expect(firstWeekday('sunday', 'de-DE')).toBe(0)
    expect(firstWeekday('auto', 'en-US')).toBe(0)
    expect(firstWeekday('auto', 'de-DE')).toBe(1)
    expect(firstWeekday('auto', 'ar-EG')).toBe(6)
  })
  it('is Sunday when the language is not known', () => {
    expect(firstWeekday('auto', 'not a language')).toBe(0)
  })
  it('goes back to the first day', () => {
    expect(startOfWeek(day('2026-12-19'), 0)).toBe('2026-12-13')
    expect(startOfWeek(day('2026-12-19'), 1)).toBe('2026-12-14')
    expect(startOfWeek(day('2026-12-19'), 6)).toBe('2026-12-19')
    expect(startOfWeek(day('2026-12-13'), 1)).toBe('2026-12-07')
  })
})

describe('views', () => {
  it('shows whole weeks around a month', () => {
    expect(VIEWS.month.range(day('2026-12-19'), 0)).toEqual({ from: '2026-11-29', to: '2027-01-02' })
    expect(VIEWS.month.range(day('2026-12-19'), 1)).toEqual({ from: '2026-11-30', to: '2027-01-03' })
    expect(VIEWS.month.range(day('2027-02-10'), 1)).toEqual({ from: '2027-02-01', to: '2027-02-28' })
  })
  it('never asks for more than moss answers, and always for whole weeks', () => {
    for (let month = 0; month < 48; month++) {
      for (const first of [0, 1, 6] as const) {
        const anchor = addMonths(day('2026-01-01'), month)
        const range = VIEWS.month.range(anchor, first)
        expect(daysOf(range).length % 7).toBe(0)
        expect(daysOf(range).length).toBeLessThanOrEqual(42)
        expect(weekdayOf(range.from)).toBe(first)
        expect(daysBetween(phoneRange(anchor, first).from, phoneRange(anchor, first).to)).toBeLessThanOrEqual(100)
      }
    }
    expect(weeksOf(VIEWS.month.range(day('2026-08-01'), 1)).map((w) => w.length)).toEqual([7, 7, 7, 7, 7, 7])
  })
  it('steps over a year end', () => {
    expect(VIEWS.month.step(day('2026-12-31'), 1)).toBe('2027-01-01')
    expect(VIEWS.month.step(day('2027-01-31'), -1)).toBe('2026-12-01')
    expect(VIEWS.week.step(day('2026-12-30'), 1)).toBe('2027-01-06')
    expect(VIEWS.list.range(VIEWS.list.step(day('2026-12-19'), 1), 0).from).toBe(addDays(VIEWS.list.range(day('2026-12-19'), 0).to, 1))
  })
  it('names the period', () => {
    expect(VIEWS.month.title(day('2026-12-19'), 0)).toBe('December 2026')
    expect(VIEWS.week.title(day('2026-12-19'), 1)).toBe('Dec 14 – 20, 2026')
    expect(VIEWS.week.title(day('2026-11-30'), 0)).toBe('Nov 29 – Dec 5, 2026')
    expect(VIEWS.week.title(day('2026-12-30'), 1)).toBe('Dec 28, 2026 – Jan 3, 2027')
    expect(rangeText({ from: day('2026-12-19'), to: day('2027-01-15') })).toBe('Dec 19, 2026 – Jan 15, 2027')
  })
  it('opens another view at today when today was in view', () => {
    const today = day('2026-12-19')
    expect(anchorFor('month', day('2026-12-01'), 0, today)).toBe(today)
    expect(anchorFor('month', day('2027-03-01'), 0, today)).toBe('2027-03-01')
    expect(anchorFor('week', day('2027-03-10'), 1, today)).toBe('2027-03-08')
  })
})

describe('releases', () => {
  it('makes one release of a season that comes out in one go', () => {
    const drop = Array.from({ length: 10 }, (_, i) => episode({ season_number: 2, number: 10 - i, available: i < 4, watched: i < 1 }))
    const releases = releasesOf(drop, all)
    expect(releases).toHaveLength(1)
    expect(releases[0]).toMatchObject({ available: 4, watched: 1, premiere: 'Season Premiere' })
    expect(releaseCode(releases[0]!)).toBe('S2 · E1–E10')
    expect(stateText(releases[0]!)).toBe('4 of 10 available')
  })
  it('keeps series, seasons and days apart, in moss order', () => {
    const list = releasesOf([
      episode({ series_id: 'a', season_number: 1, number: 8 }), episode({ series_id: 'b', season_number: 1, number: 8 }),
      episode({ series_id: 'a', season_number: 0, number: 2 }), episode({ series_id: 'a', season_number: 1, number: 9, air_date: '2026-12-26' }),
    ], all)
    expect(list.map((r) => `${r.day} ${r.seriesId} ${releaseCode(r)}`)).toEqual(['2026-12-25 a S1 · E8', '2026-12-25 b S1 · E8', '2026-12-25 a Special 2', '2026-12-26 a S1 · E9'])
    expect([...byDay(list)].map(([d, r]) => [d, r.length])).toEqual([['2026-12-25', 3], ['2026-12-26', 1]])
  })
  it('leaves specials out unless they are asked for, and never calls one a premiere', () => {
    const special = [episode({ season_number: 0, number: 1 })]
    expect(releasesOf(special, { specials: false })).toEqual([])
    expect(releasesOf(special, all)[0]!.premiere).toBeUndefined()
  })
  it('leaves out an episode with no usable date', () => {
    expect(releasesOf([episode({ air_date: 'soon' })], all)).toEqual([])
  })
  it('names the premiere', () => {
    expect(releasesOf([episode({ season_number: 1, number: 1 })], all)[0]!.premiere).toBe('Series Premiere')
    expect(releasesOf([episode({ season_number: 3, number: 1 })], all)[0]!.premiere).toBe('Season Premiere')
    expect(releasesOf([episode({ season_number: 3, number: 2 })], all)[0]!.premiere).toBeUndefined()
  })
  it('writes the numbers of a release', () => {
    const code = (season: number, ...numbers: number[]) => releaseCode(releasesOf(numbers.map((number) => episode({ season_number: season, number })), all)[0]!)
    expect([code(2, 5), code(2, 1, 2), code(2, 1, 3), code(2, 1, 3, 7), code(0, 4), code(0, 4, 5)]).toEqual(
      ['S2 · E5', 'S2 · E1–E2', 'S2 · E1, E3', 'S2 · 3 episodes', 'Special 4', '2 specials'])
  })
  it('gives a chip its full name', () => {
    const one = releasesOf([episode({ series_title: 'Severance', season_number: 2, number: 5, available: true })], all)[0]!
    expect(releaseName(one)).toBe('Severance, season 2 episode 5, Friday December 25, available')
    expect(releaseState({ ...one, watched: 1 })).toBe('watched')
  })
  it('plays and opens the first episode that the viewer can watch', () => {
    const [drop] = releasesOf([
      episode({ id: 'e1', number: 1, available: true, watched: true }), episode({ id: 'e2', number: 2, available: true }), episode({ id: 'e3', number: 3 }),
    ], all)
    expect(nextToPlay(drop!)?.id).toBe('e2')
    expect(releasePath(drop!)).toBe('/title/s1?episode=e2')
    const [later] = releasesOf([episode({ id: 'e9', number: 9 })], all)
    expect(nextToPlay(later!)).toBeUndefined()
    expect(releasePath(later!)).toBe('/title/s1?episode=e9')
  })
})
