import { expect, test } from 'vitest'
import { plainReason } from './otherAppsModel'

test('a refusal names a setting by its label, never by its key', () => {
  expect(plainReason('KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES must be 0 (off) or at least 10'))
    .toBe('RSS Sync Interval (minutes) must be 0 (off) or at least 10.')
})

test('a refusal without a name is about the value beside it', () => {
  expect(plainReason('is not a valid address: the port number is wrong')).toBe('This is not a valid address: the port number is wrong.')
  expect(plainReason('Enter how often it runs.')).toBe('Enter how often it runs.')
})
