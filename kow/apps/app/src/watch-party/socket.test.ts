import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Clock } from './clock'
import { helloFrame, type ServerMsg } from './protocol'
import { WatchPartySocket, type WebSocketLike } from './socket'
import { expectWire } from './testing'

class Fake implements WebSocketLike {
  readyState = 0
  onopen: WebSocketLike['onopen'] = null
  onmessage: WebSocketLike['onmessage'] = null
  onclose: WebSocketLike['onclose'] = null
  onerror: WebSocketLike['onerror'] = null
  sent: Record<string, unknown>[] = []
  closed = false
  send(d: string) {
    const frame = JSON.parse(d)
    expectWire(frame)
    this.sent.push(frame)
  }
  close() {
    this.closed = true
  }
  open() {
    this.readyState = 1
    this.onopen?.()
  }
  drop() {
    this.readyState = 3
    this.onclose?.()
  }
  recv(o: unknown) {
    this.onmessage?.({ data: JSON.stringify(o) })
  }
}

const room = {
  rev: 1, name: 'r', item_id: 1, file_id: 1, phase: 'paused', position_ms: 0, anchor: 0,
  settings: {}, host: 1, waiting_on: [], queue: [], requests: [], suggested: [],
}

let socks: Fake[]
const at = (i: number): Fake => {
  const f = socks[i]
  if (!f) throw new Error('no socket ' + i)
  return f
}
let msgs: ServerMsg[]
let clock: Clock
let sock: WatchPartySocket

beforeEach(() => {
  vi.useFakeTimers()
  socks = []
  msgs = []
  clock = new Clock(() => Date.now())
  sock = new WatchPartySocket({
    url: 'ws://x',
    clock,
    hello: () => helloFrame('d', 'hlsjs'),
    onMessage: (m) => msgs.push(m),
    createSocket: () => {
      const f = new Fake()
      socks.push(f)
      return f
    },
  })
})
afterEach(() => vi.useRealTimers())

describe('WatchPartySocket', () => {

  it('resets backoff after a welcome and resets the clock on reconnect', () => {
    sock.connect()
    at(0).open()
    for (let i = 0; i < 5; i++) at(0).recv({ t: 'pong', c0: 0, s1: 0, s2: 0 })
    expect(clock.ready).toBe(true)
    at(0).drop()
    vi.advanceTimersByTime(500)
    at(1).drop()
    vi.advanceTimersByTime(1000)
    at(2).open()
    expect(clock.ready).toBe(false)
    expect(at(2).sent.map((m) => m.t)).toEqual(['hello', 'ping'])
    at(2).recv({ t: 'welcome', member_id: 1, user_id: 1, server_now: 1, room })
    at(2).drop()
    vi.advanceTimersByTime(500)
    expect(socks.length).toBe(4)
  })

  it.each([20, 400])('sets the clock in five round trips (%i ms each), then takes five more samples a second apart', (rtt) => {
    sock.connect()
    const ws = at(0)
    const opened = Date.now()
    const pings: number[] = [] // ms after the socket opened
    const send = ws.send.bind(ws)
    ws.send = (d) => {
      send(d)
      const frame = JSON.parse(d) as { t: string; c0: number }
      if (frame.t !== 'ping') return
      pings.push(Date.now() - opened)
      const s1 = frame.c0 + rtt / 2 + 7000
      setTimeout(() => ws.recv({ t: 'pong', c0: frame.c0, s1, s2: s1 }), rtt)
    }
    ws.open()
    vi.advanceTimersByTime(5 * rtt)
    expect(clock.ready).toBe(true)
    expect(clock.offset).toBe(7000)
    vi.advanceTimersByTime(20_000)
    const burst = [0, 1, 2, 3, 4].map((n) => n * rtt)
    expect(pings).toEqual([...burst, ...[1, 2, 3, 4, 5].map((n) => 4 * rtt + n * 1000)])
  })

  it('close stops reconnecting and pings', () => {
    sock.connect()
    at(0).open()
    sock.close()
    expect(at(0).closed).toBe(true)
    const n = at(0).sent.length
    vi.advanceTimersByTime(60_000)
    expect(at(0).sent.length).toBe(n)
    expect(socks.length).toBe(1)

    sock = new WatchPartySocket({ url: 'x', clock, hello: () => ({ t: 'leave' }), onMessage: () => {}, createSocket: () => (socks[socks.length] = new Fake()) })
    sock.connect()
    at(1).drop()
    sock.close()
    vi.advanceTimersByTime(60_000)
    expect(socks.length).toBe(2)
  })

  /** Connected and in the room. */
  const inRoom = (n: number) => {
    at(n).open()
    at(n).recv({ t: 'welcome', member_id: 1, user_id: 1, server_now: 1, room })
  }
  const lastPing = (n: number) => at(n).sent.findLast((m) => m.t === 'ping')!.c0
  const pong = (n: number, c0 = lastPing(n)) => at(n).recv({ t: 'pong', c0, s1: 0, s2: 0 })

  it('a line that is silent for 5 s after a pause is dead: it is replaced, and the pause stays unheard until the next welcome', () => {
    sock.connect()
    inRoom(0)
    const old = lastPing(0)
    vi.advanceTimersByTime(500)
    expect(sock.send({ t: 'pause', seen_rev: 1 })).toBe(true)
    expect(sock.unheard()).toBe(true)
    pong(0, old) // the answer to an older question says nothing about the pause
    expect(sock.unheard()).toBe(true)
    vi.advanceTimersByTime(4900)
    expect(socks).toHaveLength(1)
    vi.advanceTimersByTime(200)
    expect(at(0).closed).toBe(true)
    expect(sock.send({ t: 'pause', seen_rev: 1 })).toBe(false)
    vi.advanceTimersByTime(500)
    expect(socks).toHaveLength(2)
    at(1).open()
    expect(sock.unheard()).toBe(true)
    at(1).recv({ t: 'welcome', member_id: 1, user_id: 1, server_now: 1, room })
    expect(sock.unheard()).toBe(false)
  })

  it('a line that answers is kept, and the server has the play', () => {
    sock.connect()
    inRoom(0)
    vi.advanceTimersByTime(500)
    sock.send({ t: 'play', seen_rev: 1 })
    pong(0)
    expect(sock.unheard()).toBe(false)
    vi.advanceTimersByTime(60_000)
    expect(socks).toHaveLength(1)
  })

  it('a report asks for no answer', () => {
    sock.connect()
    inRoom(0)
    sock.send({ t: 'report', position_ms: 1, at: 1 })
    expect(sock.unheard()).toBe(false)
    vi.advanceTimersByTime(60_000)
    expect(socks).toHaveLength(1)
  })

  it('a page that is shown again replaces a line that is dead', () => {
    sock.connect()
    inRoom(0)
    vi.advanceTimersByTime(500)
    sock.refreshClock()
    vi.advanceTimersByTime(5600)
    expect(socks).toHaveLength(2)
  })

  it('a connection that does not open, or says nothing, is tried again after 10 s', () => {
    sock.connect()
    vi.advanceTimersByTime(10_600)
    expect(socks).toHaveLength(2)
    at(1).open()
    vi.advanceTimersByTime(11_100)
    expect(socks).toHaveLength(3)
    at(2).open()
    at(2).recv({ t: 'pending' }) // the host is asked: that can take long
    vi.advanceTimersByTime(60_000)
    expect(socks).toHaveLength(3)
  })
})
