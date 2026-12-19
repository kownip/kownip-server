// WebSocket link to a room: hello, pings, reconnect with backoff.
import type { Clock } from './clock'
import { parseServer, type ClientMsg, type ServerMsg } from './protocol'

export const BACKOFF_MS = [500, 1000, 2000, 4000, 8000]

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
  private readonly create: (url: string) => WebSocketLike

  constructor(private readonly opts: WatchPartySocketOptions) {
    // WebSocket types its handlers with DOM events; WebSocketLike takes plain objects, so that the test sockets are simple.
    this.create = opts.createSocket ?? ((u) => new WebSocket(u) as unknown as WebSocketLike)
  }

  connect(): void {
    if (this.closed) return
    const ws = this.create(this.opts.url)
    this.ws = ws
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
    }
    ws.onclose = () => {
      if (this.ws !== ws) return
      this.ws = null
      this.stopPing()
      this.opts.onStatus?.(false)
      this.scheduleReconnect()
    }
    ws.onerror = () => {}
  }

  // Returns false and drops the message when the socket is not open.
  send(msg: ClientMsg): boolean {
    if (!this.ws || this.ws.readyState !== OPEN) return false
    this.ws.send(JSON.stringify(msg))
    return true
  }

  // Fast pings with the samples kept (tab visible again, page restored).
  refreshClock(): void {
    this.opts.clock.refresh()
    if (this.ws && this.ws.readyState === OPEN) this.ping()
  }

  close(): void {
    this.closed = true
    this.stopPing()
    if (this.retryTimer) clearTimeout(this.retryTimer)
    this.retryTimer = null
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
