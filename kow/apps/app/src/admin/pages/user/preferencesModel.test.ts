import { expect, test } from 'vitest'
import type { UserPreferences } from '../../api/queries/users'
import { preferenceLines, preferenceSections } from './preferencesModel'

const doc = (key: string, value: object, updated_at = '2026-12-01T10:00:00Z'): UserPreferences['items'][number] =>
  ({ key, value: { version: 1, ...value }, updated_at }) as UserPreferences['items'][number]

const lines = (...items: UserPreferences['items']) => preferenceLines(items, new Map([['l1', 'Films']]))
const pairs = (...items: UserPreferences['items']) => lines(...items).map((l) => `${l.label}: ${l.value}`)

test('every playback field reads in words', () => {
  expect(pairs(doc('playback', {
    autoplay_next_episode: true, seek_seconds: 10, quality: 'original', hide_controls_seconds: 0, skip_buttons: false, remember_volume: true,
  }))).toEqual([
    'Play Next Episode Automatically: On',
    'Seek Interval: 10 seconds',
    'Preferred Quality: Original',
    'Hide Controls After: Never',
    'Skip Intro Button: Off',
    'Remember Volume: On',
  ])
})

test('languages show as names, with the two words moss accepts', () => {
  expect(pairs(
    doc('playback', { audio: { language: 'en' }, subtitles: { mode: 'foreign_only', language: 'pt-BR' } }),
    doc('audio-language', { language: 'original' }),
    doc('subtitle-language', { language: 'none' }),
  )).toEqual([
    'Default Audio Language: English',
    'Subtitles: Foreign Audio Only',
    'Default Subtitle Language: Brazilian Portuguese',
    'Default Audio Language: Original Audio Language',
    'Default Subtitle Language: None',
  ])
})

test('the appearance, browse, swipe, search and portal fields', () => {
  expect(pairs(
    doc('appearance', { scheme: 'ocean', cardSize: 'x-large', keyboardHelpButton: false, keyboardTipsDisabled: true }),
    doc('browse', { pinnedLibraries: ['l1', 'gone'], searchView: 'cards' }),
    doc('swipe-actions', { leftShort: 'play', leftLong: 'watched', rightShort: 'none', rightLong: 'restart' }),
    doc('admin-portal', { refreshSeconds: 15, showAdvancedSettings: true }),
  )).toEqual([
    'Color Palette: Ocean', 'Poster Size: Extra Large', 'Keyboard Help Button: Off', 'Keyboard Tips Turned Off: On',
    'Libraries Pinned to Browse: Films, A Removed Library', 'Search Results: Cards',
    'Short Swipe Left: Play', 'Long Swipe Left: Mark As Watched', 'Short Swipe Right: Nothing', 'Long Swipe Right: Play From the Start',
    'Refresh the Lists: Every 15 seconds', 'Show Advanced Settings: On',
  ])
})

test('what the user shows on Home, with the rows by name', () => {
  expect(pairs(doc('home', {
    heroBanner: false, customOrder: ['library:l1', 'row:continue', 'library:gone', 'collection:c1', 'row:new'],
    shownRows: { 'row:continue': false, 'library:l1': true },
  }))).toEqual([
    'Hero Banner on Home: Off',
    'Custom Order of the Home Rows: Films, Continue Watching, A Removed Library, Collection c1, new',
    'Home Rows: Continue Watching: Off, Films: On',
  ])
  expect(pairs(doc('home', { shownRows: {} }))).toEqual([])
})

test('pinned libraries show their ids when the libraries are unknown', () => {
  const [line] = preferenceLines([doc('browse', { pinnedLibraries: ['l1'] })], null)
  expect(line!.value).toBe('l1')
})

test('the subtitle style fields', () => {
  expect(pairs(doc('subtitle-style', {
    preset: 'cinema', account: { size: 5, font: 'dyslexia', edge: 'outline-shadow', overrideEmbedded: true, background: { opacity: 0.5 } },
  }))).toEqual([
    'Subtitle Style Preset: cinema', 'Subtitle Size: 5% of the picture height', 'Subtitle Font: Dyslexia Friendly',
    'Subtitle Edge: Outline and Shadow', 'Replace the Style of Embedded Subtitles: On', 'Subtitle Background Opacity: 0.5',
  ])
})

test('a field and a key the table does not know are shown by key and JSON text', () => {
  const all = lines(doc('playback', { seek_seconds: 5, future: { a: [1, 2] } }), doc('mystery', { colour: 'red' }))
  expect(all).toContainEqual({ area: 'Playback', label: 'playback.future.a', value: '[1,2]' })
  expect(all).toContainEqual({ area: 'Other', label: 'mystery.colour', value: '"red"' })
  expect(all.some((l) => l.label === 'playback.version' || l.label === 'mystery.version')).toBe(false)
})

test('an unknown value of a known field stays as it is', () => {
  expect(pairs(doc('playback', { quality: '8k' }))).toEqual(['Preferred Quality: 8k'])
})

test('sections keep the order of the areas and carry the latest change', () => {
  const sections = preferenceSections({
    title_count: 0,
    items: [
      doc('admin-portal', { refreshSeconds: 5 }, '2026-12-02T00:00:00Z'),
      doc('playback', { seek_seconds: 5 }, '2026-11-01T00:00:00Z'),
      doc('playback', { audio: { language: 'en' } }, '2026-12-05T00:00:00Z'),
    ],
  })
  expect(sections.map((s) => s.area)).toEqual(['Playback', 'Subtitles and Languages', 'Admin Portal'])
  expect(sections[0]!.changedAt).toBe('2026-11-01T00:00:00Z')
  expect(sections[1]!.changedAt).toBe('2026-12-05T00:00:00Z')
})

test('titles with their own choice give one line, even with nothing else saved', () => {
  expect(preferenceSections({ items: [], title_count: 3 })).toEqual([
    { area: 'Subtitles and Languages', lines: [], changedAt: null, note: '3 titles have their own audio or subtitle choice.' },
  ])
  expect(preferenceSections({ items: [], title_count: 0 })).toEqual([])
})
