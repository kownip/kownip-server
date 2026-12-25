import { expect, test } from 'vitest'
import { GB, MB, formatBytes, formatBytesOf } from './bytes'

test('a size has one decimal below 100 and none above, in units of 1024', () => {
  expect([0, 512, 1536, 590 * MB, 1.4 * GB, 1024 * GB].map(formatBytes)).toEqual(['0 B', '512 B', '1.5 KB', '590 MB', '1.4 GB', '1.0 TB'])
  // Never "1024 MB".
  expect(formatBytes(GB - 1)).toBe('1.0 GB')
  expect(formatBytesOf(1.5 * GB, 2 * GB)).toBe('1.5 of 2.0 GB')
})
