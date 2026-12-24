import { expect, test } from 'vitest'
import { readFileSync } from 'node:fs'
import { LOOK, SCHEME, SUBTITLE_STYLE } from '@kow/shared'
import { SWIPES } from '../../title/swipeActions'
import { SAVED_HERE, SAVED_TO_ACCOUNT, savedText } from './saved'

test('a setting says where it is saved, from the list that decides it', () => {
  for (const key of [SCHEME, SWIPES, SUBTITLE_STYLE]) expect(savedText(key)).toBe(SAVED_TO_ACCOUNT)
  expect(savedText(LOOK)).toBe(SAVED_HERE)
})

test('no text of a preference page says it by hand', () => {
  for (const file of ['src/preferences/PreferencesPage.tsx', 'src/preferences/plan.tsx']) {
    const said = readFileSync(file, 'utf8').match(/[^'\n]*(\bsaved (on|to|for)\b|on this device|on (every|all your) devices?)[^'\n]*/gi) ?? []
    // Remember volume keeps its switch on the account and the volume itself on the device.
    expect(said.filter((text) => !text.includes('the volume you last used on this device') && !text.includes('look the same on every device')), 'use savedText').toEqual([])
  }
})
