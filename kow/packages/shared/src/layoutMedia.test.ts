import { expect, test } from 'vitest'
import { layoutMedia } from './layoutMedia'
import { PHONE_QUERY, RAIL_BAR_QUERY } from './layoutQueries'

test('a layout name becomes the query that the hooks ask', () => {
  expect(layoutMedia('(--phone)')).toBe(PHONE_QUERY)
  expect(layoutMedia('(--rail-bar)')).toBe(RAIL_BAR_QUERY)
  expect(layoutMedia('(max-width: 520px)')).toBe('(max-width: 520px)')
})

test('an unknown name, or a name joined with another condition, is an error', () => {
  expect(() => layoutMedia('(--phoen)')).toThrow('not a layout')
  expect(() => layoutMedia('(--phone) and (max-height: 500px)')).toThrow('not a layout')
})
