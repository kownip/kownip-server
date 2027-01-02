import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { tokensChrome } from './TokensChrome'
import { HomePage } from './HomePage'
import { FOLLOWED } from '../preferences/follow/docs'
import { FakeMoss } from '../preferences/follow/fakeMoss'
import { PreferenceFollower } from '../preferences/follow/follower'

vi.mock('../events/EventStream', async (original) => ({ ...(await original()), useFollowsUser: () => true }))

let moss: FakeMoss
let follower: PreferenceFollower
const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } })
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
const blocks = () => document.querySelectorAll('.hm-main > .hm-shelf .hm-row--sk')
const nothing = () => {
  expect(document.querySelector('.hero')).toBeNull()
  expect([...document.querySelectorAll('.hm-main h2')].map((h) => h.textContent).join('')).toBe('')
}

/** A person signs in for the first time in this browser. moss answers everything but their settings at once. */
async function signIn() {
  moss = new FakeMoss()
  moss.docs.set('home', { version: 1, heroBanner: false, shownRows: { 'row:continue': false } })
  moss.other = (path) => (path.endsWith('/auth/me') ? json({ id: 'u1', username: 'bo', is_admin: false })
    : path.endsWith('/libraries') ? json({ items: [{ id: 'l1', name: 'Films', kind: 'movies' }] })
      : path.includes('/rows/just_added') ? json({ items: [{ id: 't1', kind: 'movie', title: 'Ashfall Tapes', genres: [], playable: true }], has_more: false })
        : json({ items: [], has_more: false }))
  moss.holdReads()
  vi.stubGlobal('fetch', moss.fetch)
  follower = new PreferenceFollower(FOLLOWED, 'u1')
  follower.start()
  follower.pullAll()
  render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><AuthProvider><MemoryRouter><ToastProvider><HomePage chrome={tokensChrome} /></ToastProvider></MemoryRouter></AuthProvider></QueryClientProvider>)
  await pass(0)
}

beforeEach(() => { localStorage.clear(); vi.useFakeTimers() })
afterEach(() => { follower.stop(); cleanup(); vi.useRealTimers(); vi.unstubAllGlobals(); localStorage.clear() })

test('a slow answer for the layout shows rows with no names and no banner, then the Home of the person', async () => {
  await signIn()
  await pass(290)
  expect(blocks()).toHaveLength(0)
  await pass(20)
  expect(blocks()).toHaveLength(3)
  nothing()
  await pass(5000)
  expect(blocks()).toHaveLength(3)
  nothing()
  moss.release()
  await pass(50)
  expect(screen.getByRole('heading', { name: 'Just Added' })).toBeInTheDocument()
  expect(screen.queryByText('Continue Watching')).toBeNull()
  expect(document.querySelector('.hero')).toBeNull()
})

test('a layout that an older kownip left in this browser is not used, and does not replace what moss has', async () => {
  localStorage.setItem('kow.prefs.owner', '"u1"')
  localStorage.setItem('kow.prefs.seeded.u1', '["home"]')
  localStorage.setItem('kow.home.layout', JSON.stringify({ heroBanner: true, continueWatching: false, rowOrder: 'default', customOrder: ['library:l1'] }))
  const seen = new Set<string>()
  const watch = new MutationObserver(() => { for (const h of document.querySelectorAll('.hm-main h2')) seen.add(h.textContent) })
  watch.observe(document.body, { childList: true, subtree: true })
  await signIn()
  nothing()
  moss.release()
  await pass(1000)
  watch.disconnect()
  expect(screen.getByRole('heading', { name: 'Just Added' })).toBeInTheDocument()
  expect(seen).not.toContain('Continue Watching')
  expect(moss.puts('home')).toEqual([])
})

test('a fast answer shows no blocks for the layout at any time', async () => {
  await signIn()
  const seen: number[] = []
  const watch = new MutationObserver(() => seen.push(document.querySelectorAll('.hm-main[aria-busy] .hm-row--sk').length))
  watch.observe(document.body, { childList: true, subtree: true })
  await pass(200)
  moss.release()
  await pass(1000)
  watch.disconnect()
  expect(screen.getByRole('heading', { name: 'Just Added' })).toBeInTheDocument()
  expect(Math.max(...seen)).toBe(0)
})
