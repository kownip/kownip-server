import { expect, test } from 'vitest'
import { describeSchedule, presetFor } from './scheduleModel'

test('a schedule reads as its label, else as stored', () => {
  expect(describeSchedule('1h')).toBe('Every hour')
  expect(describeSchedule('manual')).toBe('Manual only')
  expect(describeSchedule('*/5 * * * *')).toBe('*/5 * * * *')
})

test('reads whole hours written as 6h0m0s as the same preset', () => {
  expect(presetFor('1h0m0s', false)).toBe('1h')
  expect(presetFor('6h0m0s', false)).toBe('6h')
  expect(describeSchedule('12h0m0s')).toBe('Every 12 hours')
})

test('keeps a time that is not whole hours as custom', () => {
  expect(presetFor('1h30m0s', false)).toBe('custom')
})

// Every form moss sends in `schedule`: an interval as a Go duration, a cron text, or manual. A scan timer
// can also carry what the library's own schedule holds.
test.each([
  ['24h0m0s', 'Every day'],
  ['24h', 'Every day'],
  ['168h0m0s', 'Every 7 days'],
  ['12h0m0s', 'Every 12 hours'],
  ['6h0m0s', 'Every 6 hours'],
  ['1h0m0s', 'Every hour'],
  ['1h30m0s', 'Every 90 minutes'],
  ['15m0s', 'Every 15 minutes'],
  ['5m0s', 'Every 5 minutes'],
  ['1m0s', 'Every minute'],
  ['manual', 'Manual only'],
  ['0 3 * * *', 'Every day at 3:00 AM'],
  ['30 4 * * *', 'Every day at 4:30 AM'],
  ['0 0 * * *', 'Every day at midnight'],
  ['0 3 * * 0', 'Every Sunday at 3:00 AM'],
  ['30 * * * *', 'Every hour at :30'],
  ['0 * * * *', 'Every hour'],
  ['*/5 * * * *', '*/5 * * * *'],
])('the schedule text %s reads as "%s"', (text, words) => {
  expect(describeSchedule(text)).toBe(words)
})
