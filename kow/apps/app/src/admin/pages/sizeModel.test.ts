import { expect, test } from 'vitest'
import { formatBytes } from '../../bytes'
import { formatSize, parseSize } from './sizeModel'

test('a size typed in a setting reads the same on the pages', () => {
  for (const typed of ['8G', '512M', '2T']) {
    const bytes = parseSize(typed)!
    expect(formatSize(bytes)).toBe(typed)
    expect(formatBytes(bytes).replace(/^(\d+)(?:\.0)? ([MGT])B$/, '$1$2')).toBe(typed)
  }
})
