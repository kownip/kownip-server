import { expect, test } from 'vitest'
import { duration, timeSpan } from './librariesModel'

test('a time span shows its two largest units', () => {
  expect([0, 48, 189, 3600, 11_100].map(timeSpan)).toEqual(['0 s', '48 s', '3 m 09 s', '1 h 00 m', '3 h 05 m'])
  expect(duration('2026-01-01T10:00:00Z', '2026-01-01T11:05:00Z')).toBe('1 h 05 m')
})
