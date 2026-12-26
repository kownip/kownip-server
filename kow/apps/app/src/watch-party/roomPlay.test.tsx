import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ToastProvider } from '@kow/shared'
import { PlayContext } from '../player/context'
import { WatchPartyContext, type WatchParty } from './useWatchParty'
import { makeWatchParty, makeMember, makeRoom, settings } from './testing'
import { SetItemAnswers, noteAsked, useRoomPlay } from './roomPlay'
import { loadProgress } from '../queries/playback'
import type { QueueAdds } from './protocol'

vi.mock('../queries/playback', async (importOriginal) => ({ ...(await importOriginal<typeof import('../queries/playback')>()), loadProgress: vi.fn(async () => null) }))
afterEach(() => { cleanup(); vi.mocked(loadProgress).mockReset().mockResolvedValue(null) })

const host = { id: 'u1:d1', user_id: 'u1', name: 'Alex' }
const guest = { id: 'u2:d2', user_id: 'u2', name: 'Sam' }

function Pick({ from }: { from?: number }) {
  const play = useRoomPlay()
  return <>
    <button type="button" onClick={() => play({ id: 'm2', title: 'Arrival', startMs: from })}>Play Arrival</button>
    <button type="button" onClick={() => play({ id: 'm3', title: 'Heat', startMs: 0 })}>Play Heat from the beginning</button>
  </>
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
    <QueryClientProvider client={new QueryClient()}>
      <ToastProvider>
        <PlayContext.Provider value={raw}>
          <WatchPartyContext.Provider value={watchParty}><Pick from={o.from} /><SetItemAnswers /></WatchPartyContext.Provider>
        </PlayContext.Provider>
      </ToastProvider>
    </QueryClientProvider>,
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

test('the host: Play now sets the title, Add to queue appends it, Cancel does nothing', async () => {
  let m = mount({ me: 'host' })
  press('Play now')
  await waitFor(() => expect(m.send).toHaveBeenLastCalledWith({ t: 'set_item', item_id: 'm2' }))
  expect(screen.queryByRole('button', { name: 'Play now' })).toBeNull()
  cleanup()
  m = mount({ me: 'host' })
  press('Add to queue')
  expect(m.send).toHaveBeenLastCalledWith({ t: 'queue_add', item_id: 'm2', at: 'end' })
  cleanup()
  m = mount({ me: 'host' })
  press('Cancel')
  expect(m.send).not.toHaveBeenCalled()
})

test('the host of an idle room sets the title straight away', async () => {
  const { send } = mount({ me: 'host', itemId: null })
  await waitFor(() => expect(send).toHaveBeenCalledWith({ t: 'set_item', item_id: 'm2' }))
  expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull()
})

test('the host in the middle of a title is asked where the room starts, in an idle room and after Play now', () => {
  let m = mount({ me: 'host', itemId: null, from: 2_412_000 })
  expect(m.send).not.toHaveBeenCalled()
  press('From 40:12')
  expect(m.send.mock.calls).toEqual([[{ t: 'set_item', item_id: 'm2', position_ms: 2_412_000 }]])
  expect(screen.queryByRole('dialog')).toBeNull()
  cleanup()
  m = mount({ me: 'host', from: 2_412_000 })
  press('Play now')
  expect(m.send).not.toHaveBeenCalled()
  press('From the beginning')
  expect(m.send.mock.calls).toEqual([[{ t: 'set_item', item_id: 'm2' }]])
  cleanup()
  m = mount({ me: 'host', itemId: null, from: 2_412_000 })
  press('Cancel')
  expect(m.send).not.toHaveBeenCalled()
})

const partly = { item_id: 'm2', position_ms: 240_000, duration_ms: 600_000, watched: false, updated_at: '2026-12-01T00:00:00Z' }

test('Play on a title that the host partly watched asks with the saved place, straight away and from the prompt', async () => {
  vi.mocked(loadProgress).mockResolvedValue(partly)
  const resumed = { t: 'set_item', item_id: 'm2', position_ms: 240_000 }
  let m = mount({ me: 'host', itemId: null })
  fireEvent.click(await screen.findByRole('button', { name: 'From 4:00' }))
  expect(m.send).toHaveBeenCalledWith(resumed)
  expect(loadProgress).toHaveBeenCalledWith('m2', expect.any(Number))
  cleanup()
  m = mount({ me: 'host' })
  press('Play now')
  fireEvent.click(await screen.findByRole('button', { name: 'From 4:00' }))
  expect(m.send).toHaveBeenCalledWith(resumed)
})

test('a watched title, and a place that cannot be read, start the room at the beginning', async () => {
  vi.mocked(loadProgress).mockResolvedValue({ ...partly, watched: true })
  let m = mount({ me: 'host', itemId: null })
  await waitFor(() => expect(m.send).toHaveBeenCalledWith({ t: 'set_item', item_id: 'm2' }))
  cleanup()
  vi.mocked(loadProgress).mockRejectedValue(new Error('no answer'))
  m = mount({ me: 'host', itemId: null })
  await waitFor(() => expect(m.send).toHaveBeenCalledWith({ t: 'set_item', item_id: 'm2' }))
})

test('Play from the beginning reads no place, and it wins over an earlier Play whose place comes later', async () => {
  let answer: (place: typeof partly) => void = () => {}
  vi.mocked(loadProgress).mockReturnValue(new Promise((resolve) => { answer = resolve }))
  const { send } = mount({ me: 'host', itemId: null })
  press('Play Heat from the beginning')
  expect(loadProgress).toHaveBeenCalledOnce() // for Arrival
  await act(async () => answer(partly))
  expect(send.mock.calls).toEqual([[{ t: 'set_item', item_id: 'm3' }]])
})

test('a Play that waits for its place gives way to what the host asks after it', async () => {
  let answer: (place: typeof partly) => void = () => {}
  vi.mocked(loadProgress).mockReturnValue(new Promise((resolve) => { answer = resolve }))
  const { send } = mount({ me: 'host', itemId: null })
  noteAsked() // the queue's own Play now
  await act(async () => answer(partly))
  expect(send).not.toHaveBeenCalled()
})

test('a member who is not the host asks for no place', () => {
  mount({ me: 'guest', rule: 'anyone' })
  expect(loadProgress).not.toHaveBeenCalled()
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
    <QueryClientProvider client={new QueryClient()}><ToastProvider>
      <PlayContext.Provider value={raw}>
        <WatchPartyContext.Provider value={makeWatchParty({ room: makeRoom({ item_id: 'm1' }), memberId: guest.id, members: [makeMember(guest)] })}><Own /><SetItemAnswers /></WatchPartyContext.Provider>
      </PlayContext.Provider>
    </ToastProvider></QueryClientProvider>,
  )
  fireEvent.click(screen.getByRole('button', { name: 'Play Dune' }))
  expect(raw).toHaveBeenCalledOnce()
})
