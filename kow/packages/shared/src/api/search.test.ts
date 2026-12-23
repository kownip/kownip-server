import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { settingSuggestions, type SettingArea } from './search'

let calls: ReturnType<typeof vi.fn>


beforeEach(() => {
  calls = vi.fn()
  vi.stubGlobal('fetch', calls)
})

afterEach(() => {
  vi.unstubAllGlobals()
})

test('recent searches are newest first, de-duplicated, capped and clearable', async () => {
  const { rememberSearch, recentSearches, clearRecentSearches, RECENT_MAX } = await import('./search')
  localStorage.clear()
  rememberSearch('dune')
  rememberSearch('Batman')
  rememberSearch('DUNE')
  expect(recentSearches()).toEqual(['DUNE', 'Batman'])
  for (let i = 0; i < 20; i++) rememberSearch(`q${i}`)
  expect(recentSearches()).toHaveLength(RECENT_MAX)
  expect(recentSearches()[0]).toBe('q19')
  clearRecentSearches()
  expect(recentSearches()).toEqual([])
})

const AREAS: SettingArea[] = [
  { area: 'appearance', keys: [{ id: 'user.settings.appearance.scheme', key: 'scheme', label: 'Colour scheme', scope: 'user' }] },
  {
    area: 'playback',
    keys: [
      { id: 'admin.settings.playback.link_ttl', key: 'link_ttl', label: 'Playback link lifetime', scope: 'admin' },
      { id: 'user.settings.playback.audio_language', key: 'audio_language', label: 'Default audio language', scope: 'user' },
    ],
  },
  { area: 'server', keys: [{ id: 'admin.settings.server.log_level', key: 'log_level', label: 'Log level', scope: 'admin' }] },
]

test('settingSuggestions completes areas and keys in the dotted form', () => {
  expect(settingSuggestions(AREAS, 'playback')).toEqual([])
  expect(settingSuggestions(AREAS, '.')).toEqual(['appearance.', 'playback.', 'server.'])
  expect(settingSuggestions(AREAS, 'admin.')).toEqual(['admin.playback.', 'admin.server.'])
  expect(settingSuggestions(AREAS, 'user.')).toEqual(['user.appearance.', 'user.playback.'])
  expect(settingSuggestions(AREAS, 'user.pl')).toEqual(['user.playback.'])
  expect(settingSuggestions(AREAS, 'playback.')).toEqual(['playback.link_ttl', 'playback.audio_language'])
  expect(settingSuggestions(AREAS, 'playback.aud')).toEqual(['playback.audio_language'])
  expect(settingSuggestions(AREAS, 'admin.playback.')).toEqual(['admin.playback.link_ttl'])
  expect(settingSuggestions(AREAS, 'nothing.x')).toEqual([])
  expect(settingSuggestions(AREAS, '.', 2)).toHaveLength(2)
})

test('a text with no letter or digit finds nothing and asks moss nothing', async () => {
  const { searchCatalog, searchOnline, adminSearch } = await import('./search')
  for (const q of ['🎬', ' ?! ', '.']) {
    await expect(searchCatalog({ q })).resolves.toEqual({ items: [], next_cursor: null })
    await expect(searchOnline({ q })).resolves.toEqual({ items: [], providers: [] })
    await expect(adminSearch(q)).resolves.toEqual({ items: [] })
  }
  expect(calls).not.toHaveBeenCalled()
})

test('a search text is cut to what moss takes, by characters', async () => {
  const { searchText, SEARCH_MAX } = await import('./search')
  expect(searchText(`  ${'a'.repeat(500)}  `)).toBe('a'.repeat(SEARCH_MAX))
  expect([...searchText('𝔸'.repeat(300))]).toHaveLength(SEARCH_MAX)
  expect(searchText(' dune ')).toBe('dune')
})
