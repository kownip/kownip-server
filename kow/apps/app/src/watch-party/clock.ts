// Estimates the offset between the client clock and the moss clock. The first READY_SAMPLES pings follow each other with
// no pause (socket.ts), so a new member is ready within some round trips. As many again, a second apart, then find a
// faster round trip if the first ones met a busy network (the page loads at the same time).

const KEEP = 8
const READY_SAMPLES = 5
const JUMP_MS = 50
export const FAST_PING_MS = 1000
export const SLOW_PING_MS = 30_000

// Client clock. It never uses Date.now().
export function now(): number {
  return performance.timeOrigin + performance.now()
}

const clientNow = now

interface Sample {
  offset: number
  delay: number
}

export class Clock {
  private samples: Sample[] = []
  private best: Sample | null = null
  private fastLeft = READY_SAMPLES

  constructor(readonly now: () => number = clientNow) {}

  // c0 and c3 are client times. s1 and s2 are server times.
  sample(c0: number, s1: number, s2: number, c3: number): void {
    const s: Sample = { offset: (s1 - c0 + (s2 - c3)) / 2, delay: c3 - c0 - (s2 - s1) }
    const wasReady = this.ready
    this.samples.push(s)
    if (this.samples.length > KEEP) this.samples.shift()
    const prev = this.best
    this.best = this.samples.reduce((a, b) => (b.delay < a.delay ? b : a))
    if (wasReady && this.fastLeft > 0) this.fastLeft -= 1
    if (wasReady && prev && Math.abs(this.best.offset - prev.offset) > JUMP_MS) {
      this.fastLeft = READY_SAMPLES
    }
  }

  get offset(): number {
    return this.best?.offset ?? 0
  }

  get delay(): number {
    return this.best?.delay ?? Infinity
  }

  get ready(): boolean {
    return this.samples.length >= READY_SAMPLES
  }

  serverNow(): number {
    return this.now() + this.offset
  }

  wantsFastPings(): boolean {
    return this.fastLeft > 0
  }

  pingIntervalMs(): number {
    return this.wantsFastPings() ? FAST_PING_MS : SLOW_PING_MS
  }

  // Tab visible again or page restored: keep the samples, ping fast to catch a clock change.
  refresh(): void {
    this.fastLeft = READY_SAMPLES
  }

  // Call on reconnect: the old samples describe another connection.
  reset(): void {
    this.samples = []
    this.best = null
    this.fastLeft = READY_SAMPLES
  }
}
