import { expect, test } from 'vitest'
import { rowDate } from './queueModel'

test('the date of a download row is written like every date of the portal', () => {
  const now = new Date(2026, 11, 24, 12)
  expect(rowDate(new Date(2026, 11, 24, 11, 11).toISOString(), now)).toBe('11:11 AM')
  expect(rowDate(new Date(2026, 11, 23, 11).toISOString(), now)).toBe('Yesterday')
  expect(rowDate(new Date(2026, 11, 19, 11).toISOString(), now)).toBe('Dec 19')
  expect(rowDate(new Date(2021, 11, 12, 11).toISOString(), now)).toBe('Dec 12, 2021')
})
