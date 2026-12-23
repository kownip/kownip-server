import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { ToastProvider } from '@kow/shared'
import { PlayContext } from '../player/context'
import { WatchPartyContext, type WatchParty } from './useWatchParty'
import { makeWatchParty, makeMember, makeRoom, settings } from './testing'
import { SetItemAnswers, useRoomPlay } from './roomPlay'
import type { QueueAdds } from './protocol'

afterEach(cleanup)

const host = { id: 'u1:d1', user_id: 'u1', name: 'Alex' }
const guest = { id: 'u2:d2', user_id: 'u2', name: 'Sam' }

function Pick({ from }: { from?: number }) {
  const play = useRoomPlay()
  return <button type="button" onClick={() => play({ id: 'm2', title: 'Arrival', startMs: from })}>Play Arrival</button>
}

function mount(o: { me: 'host' | 'guest'; rule?: QueueAdds; itemId?: string | null; from?: number }) {
  const send = vi.fn()
  const raw = vi.fn()
  const watchParty: WatchParty = makeWatchParty({
    room: makeRoom({ host: 'u1', item_id: o.itemId === undefined ? 'm1' : o.itemId, settings: { ...settings, queue_adds: o.rule ?? 'ask' } }),
    memberId: o.me === 'host' ? host.id : guest.id,
    members: [makeMember(host), makeMember(guest)],
    send,
  })
  render(
    <ToastProvider>
      <PlayContext.Provider value={raw}>
        <WatchPartyContext.Provider value={watchParty}><Pick from={o.from} /><SetItemAnswers /></WatchPartyContext.Provider>
      </PlayContext.Provider>
    </ToastProvider>,
  )
  fireEvent.click(screen.getByRole('button', { name: 'Play Arrival' }))
  return { send, raw }
}

const press = (name: string) => fireEvent.click(screen.getByRole('button', { name }))

test('the host picking another title is asked: play now, play next or add to the queue, and Cancel sends nothing', () => {
  const { send, raw } = mount({ me: 'host' })
  expect(screen.getByText('Arrival')).toBeTruthy()
  press('Play next')
  expect(send).toHaveBeenLastCalledWith({ t: 'queue_add', item_id: 'm2', at: 'next' })
  expect(raw).not.toHaveBeenCalled()
})

test('the host: Play now sets the title, Add to queue appends it, Cancel does nothing', () => {
  let m = mount({ me: 'host' })
  press('Play now')
  expect(m.send).toHaveBeenLastCalledWith({ t: 'set_item', item_id: 'm2' })
  cleanup()
  m = mount({ me: 'host' })
  press('Add to queue')
  expect(m.send).toHaveBeenLastCalledWith({ t: 'queue_add', item_id: 'm2', at: 'end' })
  cleanup()
  m = mount({ me: 'host' })
  press('Cancel')
  expect(m.send).not.toHaveBeenCalled()
})

test('the host of an idle room sets the title straight away', () => {
  const { send } = mount({ me: 'host', itemId: null })
  expect(send).toHaveBeenCalledWith({ t: 'set_item', item_id: 'm2' })
  expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull()
})

test('the host who resumes a title starts the room at their place, straight away and from the prompt', () => {
  const resumed = { t: 'set_item', item_id: 'm2', position_ms: 90_000 }
  let m = mount({ me: 'host', itemId: null, from: 90_000 })
  expect(m.send).toHaveBeenCalledWith(resumed)
  cleanup()
  m = mount({ me: 'host', from: 90_000 })
  press('Play now')
  expect(m.send).toHaveBeenLastCalledWith(resumed)
})

test('a member under "anyone" adds to the queue', () => {
  const { send } = mount({ me: 'guest', rule: 'anyone' })
  press('Add to queue')
  expect(send).toHaveBeenLastCalledWith({ t: 'queue_add', item_id: 'm2', at: 'end' })
})

test('a member under "ask" asks the host', () => {
  const { send } = mount({ me: 'guest', rule: 'ask' })
  press('Ask the host')
  expect(send).toHaveBeenLastCalledWith({ t: 'queue_request', item_id: 'm2' })
})

test('a member under "host" gets the rule and only Cancel', () => {
  const { send } = mount({ me: 'guest', rule: 'host' })
  expect(screen.getByText('Only the host can add titles.')).toBeTruthy()
  expect(screen.queryByRole('button', { name: /Add to queue|Ask the host|Play now/ })).toBeNull()
  press('Cancel')
  expect(send).not.toHaveBeenCalled()
})

test("the room's own title still plays in the player", () => {
  const raw = vi.fn()
  function Own() { const play = useRoomPlay(); return <button type="button" onClick={() => play({ id: 'm1', title: 'Dune' })}>Play Dune</button> }
  render(
    <ToastProvider>
      <PlayContext.Provider value={raw}>
        <WatchPartyContext.Provider value={makeWatchParty({ room: makeRoom({ item_id: 'm1' }), memberId: guest.id, members: [makeMember(guest)] })}><Own /><SetItemAnswers /></WatchPartyContext.Provider>
      </PlayContext.Provider>
    </ToastProvider>,
  )
  fireEvent.click(screen.getByRole('button', { name: 'Play Dune' }))
  expect(raw).toHaveBeenCalledOnce()
})
