import { expect, test } from 'vitest'
import { describeSchedule, presetFor } from './scheduleModel'

test('a schedule reads as its label, else as stored', () => {
  expect(describeSchedule('1h')).toBe('Every Hour')
  expect(describeSchedule('manual')).toBe('Manual Only')
  expect(describeSchedule('*/5 * * * *')).toBe('*/5 * * * *')
})

test('reads whole hours written as 6h0m0s as the same preset', () => {
  expect(presetFor('1h0m0s', false)).toBe('1h')
  expect(presetFor('6h0m0s', false)).toBe('6h')
  expect(describeSchedule('12h0m0s')).toBe('Every 12 Hours')
})

test('keeps a time that is not whole hours as custom', () => {
  expect(presetFor('1h30m0s', false)).toBe('custom')
})

// Every form moss sends in `schedule`: an interval as a Go duration, a cron text, or manual. A scan timer
// can also carry what the library's own schedule holds.
test.each([
  ['24h0m0s', 'Every Day'],
  ['24h', 'Every Day'],
  ['168h0m0s', 'Every 7 Days'],
  ['12h0m0s', 'Every 12 Hours'],
  ['6h0m0s', 'Every 6 Hours'],
  ['1h0m0s', 'Every Hour'],
  ['1h30m0s', 'Every 90 Minutes'],
  ['15m0s', 'Every 15 Minutes'],
  ['5m0s', 'Every 5 Minutes'],
  ['1m0s', 'Every Minute'],
  ['manual', 'Manual Only'],
  ['0 3 * * *', 'Every Day at 3:00 AM'],
  ['30 4 * * *', 'Every Day at 4:30 AM'],
  ['0 0 * * *', 'Every Day at Midnight'],
  ['0 3 * * 0', 'Every Sunday at 3:00 AM'],
  ['30 * * * *', 'Every Hour at :30'],
  ['0 * * * *', 'Every Hour'],
  ['*/5 * * * *', '*/5 * * * *'],
])('the schedule text %s reads as "%s"', (text, words) => {
  expect(describeSchedule(text)).toBe(words)
})
