// WebSocket link to a room: hello, pings, reconnect with backoff.
import { afterSilence } from '@kow/shared'
import type { Clock } from './clock'
import { parseServer, type ClientMsg, type ServerMsg } from './protocol'

export const BACKOFF_MS = [500, 1000, 2000, 4000, 8000]

/** A line that says nothing for this long after a question is dead, although the browser still calls it open. */
export const DEAD_AFTER_MS = 5000
/** A connection that has not said a word after this long is given up. */
export const OPEN_WITHIN_MS = 10_000

export interface WebSocketLike {
  readyState: number
  onopen: ((ev?: unknown) => void) | null
  onmessage: ((ev: { data: unknown }) => void) | null
  onclose: ((ev?: unknown) => void) | null
  onerror: ((ev?: unknown) => void) | null
  send(data: string): void
  close(): void
}

const OPEN = 1

export interface WatchPartySocketOptions {
  url: string
  clock: Clock
  hello: () => ClientMsg
  onMessage: (msg: ServerMsg) => void
  onStatus?: (connected: boolean) => void
  createSocket?: (url: string) => WebSocketLike
}

export class WatchPartySocket {
  private ws: WebSocketLike | null = null
  private closed = false
  private attempt = 0
  private connectedBefore = false
  private pingTimer: ReturnType<typeof setTimeout> | null = null
  private pingEvery = 0
  private retryTimer: ReturnType<typeof setTimeout> | null = null
  private question: number | null = null // the ping after the last play or pause: its answer says that the server has them
  private endSilence: (() => void) | null = null
  private readonly create: (url: string) => WebSocketLike

  constructor(private readonly opts: WatchPartySocketOptions) {
    // WebSocket types its handlers with DOM events; WebSocketLike takes plain objects, so that the test sockets are simple.
    this.create = opts.createSocket ?? ((u) => new WebSocket(u) as unknown as WebSocketLike)
  }

  connect(): void {
    if (this.closed) return
    const ws = this.create(this.opts.url)
    this.ws = ws
    this.listen(ws, OPEN_WITHIN_MS)
    ws.onopen = () => {
      if (this.ws !== ws) return
      if (this.connectedBefore) this.opts.clock.reset()
      this.connectedBefore = true
      this.send(this.opts.hello())
      this.opts.onStatus?.(true)
      this.ping()
    }
    ws.onmessage = (ev) => {
      if (this.ws !== ws || typeof ev.data !== 'string') return
      const msg = parseServer(ev.data)
      if (msg?.t === 'pong' && this.question !== null && msg.c0 >= this.question) this.question = null
      if (this.question === null) this.endSilence?.()
      else this.listen(ws, DEAD_AFTER_MS)
      if (!msg) return
      if (msg.t === 'pong') {
        this.opts.clock.sample(msg.c0, msg.s1, msg.s2, this.opts.clock.now())
        // The clock is not set yet: the next ping goes now, not a second later.
        if (!this.opts.clock.ready) this.ping()
        else if (this.opts.clock.pingIntervalMs() !== this.pingEvery) this.schedulePing()
        return
      }
      if (msg.t === 'welcome') this.attempt = 0
      this.opts.onMessage(msg)
      if (msg.t === 'welcome' && this.question !== null) { // the receiver knows now that the old line took its command along
        this.question = null
        this.endSilence?.()
      }
    }
    ws.onclose = () => this.lost(ws)
    ws.onerror = () => {}
  }

  // Returns false and drops the message when the socket is not open. A play or pause must not get lost: a question goes
  // after it, and a line that stays silent then is replaced.
  send(msg: ClientMsg): boolean {
    if (!this.ws || this.ws.readyState !== OPEN) return false
    this.ws.send(JSON.stringify(msg))
    if (msg.t === 'play' || msg.t === 'pause') {
      this.question = this.opts.clock.now()
      this.ask()
    }
    return true
  }

  /** The server has not said yet that it has the last play or pause. True until its answer, or until the next welcome. */
  unheard(): boolean {
    return this.question !== null
  }

  // Fast pings with the samples kept (tab visible again, page restored).
  refreshClock(): void {
    this.opts.clock.refresh()
    if (this.ws && this.ws.readyState === OPEN) this.ask()
  }

  /** Asks the server for a sign of life. */
  private ask(): void {
    this.ping()
    if (this.ws) this.listen(this.ws, DEAD_AFTER_MS)
  }

  /** Gives `ws` up when it says nothing for `ms`. */
  private listen(ws: WebSocketLike, ms: number): void {
    this.endSilence?.()
    this.endSilence = afterSilence(ms, () => {
      this.endSilence = null
      if (this.ws !== ws) return
      this.lost(ws)
      ws.close()
    })
  }

  private lost(ws: WebSocketLike): void {
    if (this.ws !== ws) return
    this.ws = null
    this.endSilence?.()
    this.stopPing()
    this.opts.onStatus?.(false)
    this.scheduleReconnect()
  }

  close(): void {
    this.closed = true
    this.stopPing()
    if (this.retryTimer) clearTimeout(this.retryTimer)
    this.retryTimer = null
    this.endSilence?.()
    const ws = this.ws
    this.ws = null
    ws?.close()
  }

  private ping(): void {
    this.send({ t: 'ping', c0: this.opts.clock.now() })
    this.schedulePing()
  }

  private schedulePing(): void {
    if (this.pingTimer) clearTimeout(this.pingTimer)
    this.pingEvery = this.opts.clock.pingIntervalMs()
    this.pingTimer = setTimeout(() => this.ping(), this.pingEvery)
  }

  private stopPing(): void {
    if (this.pingTimer) clearTimeout(this.pingTimer)
    this.pingTimer = null
    this.pingEvery = 0
  }

  private scheduleReconnect(): void {
    if (this.closed) return
    const wait = BACKOFF_MS[Math.min(this.attempt, BACKOFF_MS.length - 1)]
    this.attempt += 1
    this.retryTimer = setTimeout(() => {
      this.retryTimer = null
      this.connect()
    }, wait)
  }
}
