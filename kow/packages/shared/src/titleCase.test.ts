import { expect, test } from 'vitest'
import { titleCase } from './titleCase'

// The same cases as `crates/platform/src/title_case.rs`: the two must not differ.
test.each([
  ['Trusted proxies', 'Trusted Proxies'],
  ['Mount the library at', 'Mount the Library at'],
  ['the last day', 'The Last Day'],
  ['Size limit (GB) for iPhone', 'Size Limit (GB) for iPhone'],
  ['What kownip found', 'What kownip Found'],
  ['Path to moss.log', 'Path to moss.log'],
])('%s is written %s', (text, title) => {
  expect(titleCase(text)).toBe(title)
})
