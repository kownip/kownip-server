import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, render } from '@testing-library/react'
import type { PlaybackEngine } from '../player/engine'
import { WatchPartyProvider } from './WatchPartyProvider'
import { useWatchParty } from './useWatchParty'
import { makeMember, makeRoom } from './testing'

const engine = vi.hoisted(() => ({ value: 'hlsjs' as PlaybackEngine }))
const hellos = vi.hoisted(() => [] as unknown[])
const sockets = vi.hoisted(() => [] as Array<{ onMessage: (m: unknown) => void; onStatus: (up: boolean) => void; closed: number }>)
vi.mock('../player/engine', () => ({ playbackEngine: () => engine.value }))
vi.mock('./socket', () => ({
  WatchPartySocket: class {
    me: { onMessage: (m: unknown) => void; onStatus: (up: boolean) => void; closed: number }
    constructor(opts: { hello: () => unknown; onMessage: (m: unknown) => void; onStatus: (up: boolean) => void }) { hellos.push(opts.hello()); this.me = { onMessage: opts.onMessage, onStatus: opts.onStatus, closed: 0 }; sockets.push(this.me) }
    send() { return true }
    refreshClock() {}
    close() { this.me.closed++ }
    connect() {}
  },
}))

afterEach(() => { cleanup(); hellos.length = 0; sockets.length = 0 })

test('an unauthenticated error closes the socket and tells the owner, even after the welcome', () => {
  const left = vi.fn()
  render(<WatchPartyProvider url="ws://x/room" deviceId="dev" onUnauthenticated={left}><div /></WatchPartyProvider>)
  act(() => sockets[0]!.onMessage({ t: 'error', code: 'unauthenticated' }))
  expect(left).toHaveBeenCalledTimes(1)
  expect(sockets[0]!.closed).toBeGreaterThan(0)
})

function Read() {
  const w = useWatchParty()
  return w && <p>{`me ${String(w.userId)} pass ${w.passOnly} taken ${w.takenOver} stopped ${w.stoppedBy}`} {`closed ${w.closed?.kind} error ${w.error}`}</p>
}
const at = (url: string) => <WatchPartyProvider url={url} deviceId="d1"><Read /></WatchPartyProvider>

test('the person is found by user id, also while another device has their place; a take-over counts, and a new room starts at none', () => {
  const view = render(at('ws://x/room'))
  const say = (m: unknown) => act(() => sockets.at(-1)!.onMessage(m))
  say({ t: 'welcome', member_id: 'u1:d1', user_id: 'u1', server_now: 0, room: makeRoom() })
  say({ t: 'members', members: [makeMember({ id: 'u1:phone', own_access: false })] })
  say({ t: 'taken_over' })
  expect(view.container.textContent).toContain('me u1 pass true taken 1 stopped null')
  // The person stopped the title on the phone: nobody else did.
  say({ t: 'state', room: makeRoom({ item_id: null, file_id: null, phase: 'idle', changed_by: 'u1', changed_by_device: 'u1:phone' }) })
  expect(view.container.textContent).toContain('stopped null')
  view.rerender(at('ws://x/other'))
  expect(view.container.textContent).toContain('taken 0')
})

test.each([['need_code', 'removed'], ['need_share', 'removed'], ['refused', 'ended']])('a member who comes back and gets %s is out of the room (%s), and the page tries no more', (code, kind) => {
  const view = render(at('ws://x/room'))
  const s = sockets.at(-1)!
  act(() => { s.onStatus(true); s.onMessage({ t: 'welcome', member_id: 'u1:d1', user_id: 'u1', server_now: 0, room: makeRoom() }) })
  act(() => { s.onStatus(false); s.onStatus(true); s.onMessage({ t: 'error', code }) })
  expect(view.container.textContent).toContain(`closed ${kind} error null`)
  expect(s.closed).toBeGreaterThan(0)
})
