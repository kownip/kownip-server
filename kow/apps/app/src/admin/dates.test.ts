import { afterEach, expect, test, vi } from 'vitest'
import { when } from './dates'

test('a moment near now is named by its day, a later or earlier one by its date', () => {
  const now = new Date(2026, 11, 18, 20, 5)
  const at = (day: number) => when(new Date(2026, 11, day, 5, 2).toISOString(), now)
  expect([16, 17, 18, 19, 20].map(at)).toEqual(['Dec 16, 5:02 AM', 'Yesterday 5:02 AM', 'Today 5:02 AM', 'Tomorrow 5:02 AM', 'Dec 20, 5:02 AM'])
})

afterEach(() => { vi.restoreAllMocks(); vi.resetModules() })

/** dates.ts in a browser of this language and time zone. */
async function browser(locale: string, zone: string) {
  const Real = Intl.DateTimeFormat
  vi.spyOn(Intl, 'DateTimeFormat').mockImplementation(function (language?: Intl.LocalesArgument, options?: Intl.DateTimeFormatOptions) {
    return new Real(language ?? locale, { ...options, timeZone: options?.timeZone ?? zone })
  } as typeof Intl.DateTimeFormat)
  vi.resetModules()
  return import('./dates')
}

test('an event late in the UTC day is on the day of the browser, with its 12-hour clock', async () => {
  const { dateText, clock, momentText, hourLabel, timeOfDay } = await browser('en-US', 'Asia/Tokyo')
  const at = '2026-12-16T22:30:00Z'
  expect([dateText(at), clock(at), momentText(at)]).toEqual(['Dec 17, 2026', '7:30 AM', 'Dec 17, 2026, 7:30 AM'])
  expect(clock(at, 'UTC')).toBe('10:30 PM')
  expect([hourLabel(at), timeOfDay(3)]).toEqual(['7 AM', '3:00 AM'])
})

test('a language with a 24-hour clock gets it, also for a lone hour', async () => {
  const { clock, dateText, hourLabel, timeOfDay } = await browser('de-DE', 'Europe/Berlin')
  const at = '2026-12-16T22:30:00Z'
  expect([clock(at), hourLabel(at), hourLabel('2026-12-16T02:00:00Z'), timeOfDay(3)]).toEqual(['23:30', '23', '3', '3:00'])
  expect(dateText(at)).toMatch(/16.*2026/)
})

test('a text that is no date is shown as it is', () => {
  expect(when('soon')).toBe('soon')
})
