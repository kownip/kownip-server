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
})
