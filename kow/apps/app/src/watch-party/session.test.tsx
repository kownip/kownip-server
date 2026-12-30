import { useEffect } from 'react'
import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { WATCH_PARTY_KEYS } from '../queries/watchParty'
import { farewellText, WatchPartyRoot, useWatchPartySession, type WatchPartySession } from './session'
import { makeRoom, makeWatchParty } from './testing'
import { WatchPartyContext, type WatchParty } from './useWatchParty'

const auth = vi.hoisted(() => ({ state: { status: 'signedIn', user: { id: 1 } } as unknown }))
const provider = vi.hoisted(() => ({ url: null as string | null, urls: [] as (string | null)[], onUnauthenticated: undefined as undefined | (() => void), deviceId: '' }))
vi.mock('@kow/shared', async (orig) => ({ ...(await orig<object>()), useAuth: () => ({ state: auth.state }) }))
vi.mock('./WatchPartyProvider', () => ({
  WatchPartyProvider: (p: { url: string | null; deviceId: string; onUnauthenticated?: () => void; children: React.ReactNode }) => {
    provider.url = p.url
    provider.deviceId = p.deviceId
    if (provider.urls.at(-1) !== p.url) provider.urls.push(p.url)
    provider.onUnauthenticated = p.onUnauthenticated
    return <>{p.children}</>
  },
}))

const seen = { session: null as WatchPartySession | null }
const Probe = () => { const s = useWatchPartySession(); useEffect(() => { seen.session = s }); return null }
const session = new Proxy({} as WatchPartySession, { get: (_, k) => (seen.session as unknown as Record<string, unknown>)[k as string] })
const client = new QueryClient()
const tree = () => <QueryClientProvider client={client}><WatchPartyRoot><Probe /></WatchPartyRoot></QueryClientProvider>
const signedIn = (id: number) => ({ status: 'signedIn', user: { id } })

afterEach(() => { cleanup(); auth.state = signedIn(1); provider.url = null; provider.urls = []; client.clear() })

test.each([['no_access', /a title that you have no access to/], ['need_share', /a title that you have no access to/], ['access_revoked', /no longer have access to the title/], ['sharing_off', /can no longer be shared with you/], ['kicked', /^The host removed you from the room\. You can join again when the host invites you\.$/]])('a member who is out of the room for %s reads why', (reason, words) => {
  expect(farewellText({ kind: 'removed', reason })).toMatch(words)
})

test('a room does not outlive its user: sign-out and another sign-in leave no room, socket or cached room', () => {
  auth.state = signedIn(1)
  const view = render(tree())
  act(() => session.enter({ id: 'r1' }))
  expect(provider.url).toContain('/watch-party/rooms/r1/ws')
  client.setQueryData(WATCH_PARTY_KEYS.current, { id: 'r1' })
  client.setQueryData(WATCH_PARTY_KEYS.list, { items: [] })

  auth.state = { status: 'signedOut' }
  view.rerender(tree())
  expect(session.entered).toBeNull()
  expect(provider.url).toBeNull()

  auth.state = signedIn(2)
  view.rerender(tree())
  expect(session.entered).toBeNull()
  expect(provider.url).toBeNull()
  expect(client.getQueryData(WATCH_PARTY_KEYS.current)).toBeUndefined()
  expect(client.getQueryData(WATCH_PARTY_KEYS.list)).toBeUndefined()
})

test('an unauthenticated error from the socket leaves the room without a farewell', () => {
  render(tree())
  act(() => session.enter({ id: 'r1' }))
  act(() => provider.onUnauthenticated?.())
  expect(session.entered).toBeNull()
  expect(session.farewell).toBeNull()
})

// A member of a room is in it: no "Resume" step.
const member = (room: { id: string } | null) => vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
  const path = String(input).replace(/^.*\/api\/v1/, '')
  if (path === '/watch-party/rooms/current' && room) return new Response(JSON.stringify({ code: 'C', name: 'weebers', item: null, ...room }), { status: 200 })
  return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })
}))

test('a room that closes says its farewell once and ends the session', async () => {
  member(null)
  const asked = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).endsWith('/watch-party/rooms/current')).length
  const room = (value: WatchParty) => <WatchPartyContext.Provider value={value}>{tree()}</WatchPartyContext.Provider>
  const view = render(room(makeWatchParty()))
  act(() => session.enter({ id: 'r1' }))
  const closed = { kind: 'ended', reason: 'host_ended' } as const
  view.rerender(room(makeWatchParty({ closed })))
  expect(session.farewell).toBe('The room ended.')
  expect(session.entered).toBeNull()
  await waitFor(() => expect(asked()).toBeGreaterThan(0))
  act(() => session.clearFarewell())
  view.rerender(room(makeWatchParty({ closed })))
  view.rerender(room(makeWatchParty({ closed })))
  expect(session.farewell).toBeNull()
  view.rerender(room(makeWatchParty({ closed: { kind: 'removed', reason: 'kicked' } })))
  expect(session.farewell).toBe('The host removed you from the room. You can join again when the host invites you.')
  vi.unstubAllGlobals()
})

test('a room the person left before is not entered again when the next room lets go of them', async () => {
  member({ id: 'r1' }) // moss answered this before it had the leave of r1
  const room = (value: WatchParty) => <WatchPartyContext.Provider value={value}>{tree()}</WatchPartyContext.Provider>
  const view = render(room(makeWatchParty()))
  await waitFor(() => expect(session.entered).toEqual({ id: 'r1', auto: true }))
  act(() => session.exit())
  act(() => session.enter({ id: 'r2' }))
  view.rerender(room(makeWatchParty({ closed: { kind: 'removed', reason: 'no_access' } })))
  expect(session.entered).toBeNull()
  expect(session.farewell).toMatch(/a title that you have no access to/)
  act(() => session.enter({ id: 'r1' })) // the person's own choice still counts
  expect(session.entered).toEqual({ id: 'r1' })
  vi.unstubAllGlobals()
})

test('two open pages of one browser have two ids in the room', () => {
  render(tree())
  const first = provider.deviceId
  cleanup()
  render(tree())
  expect(first).not.toBe('')
  expect(provider.deviceId).not.toBe(first)
})

test('release makes the room one that the page entered by itself, and claim takes it again', () => {
  render(tree())
  act(() => session.release())
  expect(session.entered).toBeNull()
  act(() => session.enter({ id: 'r1' }))
  act(() => session.release())
  expect(session.entered).toEqual({ id: 'r1', auto: true })
  act(() => session.claim())
  expect(session.entered).toEqual({ id: 'r1', auto: false })
})

/** The room as moss has it: the person is a member until a connection of theirs says `leave`. */
const mossWith = (o: { member: boolean; up?: boolean }) => {
  const moss = { up: true, ...o, said: [] as string[][] }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    if (!moss.up) throw new TypeError('Failed to fetch')
    if (String(input).endsWith('/watch-party/rooms/current') && moss.member) return new Response(JSON.stringify({ id: 'r1', code: 'C', name: 'weebers', item: null }), { status: 200 })
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })
  }))
  vi.stubGlobal('WebSocket', class {
    onopen?: () => void
    onmessage?: (e: { data: string }) => void
    onclose?: () => void
    private frames: string[] = []
    constructor(readonly url: string) {
      if (!url.includes('/rooms/r1/ws')) throw new Error(url)
      moss.said.push(this.frames)
      queueMicrotask(() => (moss.up ? this.onopen?.() : this.onclose?.()))
    }
    send(data: string) {
      const { t } = JSON.parse(data) as { t: string }
      this.frames.push(t)
      if (t === 'hello') this.onmessage?.({ data: JSON.stringify({ t: 'welcome', member_id: 'u:x', user_id: 'u', server_now: 1, room: makeRoom() }) })
      if (t === 'leave') { moss.member = false; this.onclose?.() }
    }
    close() {}
  })
  return moss
}
const next = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))
const lines = () => { localStorage.clear(); vi.useFakeTimers({ shouldAdvanceTime: true }) }
const linesEnd = () => { cleanup(); vi.useRealTimers(); vi.unstubAllGlobals(); localStorage.clear() }

test('a room left without a line is not entered again, also by a new page, and moss hears it when it is back', async () => {
  lines()
  const moss = mossWith({ member: true })
  render(tree())
  await next(100)
  expect(session.entered).toEqual({ id: 'r1', auto: true })
  moss.up = false
  act(() => session.exit('left'))
  await next(20_000)
  expect(moss.said.flat()).toEqual([])
  // The page is loaded again, and moss still counts the person in the room.
  cleanup()
  client.clear()
  moss.up = true
  render(tree())
  await next(50)
  expect(session.entered).toBeNull()
  await next(12_000)
  expect(moss.said).toEqual([['hello', 'leave']])
  expect(session.entered).toBeNull()
  // Moss does not count them any more: that is the end of it.
  const asked = vi.mocked(fetch).mock.calls.length
  await next(60_000)
  expect(moss.said).toHaveLength(1)
  expect(vi.mocked(fetch).mock.calls.length - asked).toBeLessThan(3)
  linesEnd()
})

test('a leave that moss has heard opens no connection', async () => {
  lines()
  const moss = mossWith({ member: true })
  render(tree())
  await next(100)
  moss.member = false
  act(() => session.exit('left'))
  await next(30_000)
  expect(moss.said).toEqual([])
  linesEnd()
})

test('a person who enters the room again has not left it', async () => {
  lines()
  const moss = mossWith({ member: true })
  render(tree())
  await next(100)
  moss.up = false
  act(() => session.exit('left'))
  await next(100)
  act(() => session.enter({ id: 'r1' }))
  moss.up = true
  await next(30_000)
  expect(moss.said).toEqual([])
  expect(session.entered).toEqual({ id: 'r1' })
  linesEnd()
})

test('a page that only closes the room does not leave it', async () => {
  lines()
  const moss = mossWith({ member: true })
  render(tree())
  await next(100)
  act(() => session.exit())
  await next(30_000)
  expect(moss.said).toEqual([])
  linesEnd()
})
