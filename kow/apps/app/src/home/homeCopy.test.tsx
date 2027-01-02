import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, renderHook, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { forgetUnsaved } from '@kow/shared'
import { dropCachedTitle, readHomeCopy, saveHomeCopy, type HomeCopy } from './homeCopy'
import type { Title } from './model'
import { useContinueWatching, useDeferredRows, useHomeRows } from './useHomeRows'
import { useSaveHomeCopy } from './useSaveHomeCopy'

const PREFIX = 'kow.home.copy:'
const A = 'https://moss.test:alice'
let client: QueryClient
const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>

const card = (id: string, extra: Partial<Title> = {}): Title => ({ id, title: id, year: 2020, kind: 'movie', genres: [], hue: 1, meta: '', ...extra })
const moss = (id: string) => ({ id, title: id, kind: 'movie', genres: [], playable: true })
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const doc = (over: Partial<HomeCopy> = {}): HomeCopy => ({ v: 1, at: Date.now(), fixed: { just_added: [card('Old')], top_rated: [] }, shelves: [], deferred: {}, heroes: {}, ...over })
const seed = (scope: string, value: unknown) => localStorage.setItem(PREFIX + scope, typeof value === 'string' ? value : JSON.stringify(value))
const copyWrites = (set: { mock: { calls: unknown[][] } }) => set.mock.calls.filter(([key]) => String(key).startsWith(PREFIX)).length

/** moss answers for Home: the fixed rows, the libraries and the collections. */
function mossAnswers(over: { rows?: Record<string, unknown[]>; libraries?: { id: string; name: string }[]; fail?: boolean } = {}) {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const path = String(url)
    if (over.fail) return json({}, 500)
    if (path.includes('/continue-watching')) return json({ items: [] })
    if (path.includes('/rows/')) return json({ items: over.rows?.[/rows\/(\w+)/.exec(path)![1]!] ?? [], next_cursor: null })
    if (path.includes('/collections')) return json({ items: [] })
    if (path.includes('/libraries')) return json({ items: over.libraries ?? [] })
    return json({})
  }))
}

/** What Home's top level does with the copy. */
const NONE: readonly string[] = []
const ALL_ON: Record<string, boolean> = {}
const useHome = (scope: string, first = TOP, asksContinue = true, order = NONE, shownRows = ALL_ON) => {
  useSaveHomeCopy(scope, order, shownRows)
  const resuming = useContinueWatching(scope, asksContinue)
  return { ...useHomeRows(scope, first, false), shelves: useDeferredRows(scope).shelves, resuming }
}
const TOP: ReadonlySet<string> = new Set(['just_added', 'top_rated'])

beforeEach(() => { client = new QueryClient({ defaultOptions: { queries: { retry: false } } }) })
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  localStorage.clear()
  forgetUnsaved()
})

test('an empty, damaged, old or wrong copy reads as none, and a row with one bad card is left out', () => {
  expect(readHomeCopy(A)).toBeUndefined()
  for (const bad of ['', '{nope', '[]', 'null', '7', JSON.stringify({ ...doc(), v: 2 }), JSON.stringify({ ...doc(), at: 'now' }), JSON.stringify({ ...doc(), shelves: 'x' }),
    JSON.stringify(doc({ at: Date.now() - 25 * 60 * 60 * 1000 }))]) {
    seed(A, bad)
    expect(readHomeCopy(A)).toBeUndefined()
  }
  seed(A, { ...doc(), fixed: { just_added: [card('Ok')], top_rated: [card('Ok'), { id: 7 }] }, shelves: [{ id: 'l1', name: 'Films', kind: 'library' }, { id: 'x' }] })
  expect(readHomeCopy(A)?.fixed).toEqual({ just_added: [card('Ok')] })
  expect(readHomeCopy(A)?.shelves).toEqual([{ id: 'l1', name: 'Films', kind: 'library' }])
})

test('the old per-row keys are deleted once, at the first write', async () => {
  vi.resetModules()
  const { saveHomeCopy: save } = await import('./homeCopy') // a new page load: nothing was deleted yet
  localStorage.setItem('kow.home.rows.v1:https://moss.test:alice', '{"fixed:just_added":{"updated":1,"items":[]}}')
  localStorage.setItem('kow.home.layout', '{"continueWatching":false}')
  localStorage.setItem('kow.pins', '[]')
  save(A, { fixed: { just_added: [card('A')] }, shelves: [], deferred: {} })
  expect(Object.keys(localStorage).filter((k) => k.startsWith('kow.home.rows.v1:') || k === 'kow.home.layout')).toEqual([])
  expect(localStorage.getItem('kow.pins')).toBe('[]')
  localStorage.setItem('kow.home.rows.v1:late', '{}')
  save(A, { fixed: { just_added: [card('B')] }, shelves: [], deferred: {} })
  expect(localStorage.getItem('kow.home.rows.v1:late')).toBe('{}')
})

test('the same answers a second time write nothing', async () => {
  mossAnswers({ rows: { just_added: Array.from({ length: 12 }, (_, i) => moss(`New${i}`)) } })
  const first = renderHook(() => useHome(A), { wrapper })
  await waitFor(() => expect(localStorage.getItem(PREFIX + A)).not.toBeNull())
  first.unmount()
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const set = vi.spyOn(Storage.prototype, 'setItem')
  const second = renderHook(() => useHome(A), { wrapper })
  await waitFor(() => expect(second.result.current.ready).toBe(true))
  await new Promise((resolve) => setTimeout(resolve, 900))
  expect(copyWrites(set)).toBe(0)
})

const resuming = (id: string, playId: string): Title => card(id, { kind: 'series', playId, resume: { label: 'S1 E2', pos: 0.5, at: 600_000, left: '10 min left' } })

test('a dropped title leaves the saved Continue watching, as the title or as the item it plays, and its hero', () => {
  saveHomeCopy(A, { fixed: {}, shelves: [], deferred: {}, continue: [resuming('s1', 'e1'), resuming('s2', 'e2')], heroes: { 'series:s1': { tagline: 'a' }, 'series:s2': { tagline: 'b' } } })
  const restore = dropCachedTitle('s1')
  expect(readHomeCopy(A)?.continue?.map((t) => t.id)).toEqual(['s2'])
  expect(Object.keys(readHomeCopy(A)?.heroes ?? {})).toEqual(['series:s2'])
  restore()
  expect(readHomeCopy(A)?.continue?.map((t) => t.id)).toEqual(['s1', 's2'])
  dropCachedTitle('e2')
  expect(readHomeCopy(A)?.continue?.map((t) => t.id)).toEqual(['s1'])
})

test('a Home that does not ask for a row still saves its copy, without that row', async () => {
  mossAnswers({ rows: { just_added: [moss('New')], top_rated: [moss('Best')] }, libraries: [{ id: 'l1', name: 'Films' }] })
  renderHook(() => useHome(A, new Set(['top_rated']), false), { wrapper })
  await waitFor(() => expect(readHomeCopy(A)?.fixed.top_rated?.map((t) => t.id)).toEqual(['Best']))
  expect(readHomeCopy(A)?.fixed).not.toHaveProperty('just_added')
  expect(readHomeCopy(A)?.continue).toBeUndefined()
  expect(vi.mocked(fetch).mock.calls.map(([url]) => String(url)).filter((url) => /continue-watching|just_added/.test(url))).toEqual([])
})

test('a copy that cannot hold every shelf keeps the ones at the top of the person\'s order', async () => {
  mossAnswers({ libraries: Array.from({ length: 40 }, (_, i) => ({ id: `l${i}`, name: `Library ${i}` })) })
  const order = ['library:l39', 'row:continue']
  renderHook(() => useHome(A, TOP, true, order), { wrapper })
  await waitFor(() => expect(readHomeCopy(A)?.shelves).toHaveLength(32))
  expect(readHomeCopy(A)?.shelves.map((s) => s.id)).toEqual([...Array.from({ length: 31 }, (_, i) => `l${i}`), 'l39'])
})

test('a shelf that is off is not in the copy, and takes no place of one that shows', async () => {
  mossAnswers({ libraries: Array.from({ length: 34 }, (_, i) => ({ id: `l${i}`, name: `Library ${i}` })) })
  const off = { 'library:l0': false, 'library:l1': false }
  renderHook(() => useHome(A, TOP, true, NONE, off), { wrapper })
  await waitFor(() => expect(readHomeCopy(A)?.shelves.map((s) => s.id)).toEqual(Array.from({ length: 32 }, (_, i) => `l${i + 2}`)))
})
