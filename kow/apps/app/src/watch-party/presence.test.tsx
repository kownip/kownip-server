import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render } from '@testing-library/react'
import { useRoomPresence } from './presence'
import { WatchPartyContext, type WatchParty } from './useWatchParty'
import { expectWire, makeMember, makeRoom, makeWatchParty } from './testing'

const send = vi.fn((msg: Parameters<WatchParty['send']>[0]) => { expectWire(msg) })
const sent = () => send.mock.calls.map(([m]) => (m.t === 'here' ? (m.auto ? 'here auto' : 'here') : m.t))

beforeEach(() => { vi.useFakeTimers(); send.mockClear() })
afterEach(() => { cleanup(); vi.useRealTimers() })

/** The host's page, with the player of the room's title. */
const party = (o: Partial<WatchParty> = {}) => makeWatchParty({ room: makeRoom(), memberId: 'u1:d1', userId: 'u1', members: [makeMember()], send, ...o })
function Player({ asked }: { asked: boolean }) { useRoomPresence('m1', true, asked); return null }
const page = (value: WatchParty, open = true, asked = true) => <WatchPartyContext.Provider value={value}>{open && <Player asked={asked} />}</WatchPartyContext.Provider>

test('a player the person opened takes the place; after a reconnect it does not take it again', () => {
  const view = render(page(party()))
  view.rerender(page(party({ connected: false })))
  view.rerender(page(party()))
  expect(sent()).toEqual(['here', 'here auto'])
})

test('a player the page opened leaves the place to another device, unless it is the own Play of this page', () => {
  render(page(party(), true, false))
  cleanup()
  render(page(party({ room: makeRoom({ changed_by: 'u1', changed_by_device: 'u1:phone' }) }), true, false))
  cleanup()
  vi.runAllTimers()
  send.mockClear()
  render(page(party({ room: makeRoom({ changed_by: 'u1', changed_by_device: 'u1:d1' }) }), true, false))
  expect(sent()).toEqual(['here'])
})

test('each title the room gets is a new first, also in a player that is open already', () => {
  const own = (id: string) => party({ room: makeRoom({ item_id: id, changed_by: 'u1', changed_by_device: 'u1:d1' }) })
  const view = render(page(own('m1')))
  // The room ends with its player open, and the person plays the same title in a new one.
  view.rerender(page(party({ room: null })))
  view.rerender(page(own('m1')))
  expect(sent()).toEqual(['here', 'here'])
})

test("a title the person has open on their own takes no place when someone else starts it in the room", () => {
  const view = render(page(party({ room: makeRoom({ item_id: 'm2' }) })))
  view.rerender(page(party({ room: makeRoom({ changed_by: 'u2', changed_by_device: 'u2:d1' }) })))
  expect(sent()).toEqual(['away', 'here auto'])
})

test("the host's close clears the title for everyone, but not when another device of the host has the place", () => {
  const view = render(page(party()))
  view.rerender(page(party(), false))
  vi.runAllTimers()
  expect(sent()).toEqual(['here', 'clear_item'])
  cleanup()
  send.mockClear()

  const again = render(page(party()))
  const gone = party({ takenOver: 1, members: [makeMember({ id: 'u1:phone' })] })
  again.rerender(page(gone))
  again.rerender(page(gone, false))
  vi.runAllTimers()
  expect(sent()).toEqual(['here', 'away'])
  send.mockClear()

  // Watch here: a new player. Its close is the host's Stop again.
  again.rerender(page(gone))
  again.rerender(page(gone, false))
  vi.runAllTimers()
  expect(sent()).toEqual(['here', 'clear_item'])
})
