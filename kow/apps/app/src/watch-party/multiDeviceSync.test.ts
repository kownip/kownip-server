/**
 * Multi-account, heterogeneous-speed Watch Party sync simulation tests.
 *
 * Wires multiple REAL `Driver` + `Clock` + `controller.step` instances (fast desktop hls.js,
 * mobile Safari native HLS with AVPlayer rate-jump quirk, and slow cellular guest) through a
 * deterministic in-memory room hub with per-account network RTT, start latency, seek
 * latency, and clock drift.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Clock } from './clock'
import { BUFFERED_LEAD, HARD_SEEK, PAUSE_SETTLE, READY_TOL, expectedPosition } from './controller'
import { Driver, type DriverSocket } from './driver'
import { setWatchPartyPrefs } from './prefs'
import type { ClientMsg, GateState, Member, Room, ServerMsg } from './protocol'

interface DeviceProfile {
  id: string
  userId: string
  name: string
  /** One-way network delay to/from moss (ms). RTT = 2 * oneWayMs. */
  oneWayMs: number
  /** Play() start latency (ms). */
  startDelayMs: number
  /** Seek time inside buffered range vs unbuffered range (ms). */
  bufferedSeekMs: number
  unbufferedSeekMs: number
  /** Rate support: smooth (hls.js), avplayer_jump (Safari native HLS -500 ms snap), or fixed (TV). */
  rateMode: 'smooth' | 'avplayer_jump' | 'fixed'
  /** Hardware clock ratio (e.g. 0.998 drags 2 ms/s, 1.000 ideal). */
  clockDriftRatio?: number
  /** Initial gate when joining the simulation. */
  initialGate?: GateState
}

/** Realistic simulated video element with controllable start latency, buffered/unbuffered seeks, and AVPlayer rate jumps. */
class SimVideo extends EventTarget {
  paused = true
  seeking = false
  readyState = 4
  duration = 600
  muted = false
  volume = 1
  error: MediaError | null = null
  bufferedStart = 0
  bufferedEnd = 600

  playCalls = 0
  pauseCalls = 0
  seeks: { fromMs: number; toMs: number; at: number }[] = []
  rateHistory: { rate: number; at: number }[] = []

  private base = 0
  private since: number | null = null
  private r = 1
  private playTimer: ReturnType<typeof setTimeout> | null = null
  private seekTimer: ReturnType<typeof setTimeout> | null = null

  constructor(private readonly profile: DeviceProfile) {
    super()
  }

  get buffered(): TimeRanges {
    const start = this.bufferedStart
    const end = this.bufferedEnd
    const len = end > start ? 1 : 0
    return {
      length: len,
      start: () => start,
      end: () => end,
    } as TimeRanges
  }

  get currentTime(): number {
    if (this.since === null) return this.base
    const drift = this.profile.clockDriftRatio ?? 1
    return this.base + ((Date.now() - this.since) / 1000) * this.r * drift
  }

  set currentTime(sec: number) {
    const fromMs = Math.round(this.currentTime * 1000)
    const toMs = Math.round(sec * 1000)
    this.seeks.push({ fromMs, toMs, at: Date.now() })
    const inBuffer = sec >= this.bufferedStart && sec <= this.bufferedEnd
    const delay = inBuffer ? this.profile.bufferedSeekMs : this.profile.unbufferedSeekMs
    if (this.seekTimer) clearTimeout(this.seekTimer)
    this.base = sec
    if (this.since !== null) this.since = Date.now()
    if (delay <= 0) {
      this.seeking = false
      this.dispatchEvent(new Event('seeking'))
      this.dispatchEvent(new Event('seeked'))
      return
    }
    this.seeking = true
    this.readyState = 1
    this.dispatchEvent(new Event('seeking'))
    this.seekTimer = setTimeout(() => {
      this.seekTimer = null
      this.seeking = false
      this.readyState = 4
      if (!inBuffer) {
        this.bufferedStart = Math.max(0, sec - 2)
        this.bufferedEnd = Math.min(this.duration, sec + 30)
      }
      this.dispatchEvent(new Event('seeked'))
      this.dispatchEvent(new Event('canplay'))
    }, delay)
  }

  get playbackRate(): number {
    return this.r
  }

  set playbackRate(v: number) {
    if (this.profile.rateMode === 'fixed') return
    const prev = this.r
    const nowTime = this.currentTime
    // Simulate Safari native HLS AVPlayer jumping backward ~500 ms on any live playbackRate change.
    const jump = this.profile.rateMode === 'avplayer_jump' && this.since !== null && Math.abs(v - prev) > 0.001 ? -0.5 : 0
    this.base = Math.max(0, nowTime + jump)
    if (this.since !== null) this.since = Date.now()
    this.r = v
    if (Math.abs(v - prev) > 0.001) this.rateHistory.push({ rate: v, at: Date.now() })
  }

  play(): Promise<void> {
    this.playCalls++
    if (this.playTimer) clearTimeout(this.playTimer)
    const d = this.profile.startDelayMs
    this.playTimer = setTimeout(() => {
      this.playTimer = null
      this.paused = false
      this.since = Date.now()
      this.dispatchEvent(new Event('play'))
      this.dispatchEvent(new Event('playing'))
    }, d)
    return Promise.resolve()
  }

  pause(): void {
    this.pauseCalls++
    if (this.playTimer) {
      clearTimeout(this.playTimer)
      this.playTimer = null
    }
    this.base = this.currentTime
    this.since = null
    this.paused = true
    this.dispatchEvent(new Event('pause'))
  }

  /** Simulates loading a brand-new episode source on this device over its network speed. */
  loadNewEpisode(loadMs: number, onReady?: () => void): void {
    this.pause()
    this.base = 0
    this.readyState = 1
    this.bufferedStart = 0
    this.bufferedEnd = 0
    this.dispatchEvent(new Event('loadstart'))
    setTimeout(() => {
      this.bufferedStart = 0
      this.bufferedEnd = 60
      this.readyState = 4
      this.dispatchEvent(new Event('loadeddata'))
      this.dispatchEvent(new Event('canplay'))
      onReady?.()
    }, loadMs)
  }

  /** Force-shifts media time (e.g. simulating a brief network stall or decode hiccup). */
  shiftTime(deltaSec: number): void {
    this.base = Math.max(0, this.currentTime + deltaSec)
    if (this.since !== null) this.since = Date.now()
  }

  dispose(): void {
    if (this.playTimer) clearTimeout(this.playTimer)
    if (this.seekTimer) clearTimeout(this.seekTimer)
  }
}

interface AccountNode {
  profile: DeviceProfile
  video: SimVideo
  clock: Clock
  driver: Driver
  member: Member
  readyRev: number | null
}

/** Deterministic in-memory mirror of moss's room state machine with per-account RTT delivery. */
class SimWatchPartyHub {
  room: Room
  accounts = new Map<string, AccountNode>()
  private timers: ReturnType<typeof setTimeout>[] = []

  constructor(hostUserId: string, initial: Partial<Room> = {}) {
    this.room = {
      rev: 1,
      name: 'Multi-account room',
      item_id: 'ep1',
      file_id: 'f1',
      phase: 'paused',
      position_ms: 60_000,
      anchor: Date.now(),
      settings: {
        name: 'Multi-account room',
        access: 'open',
        max_members: 8,
        control: 'everyone',
        stall_policy: 'pause_once',
        gate_timeout_ms: 10_000,
        auto_next: true,
        queue_adds: 'ask',
      },
      host: hostUserId,
      waiting_on: [],
      queue: [],
      requests: [],
      suggested: [],
      ...initial,
    }
  }

  addAccount(profile: DeviceProfile, initialPositionSec = this.room.position_ms / 1000): AccountNode {
    const video = new SimVideo(profile)
    video.currentTime = initialPositionSec
    video.seeks = []
    const clock = new Clock(() => Date.now())
    // Seed clock with 5 symmetric RTT samples matching this account's network delay.
    for (let i = 0; i < 5; i++) {
      const c0 = Date.now()
      const s = c0 + profile.oneWayMs
      clock.sample(c0, s, s, c0 + profile.oneWayMs * 2)
    }
    const socket: DriverSocket = {
      send: (msg: ClientMsg) => {
        this.later(profile.oneWayMs, () => this.onClient(profile.id, msg))
        return true
      },
      refreshClock: () => {},
    }
    const driver = new Driver(socket, clock)
    driver.warmUp = false
    driver.attach(() => video as unknown as HTMLVideoElement)

    const member: Member = {
      id: profile.id,
      user_id: profile.userId,
      name: profile.name,
      connected: true,
      watching: true,
      gate: profile.initialGate ?? 'normal',
      stalled: false,
      own_access: true,
    }
    const node: AccountNode = { profile, video, clock, driver, member, readyRev: null }
    this.accounts.set(profile.id, node)
    return node
  }

  /** Connects all added accounts by sending welcome + members over their network links. */
  connectAll(): void {
    const members = this.memberList()
    for (const node of this.accounts.values()) {
      const snap = this.snapshot()
      this.later(node.profile.oneWayMs, () => {
        node.driver.handle({ t: 'welcome', member_id: node.profile.id, user_id: node.profile.userId, server_now: Date.now(), room: snap })
        node.driver.handle({ t: 'members', members })
      })
    }
  }

  /** Current room playback position at Date.now(). */
  roomPositionNow(): number {
    return expectedPosition(this.room, Date.now(), 600_000)
  }

  /** Delta (local - room) in ms for an account at Date.now(). */
  deltaMs(id: string): number {
    const node = this.accounts.get(id)!
    return Math.round(node.driver.position(node.video as unknown as HTMLVideoElement) - this.roomPositionNow())
  }

  /** Host switches the room to a new episode (mirrors Room::apply_item). */
  switchToEpisode(byId: string, itemId: string): void {
    const resume = this.room.phase === 'playing' || this.room.phase === 'ended' || this.room.phase === 'waiting'
    for (const node of this.accounts.values()) {
      if (node.member.gate === 'catch_up' || (node.member.gate === 'joining' && node.member.watching)) {
        node.member.gate = 'normal'
      }
      node.readyRev = null
    }
    this.room = {
      ...this.room,
      rev: this.room.rev + 1,
      item_id: itemId,
      file_id: `file-${itemId}`,
      phase: 'waiting',
      position_ms: 0,
      anchor: Date.now(),
      changed_by: this.userOf(byId),
      changed_by_device: byId,
    }
    this.broadcast(resume)
  }

  private userOf(id: string) { return this.accounts.get(id)!.profile.userId }

  private gateMembers(): AccountNode[] {
    return [...this.accounts.values()].filter((n) => n.member.connected && n.member.watching && !n.member.cant_play && n.member.gate === 'normal')
  }

  private leadMs(): number {
    const watchers = this.gateMembers()
    if (watchers.length <= 1) return 0
    const maxRtt = Math.max(...watchers.map((n) => n.profile.oneWayMs * 2))
    return Math.min(1000, Math.max(200, maxRtt))
  }

  private memberList(): Member[] {
    return [...this.accounts.values()].map((n) => ({ ...n.member }))
  }

  private snapshot(): Room {
    const waiting_on = this.room.phase === 'waiting'
      ? this.gateMembers().filter((n) => n.readyRev !== this.room.rev).map((n) => n.profile.id)
      : []
    return { ...this.room, waiting_on }
  }

  private broadcast(waitingResume = false): void {
    this.waitingResume = waitingResume
    const snap = this.snapshot()
    const members = this.memberList()
    for (const node of this.accounts.values()) {
      this.later(node.profile.oneWayMs, () => {
        const sMsg: ServerMsg = { t: 'state', room: snap }
        const mMsg: ServerMsg = { t: 'members', members }
        node.driver.handle(sMsg)
        node.driver.handle(mMsg)
      })
    }
  }

  private waitingResume = false

  private onClient(id: string, msg: ClientMsg): void {
    const node = this.accounts.get(id)
    if (!node) return
    const now = Date.now()
    if (msg.t === 'pause') {
      if (this.room.phase !== 'playing') return
      const pos = expectedPosition(this.room, now, 600_000)
      this.room = { ...this.room, rev: this.room.rev + 1, phase: 'paused', position_ms: Math.round(pos), anchor: now, changed_by: node.profile.userId, changed_by_device: id }
      this.broadcast()
    } else if (msg.t === 'play') {
      if (this.room.phase !== 'paused') return
      this.room = { ...this.room, rev: this.room.rev + 1, phase: 'playing', anchor: now + this.leadMs(), changed_by: node.profile.userId, changed_by_device: id }
      this.broadcast()
    } else if (msg.t === 'ready') {
      if (this.room.phase !== 'waiting' || msg.rev !== this.room.rev) return
      if (Math.abs(msg.position_ms - this.room.position_ms) > READY_TOL) return
      node.readyRev = this.room.rev
      if (node.member.gate === 'joining') node.member.gate = 'normal'
      const allReady = this.gateMembers().every((n) => n.readyRev === this.room.rev)
      if (allReady) {
        this.room = {
          ...this.room,
          rev: this.room.rev + 1,
          phase: this.waitingResume ? 'playing' : 'paused',
          anchor: this.waitingResume ? now + this.leadMs() : now,
          changed_by: undefined,
          changed_by_device: undefined,
        }
        this.broadcast()
      } else {
        this.broadcast(this.waitingResume)
      }
    }
  }

  private later(ms: number, fn: () => void): void {
    const t = setTimeout(fn, ms)
    this.timers.push(t)
  }

  dispose(): void {
    for (const t of this.timers) clearTimeout(t)
    for (const n of this.accounts.values()) {
      n.driver.dispose()
      n.video.dispose()
    }
  }
}

describe('multi-account Watch Party sync across heterogeneous speeds', () => {
  let hub: SimWatchPartyHub | undefined

  beforeEach(() => {
    vi.useFakeTimers()
    vi.setSystemTime(1_700_000_000_000)
    setWatchPartyPrefs({ nudge: true })
  })

  afterEach(() => {
    hub?.dispose()
    hub = undefined
    vi.useRealTimers()
  })

  it("pause and play in an iPhone's full-screen player reach the other member, with no jumping", () => {
    hub = new SimWatchPartyHub('u-laptop', { phase: 'playing', position_ms: 60_000, anchor: Date.now() })
    const laptop = hub.addAccount({
      id: 'laptop', userId: 'u-laptop', name: 'Laptop',
      oneWayMs: 15, startDelayMs: 20, bufferedSeekMs: 50, unbufferedSeekMs: 800, rateMode: 'smooth',
    })
    const phone = hub.addAccount({
      id: 'phone', userId: 'u-family', name: 'iPhone',
      oneWayMs: 80, startDelayMs: 80, bufferedSeekMs: 100, unbufferedSeekMs: 1500, rateMode: 'fixed',
    })
    Object.assign(phone.video, { webkitDisplayingFullscreen: true })
    void laptop.video.play()
    void phone.video.play()
    vi.advanceTimersByTime(100)
    hub.connectAll()
    vi.advanceTimersByTime(5_000)
    expect(hub.room.phase).toBe('playing')

    phone.video.pause() // the button of Safari's player, not the driver
    vi.advanceTimersByTime(PAUSE_SETTLE + 1_500)
    expect(hub.room.phase).toBe('paused')
    expect(laptop.video.paused).toBe(true)
    expect(phone.video.paused).toBe(true)

    const seeks = phone.video.seeks.length
    const pauses = phone.video.pauseCalls
    void phone.video.play()
    vi.advanceTimersByTime(8_000)
    expect(hub.room.phase).toBe('playing')
    expect(laptop.video.paused).toBe(false)
    expect(phone.video.paused).toBe(false)
    expect(phone.video.pauseCalls - pauses).toBe(1) // the wait for the common start
    expect(phone.video.seeks.length - seeks).toBe(1) // back to the paused picture
    expect(Math.abs(hub.deltaMs('phone'))).toBeLessThan(200)
    expect(Math.abs(hub.deltaMs('laptop'))).toBeLessThan(100)
  })

  it('laptop plays after mobile pause: mobile with ~80 ms start latency does NOT pause-and-seek re-land', () => {
    hub = new SimWatchPartyHub('u-laptop', { phase: 'playing', position_ms: 60_000, anchor: Date.now() })
    const laptop = hub.addAccount({
      id: 'laptop', userId: 'u-laptop', name: 'Admin Laptop',
      oneWayMs: 15, startDelayMs: 20, bufferedSeekMs: 50, unbufferedSeekMs: 800, rateMode: 'smooth',
    })
    const mobile = hub.addAccount({
      id: 'mobile', userId: 'u-family', name: 'Family iPhone',
      oneWayMs: 80, startDelayMs: 80, bufferedSeekMs: 100, unbufferedSeekMs: 1500, rateMode: 'fixed',
    })
    // Both start playing together.
    void laptop.video.play()
    void mobile.video.play()
    vi.advanceTimersByTime(100)
    hub.connectAll()
    vi.advanceTimersByTime(200)

    // Mobile pauses the room, waits past PAUSE_SETTLE so both settle cleanly at room.position_ms.
    mobile.driver.userPause()
    vi.advanceTimersByTime(PAUSE_SETTLE + 800)
    expect(laptop.video.paused).toBe(true)
    expect(mobile.video.paused).toBe(true)

    const seeksBeforePlay = mobile.video.seeks.length
    const pausesBeforePlay = mobile.video.pauseCalls

    // Laptop presses Play: mobile starts ~80 ms late, which is well within NUDGE_LIMIT (500 ms).
    void laptop.driver.userPlay()
    vi.advanceTimersByTime(6_000)

    expect(laptop.video.paused).toBe(false)
    expect(mobile.video.paused).toBe(false)
    // Mobile must NOT pause or seek forward to chase an 80 ms start offset.
    expect(mobile.video.seeks.length).toBe(seeksBeforePlay)
    expect(mobile.video.pauseCalls).toBe(pausesBeforePlay)
    expect(Math.abs(hub.deltaMs('mobile'))).toBeLessThan(200)
    expect(Math.abs(hub.deltaMs('laptop'))).toBeLessThan(100)
  })

  it.each([
    { label: 'WiFi iPhone, fixed rate, 80 ms start', oneWayMs: 80, startDelayMs: 80, rateMode: 'fixed' as const, drift: 1 },
    { label: 'slow 3G phone, fixed rate, 450 ms start', oneWayMs: 180, startDelayMs: 450, rateMode: 'fixed' as const, drift: 1 },
    { label: 'phone with a fast clock (0.5% drift), fixed rate', oneWayMs: 80, startDelayMs: 100, rateMode: 'fixed' as const, drift: 1.005 },
    { label: 'Safari AVPlayer rate jumps', oneWayMs: 80, startDelayMs: 100, rateMode: 'avplayer_jump' as const, drift: 1 },
  ])('mobile ($label) stays put through repeated pause/wait/play cycles: no jumping once playing', ({ oneWayMs, startDelayMs, rateMode, drift }) => {
    const room = new SimWatchPartyHub('u-laptop', { phase: 'playing', position_ms: 60_000, anchor: Date.now() })
    hub = room
    const laptop = hub.addAccount({
      id: 'laptop', userId: 'u-laptop', name: 'Laptop',
      oneWayMs: 15, startDelayMs: 20, bufferedSeekMs: 50, unbufferedSeekMs: 800, rateMode: 'smooth',
    })
    const mobile = hub.addAccount({
      id: 'mobile', userId: 'u-family', name: 'Phone',
      oneWayMs, startDelayMs, bufferedSeekMs: 100, unbufferedSeekMs: 1500, rateMode, clockDriftRatio: drift,
    })
    void laptop.video.play()
    void mobile.video.play()
    vi.advanceTimersByTime(100)
    hub.connectAll()
    vi.advanceTimersByTime(5_000)

    // Pause lengths: shorter than, just past, and well past PAUSE_SETTLE; alternate who drives.
    const pauses = [300, PAUSE_SETTLE + 500, 2_000, PAUSE_SETTLE + 5_000]
    pauses.forEach((pauseMs, i) => {
      const [pauser, player] = i % 2 === 0 ? [mobile, laptop] : [laptop, mobile]
      pauser.driver.userPause()
      vi.advanceTimersByTime(pauseMs)
      void player.driver.userPlay()
      // Allow the start (anchor lead + start latency + at most one catch-up seek) to settle.
      vi.advanceTimersByTime(4_000)

      // From here on the phone must be playing and steady: no seeks, no pauses.
      expect(mobile.video.paused).toBe(false)
      const seeks = mobile.video.seeks.length
      const pauseCalls = mobile.video.pauseCalls
      vi.advanceTimersByTime(10_000)
      expect(mobile.video.seeks.length).toBe(seeks)
      expect(mobile.video.pauseCalls).toBe(pauseCalls)
      expect(room.room.phase).toBe('playing')
      // Fixed-rate phones cannot nudge, so only a bounded offset is required; accounts that can nudge must converge.
      expect(Math.abs(room.deltaMs('mobile'))).toBeLessThan(HARD_SEEK)
    })

    // Over the whole run the phone seeks at most once per cycle (never a seek storm).
    expect(mobile.video.seeks.length).toBeLessThanOrEqual(pauses.length)
  })

  it('3 accounts at different speeds (15 ms Fiber, 80 ms WiFi, 180 ms 3G): mobile Play waits for coordinated anchor with zero seek jerks', () => {
    hub = new SimWatchPartyHub('u-fiber', { phase: 'paused', position_ms: 120_000, anchor: Date.now() })
    const fiber = hub.addAccount({
      id: 'fiber', userId: 'u-fiber', name: 'Fiber Desktop',
      oneWayMs: 15, startDelayMs: 15, bufferedSeekMs: 40, unbufferedSeekMs: 500, rateMode: 'smooth',
    })
    const mobile = hub.addAccount({
      id: 'mobile', userId: 'u-mobile', name: 'Mobile WiFi',
      oneWayMs: 80, startDelayMs: 70, bufferedSeekMs: 90, unbufferedSeekMs: 1200, rateMode: 'fixed',
    })
    const cellular = hub.addAccount({
      id: 'cell', userId: 'u-cell', name: 'Slow 3G',
      oneWayMs: 180, startDelayMs: 120, bufferedSeekMs: 120, unbufferedSeekMs: 2500, rateMode: 'smooth',
    })
    hub.connectAll()
    vi.advanceTimersByTime(500)

    const mobileSeeksBefore = mobile.video.seeks.length
    const mobilePausesBefore = mobile.video.pauseCalls

    // Mobile presses Play while paused in a 3-account room.
    void mobile.driver.userPlay()
    // Immediately after tap (during RTT), mobile has NOT played ahead prematurely.
    expect(mobile.video.paused).toBe(true)

    vi.advanceTimersByTime(5_000)

    // All 3 accounts are playing smoothly with zero backward/forward seek jerks on mobile.
    expect(fiber.video.paused).toBe(false)
    expect(mobile.video.paused).toBe(false)
    expect(cellular.video.paused).toBe(false)
    expect(mobile.video.seeks.length).toBe(mobileSeeksBefore)
    expect(mobile.video.pauseCalls).toBe(mobilePausesBefore)
    expect(Math.abs(hub.deltaMs('fiber'))).toBeLessThan(150)
    expect(Math.abs(hub.deltaMs('mobile'))).toBeLessThan(250)
    expect(Math.abs(hub.deltaMs('cell'))).toBeLessThan(250)
  })

  it('Safari AVPlayer -500 ms rate-jump disables rate nudging (no sawtooth), re-aligns on long pause, and buffered catch-up uses short lead', () => {
    hub = new SimWatchPartyHub('u-laptop', { phase: 'playing', position_ms: 100_000, anchor: Date.now() })
    const laptop = hub.addAccount({
      id: 'laptop', userId: 'u-laptop', name: 'Laptop',
      oneWayMs: 15, startDelayMs: 10, bufferedSeekMs: 40, unbufferedSeekMs: 600, rateMode: 'smooth',
    })
    const safari = hub.addAccount({
      id: 'safari', userId: 'u-safari', name: 'Safari iPhone',
      oneWayMs: 70, startDelayMs: 50, bufferedSeekMs: 80, unbufferedSeekMs: 2000, rateMode: 'avplayer_jump',
    }, 99.6) // starts 400 ms behind so smooth catch-up tries to engage
    const slow = hub.addAccount({
      id: 'slow', userId: 'u-slow', name: 'Slow Guest',
      oneWayMs: 150, startDelayMs: 50, bufferedSeekMs: 80, unbufferedSeekMs: 4000, rateMode: 'fixed', initialGate: 'catch_up',
    }, 96.0) // starts 4 s behind (> HARD_SEEK) while already buffered locally

    void laptop.video.play()
    void safari.video.play()
    void slow.video.play()
    vi.advanceTimersByTime(100)
    hub.connectAll()
    vi.advanceTimersByTime(20_000)

    // 1) Safari detected the -500 ms AVPlayer rate jump, disabled rate nudging, and stopped toggling playbackRate (no infinite sawtooth).
    expect(safari.video.playbackRate).toBe(1)
    const rateChanges = safari.video.rateHistory.length
    vi.advanceTimersByTime(15_000)
    expect(safari.video.rateHistory.length).toBe(rateChanges)

    // 2) Slow guest caught up from > HARD_SEEK using short BUFFERED_LEAD (600 ms) rather than multi-second seekEstimate.
    const catchUpSeek = slow.video.seeks[0]!
    expect(catchUpSeek).toBeDefined()
    expect(catchUpSeek.toMs - catchUpSeek.fromMs).toBeLessThan(4000 + BUFFERED_LEAD + 500)
    expect(Math.abs(hub.deltaMs('slow'))).toBeLessThan(HARD_SEEK)

    // 3) Long pause (> PAUSE_SETTLE) silently aligns Safari back to exact room.position_ms so next Play starts tightly in sync.
    laptop.driver.userPause()
    vi.advanceTimersByTime(PAUSE_SETTLE + 1000)
    expect(Math.abs(hub.deltaMs('safari'))).toBeLessThanOrEqual(100)
    void laptop.driver.userPlay()
    vi.advanceTimersByTime(3_000)
    expect(Math.abs(hub.deltaMs('safari'))).toBeLessThan(200)
  })

  it('next episode waits for slow mobile account (even if previously Joining) before fast laptop starts playing', () => {
    hub = new SimWatchPartyHub('u-fast', { phase: 'playing', position_ms: 500_000, anchor: Date.now() })
    const fast = hub.addAccount({
      id: 'fast', userId: 'u-fast', name: 'Fast Laptop',
      oneWayMs: 15, startDelayMs: 15, bufferedSeekMs: 40, unbufferedSeekMs: 400, rateMode: 'smooth',
    })
    const slow = hub.addAccount({
      id: 'slow', userId: 'u-slow', name: 'Slow Mobile',
      oneWayMs: 120, startDelayMs: 60, bufferedSeekMs: 100, unbufferedSeekMs: 1800, rateMode: 'fixed', initialGate: 'joining',
    })
    void fast.video.play()
    void slow.video.play()
    vi.advanceTimersByTime(100)
    hub.connectAll()
    vi.advanceTimersByTime(300)

    // Host moves to Episode 2: each client begins loading ep2 once it receives the ep2 state message
    // (fast loads in 150 ms, slow loads in 2,000 ms).
    fast.driver.listeners.onMessage = (msg) => {
      if (msg.t === 'state' && msg.room.item_id === 'ep2' && fast.video.bufferedEnd === 600) fast.video.loadNewEpisode(150)
    }
    slow.driver.listeners.onMessage = (msg) => {
      if (msg.t === 'state' && msg.room.item_id === 'ep2' && slow.video.bufferedEnd === 600) slow.video.loadNewEpisode(2_000)
    }
    hub.switchToEpisode('fast', 'ep2')

    // At t = 1,000 ms: fast is ready, slow is still loading -> room MUST still be waiting!
    vi.advanceTimersByTime(1_000)
    expect(hub.room.phase).toBe('waiting')
    expect(fast.video.paused).toBe(true)
    expect(slow.video.paused).toBe(true)

    // At t = 3,500 ms: slow finished loading & sent Ready -> room started Playing Episode 2 for BOTH together!
    vi.advanceTimersByTime(2_500)
    expect(hub.room.phase).toBe('playing')
    expect(fast.video.paused).toBe(false)
    expect(slow.video.paused).toBe(false)
    expect(Math.abs(hub.deltaMs('fast') - hub.deltaMs('slow'))).toBeLessThan(250)
  })
})
