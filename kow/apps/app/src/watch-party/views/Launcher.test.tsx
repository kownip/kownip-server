import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { WatchPartyWidget } from '../WatchPartyWidget'
import { WatchPartyContext, type WatchParty } from '../useWatchParty'
import { SessionContext, type WatchPartySession } from '../session'
import { makeWatchParty, makeMember, makeRoom } from '../testing'
import { PlayContext, type PlayFn } from '../../player/context'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } })
const entry = (n: number, o: object = {}) => ({ id: `r${n}`, name: `Room ${n}`, host: { id: 'u1', name: 'Alex' }, member_count: 2, members: [], join: 'open', full: false, item: { id: 'm1', title: 'Dune', kind: 'movie' }, ...o })

function Where() { const l = useLocation(); return <output data-testid="where">{l.pathname}{l.search}</output> }

function mount(watchParty: WatchParty | null, rooms: unknown[] = [], play: PlayFn = () => {}) {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input).replace(/^.*\/api\/v1/, '')
    return json(path === '/watch-party/rooms' ? { items: rooms } : { items: [] })
  }))
  const session: WatchPartySession = { entered: null, enter: vi.fn(), claim: vi.fn(), release: vi.fn(), exit: vi.fn(), farewell: null, clearFarewell: vi.fn() }
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={['/home']}>
        <SessionContext.Provider value={session}>
          <PlayContext.Provider value={play}><WatchPartyContext.Provider value={watchParty}><WatchPartyWidget /><Where /></WatchPartyContext.Provider></PlayContext.Provider>
        </SessionContext.Provider>
      </MemoryRouter>
    </QueryClientProvider>,
  )
  fireEvent.click(screen.getByRole('button', { name: /^Watch Party/ }))
  return session
}

test('the header menu outside a room: what a room is, three open rooms to read, and Open Watch Party', async () => {
  const session = mount(null, [entry(1), entry(2, { join: 'locked' }), entry(3), entry(4)])
  expect(await screen.findByText('Room 1')).toBeTruthy()
  expect(screen.queryByText(/^Watch a title with other people/)).toBeNull() // no description: the page has it
  expect(screen.getByText('Open now · 4')).toBeTruthy()
  expect(screen.getByText('Room 3')).toBeTruthy()
  expect(screen.queryByText('Room 4')).toBeNull()
  expect(screen.getByText('and 1 more')).toBeTruthy()
  // Information only: the rooms are joined, and rooms are made, on the Watch Party page.
  expect(screen.queryByRole('button', { name: /^Join/ })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Create room' })).toBeNull()
  expect(screen.queryByRole('textbox')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: /^Open Watch Party/ }))
  expect(screen.getByTestId('where').textContent).toBe('/watch-party')
  expect(session.enter).not.toHaveBeenCalled()
})

test('the header menu outside a room with no open rooms says so and still opens the page', async () => {
  mount(null)
  expect(await screen.findByText('No open rooms right now.')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: /^Open Watch Party/ }))
  expect(screen.getByTestId('where').textContent).toBe('/watch-party')
})

test('the header menu in a room: who is here, the host, what plays and who needs attention, then Open room only', () => {
  const watchParty = makeWatchParty({
    room: makeRoom({ phase: 'playing', rev: 7 }), memberId: 'u1:d1',
    members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Jo', gate: 'joining' })],
  })
  mount(watchParty)
  expect(screen.getByText('You are the host')).toBeTruthy()
  expect(screen.getByText(/^Playing · /)).toBeTruthy()
  expect(screen.getByRole('img', { name: '2 in the room' })).toBeTruthy()
  expect(screen.getByText('Jo is catching up')).toBeTruthy()
  // No room work in the menu: the page has Play and Pause, Invite and Leave.
  for (const name of ['Pause', 'Play', 'Leave', 'Leave Room', 'Copy invite link', 'Watch']) expect(screen.queryByRole('button', { name })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: /^Open room/ }))
  expect(screen.getByTestId('where').textContent).toBe('/watch-party')
})

test('the header menu in a room names the host for a member, and a member who cannot play without "is"', () => {
  const watchParty = makeWatchParty({
    room: makeRoom({ phase: 'paused' }), memberId: 'u3:d3',
    members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Jo', cant_play: 'no_codec' }), makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' })],
  })
  mount(watchParty)
  expect(screen.getByText(/ is the host$/)).toBeTruthy()
  expect(screen.getByText("Jo can't play")).toBeTruthy()
})

test('the header menu in a room with no title yet says how to start one', () => {
  const watchParty = makeWatchParty({ room: makeRoom({ item_id: null }), memberId: 'u1:d1', members: [makeMember()] })
  mount(watchParty)
  expect(screen.getByText('No title yet')).toBeTruthy()
  expect(screen.getByText('Play any title to watch it in the room.')).toBeTruthy()
})

test("the header menu in a room: the title's poster opens it in the player page", () => {
  const play = vi.fn()
  const watchParty = makeWatchParty({ room: makeRoom({ phase: 'paused' }), memberId: 'u1:d1', members: [makeMember()] })
  mount(watchParty, [], play)
  fireEvent.click(screen.getByRole('button', { name: /^Play / }))
  expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: String(makeRoom().item_id), page: true }))
  expect(screen.queryByRole('button', { name: /^Play / })).toBeNull() // the menu closed
})
