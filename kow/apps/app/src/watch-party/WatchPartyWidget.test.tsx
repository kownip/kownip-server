import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { PHONE_QUERY, ToastProvider } from '@kow/shared'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { MemoryRouter, useLocation } from 'react-router'
import { WatchPartyWidget } from './WatchPartyWidget'
import { WatchPartyContext, type WatchParty } from './useWatchParty'
import { SessionContext, type WatchPartySession } from './session'
import { expectWire, makeWatchParty, makeMember, makeRoom } from './testing'
import { NoticeContext } from './WatchPartyBridge'
import { OpenItemContext } from '../player/context'
import { watchPartyPrefs, setWatchPartyPrefs } from './prefs'
import { RoomClock, rateState, syncMeterOffset, syncZone } from './RoomClock'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const ref = { id: 'm1', title: 'Dune', kind: 'movie' }
const entry = (o: object = {}) => ({ id: 'r1', name: 'Movie night', host: { id: 'u1', name: 'Alex' }, member_count: 2, members: [], join: 'open', full: false, item: ref, ...o })

function api(routes: Record<string, unknown>) {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input).replace(/^.*\/api\/v1/, '')
    if (path in routes) return json(routes[path])
    return json({ error: { code: 'not_found', message: 'no' } }, 404)
  })
  vi.stubGlobal('fetch', fetchMock)
  return fetchMock
}

function mount(ui: ReactNode, o: { watchParty?: WatchParty | null; session?: Partial<WatchPartySession>; openItem?: string | null } = {}) {
  const session: WatchPartySession = { entered: null, enter: vi.fn(), claim: vi.fn(), release: vi.fn(), exit: vi.fn(), farewell: null, clearFarewell: vi.fn(), ...o.session }
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
<ToastProvider>
      <OpenItemContext.Provider value={o.openItem ?? null}>
        <SessionContext.Provider value={session}>
          <WatchPartyContext.Provider value={o.watchParty ?? null}><MemoryRouter>{ui}</MemoryRouter></WatchPartyContext.Provider>
        </SessionContext.Provider>
      </OpenItemContext.Provider>
    </ToastProvider>
</QueryClientProvider>,
  )
  return session
}

const open = () => fireEvent.click(screen.getByRole('button', { name: /^Watch Party/ }))

const inRoom = (room = {}, me = {}, extra: Partial<WatchParty> = {}) => makeWatchParty({
  room: makeRoom(room), memberId: 'u1:d1', members: [makeMember(me), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam' })], ...extra,
})

test('not in a room: the name is sent when typed, and still no title', async () => {
  const fetchMock = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => init?.method === 'POST' ? json({ id: 'r9', code: 'C', name: 'Fun' }, 201) : json({ items: [] }))
  vi.stubGlobal('fetch', fetchMock)
  mount(<WatchPartyWidget variant="player" />)
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Create room' }))
  fireEvent.change(screen.getByRole('textbox', { name: 'Room name (optional)' }), { target: { value: ' Fun ' } })
  fireEvent.submit(screen.getByRole('textbox', { name: 'Room name (optional)' }).closest('form')!)
  await waitFor(() => expect(fetchMock.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true))
  const post = fetchMock.mock.calls.find(([, init]) => init?.method === 'POST')!
  expect(JSON.parse(String(post[1]!.body))).toEqual({ name: 'Fun' })
})

test('not in a room: Join with code opens the code field in focus; Esc or Cancel brings the two buttons back', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json({ items: [] })))
  mount(<WatchPartyWidget variant="player" />)
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Join with code' }))
  const field = screen.getByRole('textbox', { name: 'Join with a code' })
  expect(document.activeElement).toBe(field)
  expect(screen.queryByRole('button', { name: 'Create room' })).toBeNull()
  fireEvent.keyDown(field, { key: 'Escape' })
  expect(screen.queryByRole('textbox', { name: 'Join with a code' })).toBeNull()
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Join with code' }))
  expect(screen.getByRole('button', { name: 'Create room' })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Join with code' }))
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(screen.getByRole('button', { name: 'Create room' })).toBeTruthy()
})

const idle = { item_id: null, file_id: null, phase: 'idle' } as const

test('after the host stopped the video, the panel shows the room title and who stopped it without the empty placeholder', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night' } })
  mount(<WatchPartyWidget variant="player" />, { watchParty: inRoom({ ...idle, host: 'u2' }, {}, { stoppedBy: 'Sam' }), session: { entered: { id: 'r1' } } })
  open()
  expect(await screen.findByRole('heading', { level: 2, name: 'Movie night' })).toBeTruthy()
  expect(screen.getByText('Sam stopped the video')).toBeTruthy()
  expect(screen.queryByText('No title yet')).toBeNull()
})

test('a locked room asks for the code before it joins', async () => {
  api({ '/watch-party/rooms': { items: [entry({ id: 'r2', name: 'Locked', join: 'locked', item: undefined })] } })
  const session = mount(<WatchPartyWidget variant="player" />)
  open()
  fireEvent.click(await screen.findByRole('button', { name: /^Join Locked/ }))
  expect(session.enter).not.toHaveBeenCalled()
  fireEvent.change(screen.getByLabelText('Code for Locked'), { target: { value: 'ABCD-1234' } })
  fireEvent.submit(screen.getByLabelText('Code for Locked').closest('form')!)
  expect(session.enter).toHaveBeenCalledWith({ id: 'r2', code: 'ABCD-1234' })
})

test('an episode card shows the show, then the season, episode and title, and the time left', async () => {
  api({
    '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: { id: 'm1', title: 'SPY x FAMILY S01E04 - The School', kind: 'episode' } },
    '/episodes/m1': { id: 'm1', series_id: 's1', runtime_s: 1440, files: [{ id: 'f1', duration_ms: 1_400_000 }] },
  })
  mount(<WatchPartyWidget variant="player" />, { watchParty: inRoom({ position_ms: 60_000 }), session: { entered: { id: 'r1' } } })
  open()
  expect(await screen.findByText('SPY x FAMILY', { selector: '.wp-now-show' })).toBeTruthy()
  expect(screen.getByText('S1 · E4 · The School')).toBeTruthy()
  expect(await screen.findByText('22:20 left')).toBeTruthy()
  expect(screen.getByText('1:00')).toBeTruthy()
})

test('a member row shows Idle with a grey dot, and a member being waited for has an amber dot', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = makeWatchParty({
    room: makeRoom({ phase: 'waiting', waiting_on: ['u3'] }), memberId: 'u1:d1',
    members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam', watching: false }), makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' })],
  })
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  await screen.findByText('Dune', { selector: '.wp-now-show' })
  const rows = [...screen.getByRole('list', { name: 'Members' }).querySelectorAll('li')]
  expect(rows[1]!.textContent).toContain('Idle')
  expect(rows[1]!.querySelector('.wp-dot')!.getAttribute('data-dot')).toBe('quiet')
  expect(rows[2]!.textContent).toContain('Being waited for')
  expect(rows[2]!.querySelector('.wp-dot')!.getAttribute('data-dot')).toBe('warn')
  expect(rows[0]!.querySelector('.wp-dot')!.getAttribute('data-dot')).toBe('sync')
})

test('Leave Room in the player menu: the host chooses Leave or End room in a dialog, and the next host is named', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = inRoom()
  const send = vi.fn(expectWire)
  watchParty.send = send
  const session = mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  expect(screen.queryByRole('button', { name: 'End room' })).toBeNull()
  fireEvent.click(await screen.findByRole('button', { name: 'Settings' }))
  fireEvent.click(screen.getByRole('button', { name: 'Leave Room' }))
  const dialog = screen.getByRole('alertdialog', { name: 'Leave or end the room?' })
  expect(dialog).toHaveTextContent('Leave: Sam becomes the host.')
  expect(dialog).toHaveTextContent('End room: the room closes for everyone.')
  expect(send).not.toHaveBeenCalled()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Leave' }))
  expect(send).toHaveBeenCalledWith({ t: 'leave' })
  expect(session.exit).toHaveBeenCalled()
})

test('the Leave dialog: Enter means Leave, and with nobody else who can be the host it says that the room closes', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = inRoom({}, {}, { members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam', own_access: false })] })
  watchParty.send = vi.fn(expectWire)
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Settings' }))
  fireEvent.click(screen.getByRole('button', { name: 'Leave Room' }))
  expect(screen.getByRole('alertdialog')).toHaveTextContent('nobody else here can be the host, so the room closes.')
  fireEvent.keyDown(document.activeElement!, { key: 'Enter' })
  expect(watchParty.send).toHaveBeenCalledTimes(1)
  expect(watchParty.send).toHaveBeenCalledWith({ t: 'leave' })
})

test('the acting host can change settings but not remove the host', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = inRoom({ host: 'u2', acting_host: 'u1' })
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Settings' }))
  expect(screen.queryByText('Only the host can change these.')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Remove Sam' })).toBeNull()
})

const people = { items: [{ id: 'u5', name: 'Kim', own_access: true }, { id: 'u6', name: 'Sam Lee', own_access: false }] }
async function openInvite(watchParty: WatchParty) {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref }, '/watch-party/rooms/r1/invitable': people })
  mount(<WatchPartyWidget variant="player" />, { watchParty, session: { entered: { id: 'r1' } } })
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Invite' }))
  await screen.findByText('Kim')
}

test('inviting someone with access sends invite only', async () => {
  const watchParty = inRoom()
  watchParty.send = vi.fn(expectWire)
  await openInvite(watchParty)
  fireEvent.click(screen.getByRole('button', { name: 'Invite Kim' }))
  expect(watchParty.send).toHaveBeenCalledTimes(1)
  expect(watchParty.send).toHaveBeenCalledWith({ t: 'invite', user_ids: ['u5'] })
})

test('inviting someone without access asks, then sends invite and share', async () => {
  const watchParty = inRoom()
  watchParty.send = vi.fn(expectWire)
  await openInvite(watchParty)
  fireEvent.click(screen.getByRole('button', { name: 'Invite Sam Lee' }))
  expect(screen.getByText("Sam Lee can't access this title. Share it for this room?")).toBeTruthy()
  expect(watchParty.send).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Share' }))
  expect(watchParty.send).toHaveBeenNthCalledWith(1, { t: 'invite', user_ids: ['u6'] })
  expect(watchParty.send).toHaveBeenNthCalledWith(2, { t: 'share', user_ids: ['u6'] })
})

test('declining the share sends nothing', async () => {
  const watchParty = inRoom()
  watchParty.send = vi.fn(expectWire)
  await openInvite(watchParty)
  fireEvent.click(screen.getByRole('button', { name: 'Invite Sam Lee' }))
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(watchParty.send).not.toHaveBeenCalled()
})

test('an empty list says no one is left to invite', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref }, '/watch-party/rooms/r1/invitable': { items: [] } })
  mount(<WatchPartyWidget variant="player" />, { watchParty: inRoom(), session: { entered: { id: 'r1' } } })
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Invite' }))
  expect(await screen.findByText('No one to invite.')).toBeTruthy()
})

async function openSettings(watchParty: WatchParty) {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Settings' }))
}

test('every setting sends a flat set_settings with only its own field: value menus, the name, the stepper', async () => {
  const watchParty = inRoom()
  const send = vi.fn(expectWire)
  watchParty.send = send
  await openSettings(watchParty)
  const page = (name: string) => { const back = screen.queryByRole('heading', { name: 'Room Settings' }) ? null : screen.getByRole('button', { name: 'Back' }); if (back) fireEvent.click(back); fireEvent.click(screen.getByRole('button', { name })) }
  page('Room')
  const choose = (row: RegExp, item: string) => {
    fireEvent.click(screen.getByRole('button', { name: row }))
    fireEvent.click(screen.getByRole('menuitemradio', { name: item }))
  }
  choose(/^Who Can Join: Open$/, 'Hidden')
  expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', access: 'hidden' })
  const name = screen.getByRole('textbox', { name: 'Name' })
  fireEvent.change(name, { target: { value: '  Night in  ' } })
  fireEvent.keyDown(name, { key: 'Enter' })
  expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', name: 'Night in' })
  const limit = screen.getByRole('group', { name: 'Member Limit' })
  fireEvent.click(within(limit).getByRole('button', { name: 'Increase member limit' }))
  fireEvent.click(within(limit).getByRole('button', { name: 'Increase member limit' }))
  expect(limit).toHaveTextContent('10')
  await waitFor(() => expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', max_members: 10 }))
  // The page is named once, in the header; Joining keeps its subheading.
  expect(screen.getAllByRole('heading', { name: 'Room' })).toHaveLength(1)
  expect(screen.getByRole('region', { name: 'Joining' })).toHaveTextContent('Anyone with access can join.')

  page('Playback')
  choose(/^Who Controls Playback: Everyone$/, 'Host only')
  expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', control: 'host' })
  choose(/^When Someone Stalls: Pause once$/, 'Never pause')
  expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', stall_policy: 'never' })
  choose(/^Who Can Add Titles: Ask the host$/, 'Anyone adds')
  expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', queue_adds: 'anyone' })

  // Playback also holds Waiting, a room rule.
  choose(/^Wait for Slow Members: 10 s$/, '20 s')
  expect(send).toHaveBeenLastCalledWith({ t: 'set_settings', gate_timeout_ms: 20_000 })
  for (const [frame] of send.mock.calls) expect(frame).not.toHaveProperty('settings')

  // This device's own settings, with Debug in it.
  page('Device')
  fireEvent.click(screen.getByRole('switch', { name: 'Smooth Catch-Up' }))
  expect(watchPartyPrefs().nudge).toBe(false)
  setWatchPartyPrefs({ nudge: true })
  fireEvent.click(screen.getByRole('switch', { name: 'Show Sync Meter' }))
  expect(watchPartyPrefs().showSyncMeter).toBe(true)
  setWatchPartyPrefs({ showSyncMeter: false })
})

test('RoomClock sync meter encodes dragging/rushing thresholds and speed-up/slow-down rate', () => {
  expect(syncMeterOffset(0)).toBe(0)
  expect(syncMeterOffset(-100)).toBeCloseTo(-0.45)
  expect(syncMeterOffset(100)).toBeCloseTo(0.45)
  expect(syncMeterOffset(-2000)).toBe(-1)
  expect(syncMeterOffset(5000)).toBe(1)
  expect(syncZone(20, 1)).toBe('sync')
  expect(syncZone(-150, 1)).toBe('nudge')
  expect(syncZone(10, 1.04)).toBe('nudge')
  expect(syncZone(2000, 1)).toBe('hard')
  expect(rateState(1.04)).toBe('fast')
  expect(rateState(0.96)).toBe('slow')
  expect(rateState(1)).toBe('normal')

  setWatchPartyPrefs({ showRoomTime: true, showSyncMeter: true, showDelta: true, timePlace: 'player' })
  try {
    const watchParty = inRoom({}, {}, { syncSample: () => ({ roomMs: 96_000, localMs: 95_800, rate: 1.04 }) })
    mount(<RoomClock place="player" />, { watchParty })
    expect(document.querySelector('.wp-sync')?.getAttribute('data-zone')).toBe('nudge')
    expect(document.querySelector('.wp-sync-rate')?.getAttribute('data-rate')).toBe('fast')
    expect(document.querySelector('.wp-sync-rate')?.textContent).toBe('▲1.04×')
    expect(document.querySelector('.wp-clock-room')?.textContent).toBe('Room 1:36')
    expect(document.querySelector('.wp-clock-delta')?.textContent).toBe('−200 ms')
  } finally {
    setWatchPartyPrefs({ showRoomTime: false, showSyncMeter: false, showDelta: false, timePlace: 'player' })
  }
})

test('the acting host hands the acting role on from the member row, and cannot remove or replace the host', async () => {
  const watchParty = makeWatchParty({
    room: makeRoom({ host: 'u2', acting_host: 'u1' }),
    memberId: 'u1:d1',
    members: [
      makeMember(),
      makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam', connected: false }),
      makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' }),
    ],
  })
  const send = vi.fn(expectWire)
  watchParty.send = send
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  fireEvent.click(await screen.findByRole('button', { name: /^Kim, .*Actions$/ }))
  expect(screen.queryByRole('menuitem', { name: 'Make host' })).toBeNull()
  fireEvent.click(screen.getByRole('menuitem', { name: 'Make acting host' }))
  expect(send).toHaveBeenCalledWith({ t: 'transfer_acting', user_id: 'u3' })
  expect(screen.queryByRole('button', { name: /^Sam, .*Actions$/ })).toBeNull() // no Remove for the host
})

test('the host can cancel the Leave dialog, or end the room for everyone', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = inRoom()
  const send = vi.fn(expectWire)
  watchParty.send = send
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Settings' }))
  const leave = screen.getByRole('button', { name: 'Leave Room' })
  leave.focus()
  fireEvent.click(leave)
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(screen.queryByRole('alertdialog')).toBeNull()
  expect(document.activeElement).toBe(leave)
  // Escape closes the dialog and keeps the menu open.
  fireEvent.click(leave)
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' })
  expect(screen.queryByRole('alertdialog')).toBeNull()
  expect(screen.getByRole('heading', { name: 'Room Settings' })).toBeTruthy()
  expect(send).not.toHaveBeenCalled()
  fireEvent.click(leave)
  fireEvent.click(screen.getByRole('button', { name: 'End room' }))
  expect(send).toHaveBeenCalledTimes(1)
  expect(send).toHaveBeenCalledWith({ t: 'end' })
})

test('the player dropdown is the phone drawer in small: the name and Settings on top, people, Invite, queue; Escape goes up a page, then closes', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref }, '/watch-party/rooms/r1/invitable': people })
  mount(<WatchPartyWidget variant="player" />, { watchParty: inRoom(), session: { entered: { id: 'r1' } }, openItem: 'm1' })
  open()
  const parts = [
    await screen.findByRole('button', { name: 'Close' }),
    screen.getByRole('heading', { name: 'Movie night' }),
    screen.getByRole('button', { name: 'Settings' }),
    screen.getByRole('list', { name: 'Members' }),
    screen.getByRole('button', { name: 'Invite' }),
    screen.getByRole('region', { name: 'Queue' }),
  ]
  for (let i = 1; i < parts.length; i++) expect(before(parts[i - 1]!, parts[i]!)).toBe(true)
  // Invite is under the people's card, not in it.
  expect(parts[4]!.closest('[data-material="panel"]')).toBeNull()
  fireEvent.click(parts[4]!)
  expect(screen.getByRole('heading', { name: 'Invite' })).toBeTruthy()
  key('Escape')
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Invite' }))
  key('Escape')
  expect(screen.queryByRole('region', { name: 'Queue' })).toBeNull()
  expect(document.activeElement).toBe(screen.getByRole('button', { name: /^Watch Party/ }))
})

/* ---- the phone drawer ---- */

test('phone drawer over the player that shows the room title: no Now Playing card, the queue starts with it', async () => {
  phoneWidth()
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  mount(<WatchPartyWidget variant="player" />, { watchParty: inRoom(), openItem: 'm1' })
  open()
  const sheet = await screen.findByRole('dialog', { name: 'Movie night' })
  expect(sheet.querySelector('.wp-now')).toBeNull()
  expect(within(within(sheet).getByRole('region', { name: 'Queue' })).getAllByRole('listitem')[0]).toHaveAttribute('data-now')
})

const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))

async function openSheet(watchParty: WatchParty) {
  phoneWidth()
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref }, '/watch-party/rooms/r1/invitable': people })
  const session = mount(<WatchPartyWidget variant="player" />, { watchParty, session: { entered: { id: 'r1' } } })
  open()
  return { session, sheet: await screen.findByRole('dialog', { name: 'Movie night' }) }
}

const before = (a: Element, b: Element) => !!(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING)
const key = (name: string) => fireEvent.keyDown(document.activeElement!, { key: name })

test('phone drawer: the members, the Invite chip, then the queue with what plays first; Settings is in the header and Leave is not here', async () => {
  const { sheet } = await openSheet(inRoom())
  const parts = [
    within(sheet).getByRole('button', { name: 'Settings' }),
    within(sheet).getByRole('list', { name: 'Members' }),
    within(sheet).getByRole('button', { name: 'Invite' }),
    within(sheet).getByRole('region', { name: 'Queue' }),
  ]
  for (let i = 1; i < parts.length; i++) expect(before(parts[i - 1]!, parts[i]!)).toBe(true)
  expect(within(sheet).queryByRole('button', { name: /Leave|End/ })).toBeNull()
})

test('phone drawer: with no title the note says so, and who stopped the video', async () => {
  const { sheet } = await openSheet(inRoom(idle, {}, { stoppedBy: 'Sam' }))
  expect(within(sheet).getByText('No title yet')).toBeTruthy()
  expect(within(sheet).getByText('Sam stopped the video')).toBeTruthy()
})

test('phone drawer: a title that waits for this person has Join in its card', async () => {
  phoneWidth()
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const notice = { notice: { item: 'm1', title: 'Dune', by: 'Sam' }, join: vi.fn() }
  mount(<NoticeContext.Provider value={notice}><WatchPartyWidget variant="player" /></NoticeContext.Provider>, { watchParty: inRoom() })
  open()
  fireEvent.click(await screen.findByRole('button', { name: /^Join/ }))
  expect(notice.join).toHaveBeenCalled()
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('phone drawer: Settings is a list, each row opens its page, Back and Escape go up one level, and the focus follows', async () => {
  await openSheet(inRoom())
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  const list = screen.getByRole('dialog', { name: 'Room Settings' })
  expect(screen.queryByRole('tab')).toBeNull()
  expect([...list.querySelectorAll('.kow-more-row')].map((r) => r.textContent)).toEqual(['Room', 'Playback', 'Device', 'Leave Room'])
  expect(document.activeElement).toBe(screen.getByRole('region', { name: 'Room Settings' }))
  fireEvent.click(screen.getByRole('button', { name: 'Playback' }))
  expect(screen.getByRole('dialog', { name: 'Playback' })).toBeTruthy()
  expect(screen.getByRole('button', { name: /^Who Controls Playback:/ })).toBeTruthy()
  expect(screen.queryByRole('button', { name: /^Who Can Join:/ })).toBeNull()
  expect(document.activeElement).toBe(screen.getByRole('region', { name: 'Playback' }))
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Playback' }))
  fireEvent.click(screen.getByRole('button', { name: 'Room' }))
  key('Escape')
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Room' }))
  key('Escape')
  expect(screen.getByRole('dialog', { name: 'Movie night' })).toBeTruthy()
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Settings' }))
  fireEvent.click(screen.getByRole('button', { name: 'Invite' }))
  expect(await screen.findByText('Kim')).toBeTruthy()
  key('Escape')
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Invite' }))
  key('Escape')
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('phone drawer: the backdrop closes the drawer from a page inside it', async () => {
  await openSheet(inRoom())
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  const backdrop = document.querySelector('.drawer-backdrop')!
  fireEvent.pointerDown(backdrop)
  fireEvent.click(backdrop)
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('phone drawer, host: Leave Room ends the settings list; its dialog ends the room', async () => {
  const watchParty = inRoom()
  watchParty.send = vi.fn(expectWire)
  await openSheet(watchParty)
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  fireEvent.click(screen.getByRole('button', { name: 'Leave Room' }))
  expect(screen.getByRole('alertdialog')).toHaveTextContent('Sam becomes the host.')
  fireEvent.click(screen.getByRole('button', { name: 'End room' }))
  expect(watchParty.send).toHaveBeenCalledWith({ t: 'end' })
  expect(screen.queryByRole('dialog')).toBeNull()
})

test.each([['guest', {}], ['acting host', { acting_host: 'u1' }]])('phone drawer, %s: Leave Room asks with Leave and Cancel only', async (who, room) => {
  const watchParty = inRoom({ host: 'u2', ...room })
  watchParty.send = vi.fn(expectWire)
  const { session } = await openSheet(watchParty)
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }))
  const rows = [...document.querySelectorAll('.kow-more-row')].map((r) => r.textContent)
  expect(rows).toEqual(who === 'guest' ? ['Device', 'Leave Room'] : ['Room', 'Playback', 'Device', 'Leave Room'])
  fireEvent.click(screen.getByRole('button', { name: 'Leave Room' }))
  const dialog = screen.getByRole('alertdialog', { name: 'Leave the room?' })
  expect(within(dialog).getAllByRole('button').map((b) => b.textContent)).toEqual(['Cancel', 'Leave'])
  fireEvent.click(within(dialog).getByRole('button', { name: 'Leave' }))
  expect(watchParty.send).toHaveBeenCalledWith({ t: 'leave' })
  expect(session.exit).toHaveBeenCalled()
})

/* ---- the player's chip ---- */

test.each([['playing', 'playing'], ['paused', 'paused'], ['waiting', 'waiting'], ['ended', 'ended'], ['idle', 'no title']] as const)(
  'the player chip marks the room as %s; a click opens the panel and sends nothing', async (phase, word) => {
    api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
    const watchParty = inRoom(phase === 'idle' ? idle : { phase })
    watchParty.send = vi.fn(expectWire)
    mount(<WatchPartyWidget variant="player" />, { watchParty })
    const chip = screen.getByRole('button', { name: `Watch Party, 2 members, ${word}` })
    const mark = chip.querySelector('.wp-state-icon')!
    expect(mark).toHaveAttribute('data-phase', phase)
    expect(mark).toHaveAttribute('aria-hidden', 'true')
    expect(chip.querySelector('.wp-bars')).toBeNull()
    fireEvent.click(chip)
    expect(chip).toHaveAttribute('aria-expanded', 'true')
    expect(await screen.findByRole('list', { name: 'Members' })).toBeTruthy()
    expect(watchParty.send).not.toHaveBeenCalled()
  })

/* ---- the pill ---- */

const pill = () => document.querySelector('.wp-pill') as HTMLElement

test('the pill: up to two avatars, then +N, and an amber ring on a member who cannot play', () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = makeWatchParty({
    room: makeRoom(), memberId: 'u1:d1',
    members: [makeMember(), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam', cant_play: 'no_codec' }), makeMember({ id: 'u3:d3', user_id: 'u3', name: 'Kim' }), makeMember({ id: 'u4:d4', user_id: 'u4', name: 'Lee' })],
  })
  mount(<WatchPartyWidget />, { watchParty })
  const avs = pill().querySelectorAll('.wp-av')
  expect(avs).toHaveLength(2)
  expect(avs[0]!.getAttribute('data-ring')).toBe('true')
  expect(avs[1]!.getAttribute('data-ring')).toBeNull()
  expect(pill().querySelector('.wp-more')!.textContent).toBe('+1')
})

test('the pill: Needs you shows the amber edge, who started what and a Join button, with no drop-down card', () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const notice = { notice: { item: 'm2', title: 'Heat', by: 'Sam' }, join: vi.fn() }
  mount(<NoticeContext.Provider value={notice}><WatchPartyWidget /></NoticeContext.Provider>, { watchParty: inRoom() })
  expect(pill().getAttribute('data-needs')).toBe('true')
  expect(pill().querySelector('.wp-marq')!.textContent).toBe('Sam started Heat')
  expect(screen.getByRole('button', { name: /needs you/ })).toBeTruthy()
  expect(screen.queryByRole('region', { name: 'Room' })).toBeNull()
  const joins = screen.getAllByRole('button', { name: 'Join' })
  expect(joins).toHaveLength(1)
  fireEvent.click(joins[0]!)
  expect(notice.join).toHaveBeenCalled()
})

/* ---- the invite view ---- */

test('invite: Copy invite link copies the join address, and the code has its own copy button', async () => {
  const writeText = vi.fn(async () => {})
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  vi.stubGlobal('isSecureContext', true)
  await openInvite(inRoom())
  fireEvent.click(screen.getByRole('button', { name: 'Copy invite link' }))
  await waitFor(() => expect(writeText).toHaveBeenCalledWith(`${location.origin}${location.pathname}${location.search}#/watch-party/C`))
  fireEvent.click(screen.getByRole('button', { name: 'Copy code' }))
  await waitFor(() => expect(writeText).toHaveBeenLastCalledWith('C'))
  expect(screen.getByRole('list', { name: 'People' })).toBeTruthy()
})

test('invite: copying works on a plain http address too, where the browser has no clipboard API', async () => {
  const copied: string[] = []
  Object.defineProperty(document, 'execCommand', { configurable: true, value: () => { copied.push(document.querySelector<HTMLTextAreaElement>('textarea[readonly]')!.value); return true } })
  try {
    await openInvite(inRoom())
    fireEvent.click(screen.getByRole('button', { name: 'Copy code' }))
    expect(await screen.findByRole('button', { name: 'Copied' })).toBeInTheDocument()
    expect(copied).toEqual(['C'])
  } finally { Reflect.deleteProperty(document, 'execCommand') }
})

test('on a phone the player\'s panel is a bottom drawer: it has a grab bar, and the close button and the backdrop close it', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  api({ '/watch-party/rooms': { items: [entry()] }, '/watch-party/rooms/current': null })
  mount(<WatchPartyWidget variant="player" />)
  open()
  const sheet = await screen.findByRole('dialog', { name: 'Watch Party' })
  expect(sheet.querySelector('.drawer-bottom .drawer-grab')).not.toBeNull()
  expect(sheet.querySelector('.drawer-head button')).toHaveAccessibleName('Close')
  fireEvent.click(screen.getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Watch Party' })).toBeNull())
  open()
  await screen.findByRole('dialog', { name: 'Watch Party' })
  const backdrop = document.querySelector('.drawer-backdrop')!
  fireEvent.pointerDown(backdrop)
  fireEvent.click(backdrop)
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Watch Party' })).toBeNull())
})

test('where the side rail is a bottom bar, the header button opens the Watch Party page and no panel', async () => {
  phoneWidth()
  const Where = () => <output>{useLocation().pathname}</output>
  mount(<><WatchPartyWidget /><Where /></>)
  open()
  await waitFor(() => expect(document.querySelector('output')).toHaveTextContent('/watch-party'))
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('host crown sits next to host name and state text marks sync vs behind', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = makeWatchParty({
    room: makeRoom({ host: 'u1' }),
    memberId: 'u1:d1',
    members: [makeMember({ id: 'u1:d1', user_id: 'u1', name: 'Admin' }), makeMember({ id: 'u2:d2', user_id: 'u2', name: 'Sam', stalled: true })],
  })
  mount(<WatchPartyWidget variant="player" />, { watchParty })
  open()
  const rows = [...(await screen.findByRole('list', { name: 'Members' })).querySelectorAll('li')]
  const nameWrap = rows[0]!.querySelector('.wp-name-wrap')!
  expect(nameWrap).toHaveTextContent('Admin')
  expect(within(nameWrap as HTMLElement).getByRole('img', { name: 'Host' })).toBeTruthy()
  expect(rows[0]!.querySelector('.wp-state-text')!.getAttribute('data-mark')).toBe('sync')
  expect(rows[1]!.querySelector('.wp-state-text')!.getAttribute('data-mark')).toBe('behind')
})

test('player variant: renders member faces pill and hides now-playing card when watching the room item', async () => {
  api({ '/watch-party/rooms/current': { id: 'r1', code: 'C', name: 'Movie night', item: ref } })
  const watchParty = inRoom()
  mount(<WatchPartyWidget variant="player" />, { watchParty, openItem: 'm1' })
  const trigger = screen.getByRole('button', { name: /^Watch Party/ })
  expect(trigger.classList.contains('wp-player-pill')).toBe(true)
  expect(trigger.querySelectorAll('.pl-member')).toHaveLength(2)
  fireEvent.click(trigger)
  await screen.findByRole('list', { name: 'Members' })
  expect(document.querySelector('.wp-now')).toBeNull()
  // The queue starts with the title that plays instead.
  expect(within(screen.getByRole('region', { name: 'Queue' })).getByText('Now playing')).toBeTruthy()

  cleanup()
  mount(<WatchPartyWidget variant="player" />, { watchParty, openItem: 'other-movie' })
  fireEvent.click(screen.getByRole('button', { name: /^Watch Party/ }))
  expect(await screen.findByText('Dune', { selector: '.wp-now-show' })).toBeTruthy()

  cleanup()
  mount(<WatchPartyWidget variant="player" />)
  const iconBtn = screen.getByRole('button', { name: 'Watch Party' })
  expect(iconBtn.classList.contains('wp-player-pill')).toBe(false)
})

test('an open panel in the player keeps its shape and the typed code when the phone turns', async () => {
  let upright = false
  const heard = new Set<() => void>()
  vi.stubGlobal('matchMedia', (query: string) => ({ get matches() { return upright && query === PHONE_QUERY }, media: query, addEventListener: (_: string, f: () => void) => heard.add(f), removeEventListener: (_: string, f: () => void) => heard.delete(f) }))
  api({ '/watch-party/rooms': { items: [] } })
  mount(<WatchPartyWidget variant="player" />)
  open()
  fireEvent.click(await screen.findByRole('button', { name: 'Join with code' }))
  const field = screen.getByRole('textbox', { name: 'Join with a code' })
  fireEvent.change(field, { target: { value: 'ABC123' } })
  act(() => { upright = true; heard.forEach((f) => f()) })
  expect(screen.getByRole('textbox', { name: 'Join with a code' })).toBe(field)
  expect(field).toHaveValue('ABC123')
})
