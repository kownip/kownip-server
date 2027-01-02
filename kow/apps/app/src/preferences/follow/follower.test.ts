import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, renderHook } from '@testing-library/react'
import { RECENT_SEARCHES, SCHEME, SUBTITLE_STYLE, clearRecentSearches, installScheme, readStored, writeStored } from '@kow/shared'
import { CARD_SIZE } from '../../cardSize'
import { DASHBOARD, PREFS, SETTINGS_ADVANCED, type Prefs } from '../../portalPrefs'
import { CALENDAR_ENABLED, CALENDAR_VIEW, CALENDAR_WEEK_START, HOME_LAYOUT, PINS, SEARCH_VIEW } from '../../storageKeys'
import { BADGE_CHOICES } from '../../badges/model'
import { DISCOVER_CHOICES } from '../../discover/topics'
import { SWIPES, type SwipeSettings } from '../../title/swipeActions'
import { FOLLOWED } from './docs'
import { useSaveFailed } from './failedSaves'
import { FakeMoss } from './fakeMoss'
import { PreferenceFollower } from './follower'

let moss: FakeMoss
let log: ReturnType<typeof vi.fn<(message: string, error: unknown) => void>>
let followers: PreferenceFollower[]

/** A device that signs in: the follower watches the local keys and reads every document. */
async function signIn(user = 'u1') {
  const follower = new PreferenceFollower(FOLLOWED, user, log)
  followers.push(follower)
  follower.start()
  follower.pullAll()
  await follower.idle()
  return follower
}

beforeEach(() => {
  localStorage.clear()
  document.documentElement.removeAttribute('data-scheme')
  moss = new FakeMoss()
  log = vi.fn()
  followers = []
  vi.stubGlobal('fetch', moss.fetch)
})
afterEach(() => {
  followers.forEach((f) => f.stop())
  vi.unstubAllGlobals()
})

test('what moss holds is written into the local keys, in the shapes kow stores', async () => {
  moss.docs.set('appearance', { version: 1, scheme: 'nebula', cardSize: 'x-large', keyboardHelpButton: false })
  moss.docs.set('browse', { version: 1, pinnedLibraries: ['a', 'b'], searchView: 'cards' })
  moss.docs.set('swipe-actions', { version: 1, leftShort: 'none', leftLong: 'play', rightShort: 'restart', rightLong: 'watched' })
  moss.docs.set('recent-searches', { version: 1, items: ['one', 'two'] })
  moss.docs.set('subtitle-style', { version: 1, preset: 'bold', account: { size: 6, edge: 'shadow' } })
  moss.docs.set('admin-portal', { version: 1, refreshSeconds: 60, showAdvancedSettings: true, dashboard: [{ id: 'egress', size: 'large', option: '7d' }, { id: 'from-a-newer-kow', size: 'huge' }] })
  await signIn()
  expect(readStored(SCHEME)).toBe('nebula')
  expect(document.documentElement.getAttribute('data-scheme')).toBe('nebula')
  expect(readStored(CARD_SIZE)).toBe('x-large')
  expect(readStored(PINS)).toEqual(['a', 'b'])
  expect(readStored(SEARCH_VIEW)).toBe('cards')
  expect(readStored(SWIPES)).toEqual({ 'left-short': 'none', 'left-long': 'play', 'right-short': 'restart', 'right-long': 'watched' })
  expect(readStored(RECENT_SEARCHES)).toEqual(['one', 'two'])
  expect(readStored(SUBTITLE_STYLE)).toEqual({ version: 1, preset: 'bold', account: { size: 6, edge: 'shadow' }, device: null })
  expect(readStored(PREFS)).toEqual({ refreshSeconds: 60 })
  expect(readStored(SETTINGS_ADVANCED)).toBe(true)
  expect(readStored(DASHBOARD)).toEqual([{ id: 'egress', size: 'large', option: '7d' }, { id: 'from-a-newer-kow', size: 'huge' }])
  expect(moss.puts()).toEqual([])
  expect(log).not.toHaveBeenCalled()
})

test('a field that moss lacks is uploaded once, merged into the document, and moss\'s own fields stay', async () => {
  writeStored(SCHEME, 'ocean')
  writeStored(CARD_SIZE, 'compact')
  // The keyboard flags made the document; the scheme was chosen on this device before K-X6.
  moss.docs.set('appearance', { version: 1, keyboardHelpButton: false, cardSize: 'large' })
  await signIn()
  expect(moss.puts('appearance')).toHaveLength(1)
  // The scheme is added; the keyboard flag stays; the card size of moss is not replaced by the local 'compact'.
  expect(moss.docs.get('appearance')).toEqual({ version: 1, keyboardHelpButton: false, cardSize: 'large', scheme: 'ocean' })
  expect(readStored(CARD_SIZE)).toBe('large')

  // The next load, even with the field gone from moss, does not upload again.
  moss.docs.set('appearance', { version: 1, keyboardHelpButton: false, cardSize: 'large' })
  followers[0]!.stop()
  await signIn()
  expect(moss.puts('appearance')).toHaveLength(1)
})

test('another account\'s local values are not uploaded into a document that moss has', async () => {
  const mossB = new FakeMoss()
  mossB.docs.set('appearance', { version: 1, keyboardHelpButton: false })
  writeStored(SCHEME, 'ocean')
  await signInAs('a', new FakeMoss())
  await signInAs('b', mossB)
  expect(mossB.puts()).toEqual([])
  expect(mossB.docs.get('appearance')).toEqual({ version: 1, keyboardHelpButton: false })
  expect(readStored(SCHEME)).toBe('moss')
})

test('local values go to moss once, in a document that moss does not have', async () => {
  writeStored(SCHEME, 'ocean')
  writeStored(CARD_SIZE, 'large')
  writeStored(PINS, ['a'])
  writeStored(RECENT_SEARCHES, ['dune'])
  await signIn()
  expect(moss.docs.get('appearance')).toEqual({ version: 1, scheme: 'ocean', cardSize: 'large' })
  expect(moss.docs.get('browse')).toEqual({ version: 1, pinnedLibraries: ['a'] })
  expect(moss.docs.get('recent-searches')).toEqual({ version: 1, items: ['dune'] })
  // Keys that this device has no value for are not made.
  expect(moss.docs.has('swipe-actions')).toBe(false)
  expect(moss.docs.has('subtitle-style')).toBe(false)
  expect(moss.docs.has('admin-portal')).toBe(false)
  expect(moss.puts()).toHaveLength(3)

  // A later sign-in on this browser does not upload again, not even when the key was cleared on moss.
  moss.docs.delete('appearance')
  followers[0]!.stop()
  await signIn()
  expect(moss.puts()).toHaveLength(3)
  expect(moss.docs.has('appearance')).toBe(false)
})

test('the old scheme names are sent as the new ones, and stored as the new ones', async () => {
  for (const [old, now] of [['amber', 'canyon'], ['violet', 'nebula'], ['rose', 'blossom']] as const) {
    // The browser starts over: the follower of the last round is gone before the keys change.
    followers.forEach((f) => f.stop())
    localStorage.clear()
    moss.docs.clear()
    moss.requests.length = 0
    localStorage.setItem('kow-scheme', old)
    installScheme()
    expect(localStorage.getItem('kow-scheme')).toBe(now)
    expect(document.documentElement.getAttribute('data-scheme')).toBe(now)
    await signIn(`u-${old}`)
    expect(moss.puts('appearance').map((r) => r.body)).toEqual([{ version: 1, scheme: now }])
  }
})

test('each setting is sent as the field that moss names', async () => {
  moss.docs.set('browse', { version: 1 })
  moss.docs.set('swipe-actions', { version: 1 })
  moss.docs.set('recent-searches', { version: 1 })
  moss.docs.set('subtitle-style', { version: 1 })
  moss.docs.set('admin-portal', { version: 1 })
  moss.docs.set('calendar', { version: 1, specials: true })
  moss.docs.set('badges', { version: 1, look: 'light' })
  await signIn()
  expect(readStored(BADGE_CHOICES)).toEqual({ look: 'light' })
  writeStored(BADGE_CHOICES, { show: ['rating', 'resolution'], look: 'light' })
  writeStored(CALENDAR_ENABLED, false)
  writeStored(CALENDAR_VIEW, 'week')
  writeStored(CALENDAR_WEEK_START, 'monday')
  writeStored(PINS, ['x', 'y'])
  writeStored(SEARCH_VIEW, 'cards')
  writeStored(SWIPES, { 'left-short': 'play', 'left-long': 'none', 'right-short': 'watched', 'right-long': 'search' } satisfies SwipeSettings)
  writeStored(RECENT_SEARCHES, ['dune'])
  writeStored(PREFS, { refreshSeconds: 15 } satisfies Prefs)
  writeStored(SETTINGS_ADVANCED, true)
  writeStored(DASHBOARD, [{ id: 'users', size: 'small' }])
  writeStored(SUBTITLE_STYLE, { version: 1, preset: 'bold', account: { size: 5 }, device: { size: 8 } })
  await followers.at(-1)!.idle()
  expect(moss.docs.get('browse')).toEqual({ version: 1, pinnedLibraries: ['x', 'y'], searchView: 'cards' })
  expect(moss.docs.get('swipe-actions')).toEqual({ version: 1, leftShort: 'play', leftLong: 'none', rightShort: 'watched', rightLong: 'search' })
  expect(moss.docs.get('recent-searches')).toEqual({ version: 1, items: ['dune'] })
  expect(moss.docs.get('admin-portal')).toEqual({ version: 1, refreshSeconds: 15, showAdvancedSettings: true, dashboard: [{ id: 'users', size: 'small' }] })
  // A save keeps the field that another device set.
  expect(moss.docs.get('calendar')).toEqual({ version: 1, enabled: false, view: 'week', weekStart: 'monday', specials: true })
  expect(moss.docs.get('badges')).toMatchObject({ version: 1, show: ['rating', 'resolution'], look: 'light' })
  // The device layer is not sent: the stored document has the preset and the account layer only.
  expect(moss.docs.get('subtitle-style')).toEqual({ version: 1, preset: 'bold', account: { size: 5 } })
})

test('the settings of the device are never sent, and no other key is written', async () => {
  writeStored(SUBTITLE_STYLE, { version: 1, preset: 'default', account: {}, device: null })
  moss.docs.set('subtitle-style', { version: 1, preset: 'default', account: {} })
  await signIn()
  localStorage.setItem('kow-look', JSON.stringify({ theme: 'dark', reduceTransparency: true }))
  for (const [key, value] of [['kow-look', '{}'], ['kow.rail', '1'], ['kow.libraries.pane', '300'], ['kow.tip.slash', '1'], ['kow.keyboardTip.seen.u1', '1'],
    ['kownip.watchParty.prefs', '{}'], ['kow.home.copy:s:u1', '{}'], ['kow.jobs.table', '{}'], ['kow.player.glass', '{"on":false}']] as const) {
    localStorage.setItem(key, value)
    window.dispatchEvent(new StorageEvent('storage', { key }))
  }
  writeStored(SUBTITLE_STYLE, { version: 1, preset: 'default', account: {}, device: { size: 8 } })
  await followers.at(-1)!.idle()
  // Only the device layer changed, so nothing moss holds changed.
  expect(moss.puts()).toEqual([])
  for (const request of moss.requests) expect(['appearance', 'browse', 'swipe-actions', 'recent-searches', 'subtitle-style', 'admin-portal', 'calendar', 'home', 'badges', 'discover']).toContain(request.key)
})

test('a value moss refuses keeps the local value, is logged, and does not stop later saves', async () => {
  moss.docs.set('appearance', { version: 1 })
  await signIn()
  moss.refuse.set('appearance', 400)
  writeStored(CARD_SIZE, 'large')
  await followers.at(-1)!.idle()
  expect(readStored(CARD_SIZE)).toBe('large')
  expect(log).toHaveBeenCalledWith(expect.stringContaining('refused the preference appearance'), expect.anything())
  moss.refuse.delete('appearance')
  writeStored(SCHEME, 'ocean')
  await followers.at(-1)!.idle()
  // The refused field is not sent again: a refusal is a bug of this client, and the value stays on this device.
  expect(moss.docs.get('appearance')).toEqual({ version: 1, scheme: 'ocean' })
  expect(readStored(CARD_SIZE)).toBe('large')
})

test('Discover pins and the wall view of an older kownip are read as today\'s, and a save does not send them as they were', async () => {
  moss.docs.set('discover', { version: 1, pinned: [{ type: 'anime' }, { type: 'series', language: 'fr', genre: 'Noir' }, { type: 'films' }], view: 'wall' })
  await signIn()
  const pinned = [{ type: 'shows', genre: 'anime' }, { type: 'shows', genre: 'noir', language: 'fr' }]
  expect(readStored(DISCOVER_CHOICES)).toEqual({ pinned })
  // The view that is gone would make moss refuse every later save.
  writeStored(DISCOVER_CHOICES, { ...readStored(DISCOVER_CHOICES), pinned: pinned.slice(1) } as typeof DISCOVER_CHOICES.initial)
  await followers.at(-1)!.idle()
  expect(moss.docs.get('discover')).toEqual({ version: 1, pinned: pinned.slice(1) })
  writeStored(DISCOVER_CHOICES, { ...readStored(DISCOVER_CHOICES), view: 'shelves' })
  await followers.at(-1)!.idle()
  expect(moss.docs.get('discover')).toEqual({ version: 1, pinned: pinned.slice(1), view: 'shelves' })
})

test('a clear of the recent searches follows the user as an empty list', async () => {
  moss.docs.set('recent-searches', { version: 1, items: ['a'] })
  await signIn()
  expect(readStored(RECENT_SEARCHES)).toEqual(['a'])
  clearRecentSearches()
  await followers.at(-1)!.idle()
  expect(moss.docs.get('recent-searches')).toEqual({ version: 1, items: [] })
})

test('a change made while moss was answering is not replaced by the older answer', async () => {
  moss.docs.set('appearance', { version: 1, cardSize: 'compact' })
  moss.holdReads()
  const follower = new PreferenceFollower(FOLLOWED, 'u1', log)
  followers.push(follower)
  follower.start()
  follower.changed(['appearance'])
  await vi.waitFor(() => expect(moss.gets('appearance')).toHaveLength(1))
  writeStored(CARD_SIZE, 'x-large')
  moss.release()
  await follower.idle()
  expect(readStored(CARD_SIZE)).toBe('x-large')
  expect(moss.docs.get('appearance')).toEqual({ version: 1, cardSize: 'x-large' })
})

test('a change made while two reads wait is not replaced by the second one, which begins before the save', async () => {
  moss.docs.set('appearance', { version: 1, cardSize: 'compact' })
  const follower = await signIn()
  moss.holdReads()
  follower.changed(['appearance'])
  follower.changed(['appearance'])
  await vi.waitFor(() => expect(moss.gets('appearance')).toHaveLength(2))
  writeStored(CARD_SIZE, 'x-large')
  moss.release()
  await follower.idle()
  expect(readStored(CARD_SIZE)).toBe('x-large')
  expect(moss.docs.get('appearance')).toEqual({ version: 1, cardSize: 'x-large' })
})

/* Two accounts on one browser: the local keys are not per user, so what A left there must not become B's. Each account
   has its own moss documents (its own FakeMoss); the browser's localStorage is the one shared thing. */
async function signInAs(user: string, account: FakeMoss) {
  followers.forEach((f) => f.stop())
  vi.stubGlobal('fetch', account.fetch)
  const follower = new PreferenceFollower(FOLLOWED, user, log)
  followers.push(follower)
  follower.start()
  follower.pullAll()
  await follower.idle()
  return follower
}

test('another account on this browser never uploads the first account\'s values, and does not show them', async () => {
  const mossA = new FakeMoss()
  const mossB = new FakeMoss()
  writeStored(SCHEME, 'ocean')
  writeStored(PINS, ['a'])
  await signInAs('a', mossA)
  expect(mossA.docs.get('appearance')).toEqual({ version: 1, scheme: 'ocean' })

  // B has nothing on moss: B gets the defaults and uploads nothing.
  await signInAs('b', mossB)
  expect(mossB.puts()).toEqual([])
  expect(mossB.docs.size).toBe(0)
  expect(readStored(SCHEME)).toBe('moss')
  expect(document.documentElement.getAttribute('data-scheme')).toBe('moss')
  expect(readStored(PINS)).toEqual([])

  // B chooses a scheme: that is B's, and goes to B's document only.
  writeStored(SCHEME, 'canyon')
  await followers.at(-1)!.idle()
  expect(mossB.docs.get('appearance')).toEqual({ version: 1, scheme: 'canyon' })
  expect(mossA.docs.get('appearance')).toEqual({ version: 1, scheme: 'ocean' })

  // A signs back in: A's values come from moss, over B's.
  await signInAs('a', mossA)
  expect(readStored(SCHEME)).toBe('ocean')
  expect(document.documentElement.getAttribute('data-scheme')).toBe('ocean')
  expect(readStored(PINS)).toEqual(['a'])
  expect(mossA.puts()).toHaveLength(2)
})

test('another account takes moss\'s values, and the defaults for what moss lacks', async () => {
  const mossB = new FakeMoss()
  mossB.docs.set('appearance', { version: 1, cardSize: 'large' })
  writeStored(SCHEME, 'ocean')
  writeStored(CARD_SIZE, 'compact')
  writeStored(RECENT_SEARCHES, ['secret'])
  writeStored(SUBTITLE_STYLE, { version: 1, preset: 'bold', account: { size: 6 }, device: { size: 9 } })
  await signInAs('a', new FakeMoss())
  await signInAs('b', mossB)
  expect(readStored(CARD_SIZE)).toBe('large')
  expect(readStored(SCHEME)).toBe('moss')
  expect(readStored(RECENT_SEARCHES)).toEqual([])
  // The device layer of the subtitle style stays; the account layer is A's and goes.
  expect(readStored(SUBTITLE_STYLE)).toEqual({ version: 1, preset: SUBTITLE_STYLE.initial.preset, account: SUBTITLE_STYLE.initial.account, device: { size: 9 } })
  expect(mossB.puts()).toEqual([])
})

test('the same account signing in again still uploads nothing new and keeps its local values', async () => {
  const mossA = new FakeMoss()
  writeStored(SCHEME, 'ocean')
  await signInAs('a', mossA)
  mossA.docs.delete('appearance')
  await signInAs('a', mossA)
  expect(readStored(SCHEME)).toBe('ocean')
  expect(mossA.puts()).toHaveLength(1)
})

test('a browser with no recorded owner (settings from before the record) goes to the first account that signs in', async () => {
  writeStored(SCHEME, 'ocean')
  const mossA = new FakeMoss()
  await signInAs('a', mossA)
  expect(mossA.docs.get('appearance')).toEqual({ version: 1, scheme: 'ocean' })
})

/* `home` is an exact document: the local key says what moss has, and nothing else. */
const HOME = 'home'
const failures = () => {
  const { result } = renderHook(() => ({ order: useSaveFailed(HOME, ['customOrder', 'shownRows']), banner: useSaveFailed(HOME, ['heroBanner']) }))
  return result
}

test('the layout of Home is unknown until moss answers, and known after an answer of any kind', async () => {
  moss.holdReads()
  const follower = new PreferenceFollower(FOLLOWED, 'u1', log)
  followers.push(follower)
  follower.start()
  follower.pullAll()
  expect(readStored(HOME_LAYOUT)).toBeNull()
  moss.release()
  await follower.idle()
  expect(readStored(HOME_LAYOUT)).toEqual({})
  expect(moss.puts(HOME)).toEqual([])

  localStorage.clear()
  vi.stubGlobal('fetch', vi.fn(async () => { throw new TypeError('offline') }))
  await signIn('u2')
  expect(readStored(HOME_LAYOUT)).toEqual({})
})

test('the layout of Home follows the user, and a field that moss lacks goes back to its default', async () => {
  moss.docs.set(HOME, { version: 1, heroBanner: false, customOrder: ['library:l1', 'row:continue'], shownRows: { 'row:continue': false } })
  const follower = await signIn()
  expect(readStored(HOME_LAYOUT)).toEqual({ heroBanner: false, customOrder: ['library:l1', 'row:continue'], shownRows: { 'row:continue': false } })
  moss.docs.set(HOME, { version: 1, customOrder: ['library:l1'] })
  follower.changed([HOME])
  await follower.idle()
  expect(readStored(HOME_LAYOUT)).toEqual({ customOrder: ['library:l1'] })
  expect(moss.puts(HOME)).toEqual([])
})

test('fast moves are saved in order: the last one is what moss has, with fewer saves than moves', async () => {
  const follower = await signIn()
  const rows = Array.from({ length: 9 }, (_, i) => `library:l${i}`)
  for (let i = 0; i < 9; i++) writeStored(HOME_LAYOUT, { customOrder: rows.toSpliced(0, 1).toSpliced(i, 0, rows[0]!) })
  await follower.idle()
  const last = [...rows.slice(1), rows[0]]
  expect(moss.docs.get(HOME)).toEqual({ version: 1, customOrder: last })
  expect(readStored(HOME_LAYOUT)?.customOrder).toEqual(last)
  expect(moss.puts(HOME).length).toBeLessThanOrEqual(2)
})

test('a save of Home that fails is taken back and reported for that setting only, until the next change', async () => {
  moss.docs.set(HOME, { version: 1, customOrder: ['library:a', 'library:b'] })
  const follower = await signIn()
  const failed = failures()
  moss.refuse.set(HOME, 500)
  writeStored(HOME_LAYOUT, { customOrder: ['library:b', 'library:a'] })
  await act(() => follower.idle())
  expect(readStored(HOME_LAYOUT)).toEqual({ customOrder: ['library:a', 'library:b'] })
  expect(failed.current).toEqual({ order: true, banner: false })
  moss.refuse.delete(HOME)
  act(() => writeStored(HOME_LAYOUT, { customOrder: ['library:a', 'library:b'], shownRows: { 'library:a': false } }))
  expect(failed.current.order).toBe(false)
  await follower.idle()
  expect(moss.docs.get(HOME)).toEqual({ version: 1, customOrder: ['library:a', 'library:b'], shownRows: { 'library:a': false } })
})

test('a failed save with a newer change behind it is not taken back: the newer save sends both', async () => {
  const follower = await signIn()
  moss.refuse.set(HOME, 500)
  const saved = moss.fetch.getMockImplementation()!
  moss.fetch.mockImplementation(async (url, init) => {
    const answer = await saved(url, init)
    if (init?.method === 'PUT' && moss.refuse.delete(HOME)) writeStored(HOME_LAYOUT, { ...readStored(HOME_LAYOUT), shownRows: { 'row:continue': false } })
    return answer
  })
  writeStored(HOME_LAYOUT, { heroBanner: false })
  await follower.idle()
  await follower.idle()
  expect(moss.docs.get(HOME)).toEqual({ version: 1, heroBanner: false, shownRows: { 'row:continue': false } })
  expect(readStored(HOME_LAYOUT)).toEqual({ heroBanner: false, shownRows: { 'row:continue': false } })
})

test('an answer that is older than what another tab just wrote does not replace it', async () => {
  moss.docs.set(HOME, { version: 1, customOrder: ['library:a'] })
  const follower = await signIn()
  moss.holdReads()
  follower.changed([HOME])
  await vi.waitFor(() => expect(moss.gets(HOME)).toHaveLength(2))
  // The other tab wrote the shared localStorage; its storage event is not here yet.
  localStorage.setItem(HOME_LAYOUT.key, JSON.stringify({ customOrder: ['library:b'] }))
  moss.release()
  await follower.idle()
  expect(readStored(HOME_LAYOUT)).toEqual({ customOrder: ['library:b'] })
})

test('what another tab wrote stays newer until its event is here, also for a second read', async () => {
  moss.docs.set(HOME, { version: 1, customOrder: ['library:a'] })
  const follower = await signIn()
  localStorage.setItem(HOME_LAYOUT.key, JSON.stringify({ customOrder: ['library:b'] }))
  follower.changed([HOME])
  follower.changed([HOME])
  await follower.idle()
  expect(readStored(HOME_LAYOUT)).toEqual({ customOrder: ['library:b'] })
  window.dispatchEvent(new StorageEvent('storage', { key: HOME_LAYOUT.key }))
  await follower.idle()
  expect(readStored(HOME_LAYOUT)).toEqual({ customOrder: ['library:b'] })
  expect(moss.puts(HOME)).toHaveLength(0) // the other tab saves it
})

/** A second tab of this browser: its own copy of the modules, on the same localStorage and moss. */
async function otherTab() {
  vi.resetModules()
  const [{ PreferenceFollower: Follower }, { FOLLOWED: docs }] = await Promise.all([import('./follower'), import('./docs')])
  const follower = new Follower(docs, 'u1', log)
  followers.push(follower as unknown as PreferenceFollower)
  follower.start()
  follower.pullAll()
  await follower.idle()
  return follower
}
/** The browser tells the other tabs of a write. */
const tellTabs = (key: string) => window.dispatchEvent(new StorageEvent('storage', { key }))

test.each([
  ['Home', HOME, HOME_LAYOUT.key, () => writeStored(HOME_LAYOUT, { heroBanner: false })],
  ['the card size', 'appearance', CARD_SIZE.key, () => writeStored(CARD_SIZE, 'large')],
])('with two tabs open, one change of %s is saved once', async (_, doc, key, change) => {
  const mine = await signIn()
  const other = await otherTab()
  const before = moss.puts(doc).length
  change()
  tellTabs(key)
  await Promise.all([mine.idle(), other.idle()])
  expect(moss.puts(doc).length - before).toBe(1)
})

test('with two tabs open, a save that fails is taken back in both, and is not saved by the other one', async () => {
  moss.docs.set(HOME, { version: 1, heroBanner: true })
  const mine = await signIn()
  const other = await otherTab()
  const failed = failures()
  const answer = moss.fetch.getMockImplementation()!
  let refused = false
  moss.fetch.mockImplementation(async (url, init) => {
    if (init?.method !== 'PUT' || refused) return answer(url, init)
    refused = true // only the first save fails
    return new Response(JSON.stringify({ error: { code: 'internal', message: 'x' } }), { status: 500 })
  })
  writeStored(HOME_LAYOUT, { heroBanner: false })
  tellTabs(HOME_LAYOUT.key)
  await act(async () => { await Promise.all([mine.idle(), other.idle()]) })
  tellTabs(HOME_LAYOUT.key)
  await act(async () => { await Promise.all([mine.idle(), other.idle()]) })
  expect(failed.current.banner).toBe(true)
  expect(readStored(HOME_LAYOUT)).toEqual({ heroBanner: true })
  expect(moss.docs.get(HOME)).toEqual({ version: 1, heroBanner: true })
})

test('a tab follows moss again after another tab saved its change', async () => {
  const follower = await signIn()
  localStorage.setItem(HOME_LAYOUT.key, JSON.stringify({ customOrder: ['library:b'] }))
  tellTabs(HOME_LAYOUT.key)
  moss.docs.set(HOME, { version: 1, customOrder: ['library:c'] })
  follower.changed([HOME])
  await follower.idle()
  expect(readStored(HOME_LAYOUT)).toEqual({ customOrder: ['library:c'] })
})

test('another account on this browser does not get the first account\'s Home', async () => {
  const mossA = new FakeMoss()
  const mossB = new FakeMoss()
  await signInAs('a', mossA)
  writeStored(HOME_LAYOUT, { heroBanner: false, customOrder: ['library:secret'] })
  await followers.at(-1)!.idle()
  await signInAs('b', mossB)
  expect(readStored(HOME_LAYOUT)).toEqual({})
  expect(mossB.puts()).toEqual([])
  await signInAs('a', mossA)
  expect(readStored(HOME_LAYOUT)).toEqual({ heroBanner: false, customOrder: ['library:secret'] })
})

test('the badges are unknown until moss answers, and a person who chose nothing gets no document', async () => {
  moss.holdReads()
  const follower = new PreferenceFollower(FOLLOWED, 'u1', log)
  followers.push(follower)
  follower.start()
  follower.pullAll()
  expect(readStored(BADGE_CHOICES)).toBeNull()
  moss.release()
  await follower.idle()
  expect(readStored(BADGE_CHOICES)).toEqual({})
  expect(moss.puts('badges')).toEqual([])
})

test('a save of the badges that fails is taken back and reported', async () => {
  moss.docs.set('badges', { version: 1, look: 'light' })
  const follower = await signIn()
  const { result } = renderHook(() => ({ badges: useSaveFailed('badges'), home: useSaveFailed(HOME) }))
  moss.refuse.set('badges', 500)
  writeStored(BADGE_CHOICES, { look: 'accent' })
  await act(() => follower.idle())
  expect(readStored(BADGE_CHOICES)).toEqual({ look: 'light' })
  expect(result.current).toEqual({ badges: true, home: false })
})
