import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Clock } from './clock'
import { Driver, type DriverSocket } from './driver'
import { BUFFERED_LEAD, RELAND_CONFIRM } from './controller'
import { HLSJS_PLAY_DELAY, NATIVE_PLAY_DELAY, RESIDUAL_WAIT, STEP_MS } from './driverTiming'
import { PlayerController } from '../player/controller/PlayerController'
import type { ClientMsg, Member, Room } from './protocol'
import { registerTimelineOffset, stepForward } from '../player/timelineOffset'
import { expectWire } from './testing'
import { setWatchPartyPrefs } from './prefs'

class FakeVideo extends EventTarget {
  paused = true
  currentTime = 0
  duration = 600
  readyState = 4
  seeking = false
  muted = false
  volume = 1
  fixedRate = false // a player that ignores playbackRate (some TV browsers)
  private rateValue = 1
  get playbackRate() { return this.rateValue }
  set playbackRate(v: number) { if (!this.fixedRate) this.rateValue = v }
  error: { code: number; message: string } | null = null
  buffered = { length: 1, start: () => 0, end: () => 600 }
  playRejects: ('NotAllowedError' | 'ok')[] = []
  playCalls: number[] = []
  pause = vi.fn(() => { this.paused = true; this.dispatchEvent(new Event('pause')) })
  play = vi.fn((): Promise<void> => {
    this.playCalls.push(Date.now())
    if (this.playRejects.shift() === 'NotAllowedError') return Promise.reject(new DOMException('', 'NotAllowedError'))
    this.paused = false
    this.dispatchEvent(new Event('play'))
    this.dispatchEvent(new Event('playing'))
    return Promise.resolve()
  })
}

class FakeSocket implements DriverSocket {
  sent: ClientMsg[] = []
  refreshes = 0
  send(m: ClientMsg) { expectWire(m); this.sent.push(m); return true }
  refreshClock() { this.refreshes++ }
  of(t: string) { return this.sent.filter((m) => m.t === t) }
}

const settings = { name: 'r', control: 'everyone', stall_policy: 'pause_once', auto_next: false, access: 'open', max_members: 8, gate_timeout_ms: 1000, queue_adds: 'ask' } as const
const room = (o: Partial<Room> = {}): Room => ({
  rev: 3, name: 'r', item_id: 1, file_id: 1, phase: 'paused', position_ms: 10_000, anchor: 0,
  settings: { ...settings }, host: 7, waiting_on: [], queue: [], requests: [], suggested: [], ...o,
})
/** Entry 1 is this device, of user 7; another id is another person. */
const member = (o: Partial<Member> = {}): Member => ({ id: 1, user_id: (o.id ?? 1) === 1 ? 7 : 8, name: 'a', connected: true, watching: true, gate: 'normal', stalled: false, own_access: true, ...o })

let vid: FakeVideo, sock: FakeSocket, clock: Clock, driver: Driver, player: PlayerController | undefined
/** The player of this element, driven by the room. */
const inRoom = () => {
  player = new PlayerController({ startMs: 0, fetch: () => new Promise(() => {}), kindOf: async () => undefined, save: () => {}, notify: () => {} })
  player.start(vid as unknown as HTMLVideoElement)
  player.attachSync(driver)
  return player
}

const readyClock = () => {
  const c = new Clock(() => Date.now())
  for (let i = 0; i < 5; i++) c.sample(1000, 1010, 1010, 1020) // offset 0
  return c
}
const setup = (members: Member[] = [member()]) => {
  vid = new FakeVideo()
  sock = new FakeSocket()
  clock = readyClock()
  driver = new Driver(sock, clock)
  driver.warmUp = false // the warm-up has its own tests
  driver.attach(() => vid as unknown as HTMLVideoElement)
  driver.handle({ t: 'members', members })
}
const welcome = (r: Room) => driver.handle({ t: 'welcome', member_id: 1, user_id: 7, server_now: Date.now(), room: r })
const state = (r: Room) => driver.handle({ t: 'state', room: r })

beforeEach(() => {
  localStorage.clear()
  vi.useFakeTimers()
  vi.setSystemTime(1_000_000)
  vi.stubGlobal('requestAnimationFrame', (cb: () => void) => setTimeout(cb, 16) as unknown as number)
  vi.stubGlobal('cancelAnimationFrame', (id: number) => clearTimeout(id))
})
afterEach(() => {
  player?.dispose()
  player = undefined
  driver?.dispose()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks() // a spy on document.visibilityState must not leave the tests after it in a hidden tab
})

describe('Driver at a place with no picture of its own', () => {
  /** The room waits at 10 s, and the engine moved the element to the first picture after it. */
  const waits = () => {
    setup([member(), member({ id: 2 })])
    vid.currentTime = 10
    stepForward(vid, 10.29)
    welcome(room({ phase: 'waiting', waiting_on: [1] }))
    vi.advanceTimersByTime(3000)
  }

  it('is ready there, and does not seek back', () => {
    waits()
    expect(vid.currentTime).toBe(10.29)
    expect(sock.of('ready')).toHaveLength(1)
  })

  it('starts when the room is at its picture', () => {
    waits()
    const anchor = Date.now() + 2000
    state(room({ phase: 'playing', anchor, rev: 4 }))
    vi.advanceTimersByTime(4000)
    expect(vid.playCalls).toHaveLength(1)
    const late = vid.playCalls[0]! - (anchor + 290 - driver.playDelayMs)
    expect(Math.abs(late)).toBeLessThanOrEqual(25)
  })
})

describe('Driver with no title', () => {
  const idle = () => room({ item_id: null, file_id: null, phase: 'idle', position_ms: 0 })

  it('sends no ready and no command while the room has no title', async () => {
    setup()
    welcome(idle())
    vi.advanceTimersByTime(3000)
    await driver.userPlay()
    driver.userPause()
    driver.userSeek(5)
    expect(driver.userSkip(10)).toBe(0)
    expect(sock.sent.filter((m) => m.t !== 'ping' && m.t !== 'hello')).toEqual([])
  })
})

describe('Driver before its clock is set', () => {
  const unset = () => {
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    clock.reset()
  }

  it.each(['waiting', 'paused'] as const)('goes to the position of a %s room and says it is ready: that needs no clock', (phase) => {
    unset()
    welcome(room({ phase }))
    expect(vid.currentTime).toBe(10)
    vi.advanceTimersByTime(STEP_MS)
    expect(sock.of('ready')).toEqual([{ t: 'ready', rev: 3, position_ms: 10_000 }])
  })

  it('leaves the element alone in a playing room: where the room is depends on the clock', () => {
    unset()
    welcome(room({ phase: 'playing', anchor: Date.now() }))
    vi.advanceTimersByTime(10_000)
    expect(vid.currentTime).toBe(0)
    expect(vid.play).not.toHaveBeenCalled()
    expect(sock.sent).toEqual([])
  })
})

describe('Driver on a reused element', () => {
  it('a new title on the same element: silent until the new source loads, then ready for the new rev', () => {
    setup()
    vid.currentTime = 10
    welcome(room({ rev: 2, item_id: 1 }))
    vi.advanceTimersByTime(300)
    expect(sock.of('ready')).toHaveLength(1)
    state(room({ rev: 3, item_id: 2, file_id: 2, phase: 'waiting', position_ms: 0 }))
    vi.advanceTimersByTime(600)
    expect(sock.of('ready')).toHaveLength(1) // still the old title's picture
    // The player loads the new source on the same element.
    vid.currentTime = 0
    vid.dispatchEvent(new Event('emptied'))
    vid.dispatchEvent(new Event('loadstart'))
    vid.dispatchEvent(new Event('loadeddata'))
    vid.dispatchEvent(new Event('canplay'))
    vi.advanceTimersByTime(300)
    expect(sock.of('ready')).toHaveLength(2)
    expect(sock.of('ready')[1]).toMatchObject({ rev: 3, position_ms: 0 })
    expect(sock.of('restarting')).toHaveLength(0)
  })
})

describe('Driver effects', () => {

  it('refreshes the clock when the tab becomes visible', () => {
    setup()
    document.dispatchEvent(new Event('visibilitychange'))
    expect(sock.refreshes).toBe(1)
    window.dispatchEvent(new Event('pageshow'))
    expect(sock.refreshes).toBe(2)
  })
})

// A video whose play() takes a while to show the first frame, as a slow device does.
class SlowVideo extends FakeVideo {
  delays: number[] = [100]
  rateJumpSec = 0
  rateSets: number[] = []
  private base = 0
  private since: number | null = null
  private r = 1
  declare currentTime: number
  constructor() {
    super()
    Object.defineProperty(this, 'currentTime', {
      get: () => this.base + (this.since === null ? 0 : ((Date.now() - this.since) / 1000) * this.r),
      set: (v: number) => { this.base = v; if (this.since !== null) this.since = Date.now() },
    })
    Object.defineProperty(this, 'playbackRate', {
      get: () => this.r,
      set: (v: number) => {
        this.rateSets.push(v)
        if (this.fixedRate) return
        const prev = this.r
        this.base = this.currentTime + (this.since !== null && v !== prev ? this.rateJumpSec : 0)
        if (this.since !== null) this.since = Date.now()
        this.r = v
      },
    })
    this.play = vi.fn((): Promise<void> => {
      this.playCalls.push(Date.now())
      const d = this.delays.length > 1 ? this.delays.shift()! : this.delays[0]!
      setTimeout(() => {
        this.paused = false
        this.since = Date.now()
        this.dispatchEvent(new Event('play'))
        this.dispatchEvent(new Event('playing'))
      }, d)
      return Promise.resolve()
    })
    this.pause = vi.fn(() => { this.base = this.currentTime; this.since = null; this.paused = true; this.dispatchEvent(new Event('pause')) })
  }
}

describe('Driver start error', () => {
  const peer = member({ id: 2, user_id: 8, name: 'b' })
  // These are the re-land rules of a player that cannot change its rate; nudging has its own tests.
  const start = (delays: number[], canRate = false) => {
    setup([member(), peer])
    const v = new SlowVideo()
    v.delays = delays
    v.fixedRate = !canRate
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    vid.currentTime = 10
    const anchor = Date.now() + 2000
    welcome(room({ phase: 'playing', anchor, rev: 4 }))
    return anchor
  }

  it('learns the real start error of a warm start without re-landing for small delays: the next playAt calls play() earlier', () => {
    const anchor = start([200])
    vi.advanceTimersByTime(2000 + 8000)
    expect(vid.playCalls[0]! - anchor).toBeGreaterThanOrEqual(-5)
    expect(vid.play).toHaveBeenCalledTimes(1)
    expect(vid.pause).not.toHaveBeenCalled()
    const again = (rev: number) => {
      state(room({ rev, phase: 'paused', position_ms: 10_000 }))
      vi.advanceTimersByTime(1500)
      const at = Date.now() + 2000
      state(room({ rev: rev + 1, phase: 'playing', position_ms: 10_000, anchor: at }))
      vi.advanceTimersByTime(2000 + 8000)
      return at
    }
    again(5)
    expect(driver.playDelayMs).toBeGreaterThan(150)
    expect(driver.playDelayMs).toBeLessThan(260)
    const next = again(7)
    const last = vid.playCalls[vid.playCalls.length - 1]!
    expect(next - last).toBeGreaterThan(150)
    expect(next - last).toBeLessThan(260)
  })

  it('re-lands once when the start was more than NUDGE_LIMIT (500 ms) off', () => {
    start([600])
    vi.advanceTimersByTime(2000 + 12_000)
    expect(vid.pause).toHaveBeenCalled()
    expect(vid.play).toHaveBeenCalledTimes(2)
  })

  it('does not re-land when the first start was within NUDGE_LIMIT (e.g. 0 to 100 ms off)', () => {
    start([70])
    vi.advanceTimersByTime(2000 + 12_000)
    expect(vid.play).toHaveBeenCalledTimes(1)
    expect(vid.pause).not.toHaveBeenCalled()
  })

  it('does not re-land a later start that was 30 to 100 ms off', () => {
    start([0, 80])
    vi.advanceTimersByTime(2000 + 6000)
    expect(vid.play).toHaveBeenCalledTimes(1)
    state(room({ rev: 5, phase: 'paused', position_ms: 10_000 }))
    vi.advanceTimersByTime(1500)
    state(room({ rev: 6, phase: 'playing', position_ms: 10_000, anchor: Date.now() + 2000 }))
    vi.advanceTimersByTime(2500 + 8000)
    expect(vid.play).toHaveBeenCalledTimes(2)
    expect(driver.playDelayMs).toBeGreaterThan(20)
  })

  it('starts with the native play delay, which is negative: play() comes after the start instant', () => {
    const anchor = start([0])
    vi.advanceTimersByTime(2100)
    expect(driver.playDelayMs).toBeLessThan(0)
    expect(vid.playCalls[0]! - anchor).toBeGreaterThanOrEqual(-NATIVE_PLAY_DELAY)
  })

  it('starts with the hls.js play delay when the element has an engine offset', () => {
    setup([member(), peer])
    const v = new SlowVideo()
    v.delays = [HLSJS_PLAY_DELAY]
    vid = v
    registerTimelineOffset(vid, () => -80)
    driver.attach(() => vid as unknown as HTMLVideoElement)
    vid.currentTime = 10.08
    const anchor = Date.now() + 2000
    welcome(room({ phase: 'playing', anchor, rev: 4 }))
    vi.advanceTimersByTime(2000)
    expect(anchor - vid.playCalls[0]!).toBeGreaterThanOrEqual(HLSJS_PLAY_DELAY - 20)
    expect(anchor - vid.playCalls[0]!).toBeLessThanOrEqual(HLSJS_PLAY_DELAY + 25)
  })

  it('does not re-land a second time', () => {
    start([650, 700, 700, 700])
    vi.advanceTimersByTime(2000 + 40_000)
    expect(vid.play).toHaveBeenCalledTimes(2)
  })

  it('a player that can change its rate nudges a late start back, with no pause and no seek', () => {
    const anchor = start([300], true)
    vi.advanceTimersByTime(2000 + 1500)
    const rates: number[] = []
    for (let i = 0; i < 80; i++) {
      vi.advanceTimersByTime(250)
      rates.push(vid.playbackRate)
    }
    expect(Math.max(...rates)).toBeGreaterThan(1)
    expect(Math.max(...rates)).toBeLessThanOrEqual(1.05)
    expect(vid.pause).not.toHaveBeenCalled()
    expect(vid.play).toHaveBeenCalledTimes(1)
    expect(vid.playbackRate).toBe(1) // back at 1 once in sync
    const expected = 10_000 + (Date.now() - anchor)
    expect(Math.abs(expected - vid.currentTime * 1000)).toBeLessThan(25)
  })

  it('with the nudge turned off on this device, a player that can change its rate only lands for large (> 500 ms) errors', () => {
    setWatchPartyPrefs({ nudge: false })
    start([600], true)
    const rates: number[] = []
    for (let i = 0; i < 56; i++) {
      vi.advanceTimersByTime(250)
      rates.push(vid.playbackRate)
    }
    expect(rates.every((r) => r === 1)).toBe(true)
    expect(vid.pause).toHaveBeenCalled()
  })
})

describe('Driver tap start', () => {
  // A playing element 600 ms behind the room (iOS after "Tap to unmute"): the tap must check it again. The player
  // cannot change its rate (a nudge would close the gap before the tap).
  const playingBehind = (rev: number) => {
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    const v = new SlowVideo()
    v.delays = [0]
    v.fixedRate = true
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    vid.currentTime = 9.4
    void vid.play()
    vi.advanceTimersByTime(5)
    welcome(room({ phase: 'playing', position_ms: 10_000, anchor: Date.now(), rev }))
  }

  it('lands once more when the offset after the tap is over NUDGE_LIMIT', async () => {
    playingBehind(4)
    const d = driver as unknown as { state: { landAfter: number | null } }
    d.state = { ...d.state, landAfter: Infinity } // its last landing missed: only a new start lands it again
    vi.advanceTimersByTime(4000)
    expect(vid.pause).not.toHaveBeenCalled()
    await driver.userGesture()
    vi.advanceTimersByTime(4000)
    expect(vid.pause).toHaveBeenCalled()
  })

  it('lets the controller re-land after the tap even when this room already re-landed', async () => {
    playingBehind(4)
    vi.advanceTimersByTime(1000)
    const d = driver as unknown as { state: { relanded: boolean } }
    d.state = { ...d.state, relanded: true }
    const tap = driver.userGesture()
    expect(d.state.relanded).toBe(false) // a tap is a new start: one more re-land is allowed
    await tap
  })

  it('leaves a tap start that is within START_TOL alone', async () => {
    playingBehind(4)
    vid.currentTime = 9.95
    const before = driver.playDelayMs
    await driver.userGesture()
    vi.advanceTimersByTime(4000)
    expect(vid.pause).not.toHaveBeenCalled()
    expect(driver.playDelayMs).toBe(before) // a tap is no timed start: nothing to learn
  })
})

describe('Driver cold start learning', () => {
  // Measured in Chrome after 9 s paused: the first start 430 ms late, the next one (a landing) 56 ms.
  it('does not take the delay of a cold start for the next one', () => {
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    const v = new SlowVideo()
    v.delays = [430, 56]
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    vid.currentTime = 10
    welcome(room({ phase: 'playing', anchor: Date.now() + 2000, rev: 4 }))
    vi.advanceTimersByTime(2000 + 10_000)
    state(room({ rev: 5, phase: 'paused', position_ms: 60_000 }))
    vi.advanceTimersByTime(1500)
    const anchor = Date.now() + 2000
    state(room({ rev: 6, phase: 'playing', position_ms: 60_000, anchor }))
    vi.advanceTimersByTime(3000)
    expect(Math.abs(vid.currentTime * 1000 - (60_000 + Date.now() - anchor))).toBeLessThan(100)
  })

  it('does not learn a large cold start spike (> NUDGE_LIMIT): the re-land teaches', () => {
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    const v = new SlowVideo()
    v.delays = [650, 70]
    v.fixedRate = true
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    vid.currentTime = 10
    welcome(room({ phase: 'playing', anchor: Date.now() + 2000, rev: 4 }))
    vi.advanceTimersByTime(2000 + 2100) // the cold start has been read, the re-land has not played yet
    expect(vid.pause).toHaveBeenCalled()
    expect(driver.playDelayMs).toBeLessThan(0) // still the native seed
  })
})

describe('Driver warm-up probe', () => {
  const probeSetup = (v?: FakeVideo) => {
    setup()
    if (v) { vid = v; driver.attach(() => vid as unknown as HTMLVideoElement) }
    driver.warmUp = true
    vid.currentTime = 10
  }

  it('plays the element once, near-silent, then pauses and seeks back; ready waits for it', () => {
    probeSetup()
    welcome(room())
    expect(vid.play).toHaveBeenCalledTimes(1)
    expect(vid.volume).toBe(0.001)
    expect(sock.of('ready')).toHaveLength(0)
    vid.currentTime = 10.3 // the probe moved the element
    vi.advanceTimersByTime(600)
    expect(vid.pause).toHaveBeenCalled()
    expect(vid.currentTime).toBe(10)
    expect(sock.of('ready')).toEqual([{ t: 'ready', rev: 3, position_ms: 10_000 }])
    expect(driver.coldDelayMs).not.toBeNull()
  })

  it('does not run in the first place when the element is already playing', () => {
    probeSetup()
    vid.paused = false
    welcome(room({ phase: 'playing', anchor: Date.now() - 100, position_ms: 10_000 }))
    expect(vid.play).not.toHaveBeenCalled()
  })

  it('restores volume and muted', () => {
    probeSetup()
    vid.volume = 0.7
    welcome(room())
    expect(vid.volume).toBe(0.001)
    vi.advanceTimersByTime(600)
    expect(vid.volume).toBe(0.7)
    expect(vid.muted).toBe(false)
  })

  it('retries muted when the silent play is refused, and restores muted', async () => {
    probeSetup()
    vid.playRejects = ['NotAllowedError']
    welcome(room())
    await vi.advanceTimersByTimeAsync(0)
    expect(vid.muted).toBe(true)
    expect(vid.play).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(600)
    expect(vid.muted).toBe(false)
    expect(vid.pause).toHaveBeenCalled()
    expect(sock.of('ready')).toHaveLength(1)
  })

  it('skips the probe when play() is refused silent and muted', async () => {
    probeSetup()
    vid.playRejects = ['NotAllowedError', 'NotAllowedError']
    vid.muted = false
    vid.volume = 0.7
    welcome(room())
    await vi.advanceTimersByTimeAsync(0)
    expect(vid.pause).not.toHaveBeenCalled()
    expect(vid.muted).toBe(false)
    expect(vid.volume).toBe(0.7)
    expect(sock.of('ready')).toHaveLength(1)
    vi.advanceTimersByTime(3000)
    expect(vid.play).toHaveBeenCalledTimes(2)
  })

  it('a user play during the probe takes over: nothing pauses it afterwards', () => {
    probeSetup()
    welcome(room())
    void driver.userPlay()
    vi.advanceTimersByTime(600)
    expect(vid.pause).not.toHaveBeenCalled()
  })

  it('the first start after a probe does not re-land when the residual is under 30 ms', () => {
    const v = new SlowVideo()
    v.delays = [0]
    probeSetup(v)
    welcome(room({ rev: 2 }))
    vi.advanceTimersByTime(800) // probe done, ready sent
    vid.currentTime = 10
    const pauses = v.pause.mock.calls.length
    const anchor = Date.now() + 2000
    state(room({ rev: 4, phase: 'playing', position_ms: 10_000, anchor }))
    vi.advanceTimersByTime(2000 + 12_000)
    expect(v.play).toHaveBeenCalledTimes(2) // the probe and the start
    expect(v.pause.mock.calls.length).toBe(pauses)
  })
})

describe('Driver with an element that loads nothing until play()', () => {
  // Native HLS in iOS Safari: metadata only, no buffered range, no data until play().
  class LazyVideo extends FakeVideo {
    constructor() {
      super()
      this.readyState = 1
      this.buffered = { length: 0, start: () => 0, end: () => 0 }
      const play = this.play
      this.play = vi.fn((): Promise<void> => {
        const r = play()
        if (!this.paused) {
          this.readyState = 4
          this.buffered = { length: 1, start: () => 0, end: () => 600 }
        }
        return r
      })
    }
  }
  const lazySetup = (v: FakeVideo) => {
    setup()
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    driver.warmUp = true
    vid.currentTime = 10
  }

  it('probes it after a second, then sends ready', () => {
    lazySetup(new LazyVideo())
    welcome(room())
    vi.advanceTimersByTime(900)
    expect(vid.play).not.toHaveBeenCalled()
    expect(sock.of('ready')).toHaveLength(0)
    vi.advanceTimersByTime(1000)
    expect(vid.play).toHaveBeenCalledTimes(1)
    vi.advanceTimersByTime(1000)
    expect(vid.pause).toHaveBeenCalled()
    expect(vid.paused).toBe(true)
    expect(vid.currentTime).toBe(10)
    expect(sock.of('ready')).toEqual([{ t: 'ready', rev: 3, position_ms: 10_000 }])
  })

  it('keeps a muted loading probe muted and offers Tap to unmute', async () => {
    const v = new LazyVideo()
    v.playRejects = ['NotAllowedError']
    lazySetup(v)
    const onMutedFallback = vi.fn()
    driver.listeners.onMutedFallback = onMutedFallback
    welcome(room())
    await vi.advanceTimersByTimeAsync(3000)
    expect(v.muted).toBe(true)
    expect(onMutedFallback).toHaveBeenCalledTimes(1)
    expect(driver.mutedFallback).toBe(true)
    expect(sock.of('ready')).toHaveLength(1)
    await driver.userGesture()
    expect(v.muted).toBe(false)
  })

  it('shows Tap to sync when even the muted probe is refused', async () => {
    const v = new LazyVideo()
    v.playRejects = ['NotAllowedError', 'NotAllowedError']
    lazySetup(v)
    const onCannotSync = vi.fn()
    driver.listeners.onCannotSync = onCannotSync
    welcome(room())
    await vi.advanceTimersByTimeAsync(2000)
    expect(v.play).toHaveBeenCalledTimes(2)
    expect(driver.cannotSync).toBe(true)
    expect(onCannotSync).toHaveBeenCalledTimes(1)
    expect(sock.of('ready')).toHaveLength(0)
  })

  it('shows Tap to sync when the probe times out with no data', () => {
    const v = new LazyVideo()
    lazySetup(v)
    v.play = vi.fn(() => new Promise<void>(() => {})) // accepted, but nothing loads
    welcome(room())
    vi.advanceTimersByTime(10_500)
    expect(driver.cannotSync).toBe(true)
    expect(sock.of('ready')).toHaveLength(0)
  })

  it('shows Tap to sync when an element that should play has no data', () => {
    setup()
    vid.paused = false
    vid.readyState = 0
    vid.currentTime = 10
    const onCannotSync = vi.fn()
    driver.listeners.onCannotSync = onCannotSync
    welcome(room({ phase: 'playing', anchor: Date.now() - 100 }))
    vi.advanceTimersByTime(3000)
    expect(onCannotSync).not.toHaveBeenCalled()
    vi.advanceTimersByTime(2500)
    expect(driver.cannotSync).toBe(true)
    expect(onCannotSync).toHaveBeenCalledTimes(1)
  })

  it('does not show the prompt while a play is in flight', () => {
    setup()
    vid.readyState = 0
    vid.play = vi.fn(() => new Promise<void>(() => {}))
    vid.currentTime = 10
    welcome(room({ phase: 'playing', anchor: Date.now() - 100 }))
    void driver.userPlay() // the play() never settles
    vi.advanceTimersByTime(10_000)
    expect(vid.play).toHaveBeenCalled()
    expect(driver.cannotSync).toBe(false)
  })

  it('leaves an element that loads by itself alone', () => {
    const v = new FakeVideo()
    v.readyState = 1
    v.buffered = { length: 0, start: () => 0, end: () => 0 }
    lazySetup(v)
    welcome(room())
    vi.advanceTimersByTime(800)
    v.readyState = 4 // it loads, as hls.js does
    v.buffered = { length: 1, start: () => 0, end: () => 600 }
    vi.advanceTimersByTime(600) // the regular probe runs once
    vi.advanceTimersByTime(600)
    expect(v.play).toHaveBeenCalledTimes(1)
    expect(driver.cannotSync).toBe(false)
    expect(sock.of('ready')).toHaveLength(1)
  })
})

describe('Driver in a hidden tab', () => {
  it('uses a timer, not requestAnimationFrame, and calls play()', () => {
    setup()
    const raf = vi.fn(() => 0)
    vi.stubGlobal('requestAnimationFrame', raf)
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
    vid.currentTime = 10
    const anchor = Date.now() + 2000
    welcome(room({ phase: 'playing', anchor }))
    vi.advanceTimersByTime(2100)
    expect(raf).not.toHaveBeenCalled()
    expect(vid.play).toHaveBeenCalledTimes(1)
    // the native seed: play() comes a little after the start instant
    expect(vid.playCalls[0]! - anchor).toBeLessThanOrEqual(-NATIVE_PLAY_DELAY + 5)
  })
})

describe('Driver autoplay', () => {

  it('reports cannot-sync, holds ready, and retries inside a gesture', async () => {
    setup()
    const onCannot = vi.fn()
    driver.listeners.onCannotSync = onCannot
    vid.playRejects = ['NotAllowedError', 'NotAllowedError']
    await driver.startPlay()
    expect(onCannot).toHaveBeenCalled()
    vid.currentTime = 10
    vid.paused = true
    welcome(room())
    expect(sock.of('ready')).toHaveLength(0)
    await driver.userGesture() // room is paused: plays, then pauses
    expect(driver.cannotSync).toBe(false)
    expect(vid.pause).toHaveBeenCalled()
    vi.advanceTimersByTime(600)
    expect(sock.of('ready')).toHaveLength(1)
  })
})

describe('Driver stalls and failures', () => {
  const playing = () => {
    setup()
    vid.paused = false
    vid.currentTime = 100
    vid.dispatchEvent(new Event('loadeddata'))
    welcome(room({ phase: 'playing', position_ms: 100_000, anchor: Date.now() }))
  }

  it('sends buffering after 500 ms and buffered on recovery', () => {
    playing()
    vid.readyState = 1
    vid.dispatchEvent(new Event('waiting'))
    vi.advanceTimersByTime(499)
    expect(sock.of('buffering')).toHaveLength(0)
    vi.advanceTimersByTime(3)
    expect(sock.of('buffering')).toHaveLength(1)
    vid.readyState = 4
    vid.dispatchEvent(new Event('canplay'))
    vi.advanceTimersByTime(600)
    expect(sock.of('buffered')).toHaveLength(1)
  })

  it('sends restarting once when the stream reloads after the first load', () => {
    setup()
    vid.dispatchEvent(new Event('loadstart'))
    expect(sock.of('restarting')).toHaveLength(0)
    vid.dispatchEvent(new Event('loadeddata'))
    vid.dispatchEvent(new Event('emptied'))
    vid.dispatchEvent(new Event('loadstart'))
    expect(sock.of('restarting')).toHaveLength(1)
  })

  it('sends cant_play on an element error and on reportFailure', () => {
    setup()
    vid.error = { code: 4, message: '' }
    vid.dispatchEvent(new Event('error'))
    expect(sock.of('cant_play')).toHaveLength(1)
    driver.reportFailure('nope')
    expect(sock.of('cant_play')[1]).toEqual({ t: 'cant_play', reason: 'nope' })
  })

  it('learns the seek estimate up to enough buffer for a landing, and keeps it for the next driver', () => {
    setup()
    welcome(room({ phase: 'paused', position_ms: 10_000 }))
    vid.currentTime = 0
    vid.buffered = { length: 1, start: () => 0, end: () => 0.5 } // canplay, but under LAND_BUFFER ahead
    driver.userSeek(100)
    vi.advanceTimersByTime(400)
    vid.dispatchEvent(new Event('canplay'))
    expect(driver.seekEstimateMs).toBe(3000) // not enough buffer yet
    vid.buffered = { length: 1, start: () => 0, end: () => 600 }
    vid.dispatchEvent(new Event('progress'))
    expect(driver.seekEstimateMs).toBe(400) // the first measure replaces the seed
    driver.dispose()
    setup()
    expect(driver.seekEstimateMs).toBe(400)
  })
})

describe('Driver frame samples', () => {
  type Meta = { mediaTime: number; expectedDisplayTime?: number }
  class FrameVideo extends FakeVideo {
    callback: ((now: number, meta: Meta) => void) | null = null
    requestVideoFrameCallback = (cb: (now: number, meta: Meta) => void) => { this.callback = cb; return 1 }
    cancelVideoFrameCallback = () => { this.callback = null }
    /** One frame: the callback runs at `now`, and the frame shows at `shown` (both on the page's timer). */
    frame(now: number, mediaTime: number, shown?: number) {
      const cb = this.callback!
      this.callback = null
      cb(now, { mediaTime, expectedDisplayTime: shown })
    }
  }
  const playing = () => {
    const v = new FrameVideo()
    vid = v
    sock = new FakeSocket()
    clock = readyClock()
    driver = new Driver(sock, clock)
    driver.warmUp = false
    driver.attach(() => v as unknown as HTMLVideoElement)
    v.paused = false
    return v
  }
  const position = () => driver.position(vid as unknown as HTMLVideoElement)

  it('puts a frame at the time it is shown when the callback comes after it (Safari)', () => {
    const v = playing()
    for (let i = 0; i < 3; i++) v.frame(500, 10, 476) // shown 24 ms before the callback
    expect(position()).toBeCloseTo(10_024)
  })

  it('puts a frame at the time it is shown when the callback comes before it (Chrome)', () => {
    const v = playing()
    for (let i = 0; i < 3; i++) v.frame(500, 10, 516.6)
    expect(position()).toBeCloseTo(9_983.4)
  })

  it('pairs the frame with the callback time when the display time is missing or far off', () => {
    const v = playing()
    v.frame(500, 10)
    v.frame(500, 10, 500 + 5000)
    v.frame(500, 10, Number.NaN)
    expect(position()).toBeCloseTo(10_000)
  })

  it('ignores a frame shown while paused (a seek preview)', () => {
    const v = playing()
    v.paused = true
    for (let i = 0; i < 3; i++) v.frame(500, 4, 500) // previews of the seek target, 6 s behind the play
    v.paused = false
    for (let i = 0; i < 2; i++) v.frame(500, 10, 500) // too few to outvote three stale samples
    expect(position()).toBeCloseTo(10_000)
  })

  it('drops frames of the old position that arrive after the driver\'s own seek', () => {
    const v = playing()
    welcome(room({ phase: 'playing', anchor: Date.now() - 1, position_ms: 10_000 }))
    driver.handle({ t: 'members', members: [member()] })
    for (let i = 0; i < 3; i++) v.frame(500, 10, 500)
    driver.userSeek(50) // the room's own seek: it clears the samples
    for (let i = 0; i < 3; i++) v.frame(500, 10, 500) // frames shown before the jump, delivered after it
    v.dispatchEvent(new Event('seeking'))
    v.dispatchEvent(new Event('seeked'))
    for (let i = 0; i < 2; i++) v.frame(500, 50, 500)
    expect(position()).toBeCloseTo(50_000)
  })

  it('keeps the element offset on top of the frame time', () => {
    const v = playing()
    registerTimelineOffset(v, () => -84)
    for (let i = 0; i < 3; i++) v.frame(500, 10.084, 500)
    expect(position()).toBeCloseTo(10_000)
  })
})

describe('the player in a room', () => {
  const make = (members?: Member[]) => {
    setup(members)
    return inRoom()
  }

  it("gives the room the element of a player that is already open, and the end takes it away", () => {
    vid = new FakeVideo()
    sock = new FakeSocket()
    clock = readyClock()
    driver = new Driver(sock, clock)
    driver.warmUp = false
    driver.handle({ t: 'members', members: [member()] })
    welcome(room())
    expect(driver.syncSample()).toBeNull()
    player = new PlayerController({ startMs: 0, fetch: () => new Promise(() => {}), kindOf: async () => undefined, save: () => {}, notify: () => {} })
    player.start(vid as unknown as HTMLVideoElement)
    const detach = player.attachSync(driver)
    expect(driver.syncSample()).not.toBeNull()
    detach()
    vi.advanceTimersByTime(600)
    expect(driver.syncSample()).toBeNull()
    player.attachSync(driver)
    player.dispose() // a player that closes takes it away too
    vi.advanceTimersByTime(600)
    expect(driver.syncSample()).toBeNull()
  })

  it('user pause, seek and skip send and apply', () => {
    const t = make()
    welcome(room({ phase: 'playing', anchor: Date.now() - 1 }))
    vid.paused = false
    vid.currentTime = 10
    t.pause('user')
    expect(sock.of('pause')).toEqual([{ t: 'pause', seen_rev: 3 }])
    expect(vid.pause).toHaveBeenCalled()
    t.seek(30, 'user')
    expect(sock.of('seek')).toEqual([{ t: 'seek', position_ms: 30_000 }])
    expect(vid.currentTime).toBe(30)
    t.skip(10)
    expect(t.timeline().time).toBe(40)
    vid.currentTime = 595
    t.skip(10)
    expect(t.timeline().time).toBe(600)
    expect(sock.of('seek')).toHaveLength(3)
  })

  it('host-only control blocks a member who is not the host', async () => {
    const t = make([member({ id: 1, user_id: 8 })])
    welcome(room({ settings: { ...settings, control: 'host' } }))
    await t.play('user')
    t.pause('user')
    t.seek(5, 'user')
    expect(sock.sent.filter((m) => ['play', 'pause', 'seek'].includes(m.t))).toHaveLength(0)
    expect(vid.play).not.toHaveBeenCalled()
  })

  it('a command of the person on their other device does not end the hold of this one, and that device is nobody else', async () => {
    setup()
    welcome(room({ rev: 1, phase: 'paused', position_ms: 10_000 }))
    inRoom()
    driver.userSeek(20)
    state(room({ rev: 2, phase: 'paused', position_ms: 15_000, changed_by: 7, changed_by_device: 5 }))
    vi.advanceTimersByTime(500)
    expect(vid.currentTime).toBe(20)
    // The other device has the place: the gate of that entry is not this player's.
    driver.handle({ t: 'members', members: [member({ id: 5, user_id: 7, gate: 'catch_up' })] })
    expect(driver.gate).toBe('normal')
    expect(driver.canControl()).toBe(true)
  })

  it('keeps holdUntil on another member state while own seek is in flight, and clears on error', () => {
    setup([member({ id: 1, user_id: 7 }), member({ id: 2, user_id: 8 })])
    welcome(room({ rev: 1, phase: 'paused', position_ms: 10_000 }))
    vid.currentTime = 10
    driver.userSeek(20)
    expect(vid.currentTime).toBe(20)
    // Concurrent state from member 2 arrives before member 1's seek lands on the server.
    driver.handle({ t: 'state', room: room({ rev: 2, phase: 'waiting', position_ms: 15_000, changed_by: 8, changed_by_device: 2 }) })
    expect(vid.currentTime).toBe(20)
    // A server error (e.g. not_allowed) clears holdUntil so the player snaps back.
    driver.handle({ t: 'error', code: 'not_allowed' })
    expect(vid.currentTime).toBe(15)
  })

  it('a State that keeps the rev (a queue change) does not end the hold of a seek in flight: no jump back and forward again', () => {
    setup([member({ id: 1, user_id: 7 }), member({ id: 2, user_id: 8 })])
    welcome(room({ rev: 1, phase: 'paused', position_ms: 10_000 }))
    vid.currentTime = 10
    driver.userSeek(20)
    expect(vid.currentTime).toBe(20)
    // Member 2 adds a title to the queue before the seek lands: moss sends the snapshot with the same rev, no author.
    driver.handle({ t: 'state', room: room({ rev: 1, phase: 'paused', position_ms: 10_000 }) })
    expect(vid.currentTime).toBe(20)
    // The same with this member as the last author (its earlier command): still not the answer to the seek.
    driver.handle({ t: 'state', room: room({ rev: 1, phase: 'paused', position_ms: 10_000, changed_by: 7, changed_by_device: 1 }) })
    expect(vid.currentTime).toBe(20)
    // The seek's own answer (a new rev) ends the hold, and the player stays where the room now is.
    driver.handle({ t: 'state', room: room({ rev: 2, phase: 'paused', position_ms: 20_000, changed_by: 7, changed_by_device: 1 }) })
    expect(vid.currentTime).toBe(20)
    expect(sock.of('seek')).toHaveLength(1)
  })

  it('a sole watching member never rate-nudges or opens a drift prompt and reports drift to re-anchor', () => {
    setup([member()])
    const v = new SlowVideo()
    v.delays = [0]
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    const prompts: (number | null)[] = []
    driver.listeners.onPrompt = (d) => prompts.push(d)
    vid.currentTime = 10
    vid.paused = false
    welcome(room({ phase: 'playing', position_ms: 13_000, anchor: Date.now() }))
    vi.advanceTimersByTime(6000)
    expect(vid.playbackRate).toBe(1)
    expect(vid.pause).not.toHaveBeenCalled()
    expect(prompts.filter((p) => p !== null)).toHaveLength(0)
    expect(sock.of('report').length).toBeGreaterThan(0)
  })

  it('waiting event drops stale frame samples so position() does not extrapolate forward during a stall', () => {
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    vid.paused = false
    vid.currentTime = 10
    expect(driver.position(vid as unknown as HTMLVideoElement)).toBeCloseTo(10_000)
    vid.readyState = 1
    vid.dispatchEvent(new Event('waiting'))
    vi.advanceTimersByTime(2000)
    // Video stayed at 10s while buffering: position must remain 10s, not 12s.
    expect(driver.position(vid as unknown as HTMLVideoElement)).toBeCloseTo(10_000)
  })

  it('multi-user userPlay waits for the coordinated anchor instead of playing ahead and seeking back', async () => {
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    welcome(room({ rev: 2, phase: 'paused', position_ms: 10_000, anchor: 0 }))
    vid.currentTime = 10
    vid.paused = true
    vid.play.mockClear()
    await driver.userPlay()
    // Sent play to moss, stayed cleanly paused at 10s without premature play before server anchor.
    expect(sock.of('play')).toHaveLength(1)
    expect(vid.play).not.toHaveBeenCalled()
    expect(vid.currentTime).toBe(10)

    // Server replies with coordinated future anchor: starts once at anchor with zero seeks.
    const anchor = Date.now() + 250
    state(room({ rev: 3, phase: 'playing', position_ms: 10_000, anchor, changed_by: 7, changed_by_device: 1 }))
    expect(vid.currentTime).toBe(10)
    vi.advanceTimersByTime(300)
    expect(vid.play).toHaveBeenCalledTimes(1)
  })

  it('disables rate nudging when changing playbackRate causes a media clock jump', () => {
    const v = new SlowVideo()
    v.delays = [0]
    v.rateJumpSec = -0.5 // an engine that flushes its pipeline and jumps backward 500 ms on a rate change
    setup([member(), member({ id: 2, user_id: 8, name: 'b' })])
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    v.currentTime = 9.7
    void v.play()
    vi.advanceTimersByTime(10)
    welcome(room({ rev: 2, phase: 'playing', position_ms: 10_000, anchor: Date.now() }))
    const rates: number[] = []
    for (let i = 0; i < 40; i++) {
      vi.advanceTimersByTime(500)
      rates.push(v.playbackRate)
    }
    // Rate nudging engaged once, triggered the -500 ms jump, and driver immediately disabled rate nudging for the rest of the session.
    expect(rates.some((r) => r > 1)).toBe(true)
    expect(rates.slice(-10).every((r) => r === 1)).toBe(true)
  })
})

// Each change of the rate costs WebKit a part of the picture, with its own HLS and with hls.js.
describe('where a stream that loads in a room starts', () => {
  it('at the position of the room, which moves while it plays', () => {
    setup()
    expect(driver.startsAt()).toBeUndefined() // no room yet
    welcome(room({ phase: 'paused', position_ms: 90_000 }))
    expect(driver.startsAt()).toBe(90)
    state(room({ rev: 9, phase: 'playing', position_ms: 90_000, anchor: clock.serverNow() }))
    vi.advanceTimersByTime(4000)
    expect(driver.startsAt()).toBeCloseTo(94, 1)
  })

  it.each([{ phase: 'idle' as const, item_id: null }, { phase: 'ended' as const }])('nowhere in a room that is $phase', (o) => {
    setup()
    welcome(room(o))
    expect(driver.startsAt()).toBeUndefined()
  })
})

describe('the end of the room for the player', () => {
  /** The player joins `r`, runs for `ms`, and then the room lets go of it. */
  const leave = (r: Room, ms: number, before?: () => void) => {
    setup()
    before?.()
    player = new PlayerController({ startMs: 0, fetch: () => new Promise(() => {}), kindOf: async () => undefined, save: () => {}, notify: () => {} })
    player.start(vid as unknown as HTMLVideoElement)
    const detach = player.attachSync(driver)
    welcome(r)
    vi.advanceTimersByTime(ms)
    return detach
  }

  it.each(['paused', 'waiting', 'ended'] as const)('a %s room leaves it paused, at its position', (phase) => {
    leave(room({ phase }), 1000)()
    expect([vid.paused, vid.currentTime]).toEqual([true, 10])
    expect(player!.resumes).toBe(false)
  })

  it('a room that plays leaves it playing', () => {
    leave(room({ phase: 'playing', anchor: Date.now() }), 1000)()
    expect(vid.paused).toBe(false)
    expect(player!.resumes).toBe(true)
  })

  it('a room that is about to start leaves it playing: the start would have come', () => {
    const detach = leave(room({ phase: 'playing', anchor: Date.now() + 5000 }), 200)
    expect(vid.paused).toBe(true)
    detach()
    expect(vid.paused).toBe(false)
  })

  it('a pause that the room did not answer yet stays a pause', () => {
    const detach = leave(room({ phase: 'playing', anchor: Date.now() }), 1000)
    player!.pause('user')
    detach()
    expect(vid.paused).toBe(true)
    expect(player!.resumes).toBe(false)
  })

  it('in the middle of the warm-up of a paused room: paused, at the room\'s position, with its sound', () => {
    const detach = leave(room(), 0, () => { driver.warmUp = true })
    vid.currentTime = 0.1
    expect(vid.paused).toBe(false) // the warm-up plays it
    detach()
    expect([vid.paused, vid.currentTime, vid.volume, vid.muted]).toEqual([true, 10, 1, false])
  })

  it('at normal speed: a nudge toward the room ends with it', () => {
    const detach = leave(room({ phase: 'playing', anchor: Date.now() }), 1000)
    vid.playbackRate = 1.05
    detach()
    expect(vid.playbackRate).toBe(1)
  })

  it('the player says that the room muted it', () => {
    const detach = leave(room({ phase: 'playing', anchor: Date.now() }), 1000)
    vid.muted = true // the browser refused the sound
    detach()
    expect(player!.snapshot().muted).toBe(true)
  })
})

describe('Driver in WebKit', () => {
  const peer = member({ id: 2, user_id: 8, name: 'b' })
  const behind = (sec: number, members: Member[]) => {
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.2 Safari/605.1.15' })
    setup(members)
    const v = new SlowVideo()
    v.delays = [0]
    v.rateJumpSec = -0.27 // measured in WebKit
    vid = v
    const places: boolean[] = []
    driver.listeners.onInPlace = (p) => { places.push(p) }
    v.currentTime = 10 - sec
    void v.play()
    vi.advanceTimersByTime(5)
    driver.attach(() => vid as unknown as HTMLVideoElement)
    welcome(room({ phase: 'playing', anchor: Date.now(), rev: 4 }))
    return { v, places }
  }

  it.each([
    { label: 'with another member', members: [member(), peer] },
    { label: 'set aside by the room', members: [member({ gate: 'catch_up' }), peer] },
  ])('1.1 s behind the room ($label): one landing brings it in place, and the rate stays at 1', ({ members }) => {
    const { v, places } = behind(1.1, members)
    expect(places).toEqual([false])
    vi.advanceTimersByTime(RELAND_CONFIRM + BUFFERED_LEAD + RESIDUAL_WAIT + 2 * STEP_MS) // then the start is measured
    expect(places.at(-1)).toBe(true)
    vi.advanceTimersByTime(60_000)
    expect(places.at(-1)).toBe(true)
    expect(v.pause).toHaveBeenCalledTimes(1)
    expect(v.rateSets).toEqual([])
  })

  it('keeps a small offset: no seek and no change of the rate', () => {
    const { v, places } = behind(0.4, [member(), peer])
    vi.advanceTimersByTime(60_000)
    expect(places).toEqual([true])
    expect(v.pause).not.toHaveBeenCalled()
    expect(v.rateSets).toEqual([])
  })
})

// An iPhone's own full-screen player: its buttons reach the page only as media events. As in a browser, a pause of a
// paused element and a play of a playing one fire nothing.
class NativeVideo extends FakeVideo {
  webkitDisplayingFullscreen = true
  ended = false
  pause = vi.fn(() => { if (!this.paused) { this.paused = true; this.dispatchEvent(new Event('pause')) } })
  play = vi.fn((): Promise<void> => {
    if (this.playRejects.shift() === 'NotAllowedError') return Promise.reject(new DOMException('', 'NotAllowedError'))
    if (this.paused) { this.paused = false; this.dispatchEvent(new Event('play')); this.dispatchEvent(new Event('playing')) }
    return Promise.resolve()
  })
  /** What the person, or the system, does to the element without the driver. */
  by = {
    pause: () => { this.paused = true; this.dispatchEvent(new Event('pause')) },
    play: () => { this.paused = false; this.dispatchEvent(new Event('play')); this.dispatchEvent(new Event('playing')) },
    seek: (to: number) => { this.currentTime = to; this.dispatchEvent(new Event('seeking')); this.dispatchEvent(new Event('seeked')) },
  }
  leave() { this.webkitDisplayingFullscreen = false; this.dispatchEvent(new Event('webkitendfullscreen')) }
}

describe('Driver in the full-screen player of an iPhone', () => {
  const peer = member({ id: 2, user_id: 8, name: 'b' })
  let v: NativeVideo
  const commands = () => sock.sent.filter((m) => ['play', 'pause', 'seek'].includes(m.t))
  const open = (r: Partial<Room>, members = [member(), peer]) => {
    setup(members)
    v = new NativeVideo()
    vid = v
    driver.attach(() => vid as unknown as HTMLVideoElement)
    v.currentTime = 10
    v.paused = r.phase !== 'playing'
    welcome(room(r))
  }
  const playing = (members?: Member[]) => open({ phase: 'playing', anchor: Date.now() }, members)
  const visibility = (s: string) => {
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(s as DocumentVisibilityState)
    document.dispatchEvent(new Event('visibilitychange'))
  }

  it('a pause there pauses the room, and the driver does not play again', () => {
    playing()
    v.by.pause()
    vi.advanceTimersByTime(1500)
    expect(commands()).toEqual([{ t: 'pause', seen_rev: 3 }])
    expect(v.play).not.toHaveBeenCalled()
    state(room({ rev: 4, phase: 'paused', position_ms: 10_300, changed_by: 7, changed_by_device: 1 }))
    vi.advanceTimersByTime(3000)
    expect(v.paused).toBe(true)
    expect(commands()).toHaveLength(1)
  })

  it('a pause outside it is no command: the driver plays again', () => {
    playing()
    v.webkitDisplayingFullscreen = false
    v.by.pause()
    vi.advanceTimersByTime(3000)
    expect(commands()).toEqual([])
    expect(v.play).toHaveBeenCalled()
  })

  it.each(['pause first', 'close first', 'close later in the settle'])('the pause of Done is no command (%s)', (order) => {
    playing()
    if (order === 'close first') { v.leave(); v.by.pause() }
    else { v.by.pause(); if (order !== 'pause first') vi.advanceTimersByTime(200); v.leave() }
    vi.advanceTimersByTime(3000)
    expect(commands()).toEqual([])
    expect(v.play).toHaveBeenCalled()
  })

  it('a pause with the page hidden (lock, a call, another app) is no command, also after the page is back', () => {
    playing()
    v.by.pause()
    visibility('hidden')
    visibility('visible')
    vi.advanceTimersByTime(3000)
    expect(commands()).toEqual([])
  })

  it('a pause whose settle ends long after its time (the phone slept) is no command', () => {
    playing()
    v.by.pause()
    vi.setSystemTime(Date.now() + 60_000)
    vi.advanceTimersByTime(300)
    expect(commands()).toEqual([])
  })

  it('the end of the media, a stall and a new source are no commands', () => {
    playing()
    v.ended = true
    v.by.pause()
    vi.advanceTimersByTime(400)
    expect(commands()).toEqual([])

    playing()
    v.readyState = 2
    v.dispatchEvent(new Event('waiting'))
    vi.advanceTimersByTime(1000)
    expect(commands()).toEqual([])

    playing()
    v.by.pause()
    v.dispatchEvent(new Event('emptied'))
    vi.advanceTimersByTime(400)
    expect(commands()).toEqual([])
  })

  it('the warm-up is no command', () => {
    setup([member(), peer])
    v = new NativeVideo()
    vid = v
    driver.warmUp = true
    driver.attach(() => vid as unknown as HTMLVideoElement)
    v.currentTime = 10
    welcome(room())
    vi.advanceTimersByTime(4000)
    expect(v.play).toHaveBeenCalled()
    expect(v.paused).toBe(true)
    expect(commands()).toEqual([])
  })

  it.each([
    ['a skip', () => { v.by.seek(25) }],
    ['pause, seek and play', () => { v.by.pause(); v.by.seek(25); v.by.play() }],
    ['a skip with a late play', () => { v.by.pause(); v.by.seek(25); vi.advanceTimersByTime(600); v.by.play() }],
    ['a scrub', () => { v.by.pause(); for (const t of [12, 15, 19, 23, 25]) { v.by.seek(t); vi.advanceTimersByTime(100) } v.by.play() }],
    ['two skips', () => { v.by.seek(17); vi.advanceTimersByTime(200); v.by.seek(25) }],
  ])('%s is one seek to the last position', (_, act) => {
    playing()
    act()
    vi.advanceTimersByTime(400)
    expect(commands()).toEqual([{ t: 'seek', position_ms: 25_000 }])
    expect(v.currentTime).toBe(25)
  })

  it('a seek that stays paused is a pause and one seek', () => {
    playing()
    v.by.pause()
    v.by.seek(25)
    vi.advanceTimersByTime(1500)
    expect(commands()).toEqual([{ t: 'pause', seen_rev: 3 }, { t: 'seek', position_ms: 25_000 }])
  })

  it('a second skip while the driver holds the element for the start is a seek, not a pause', () => {
    playing()
    v.by.seek(25)
    vi.advanceTimersByTime(300)
    state(room({ rev: 4, phase: 'waiting', position_ms: 25_000, changed_by: 7, changed_by_device: 1 }))
    expect(v.paused).toBe(true)
    v.by.seek(40)
    vi.advanceTimersByTime(1500)
    expect(commands()).toEqual([{ t: 'seek', position_ms: 25_000 }, { t: 'seek', position_ms: 40_000 }])
  })

  it("the driver's own pause, seek and play are no commands, and a pause right after its play is one", () => {
    playing()
    state(room({ rev: 4, phase: 'paused', position_ms: 30_000, changed_by: 8, changed_by_device: 2 }))
    vi.advanceTimersByTime(1500)
    expect(v.currentTime).toBe(30)
    state(room({ rev: 5, phase: 'playing', position_ms: 30_000, anchor: Date.now() + 200, changed_by: 8, changed_by_device: 2 }))
    vi.advanceTimersByTime(400)
    expect(v.paused).toBe(false)
    expect(commands()).toEqual([])
    v.by.pause()
    vi.advanceTimersByTime(300)
    expect(commands()).toEqual([{ t: 'pause', seen_rev: 5 }])
  })

  it("a pause within a second of the driver's own pause is a command", () => {
    playing()
    state(room({ rev: 4, phase: 'paused', position_ms: 10_000, changed_by: 8, changed_by_device: 2 }))
    vi.advanceTimersByTime(50)
    state(room({ rev: 5, phase: 'playing', position_ms: 10_000, anchor: Date.now() + 100, changed_by: 8, changed_by_device: 2 }))
    vi.advanceTimersByTime(300)
    expect(v.paused).toBe(false)
    v.by.pause()
    vi.advanceTimersByTime(300)
    expect(commands()).toEqual([{ t: 'pause', seen_rev: 5 }])
  })

  it('a play with others waits for the common start: one step back, one start', () => {
    open({ phase: 'paused' })
    v.by.play()
    v.currentTime = 10.25
    vi.advanceTimersByTime(300)
    expect(commands()).toEqual([{ t: 'play', seen_rev: 3 }])
    expect(v.paused).toBe(true)
    expect(v.currentTime).toBe(10)
    state(room({ rev: 4, phase: 'playing', anchor: Date.now() + 250, changed_by: 7, changed_by_device: 1 }))
    vi.advanceTimersByTime(400)
    expect(v.play).toHaveBeenCalledTimes(1)
    expect(v.pause).toHaveBeenCalledTimes(1)
    expect(v.paused).toBe(false)
    expect(commands()).toHaveLength(1)
  })

  it('a play alone in the room goes on playing', () => {
    open({ phase: 'paused' }, [member()])
    v.by.play()
    vi.advanceTimersByTime(300)
    expect(commands()).toEqual([{ t: 'play', seen_rev: 3 }])
    expect(v.paused).toBe(false)
    expect(v.pause).not.toHaveBeenCalled()
  })

  it('a start that the browser refuses with sound plays muted; a play by the person after a full refusal clears the prompt', async () => {
    open({ phase: 'paused' })
    const canSync = vi.fn()
    driver.listeners.onCanSync = canSync
    v.playRejects = ['NotAllowedError']
    state(room({ rev: 4, phase: 'playing', anchor: Date.now() }))
    await vi.advanceTimersByTimeAsync(100)
    expect(v.paused).toBe(false)
    expect(v.muted).toBe(true)
    expect(driver.mutedFallback).toBe(true)

    open({ phase: 'paused' })
    driver.listeners.onCanSync = canSync
    v.playRejects = ['NotAllowedError', 'NotAllowedError']
    state(room({ rev: 4, phase: 'playing', anchor: Date.now() }))
    await vi.advanceTimersByTimeAsync(100)
    expect(driver.cannotSync).toBe(true)
    v.by.play()
    await vi.advanceTimersByTimeAsync(300)
    expect(driver.cannotSync).toBe(false)
    expect(canSync).toHaveBeenCalledTimes(1)
    expect(commands()).toEqual([])
  })

  it('a member without control sends nothing and goes back to the room', () => {
    open({ phase: 'playing', anchor: Date.now(), host: 8, settings: { ...settings, control: 'host' } }, [member(), member({ id: 2 })])
    v.by.pause()
    vi.advanceTimersByTime(1000)
    expect(commands()).toEqual([])
    expect(v.play).toHaveBeenCalled()
  })
})
