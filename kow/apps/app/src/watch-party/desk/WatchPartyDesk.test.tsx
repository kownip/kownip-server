import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { WatchPartyPage } from '../WatchPartyPage'
import { WatchPartyContext, type WatchParty } from '../useWatchParty'
import { SessionContext, type WatchPartySession } from '../session'
import { makeWatchParty, makeMember, makeRoom } from '../testing'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear() })

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const entry = (o: object = {}) => ({ id: 'r1', name: 'Movie night', host: { id: 'u1', name: 'Alex' }, member_count: 2, members: [], join: 'open', full: false, item: { id: 'm1', title: 'Dune', kind: 'movie' }, ...o })

function mount(watchParty: WatchParty | null, o: { path?: string; rooms?: unknown[]; libraries?: unknown[]; admin?: boolean } = {}) {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input).replace(/^.*\/api\/v1/, '')
    if (path === '/watch-party/rooms/current') return json({ id: 'r1', code: 'CODE99', name: 'Treble', item: null })
    if (path === '/watch-party/rooms') return json({ items: o.rooms ?? [] })
    if (path.startsWith('/watch-party/rooms/r1/invitable')) return json({ items: [] })
    if (path === '/auth/me') return json({ id: 'u1', username: 'admin', display_name: 'Admin', is_admin: o.admin ?? true })
    if (path.startsWith('/libraries')) return json({ items: o.libraries ?? [{ id: 'l1', name: 'Films', kind: 'movies' }] })
    return json({ items: [] })
  }))
  const session: WatchPartySession = { entered: watchParty?.room ? { id: 'r1' } : null, enter: vi.fn(), claim: vi.fn(), release: vi.fn(), exit: vi.fn(), farewell: null, clearFarewell: vi.fn() }
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
<ToastProvider>
      <AuthProvider>
        <MemoryRouter initialEntries={[o.path ?? '/watch-party']}>
          <SessionContext.Provider value={session}>
            <WatchPartyContext.Provider value={watchParty}>
              <Routes><Route path="/watch-party" element={<WatchPartyPage />} /><Route path="/" element={<p>Home page</p>} /></Routes>
            </WatchPartyContext.Provider>
          </SessionContext.Provider>
        </MemoryRouter>
      </AuthProvider>
    </ToastProvider>
</QueryClientProvider>,
  )
  return session
}

const host = { id: 'u1:d1', user_id: 'u1', name: 'Alex' }
const guest = { id: 'u2:d2', user_id: 'u2', name: 'Sam' }
/** Alex hosts; `me` says whose page it is. */
const room = (me: 'host' | 'guest', extra: Partial<WatchParty> = {}) => makeWatchParty({
  room: makeRoom({ name: 'Treble', host: 'u1', phase: 'playing', item_id: null, file_id: null }),
  memberId: me === 'host' ? host.id : guest.id,
  members: [makeMember(host), makeMember({ ...guest, gate: 'joining' }), makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Jo', connected: false })],
  ...extra,
})

test('not in a room: the page offers Create room and Join with a code, lists the rooms as tiles, and a locked one asks for its code', async () => {
  const session = mount(null, { rooms: [entry(), entry({ id: 'r2', name: 'Locked room', join: 'locked', item: undefined })] })
  expect(screen.getByRole('heading', { level: 1, name: 'Watch Party' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Create room' })).toBeTruthy()
  expect(screen.getByRole('textbox', { name: 'Join with a code' })).toBeTruthy()
  expect(await screen.findByText('Movie night')).toBeTruthy()
  expect(screen.getByText('No title yet')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: /^Join Movie night/ }))
  expect(session.enter).toHaveBeenCalledWith({ id: 'r1' })
  fireEvent.click(screen.getByRole('button', { name: /^Join Locked room/ }))
  fireEvent.change(screen.getByRole('textbox', { name: 'Code for Locked room' }), { target: { value: ' ab12 ' } })
  fireEvent.submit(screen.getByRole('textbox', { name: 'Code for Locked room' }).closest('form')!)
  expect(session.enter).toHaveBeenCalledWith({ id: 'r2', code: 'ab12' })
})

test('not in a room: with no rooms the page says so in one block; ?do=create opens the name field and ?do=join focuses the code', async () => {
  mount(null, { path: '/watch-party?do=create' })
  expect(await screen.findByText('No rooms to join right now.')).toBeTruthy()
  expect(screen.getByText('Rooms that people on this server open, or invite you to, show here.')).toBeTruthy()
  expect(screen.getByRole('textbox', { name: 'Room name (optional)' })).toBeTruthy()
  cleanup()
  mount(null, { path: '/watch-party?do=join' })
  expect(document.activeElement).toBe(screen.getByRole('textbox', { name: 'Join with a code' }))
})

const openSettings = () => fireEvent.click(screen.getByRole('button', { name: 'Settings' }))

test('in a room the rail shows the people; Room settings swaps it for the settings, and Close or the button again brings them back', () => {
  mount(room('host'))
  expect(screen.getByRole('complementary', { name: 'People' })).toBeTruthy()
  expect(screen.queryByRole('tab')).toBeNull()
  expect(screen.getByRole('button', { name: 'Settings' }).getAttribute('aria-pressed')).toBe('false')
  openSettings()
  expect(screen.getByRole('complementary', { name: 'Room Settings' })).toBeTruthy()
  expect(screen.queryByRole('region', { name: 'Members' })).toBeNull()
  expect(screen.getByRole('button', { name: 'Settings' }).getAttribute('aria-pressed')).toBe('true')
  fireEvent.click(screen.getByRole('button', { name: 'Close Room Settings' }))
  expect(screen.getByRole('region', { name: 'Members' })).toBeTruthy()
  openSettings()
  openSettings()
  expect(screen.getByRole('region', { name: 'Members' })).toBeTruthy()
  // One Leave Room button stays at the foot of the rail in both. Its dialog offers End room to the host.
  expect(screen.queryByRole('button', { name: 'End room' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Leave Room' }))
  expect(within(screen.getByRole('alertdialog')).getByRole('button', { name: 'End room' })).toBeTruthy()
})

test('Room Settings, host: Room, Playback and Device tabs, the code, the rules, and Leave Room', async () => {
  mount(room('host'))
  openSettings()
  expect(screen.getByRole('heading', { level: 1, name: 'Treble' })).toBeTruthy()
  expect(screen.getByText('Open · 3 of 8')).toBeTruthy()
  expect(screen.getByText('Picking a title')).toBeTruthy()
  const tabs = screen.getAllByRole('tab').map((t) => t.textContent)
  expect(tabs).toEqual(['Room', 'Playback', 'Device'])
  expect(await screen.findByText('CODE99')).toBeTruthy()
  expect(screen.getByRole('button', { name: /^Who Can Join:/ })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Leave Room' })).toBeTruthy()
  fireEvent.click(screen.getByRole('tab', { name: 'Playback' }))
  expect(screen.getByRole('button', { name: /^Who Controls Playback:/ })).toBeTruthy()
  expect(screen.getByRole('button', { name: /^Wait for Slow Members:/ })).toBeTruthy()
  fireEvent.click(screen.getByRole('tab', { name: 'Device' }))
  expect(screen.getByRole('switch', { name: 'Smooth Catch-Up' })).toBeTruthy()
  expect(screen.getByRole('switch', { name: 'Show Sync Meter' })).toBeTruthy()
})

test('Room Settings, member: only the device settings, no tabs and no host setting, and a Leave dialog with no End room', () => {
  mount(room('guest'))
  openSettings()
  expect(screen.queryByRole('tab')).toBeNull()
  expect(screen.getByRole('switch', { name: 'Smooth Catch-Up' })).toBeTruthy()
  expect(screen.getByRole('switch', { name: 'Show Sync Meter' })).toBeTruthy()
  expect(screen.queryByText('Who Can Join')).toBeNull()
  expect(screen.queryByText('Who Controls Playback')).toBeNull()
  expect(screen.queryByText('CODE99')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Leave Room' }))
  expect(within(screen.getByRole('alertdialog')).queryByRole('button', { name: 'End room' })).toBeNull()
})

test('people: one row for each person, you marked, no free seats, an Invite button that opens the drawer; only the host has actions', async () => {
  mount(room('host'))
  const seats = screen.getByRole('region', { name: 'Members' })
  expect(within(seats).getByText('Alex (you)')).toBeTruthy()
  expect(within(seats).getByText('Host')).toBeTruthy()
  expect(within(seats).getByText('Catching up')).toBeTruthy()
  expect(within(seats).getByText('Offline')).toBeTruthy()
  expect(within(seats).queryByText('Free')).toBeNull()
  expect(within(seats).getByRole('button', { name: /^Sam, Catching up\. Actions/ })).toBeTruthy()
  expect(within(seats).queryByRole('button', { name: /^Alex/ })).toBeNull() // not an action on yourself
  fireEvent.click(within(seats).getByRole('button', { name: 'Invite' }))
  expect(await screen.findByRole('textbox', { name: 'Find people to invite' })).toBeTruthy()
  cleanup()
  mount(room('guest'))
  expect(within(screen.getByRole('region', { name: 'Members' })).queryByRole('button', { name: /Actions/ })).toBeNull()
})

test('Back to Home leaves the Watch Party page for Home, outside a room and in a room', () => {
  mount(null)
  fireEvent.click(screen.getByRole('button', { name: 'Back to Home' }))
  expect(screen.getByText('Home page')).toBeTruthy()
  cleanup()
  mount(room('host'))
  fireEvent.click(screen.getByRole('button', { name: 'Back to Home' }))
  expect(screen.getByText('Home page')).toBeTruthy()
})

test.each(['guest', 'host'] as const)('a %s who lost the connection reads that the page is reconnecting, not a state from before', (me) => {
  const lost = room(me, { connected: false })
  lost.room = { ...lost.room!, item_id: 'm1', file_id: 'f1' }
  lost.members = lost.members.map((m) => ({ ...m, gate: 'normal' as const }))
  mount(lost)
  const rows = within(screen.getByRole('region', { name: 'Members' })).getAllByRole('listitem')
  const mine = rows.find((row) => row.textContent!.includes('(you)'))!
  expect(mine.textContent).toContain('Reconnecting…')
  expect(mine.textContent).not.toMatch(/In sync|Host/)
  const head = screen.getByRole('heading', { level: 1, name: 'Treble' }).parentElement!
  expect(head.textContent).toContain('Reconnecting…')
  expect(head.textContent).not.toContain('Playing')
})

test('a room with no title says who picks one, and a host with no library reads why they cannot', async () => {
  mount(room('host'), { admin: false })
  expect(await screen.findByText('Play any title to watch it here.')).toBeTruthy()
  cleanup()
  mount(room('host'), { admin: false, libraries: [] })
  expect(await screen.findByText('You have no library. Ask an administrator for access.')).toBeTruthy()
  expect(screen.queryByText('Play any title to watch it here.')).toBeNull()
  cleanup()
  mount(room('guest'), { admin: false, libraries: [] })
  expect(await screen.findByText('Alex picks what to watch.')).toBeTruthy()
})

test('outside a room a person with no library can still make a room and join one', async () => {
  mount(null, { admin: false, libraries: [], rooms: [entry()] })
  expect(screen.getByRole('button', { name: 'Create room' })).toBeEnabled()
  expect(screen.getByRole('textbox', { name: 'Join with a code' })).toBeEnabled()
  expect(await screen.findByRole('button', { name: /^Join Movie night/ })).toBeEnabled()
})
