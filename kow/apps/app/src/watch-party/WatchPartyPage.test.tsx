import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { WatchPartyInvitePage, WatchPartyPage, WatchPartySettingsPage, WatchPartySettingsSectionPage } from './WatchPartyPage'
import { WatchPartyContext, type WatchParty } from './useWatchParty'
import { SessionContext, type WatchPartySession } from './session'
import { makeWatchParty, makeMember, makeRoom } from './testing'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

/** Turns the phone after `mountPage`: upright has the phone's page, sideways the wide window's desk. */
let turn: (upright: boolean) => void

function mountPage(initial: string, watchParty: WatchParty | null, phone = true, rooms: unknown[] = []) {
  let upright = phone
  const heard = new Set<() => void>()
  turn = (to) => act(() => { upright = to; heard.forEach((f) => f()) })
  // The phone keeps the page of sections; a wide window has the desk (desk/WatchPartyDesk.test.tsx).
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ get matches() { return upright && query.includes('max-width') }, media: query, addEventListener: (_: string, f: () => void) => heard.add(f), removeEventListener: (_: string, f: () => void) => heard.delete(f) })))
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input).replace(/^.*\/api\/v1/, '')
    if (path === '/watch-party/rooms/current') return json({ id: 'r1', code: 'CODE99', name: 'Treble', item: null })
    if (path === '/watch-party/rooms') return json({ items: rooms })
    if (path === '/watch-party/rooms/r1/invitable') return json({ items: [] })
    if (path === '/auth/me') return json({ id: 'u1', username: 'admin', display_name: 'Admin', is_admin: true })
    return json({ items: [] })
  }))
  const session: WatchPartySession = { entered: watchParty?.room ? { id: 'r1' } : null, enter: vi.fn(), claim: vi.fn(), release: vi.fn(), exit: vi.fn(), farewell: null, clearFarewell: vi.fn() }
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
<ToastProvider>
      <AuthProvider>
        <MemoryRouter initialEntries={[initial]}>
          <SessionContext.Provider value={session}>
            <WatchPartyContext.Provider value={watchParty}>
              <Routes>
                <Route path="/watch-party" element={<WatchPartyPage />} />
                <Route path="/watch-party/invite" element={<WatchPartyInvitePage />} />
                <Route path="/watch-party/settings" element={<WatchPartySettingsPage />} />
                <Route path="/watch-party/settings/:section" element={<WatchPartySettingsSectionPage />} />
              </Routes>
            </WatchPartyContext.Provider>
          </SessionContext.Provider>
        </MemoryRouter>
      </AuthProvider>
    </ToastProvider>
</QueryClientProvider>,
  )
}

test('in-room WatchPartyPage keeps Invite and Settings on separate pages rather than inline', async () => {
  const watchParty = makeWatchParty({
    room: makeRoom({ name: 'Treble', item_id: null, file_id: null, phase: 'idle', settings: { name: 'Treble', access: 'open', max_members: 8, control: 'everyone', stall_policy: 'pause_once', gate_timeout_ms: 10_000, auto_next: true, queue_adds: 'ask' } }),
    memberId: 'u1:d1',
    members: [makeMember()],
  })
  mountPage('/watch-party', watchParty)

  expect(screen.getByRole('heading', { level: 1, name: 'Treble' })).toBeTruthy()
  // Main room page does not inline the Invite search field or Room settings controls.
  expect(screen.queryByRole('textbox', { name: 'Find people to invite' })).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Smooth Catch-Up' })).toBeNull()

  // Navigate to Invite page and back.
  fireEvent.click(screen.getByRole('button', { name: 'Invite' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Invite' })).toBeTruthy()
  expect(screen.getByRole('textbox', { name: 'Find people to invite' })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Treble' })).toBeTruthy()

  // Navigate to Settings list, drill into Playback, and return.
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Room Settings' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Room' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Device' })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Playback' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Playback' })).toBeTruthy()
  expect(screen.getByRole('button', { name: /^Wait for Slow Members:/ })).toBeTruthy()
  expect(screen.queryByRole('switch', { name: 'Smooth Catch-Up' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Room Settings' })).toBeTruthy()
})

test('non-host mobile settings pages hide host-only sections and fields', async () => {
  const watchParty = makeWatchParty({
    room: makeRoom({ name: 'Treble', host: 'u2', item_id: null, file_id: null, phase: 'idle' }),
    memberId: 'u1:d1',
    members: [makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' }), makeMember()],
  })
  mountPage('/watch-party/settings/room', watchParty)

  // A direct visit to the host's Room section goes to Room Settings: Device, then Leave Room.
  expect(await screen.findByRole('heading', { level: 1, name: 'Room Settings' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Room' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Playback' })).toBeNull()
  expect(screen.getByRole('button', { name: 'Leave Room' })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Device' }))
  expect(await screen.findByRole('switch', { name: 'Smooth Catch-Up' })).toBeTruthy()
  expect(screen.getByRole('switch', { name: 'Show Sync Meter' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: /^Wait for Slow Members:/ })).toBeNull()
  expect(screen.queryByRole('button', { name: /^Who Can Join:/ })).toBeNull()
})

test('the phone page: Settings beside the name, the members with Invite, then the queue with what plays first; Leave Room is in the settings', async () => {
  const watchParty = makeWatchParty({ room: makeRoom({ name: 'Treble' }), memberId: 'u1:d1', members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })], send: vi.fn() })
  mountPage('/watch-party', watchParty)
  const parts = [
    screen.getByRole('heading', { level: 1, name: 'Treble' }),
    screen.getByRole('button', { name: 'Settings' }),
    screen.getByRole('list', { name: 'Members' }),
    screen.getByRole('button', { name: 'Invite' }),
    screen.getByRole('region', { name: 'Queue' }),
    screen.getByRole('button', { name: /^Open player/ }),
  ]
  for (let i = 1; i < parts.length; i++) expect(parts[i - 1]!.compareDocumentPosition(parts[i]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  expect(screen.queryByRole('button', { name: /Leave|End room/ })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Leave Room' }))
  expect(screen.getByRole('alertdialog')).toHaveTextContent('Sam becomes the host.')
  fireEvent.click(screen.getByRole('button', { name: 'End room' }))
  expect(watchParty.send).toHaveBeenCalledWith({ t: 'end' })
})

test('the phone page out of a room has no Settings button', () => {
  mountPage('/watch-party', null)
  expect(screen.getByRole('heading', { level: 1, name: 'Watch Party' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Settings' })).toBeNull()
})

const upright = () => !document.querySelector('.dk')
const field = (name: string) => screen.getByRole('textbox', { name })
const type = (name: string, value: string) => fireEvent.change(field(name), { target: { value } })

test('a turn of the phone keeps the typed code and the room name, in both directions; Cancel forgets them', () => {
  mountPage('/watch-party', null)
  fireEvent.click(screen.getByRole('button', { name: 'Join with code' }))
  type('Join with a code', 'ABC123')
  turn(false)
  expect(upright()).toBe(false)
  expect(field('Join with a code')).toHaveValue('ABC123')
  fireEvent.click(screen.getByRole('button', { name: 'Create room' }))
  type('Room name (optional)', 'Film night')
  turn(true)
  expect(upright()).toBe(true)
  expect(field('Room name (optional)')).toHaveValue('Film night')
  // The name goes, and the code that was typed first is there again.
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(field('Join with a code')).toHaveValue('ABC123')
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  fireEvent.click(screen.getByRole('button', { name: 'Create room' }))
  expect(field('Room name (optional)')).toHaveValue('')
})

test('a turn of the phone keeps the code typed for a locked room', async () => {
  mountPage('/watch-party', null, true, [{ id: 'r5', name: 'Movie night', host: { id: 'u5', name: 'Alex' }, member_count: 1, members: [], join: 'locked', full: false, item: null }])
  fireEvent.click(await screen.findByRole('button', { name: /^Join Movie night/ }))
  type('Code for Movie night', 'XYZ')
  for (const to of [false, true]) {
    turn(to)
    expect(field('Code for Movie night')).toHaveValue('XYZ')
  }
})

const hosted = (send = vi.fn()) => makeWatchParty({ room: makeRoom({ name: 'Treble' }), memberId: 'u1:d1', members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })], send })

test('in a room, the settings and the invite search of the wide window are there again after a turn and back', () => {
  mountPage('/watch-party', hosted(), false)
  fireEvent.click(screen.getByRole('button', { name: 'Invite' }))
  type('Find people to invite', 'sa')
  turn(true)
  turn(false)
  expect(field('Find people to invite')).toHaveValue('sa')
  fireEvent.click(within(screen.getByRole('dialog', { name: 'Invite' })).getByRole('button', { name: 'Close' }))
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  type('Name', 'Bass')
  turn(true)
  expect(screen.getByRole('heading', { level: 1, name: 'Treble' })).toBeTruthy()
  turn(false)
  expect(field('Name')).toHaveValue('Bass')
  // Closing the settings forgets a name that was not saved.
  fireEvent.click(screen.getByRole('button', { name: 'Close Room Settings' }))
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  expect(field('Name')).toHaveValue('Movie night')
})

test('a new member limit is sent when the phone turns before the steps are sent', () => {
  const send = vi.fn()
  mountPage('/watch-party', hosted(send), false)
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  fireEvent.click(within(screen.getByRole('group', { name: 'Member Limit' })).getAllByRole('button').at(-1)!)
  expect(send).not.toHaveBeenCalled()
  turn(true)
  expect(send).toHaveBeenCalledExactlyOnceWith({ t: 'set_settings', max_members: expect.any(Number) })
})
