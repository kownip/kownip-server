// Binds the sync controller to one video element and one Watch Party socket.
// The driver is the only code that changes play state or position inside a room.
import type { Clock } from './clock'
import { END_MARGIN, HARD_SEEK, LAND_BUFFER, READY_TOL, expectedPosition, initialState, step, type Effect, type LocalPlayer, type State } from './controller'
import { stillCounts, wantsPlay, type Press } from './press'
import type { ClientMsg, GateState, Id, Member, Room, ServerMsg } from './protocol'
import { isWebKit } from '../player/engine'
import { mediaFailure } from '../player/mediaError'
import { writeStored } from '@kow/shared'
import { watchPartyPrefs } from './prefs'
import { canControl, findMe, sameId } from './roster'
import { seekTo } from '../player/time'
import { elementMs, hasTimelineOffset, roomMs, steppedMs, timelineOffsetMs } from '../player/timelineOffset'
import { Average, EVENTS, type FrameMeta, type Probe, type StreamKind, type VideoFrameElement, hidden, nativeFullscreen, seekAverage, seekKey, takesRate } from './driverSupport'
import { EARLY_MS, EXPECT_MS, FIRST_START_TOL, HAVE_CURRENT_DATA, HAVE_FUTURE_DATA, HAVE_METADATA, HLSJS_PLAY_DELAY, HOLD_MS, IDLE_MS, LEARNED_START_TOL, MAX_DISPLAY_LEAD, MAX_PLAY_DELAY, MEDIAN, MIN_PLAY_DELAY, NATIVE_PLAY_DELAY, PERSON_FROZEN, PERSON_SEEK_WAIT, PERSON_SETTLE, PROBE_PLAY, PROBE_SETTLE, PROBE_TIMEOUT, PROBE_VOLUME, RATE_JUMP_MS, RATE_JUMP_WAIT_MS, REPORT_MS, RESIDUAL_WAIT, SAMPLE_STALE_MS, SOLO_REPORT_COOLDOWN_MS, SOLO_REPORT_DRIFT_MS, STALL_MS, STEP_MS, STUCK_MS, STUCK_PROBE_TIMEOUT } from './driverTiming'

export interface DriverSocket {
  /** False: the line is gone, and the message is lost. */
  send(msg: ClientMsg): boolean
  refreshClock(): void
  /** A play or pause went out, and nothing says yet that the server has it: the line can be dead. True until the server
      answers, or until the next welcome. */
  unheard?(): boolean
}

export interface DriverListeners {
  onPrompt?: (driftMs: number | null) => void
  onMutedFallback?: () => void
  onCannotSync?: () => void
  onCanSync?: () => void // the element plays after onCannotSync: a play in Safari's own full-screen player was the tap
  onMessage?: (msg: ServerMsg) => void // after the driver has taken the room and members
  onInPlace?: (inPlace: boolean) => void // the element shows the room: at its position, and playing when the room plays
}

type OwnEvent = 'pause' | 'play' | 'seeking'

// A pause, play or seek of the person in Safari's own full-screen player that has not settled yet.
interface PersonAct {
  playState: boolean // the person paused or played: the element's paused state when it settles is theirs
  seekMs: number | null // the last position the person sought to, on the stream's timeline
  wall: number // Date.now() at the last event
  waitMs: number // the settle of the last event
  timer: ReturnType<typeof setTimeout> | null
}

export class Driver implements EventListenerObject {
  room: Room | null = null
  members: Member[] = []
  memberId: Id | null = null
  userId: Id | null = null
  listeners: DriverListeners = {}
  mutedFallback = false
  cannotSync = false
  extraLeadMs = 0
  warmUp = true // play an element once, muted, before its first ready or start
  coldDelayMs: number | null = null // play() to first frame of the last warm-up probe

  private getVideo: () => HTMLVideoElement | null = () => null
  private el: VideoFrameElement | null = null
  private state: State = initialState
  private answer: 'sync' | 'stay' | undefined
  private samples: { mediaMs: number; at: number }[] = [] // frame media position at client time
  private rvfc: number | null = null
  private lastSoloReportAt = -Infinity
  // The media events the driver's own calls will fire: how many, until when. Each event takes one.
  private marks: Partial<Record<OwnEvent, { n: number; until: number }>> = {}
  // What the person does in Safari's own full-screen player, until it settles into room commands.
  private act: PersonAct | null = null
  private holdUntil = 0
  private press: Press | null = null // holds the element too, until the server can have heard it
  private freshMembers = false // the members came after the last welcome: before that they are an old list
  private stepTimer: ReturnType<typeof setInterval> | null = null
  private reportTimer: ReturnType<typeof setInterval> | null = null
  private stallTimer: ReturnType<typeof setTimeout> | null = null
  private playTimer: ReturnType<typeof setTimeout> | null = null
  private wakeTimer: ReturnType<typeof setTimeout> | null = null // a step the controller asked for (the pause settle)
  private playFrame: number | null = null
  private kind: StreamKind = 'remux'
  private seekEstimate = { remux: seekAverage('remux', 3000), transcode: seekAverage('transcode', 8000) }
  private playDelay = new Average(0, 5, true) // the first real measure replaces the seed
  private delayLearned = false
  private seekStart: number | null = null
  private playStart: number | null = null
  // The last playAt start, until its error against the room is read.
  private startCheck: {
    serverMs: number
    positionMs: number
    leadMs: number // how early play() was called, in ms before serverMs
    frameDelay: number | null
    frameAt: number | null
    timed: boolean // a scheduled start: its delay is learned. A tap start is only checked.
  } | null = null
  private startResidual: number | undefined
  private startTol: number | undefined
  private warm = false // an earlier start on this element is behind us
  private loadedOnce = false
  private warmed = new WeakSet<HTMLVideoElement>()
  private probing: Probe | null = null
  private idleSince: number | null = null // the element is paused with metadata and nothing buffered
  private noDataSince: number | null = null // the element should play and has no current data
  private playsInFlight = 0
  private restartSent = false
  private restartOwed = false // the room did not hear that the stream opened again
  private stallSince: number | null = null
  private stallSent = false
  private disposed = false
  private lastItem: Id | null | undefined // the room's title at the last message; undefined before the first
  private staleEl: HTMLVideoElement | null = null // the element of the title the room has left: it answers nothing
  private inPlace: boolean | null = null // the last value told to onInPlace
  // The element takes a playback rate; null until it is tried (followsRate).
  private rateOk: boolean | null = null
  // Watches for other engines whose clock jumps like that on a change of the rate.
  private rateCheck: { pos: number; at: number; rate: number } | null = null

  constructor(private readonly socket: DriverSocket, private readonly clock: Clock) {
    this.stepTimer = setInterval(() => this.run(), STEP_MS)
    this.reportTimer = setInterval(() => this.report(), REPORT_MS)
    document.addEventListener('visibilitychange', this.wake)
    window.addEventListener('pageshow', this.wake)
  }

  /** Gives the driver the getter of the transport factory. The element may appear later. */
  attach(getVideo: () => HTMLVideoElement | null): void {
    this.getVideo = getVideo
    this.element()
  }

  /** The room's position (RoomSync). Only where the load starts: the driver still lands the element once it has data. */
  startsAt(): number | undefined {
    const room = this.room
    if (!room || room.item_id === null || room.phase === 'idle' || room.phase === 'ended') return undefined
    // The room hears the person's press at the place of the player: a new stream goes on there.
    if (this.isKept() && this.isSolo() && this.press!.at !== null) return this.press!.at / 1000
    if (room.phase === 'playing' && !this.clock.ready) return undefined
    return expectedPosition(room, this.clock.serverNow()) / 1000
  }

  /** The page leaves the room and the player stays (RoomSync). A room that plays and only has not started this element yet
      (a landing, a start that is planned) plays on; every other element that is paused stays paused. */
  release(): boolean | undefined {
    const el = this.el
    const room = this.room
    if (!el || !room || el === this.staleEl) return undefined
    const own = this.act !== null || this.isHeld() // the person's change, which the room did not answer yet
    const plays = own && !this.probing ? !el.paused : room.phase === 'playing' && !this.cannotSync && !el.ended
    const at = this.probing ? this.clock.ready ? this.clock.serverNow() : room.anchor : null // the warm-up moved it
    this.cancelPlay()
    this.attach(() => null) // from here on nothing of the room touches the element
    if (at !== null) {
      const off = timelineOffsetMs(el)
      const duration = Number.isFinite(el.duration) ? roomMs(el.duration * 1000, off) : undefined
      el.currentTime = elementMs(expectedPosition(room, at, duration), off) / 1000
    }
    el.playbackRate = 1
    if (!plays) el.pause()
    else if (el.paused) void el.play().catch(() => {}) // refused: the person's next press on Play starts it
    return plays
  }

  setStreamKind(kind: StreamKind): void {
    this.kind = kind
  }

  get playDelayMs(): number {
    return this.playDelay.value
  }

  get seekEstimateMs(): number {
    return this.seekEstimate[this.kind].value
  }

  /** The moss clock now, in epoch ms. */
  serverNow(): number {
    return this.clock.serverNow()
  }

  /** The entry of this device. None while another device of the person has their place. */
  private own(): Member | undefined {
    return this.members.find((m) => sameId(m.id, this.memberId))
  }

  get gate(): GateState {
    return this.own()?.gate ?? 'normal'
  }

  /** True when this device is the sole connected, watching, playable member in the room. */
  private isSolo(): boolean {
    const me = this.own()
    if (!me || !me.connected || !me.watching || me.cant_play) return false
    return this.members.filter((m) => m.connected && m.watching && !m.cant_play).length === 1
  }

  /** True when this member may send play, pause and seek. */
  canControl(): boolean {
    const r = this.room
    if (!r || r.item_id === null) return false // no title: moss refuses play, pause and seek
    return canControl(r, findMe(this))
  }

  send(msg: ClientMsg): boolean {
    return this.socket.send(msg)
  }

  private resetController(): void {
    const hadPrompt = this.state.prompt !== null
    this.state = initialState
    if (hadPrompt) this.listeners.onPrompt?.(null)
  }

  // Server messages

  handle(msg: ServerMsg): void {
    if (msg.t === 'welcome') {
      this.memberId = msg.member_id
      this.userId = msg.user_id
      this.room = msg.room
      this.resetController() // a new welcome is a fresh join
      this.freshMembers = false
      this.stallSent = false // `here` lets the room forget the stall: say it again
      this.stallSince = null
      this.restartOwed ||= this.restartSent // the line can have been dead then
      // Everything that the room has not answered is lost with the old line.
      const kept = this.press && stillCounts(this.press, msg.room, this.memberId) ? { ...this.press, sent: false, placed: false } : null
      this.endHold()
      this.press = kept
    } else if (msg.t === 'state') {
      const byOther = msg.room.changed_by_device !== undefined && !sameId(msg.room.changed_by_device, this.memberId)
      const itemChanged = String(msg.room.item_id) !== String(this.lastItem)
      // Only a new rev can answer this device's play, pause or seek. A State that keeps the rev (a queue change, a
      // suggestion, a smaller wait) answers nothing and keeps its old `changed_by_device`, so it must not end the hold: the
      // player would go back to the old position and then jump forward again when the answer comes.
      const newRev = !this.room || msg.room.rev > this.room.rev
      this.room = msg.room
      const p = this.press
      const ofPlace = !!p?.placed && p.play !== wantsPlay(msg.room) // the place that went before the press has its own answer
      if (p && !p.sent) {
        if (!stillCounts(p, msg.room, this.memberId)) this.endHold()
      } else if ((newRev && !byOther && !ofPlace) || itemChanged || msg.room.phase === 'ended' || msg.room.phase === 'idle') {
        this.endHold()
      }
    } else if (msg.t === 'members') {
      this.members = msg.members
      this.freshMembers = true
    } else if (msg.t === 'resync') {
      this.resetController()
      this.endHold()
    } else if (msg.t === 'error' || msg.t === 'taken_over') {
      this.endHold()
    }
    if (this.room && String(this.room.item_id) !== String(this.lastItem)) {
      // A title set or changed. The element that plays the old one must not answer for the new one: the page opens a
      // new element, and the controller starts fresh on it (see element()).
      if (this.lastItem !== undefined && this.room.item_id !== null) this.staleEl = this.el
      this.lastItem = this.room.item_id
      this.resetController()
    }
    if (this.room && this.room.phase !== 'playing') {
      this.cancelPlay()
      this.dropStart()
    }
    this.listeners.onMessage?.(msg)
    this.run()
  }

  answerPrompt(a: 'sync' | 'stay'): void {
    this.answer = a
    this.run()
  }

  // The controller loop

  private readonly wake = (): void => {
    if (this.disposed) return
    // A pause as the page hides is the system's (lock, a call, another app), not the person's.
    if (hidden()) this.dropAct()
    // The step loop and play both run in a hidden tab (on timers); only the clock refresh waits for a visible one.
    if (!hidden()) this.socket.refreshClock()
    this.run()
  }

  private run(): void {
    this.runStep()
    this.tellPlace()
  }

  private runStep(): void {
    const el = this.element()
    const room = this.room
    if (this.disposed || !el || !room || el === this.staleEl) return
    this.keepPress(el, room)
    this.oweRestart()
    // Only a playing room has a position that depends on the time. A room that waits or is paused counts on this
    // device's `ready`, so that does not wait for the clock.
    if (room.phase === 'playing' && !this.clock.ready) return
    this.measure()
    this.readStart(el)
    this.checkRateJump(el)
    this.checkStall()
    if (this.isHeld()) return
    this.press = null
    if (this.act) return // the person's change is the room's next command, not a drift to undo
    if (this.probing) return // the warm-up owns the element until it has paused and sought back
    if (this.shouldProbe(el, room)) {
      this.startProbe(el, el.readyState < HAVE_FUTURE_DATA)
      return
    }
    const answer = this.answer
    this.answer = undefined
    const startResidualMs = this.startResidual
    this.startResidual = undefined
    const startTolMs = this.startTol
    this.startTol = undefined
    const durationMs = Number.isFinite(el.duration) ? roomMs(el.duration * 1000, timelineOffsetMs(el)) : undefined
    const serverNow = this.clock.serverNow()
    const expectedMs = room.phase === 'playing' ? expectedPosition(room, serverNow, durationMs) : undefined
    const solo = this.isSolo()
    const out = step(
      this.state,
      {
        room,
        gate: this.gate,
        serverNow,
        local: this.local(el, expectedMs),
        seekEstimateMs: this.seekEstimateMs,
        extraLeadMs: this.extraLeadMs,
        durationMs,
        answer,
        startResidualMs,
        startTolMs,
        // No nudge while a start error is measured: it would change the error.
        // The person can turn the nudge off for this device.
        canRate: this.startCheck === null && watchPartyPrefs().nudge && this.followsRate(el),
        measuring: this.startCheck !== null,
        solo,
      },
      this.clock.now(),
    )
    this.state = out.state
    for (const e of out.effects) this.apply(el, e)
    // Re-anchor moss promptly when a solo watcher drifts (e.g. after a brief buffer hiccup or clock skew).
    if (
      solo &&
      this.gate === 'normal' &&
      room.phase === 'playing' &&
      !el.paused &&
      !el.seeking &&
      this.state.landing === null &&
      this.startCheck === null &&
      this.clock.serverNow() >= room.anchor
    ) {
      const now = this.clock.now()
      const drift = Math.abs(expectedPosition(room, this.clock.serverNow(), durationMs) - this.position(el))
      if (drift > SOLO_REPORT_DRIFT_MS && now - this.lastSoloReportAt >= SOLO_REPORT_COOLDOWN_MS) {
        this.lastSoloReportAt = now
        this.report()
      }
    }
  }

  // True when the element shows what the room shows. The player keeps its loading screen until then, so a joiner does
  // not see the warm-up, the landing seek and a re-land.
  private placed(): boolean {
    const el = this.el
    const room = this.room
    if (!el || !room || el === this.staleEl) return false
    if (this.cannotSync || room.item_id === null || room.phase === 'ended' || room.phase === 'idle') return true
    if (this.probing || el.seeking) return false
    if (this.isKept()) return true // the person's own choice, which the room does not know yet
    const now = this.clock.serverNow()
    const pos = this.position(el)
    if (room.phase !== 'playing' || now < room.anchor) return el.paused && Math.abs(pos - room.position_ms) <= READY_TOL
    const duration = Number.isFinite(el.duration) ? roomMs(el.duration * 1000, timelineOffsetMs(el)) : undefined
    return (
      !el.paused &&
      this.state.landing === null &&
      this.startCheck === null && // the start error is read: a re-land would come before this
      Math.abs(expectedPosition(room, now, duration) - pos) <= READY_TOL
    )
  }

  private tellPlace(): void {
    if (this.disposed || !this.el || !this.room) return
    const p = this.placed()
    if (p === this.inPlace) return
    this.inPlace = p
    this.listeners.onInPlace?.(p)
  }

  private apply(el: HTMLVideoElement, e: Effect): void {
    switch (e.kind) {
      case 'pause':
        this.cancelPlay()
        this.dropStart()
        this.rateCheck = null
        this.pause(el)
        this.samples = []
        break
      case 'seek':
        this.rateCheck = null
        this.seekTo(el, e.toMs)
        break
      case 'playAt':
        this.schedulePlay(e.serverMs, e.positionMs)
        break
      case 'finish':
        if (this.playsInFlight === 0 && !this.cannotSync) void this.startPlay()
        break
      case 'rate': {
        const before = !el.paused && !el.seeking ? this.position(el) : null
        el.playbackRate = e.rate
        this.samples = [] // previous samples were captured at the old playback rate
        // A player that stops taking the rate: put it back to 1 and do not ask again for this element.
        if (Math.abs(el.playbackRate - e.rate) > 0.001) {
          this.rateOk = false
          this.rateCheck = null
          el.playbackRate = 1
        } else if (before !== null) {
          this.rateCheck = { pos: before, at: this.clock.now(), rate: e.rate }
        }
        break
      }
      case 'wake':
        if (this.wakeTimer) clearTimeout(this.wakeTimer)
        this.wakeTimer = setTimeout(() => { this.wakeTimer = null; this.run() }, e.afterMs)
        break
      case 'send':
        if (e.msg.t === 'ready' && this.cannotSync) {
          this.state = { ...this.state, readyRev: null } // send it again after the tap
          break
        }
        this.socket.send(e.msg)
        break
      case 'prompt':
        this.listeners.onPrompt?.(e.driftMs)
        break
      case 'closePrompt':
        this.listeners.onPrompt?.(null)
        break
    }
  }

  private seekTo(el: HTMLVideoElement, ms: number): void {
    this.mark('seeking')
    this.seekStart = this.clock.now()
    this.samples = []
    el.currentTime = elementMs(ms, timelineOffsetMs(el)) / 1000
  }

  // Local sampling. Positions in the room are on the stream's timeline; the element's own time is
  // that plus the engine's offset (0 in native HLS, a little less than 0 in hls.js).

  private local(el: HTMLVideoElement, expectedMs?: number): LocalPlayer {
    const t = el.currentTime * 1000
    const off = timelineOffsetMs(el)
    return {
      positionMs: this.position(el),
      paused: el.paused,
      canPlay: el.readyState >= HAVE_FUTURE_DATA,
      bufferedAheadMs: this.bufferedAhead(el, t),
      expectedBufferedAheadMs: expectedMs !== undefined ? this.bufferedAhead(el, elementMs(expectedMs, off)) : undefined,
      seeking: el.seeking,
      ended: el.ended,
      rate: el.playbackRate,
    }
  }

  // Median of the last samples, each carried forward at the current playback rate to now.
  // A paused, seeking, or stalled element reports its own time directly instead of extrapolating.
  // Paused at the first picture after the asked place (a place with no picture of its own), it is where it was asked
  // to be: a seek back would find no picture again.
  position(el: HTMLVideoElement): number {
    const off = timelineOffsetMs(el)
    if (el.paused) return roomMs(el.currentTime * 1000, off) - steppedMs(el)
    if (el.seeking || el.readyState < HAVE_FUTURE_DATA) return roomMs(el.currentTime * 1000, off)
    const now = this.clock.now()
    const hasRvfc = !!this.el?.requestVideoFrameCallback && !hidden()
    if (!hasRvfc) this.sample(el.currentTime * 1000, now) // no frame callbacks in a hidden tab
    else this.samples = this.samples.filter((s) => now - s.at <= SAMPLE_STALE_MS)
    if (this.samples.length === 0) return roomMs(el.currentTime * 1000, off)
    const rate = el.playbackRate || 1
    const projected = this.samples.map((s) => s.mediaMs + (now - s.at) * rate).toSorted((a, b) => a - b)
    return roomMs(projected[Math.floor(projected.length / 2)]!, off)
  }

  /** Records that the frame at `mediaMs` is on screen at client time `at`. */
  private sample(mediaMs: number, at = this.clock.now()): void {
    this.samples.push({ mediaMs, at })
    if (this.samples.length > MEDIAN) this.samples.shift()
  }

  /** The element's current time as a room position. */
  private roomPosition(el: HTMLVideoElement): number {
    return roomMs(el.currentTime * 1000, timelineOffsetMs(el))
  }

  private bufferedAhead(el: HTMLVideoElement, ms: number): number {
    const t = ms / 1000
    const b = el.buffered
    for (let i = 0; i < b.length; i++) {
      if (b.start(i) <= t + 0.05 && b.end(i) >= t) return (b.end(i) - t) * 1000
    }
    return 0
  }

  private watchFrames(el: VideoFrameElement): void {
    if (!el.requestVideoFrameCallback || this.rvfc !== null) return
    const onFrame = (now: number, meta: FrameMeta): void => {
      this.rvfc = null
      if (this.disposed || this.el !== el) return
      // The callback does not run when the frame is shown: Chrome and Firefox call it up to a frame
      // before the display time, Safari about a frame after it (measured: -24 ms). Pair the frame with
      // the time it is shown, not with the time of the callback.
      // A frame shown while paused is a seek preview (Firefox calls back for it): it carries no clock, and a
      // sample of it put the element 3 s ahead of the room for the first moments after a landing.
      if (!el.paused) {
        const lead = (meta.expectedDisplayTime ?? now) - now
        this.sample(meta.mediaTime * 1000, this.clock.now() + (Math.abs(lead) <= MAX_DISPLAY_LEAD ? lead : 0))
        this.firstFrame()
      }
      this.rvfc = el.requestVideoFrameCallback!(onFrame)
    }
    this.rvfc = el.requestVideoFrameCallback(onFrame)
  }

  // Element binding

  private element(): VideoFrameElement | null {
    const el = this.disposed ? null : (this.getVideo() as VideoFrameElement | null)
    if (el === this.el) return el
    if (this.el) {
      for (const t of EVENTS) this.el.removeEventListener(t, this)
      if (this.rvfc !== null) this.el.cancelVideoFrameCallback?.(this.rvfc)
      this.rvfc = null
    }
    if (this.probing && this.probing.el !== el) this.endProbe(this.probing, 'abort')
    this.dropAct(false)
    this.marks = {}
    this.el = el
    if (el !== this.staleEl) this.staleEl = null
    this.resetController() // the controller is per element
    this.loadedOnce = false
    this.restartSent = false
    this.warm = false
    this.idleSince = null
    this.noDataSince = null
    this.samples = []
    this.rateCheck = null
    this.rateOk = null
    if (el) {
      for (const t of EVENTS) el.addEventListener(t, this)
      this.watchFrames(el)
    }
    return el
  }

  handleEvent(ev: Event): void {
    const el = this.el
    if (!el || this.disposed) return
    const now = this.clock.now()
    // A player that keeps the element for the next title loads the new source on it: from then on the element is the
    // new title's, and the driver steps again.
    if (el === this.staleEl && (ev.type === 'loadstart' || ev.type === 'emptied')) {
      this.staleEl = null
      this.resetController()
      this.loadedOnce = false // the old title's data is gone, and this load is not a restart of it
      this.restartSent = false
    }
    switch (ev.type) {
      case 'pause':
      case 'play':
      case 'seeking': {
        const own = this.takeMark(ev.type)
        if (ev.type !== 'play' && !own) this.samples = []
        if (ev.type === 'seeking') this.samples = [] // our own seek too: a frame shown before the jump is from the old position
        if (!own) this.foreign(el, ev.type)
        break
      }
      case 'webkitendfullscreen':
        this.dropAct() // the pause of Done comes with it, in either order
        break
      case 'seeked':
        this.samples = [] // frames of the old position can arrive until the seek is done
        this.measure()
        break
      case 'canplay':
      case 'progress':
        this.measure()
        break
      case 'playing': {
        const pr = this.probing
        if (pr && pr.el === el && pr.frame === null && !pr.settle) pr.settle = setTimeout(() => this.endProbe(pr, 'frame'), PROBE_SETTLE)
        this.firstFrame()
        this.measure()
        this.stallSince = null
        this.recovered(el)
        break
      }
      case 'waiting':
        this.samples = [] // drop pre-stall frame samples so position() never fabricates forward motion
        this.rateCheck = null
        if (this.stallSince === null) this.stallSince = now
        if (this.stallTimer) clearTimeout(this.stallTimer)
        this.stallTimer = setTimeout(() => this.checkStall(), STALL_MS + 1)
        break
      case 'loadeddata':
        this.loadedOnce = true
        this.restartSent = false
        break
      case 'loadstart':
      case 'emptied':
        this.dropAct(false) // a new source pauses the element: not the person
        this.idleSince = null
        if (this.loadedOnce && !this.restartSent) {
          this.warmed.delete(el) // a new source starts cold
          this.restartSent = true
          this.resetController()
          this.restartOwed = !this.socket.send({ t: 'restarting' })
        }
        break
      case 'error':
        this.dropAct(false)
        this.socket.send({ t: 'cant_play', reason: mediaFailure(el.error).message })
        break
    }
    if (ev.type === 'canplay' || ev.type === 'playing') this.run()
  }

  // The driver's call fires one event of this kind. Call it only for a call that fires one: a pause() of a paused
  // element and a play() of a playing one fire nothing, and their mark would take the person's next event.
  private mark(kind: OwnEvent): void {
    const now = this.clock.now()
    const m = this.marks[kind]
    this.marks[kind] = { n: (m && m.until > now ? m.n : 0) + 1, until: now + EXPECT_MS }
  }

  // A marked call that fired nothing after all (a refused play()).
  private unmark(kind: OwnEvent): void {
    const m = this.marks[kind]
    if (m && m.n > 0) m.n--
  }

  // True when the event of this kind is the driver's own: it takes the mark.
  private takeMark(kind: OwnEvent): boolean {
    const m = this.marks[kind]
    if (!m || m.n === 0 || m.until <= this.clock.now()) return false
    m.n--
    return true
  }

  private pause(el: HTMLVideoElement): void {
    if (!el.paused) this.mark('pause')
    el.pause()
  }

  // play() as the driver's. A play() that is refused (autoplay, an unplayable source) fires no 'play' event.
  private play(el: HTMLVideoElement): Promise<void> {
    const marked = el.paused
    if (marked) this.mark('play')
    let started: Promise<void> | undefined
    try {
      started = el.play()
    } catch (e) {
      started = Promise.reject(e instanceof Error ? e : new Error('play'))
    }
    return (started ?? Promise.resolve()).catch((e: unknown) => {
      const name = (e as DOMException | undefined)?.name
      if (marked && (name === 'NotAllowedError' || name === 'NotSupportedError')) this.unmark('play')
      throw e
    })
  }

  // Safari's own full-screen player

  // A pause, play or seek that the driver did not make. Outside Safari's own full-screen player it is the browser's or
  // the system's (a stall, a call, the lock screen): never a room command, and the next step undoes it. In that player
  // the person has only Apple's controls, so there it is the person's, and it becomes a room command once it settles.
  private foreign(el: HTMLVideoElement, kind: OwnEvent): void {
    if (kind === 'play' && this.cannotSync) {
      // The element plays: the person's play was the tap that "Tap to sync" asks for.
      this.cannotSync = false
      this.checkTapStart(el)
      this.listeners.onCanSync?.()
    }
    if (!this.personCanCommand(el)) return
    const a = this.act ?? { playState: false, seekMs: null, wall: 0, waitMs: 0, timer: null }
    this.act = a
    if (kind === 'seeking') a.seekMs = this.roomPosition(el)
    else a.playState = true
    a.wall = Date.now()
    a.waitMs = a.playState && a.seekMs !== null && el.paused ? PERSON_SEEK_WAIT : PERSON_SETTLE
    if (a.timer) clearTimeout(a.timer)
    a.timer = setTimeout(() => this.settleAct(a), a.waitMs)
  }

  private personCanCommand(el: HTMLVideoElement): boolean {
    const r = this.room
    return (
      nativeFullscreen(el) &&
      !hidden() &&
      !el.ended && // the end of the media pauses it
      !this.probing &&
      el !== this.staleEl &&
      !!r && r.phase !== 'ended' && r.phase !== 'idle' &&
      this.canControl()
    )
  }

  // The person's change has settled: send what differs from the room. Pause before seek, so the room pauses at the new
  // position; seek before play, so it starts there.
  private settleAct(a: PersonAct): void {
    if (this.act !== a) return
    this.act = null
    const el = this.el
    const room = this.room
    if (this.disposed || !el || !room) return
    // The timer is late when the page was frozen. Wall time, because the monotonic clock stops while the phone sleeps.
    const frozen = Date.now() - a.wall > a.waitMs + PERSON_FROZEN
    if (!frozen && this.personCanCommand(el)) {
      const plays = wantsPlay(room)
      const pause = a.playState && el.paused && plays
      const play = a.playState && !el.paused && !plays
      if (pause) this.tell(room, false)
      if (a.seekMs !== null) this.socket.send({ t: 'seek', position_ms: Math.round(a.seekMs) })
      if (play) this.tell(room, true)
      // Hold the element until moss answers, as for a command from the page's own controls. A play with others watching
      // is the exception: the element goes back to the room's position at once and waits for the common start.
      if (pause || a.seekMs !== null || (play && !this.othersWatching())) this.holdUntil = this.clock.now() + HOLD_MS
    }
    this.run()
  }

  // The person's change is not theirs after all (Done, the lock screen, a new source): the next step undoes it.
  private dropAct(step = true): void {
    const a = this.act
    if (!a) return
    this.act = null
    if (a.timer) clearTimeout(a.timer)
    if (step) this.run()
  }

  // Measuring

  private measure(): void {
    const el = this.el
    if (!el || this.seekStart === null) return
    if (el.seeking || el.readyState < HAVE_FUTURE_DATA) return
    // The estimate ends when a landing could play (LAND_BUFFER buffered, or all that is left), not at the first frame:
    // that is the time a landing's lead must cover.
    const t = el.currentTime * 1000
    const left = Number.isFinite(el.duration) ? el.duration * 1000 - t - END_MARGIN : Infinity
    if (this.bufferedAhead(el, t) < Math.min(LAND_BUFFER, Math.max(0, left))) return
    const avg = this.seekEstimate[this.kind]
    avg.add(this.clock.now() - this.seekStart)
    this.seekStart = null
    writeStored(seekKey(this.kind), avg.value)
  }

  private firstFrame(): void {
    if (this.playStart === null) return
    const delay = this.clock.now() - this.playStart
    this.playStart = null
    const c = this.startCheck
    if (c && c.frameDelay === null) {
      c.frameDelay = delay
      c.frameAt = this.clock.now()
    } else {
      this.playDelay.add(delay)
      this.delayLearned = true
    }
  }

  // Reads the error of a playAt start once the position is steady: the room position it should have
  // minus the local one. The residual is how much earlier play() should have been called, so it is
  // added to the lead that was used; the controller gets it too and may land once more.
  private readStart(el: HTMLVideoElement): void {
    const c = this.startCheck
    if (!c || c.frameAt === null) return
    const learnedBefore = this.delayLearned
    const now = this.clock.now()
    if (now - c.frameAt < RESIDUAL_WAIT || this.samples.length < MEDIAN || el.paused || el.seeking) return
    const expected = c.positionMs + (this.clock.serverNow() - c.serverMs)
    const residual = expected - this.position(el)
    this.startCheck = null
    // A cold start says nothing about the next one: the browser wakes its audio output and decoder (measured in Chrome:
    // 430 ms late, then 56 ms warm). Learned from, it made the next landing start that much too early.
    if (c.timed && this.warm) {
      this.playDelay.add(Math.min(MAX_PLAY_DELAY, Math.max(MIN_PLAY_DELAY, c.leadMs + residual)))
      this.delayLearned = true
    }
    this.startTol = c.timed && !this.warm ? (learnedBefore ? LEARNED_START_TOL : FIRST_START_TOL) : undefined
    this.warm = true
    this.startResidual = residual
  }

  // A pause or seek ends the check: the start no longer says anything about the play delay.
  private dropStart(): void {
    this.startCheck = null
  }

  // True when a nudge can close drift on this element. Not in WebKit: its media clock loses 250 to 300 ms at each change
  // of the rate (measured with hls.js: to 1.05, to 1.02 and back to 1; Chrome loses less than 30), so a nudge there, or
  // only the try, puts the device further from the room.
  private followsRate(el: HTMLVideoElement): boolean {
    if (isWebKit()) return false
    this.rateOk ??= takesRate(el)
    return this.rateOk
  }

  // Detects engines whose media clock jumps by hundreds of ms whenever playbackRate changes, which would otherwise
  // cause an endless catch-up -> reset -> jump-back sawtooth.
  private checkRateJump(el: HTMLVideoElement): void {
    const rc = this.rateCheck
    if (!rc) return
    if (el.paused || el.seeking || el.readyState < HAVE_FUTURE_DATA || this.state.landing !== null) {
      this.rateCheck = null
      return
    }
    const elapsed = this.clock.now() - rc.at
    if (elapsed < RATE_JUMP_WAIT_MS) return
    this.rateCheck = null
    const expectedAdvance = elapsed * rc.rate
    const actualAdvance = this.position(el) - rc.pos
    if (Math.abs(actualAdvance - expectedAdvance) >= RATE_JUMP_MS) {
      this.rateOk = false
      el.playbackRate = 1
      this.samples = []
    }
  }

  // Warm-up. The first play() of an element is slow (decoder set-up that a pause or seek does not undo),
  // so it is played once, muted, before the room needs it. While it runs the driver does not step.

  private shouldProbe(el: HTMLVideoElement, room: Room): boolean {
    if (!this.warmUp || this.warmed.has(el) || this.cannotSync || room.phase === 'ended') return false
    if (el.readyState < HAVE_FUTURE_DATA) return this.unloaded(el)
    this.idleSince = null
    if (!el.paused) {
      this.warmed.add(el) // already playing: warm
      return false
    }
    return true
  }

  // True when the element has not started to load and will not without a play(): paused, has metadata,
  // nothing buffered, for IDLE_MS. Decided from the element's state, not from the browser.
  private unloaded(el: HTMLVideoElement): boolean {
    if (!el.paused || el.readyState < HAVE_METADATA || el.buffered.length > 0) {
      this.idleSince = null
      return false
    }
    const now = this.clock.now()
    this.idleSince ??= now
    return now - this.idleSince > IDLE_MS
  }

  private startProbe(el: VideoFrameElement, loading = false): void {
    this.idleSince = null
    const p: Probe = {
      el,
      time: el.currentTime,
      muted: el.muted,
      volume: el.volume,
      startedAt: this.clock.now(),
      timeout: setTimeout(() => this.endProbe(p, 'timeout'), loading ? STUCK_PROBE_TIMEOUT : PROBE_TIMEOUT),
      settle: null,
      frame: null,
      mutedRetry: false,
      loading,
    }
    this.probing = p
    el.volume = PROBE_VOLUME
    if (el.requestVideoFrameCallback && !hidden()) {
      const onFrame = (): void => {
        p.frame = null
        if (el.currentTime >= p.time + PROBE_PLAY) this.endProbe(p, 'frame')
        else p.frame = el.requestVideoFrameCallback!(onFrame)
      }
      p.frame = el.requestVideoFrameCallback(onFrame)
    }
    this.probePlay(p)
  }

  // Near-silent play first. When autoplay refuses that, play muted (video warms, audio does not);
  // when that is refused too, skip the probe.
  private probePlay(p: Probe): void {
    this.play(p.el).catch(() => {
      if (this.probing !== p) return
      if (p.mutedRetry) {
        this.endProbe(p, 'refused')
        return
      }
      p.mutedRetry = true
      p.el.muted = true
      this.probePlay(p)
    })
  }

  private endProbe(p: Probe, why: 'frame' | 'timeout' | 'refused' | 'abort'): void {
    if (this.probing !== p) return
    this.probing = null
    clearTimeout(p.timeout)
    if (p.settle) clearTimeout(p.settle)
    if (p.frame !== null) p.el.cancelVideoFrameCallback?.(p.frame)
    this.warmed.add(p.el)
    if (why === 'frame') this.coldDelayMs = this.clock.now() - p.startedAt
    if (why !== 'abort') {
      if (why !== 'refused') {
        this.pause(p.el)
        this.mark('seeking')
        p.el.currentTime = p.time
      }
      this.samples = []
    }
    // An element that had to be loaded by a muted play stays muted: native iOS HLS stops seeking after a
    // script unmutes it. The "Tap to unmute" prompt (a gesture) unmutes it.
    const keepMuted = p.loading && p.mutedRetry && why !== 'refused'
    if (keepMuted) {
      this.mutedFallback = true
      this.listeners.onMutedFallback?.()
    } else {
      p.el.muted = p.muted
    }
    p.el.volume = p.volume
    // An element that had not loaded and still has no data after a play attempt needs a tap.
    if (p.loading && (why === 'refused' || (why === 'timeout' && p.el.readyState < HAVE_CURRENT_DATA))) this.setCannotSync()
    if (!this.disposed) this.run()
  }

  // Stalls

  private setCannotSync(): void {
    if (this.cannotSync) return
    this.cannotSync = true
    this.playStart = null
    this.startCheck = null
    this.listeners.onCannotSync?.()
  }

  // An element that should be playing but has no data for STUCK_MS, with no play() waiting and no warm-up
  // running, cannot get going without a tap: show "Tap to sync".
  private checkStuck(el: HTMLVideoElement, room: Room): void {
    const should = room.phase === 'playing' && this.clock.serverNow() >= room.anchor
    if (!should || this.cannotSync || this.probing || this.playsInFlight > 0 || el.readyState >= HAVE_CURRENT_DATA) {
      this.noDataSince = null
      return
    }
    const now = this.clock.now()
    this.noDataSince ??= now
    if (now - this.noDataSince > STUCK_MS) {
      this.noDataSince = null
      this.setCannotSync()
    }
  }

  private checkStall(): void {
    const el = this.el
    const room = this.room
    if (!el || !room) return
    this.checkStuck(el, room)
    const l = this.state.landing
    const should =
      room.phase === 'playing' &&
      this.clock.serverNow() >= room.anchor &&
      (!l || l.played) &&
      this.playStart === null &&
      this.started(el)
    const stalled = should && !el.paused && !el.seeking && el.readyState < HAVE_FUTURE_DATA
    const now = this.clock.now()
    if (!stalled) {
      this.stallSince = null
      this.recovered(el)
      return
    }
    if (this.stallSince === null) this.stallSince = now
    if (!this.stallSent && now - this.stallSince > STALL_MS) {
      this.stallSent = true
      this.socket.send({ t: 'buffering', position_ms: Math.round(this.roomPosition(el)) })
    }
  }

  private started(el: HTMLVideoElement): boolean {
    return this.loadedOnce && el.currentTime > 0 && !el.paused
  }

  private recovered(el: HTMLVideoElement): void {
    if (!this.stallSent || el.readyState < HAVE_FUTURE_DATA) return
    this.stallSent = false
    this.socket.send({ t: 'buffered', position_ms: Math.round(this.roomPosition(el)) })
  }

  private report(): void {
    const el = this.el
    if (
      this.disposed ||
      !el ||
      !this.room ||
      !this.clock.ready ||
      el === this.staleEl ||
      this.room.phase !== 'playing' ||
      el.paused ||
      el.seeking ||
      this.probing ||
      this.state.landing !== null ||
      this.startCheck !== null ||
      this.act !== null ||
      this.isHeld() ||
      this.clock.serverNow() < this.room.anchor
    ) return
    this.socket.send({
      t: 'report',
      position_ms: Math.round(this.position(el)),
      at: Math.round(this.clock.serverNow()),
    })
  }

  // Starting playback

  private cancelPlay(): void {
    if (this.playTimer) clearTimeout(this.playTimer)
    if (this.playFrame !== null) cancelAnimationFrame(this.playFrame)
    this.playTimer = null
    this.playFrame = null
  }

  // Calls play() playDelayMs before the server instant: a timeout gets close, a frame callback does the rest.
  // An element whose picture begins later than the asked place starts that much later, together with the room.
  private schedulePlay(askedServerMs: number, askedPositionMs: number): void {
    this.cancelPlay()
    const later = this.el ? steppedMs(this.el) : 0
    const serverMs = askedServerMs + later
    const positionMs = askedPositionMs + later
    // The engine registers its offset after the element exists, so the seed is chosen here, not when it binds.
    if (!this.delayLearned) this.playDelay = new Average(hasTimelineOffset(this.el) ? HLSJS_PLAY_DELAY : NATIVE_PLAY_DELAY, 5, true)
    this.startCheck = { serverMs, positionMs, leadMs: 0, frameDelay: null, frameAt: null, timed: true }
    const tick = (): void => {
      this.playTimer = null
      this.playFrame = null
      if (this.disposed) return
      const left = serverMs - this.playDelay.value - this.clock.serverNow()
      if (left <= 0) {
        this.playStart = this.clock.now()
        if (this.startCheck) this.startCheck.leadMs = serverMs - this.clock.serverNow()
        void this.startPlay()
      } else if (hidden()) {
        this.playTimer = setTimeout(tick, left) // requestAnimationFrame does not run in a hidden document
      } else if (left > EARLY_MS) {
        this.playTimer = setTimeout(tick, left - EARLY_MS)
      } else {
        this.playFrame = requestAnimationFrame(tick)
      }
    }
    tick()
  }

  // play() with the autoplay fallback: muted first, then ask for a tap.
  async startPlay(): Promise<void> {
    const el = this.element()
    if (!el) return
    if (this.probing) this.endProbe(this.probing, 'abort')
    this.playsInFlight++
    try {
      await this.playWithFallback(el)
    } finally {
      this.playsInFlight--
    }
  }

  private async playWithFallback(el: HTMLVideoElement): Promise<void> {
    try {
      await this.play(el)
      return
    } catch (e) {
      if ((e as DOMException)?.name !== 'NotAllowedError') return
    }
    el.muted = true
    try {
      await this.play(el)
      this.mutedFallback = true
      this.listeners.onMutedFallback?.()
    } catch {
      this.setCannotSync()
    }
  }

  /** Call inside a tap. Retries play, unmutes after a muted fallback, then holds the room state. */
  async userGesture(): Promise<void> {
    const el = this.element()
    if (!el) return
    this.cannotSync = false
    if (this.mutedFallback) {
      this.mutedFallback = false
      el.muted = false
    }
    this.checkTapStart(el)
    await this.startPlay()
    const r = this.room
    if (r && !this.cannotSync && (r.phase !== 'playing' || this.clock.serverNow() < r.anchor)) this.pause(el)
    this.run()
  }

  // A tap starts or unmutes playback outside the scheduled start (iOS: unmuting restarts the audio output
  // and moved the picture 270 to 480 ms). Read the offset once it is steady, as for a scheduled start, and
  // let the controller land again: the earlier re-land, if any, does not count.
  private checkTapStart(el: HTMLVideoElement): void {
    const r = this.room
    if (!r || r.phase !== 'playing' || this.clock.serverNow() < r.anchor) return
    const now = this.clock.now()
    const sn = this.clock.serverNow()
    this.startCheck = {
      serverMs: sn,
      positionMs: expectedPosition(r, sn),
      leadMs: 0,
      // A playing element has shown its first frame already. A paused one shows it after play().
      frameDelay: el.paused ? null : 0,
      frameAt: el.paused ? null : now,
      timed: false,
    }
    if (el.paused) this.playStart = now
    this.state = { ...this.state, relanded: false }
  }

  // The person's play or pause while the line is gone (press.ts)

  /** Sends the person's play or pause, or keeps it for the return. False when it is kept. */
  private tell(room: Room, play: boolean): boolean {
    const sent = this.socket.send({ t: play ? 'play' : 'pause', seen_rev: room.rev })
    this.freshMembers &&= sent
    this.press = { play, seen: room, sent, placed: false, at: null }
    return sent
  }

  /** The person's press waits for the return. */
  private isKept(): boolean {
    return this.press !== null && !this.press.sent
  }

  /** The person's command is newer than what the room says. */
  private isHeld(): boolean {
    return this.clock.now() < this.holdUntil || this.isKept() || (this.press !== null && !!this.socket.unheard?.())
  }

  private endHold(): void {
    this.holdUntil = 0
    this.press = null
  }

  // A kept press: the element does it, whatever becomes of its stream. The room hears it as soon as it has this device
  // back in its place, and not before: `here` comes first, and the members say who watches now.
  private keepPress(el: HTMLVideoElement, room: Room): void {
    const p = this.press
    if (!p || p.sent || this.probing || el.seeking || el.readyState < HAVE_CURRENT_DATA) return
    const at = Math.round(this.position(el))
    p.at = at
    if (!p.play) this.pause(el)
    else if (el.paused && !el.ended && !this.cannotSync && this.playsInFlight === 0) void this.startPlay()
    if (!this.freshMembers) return
    const me = this.own()
    if (!me?.watching) {
      // Another device of the person has the place. The press was for the player here.
      if (this.members.some((m) => sameId(m.user_id, this.userId) && !sameId(m.id, this.memberId) && m.connected && m.watching)) this.endHold()
      return
    }
    if (!this.canControl() || (p.play && el.ended)) return this.endHold()
    if (this.isSolo()) {
      // Alone the room is this person's own player: the press belongs to the place where that is now.
      const left = Number.isFinite(el.duration) ? roomMs(el.duration * 1000, timelineOffsetMs(el)) - at : Infinity
      if (room.phase === 'playing') {
        if (!this.clock.ready) return
        this.socket.send({ t: 'report', position_ms: at, at: Math.round(this.clock.serverNow()) })
      } else if (p.play && room.phase === 'paused' && left > HARD_SEEK && Math.abs(at - room.position_ms) > SOLO_REPORT_DRIFT_MS) {
        p.placed = this.socket.send({ t: 'seek', position_ms: at })
      }
    }
    const { placed } = p
    if (this.tell(room, p.play)) this.holdUntil = this.clock.now() + HOLD_MS
    this.press!.placed = placed
  }

  // A stream that opened again while the line was gone. Alone the room waits for it, from where the last one stopped. A
  // kept press goes first: it says where the player is.
  private oweRestart(): void {
    if (!this.restartOwed || this.isKept() || !this.freshMembers || !this.own()?.watching) return
    this.restartOwed = !this.socket.send({ t: 'restarting' })
  }

  // User commands (called by the Watch Party transport)

  userPlay(): Promise<void> {
    if (!this.canControl()) return Promise.resolve()
    const room = this.room!
    if (!this.tell(room, true)) {
      // The others play on without this device. The way back to them needs no server.
      if (room.phase === 'playing' && this.othersWatching()) {
        this.endHold()
        this.run()
        return Promise.resolve()
      }
      return this.startPlay()
    }
    // A waiting room (a new title, or a member who is still loading) starts when every member is ready. A local
    // play now ran only until the room's answer, which paused it again until the start.
    if (room.phase === 'waiting') return Promise.resolve()
    // When another member is watching, moss replies with a coordinated future anchor (now + lead_ms). Starting locally
    // before that reply plays past position_ms during the RTT, causing a pause + seek backward + forward landing seek.
    // Unlock audio/autoplay inside the tap gesture only if needed, then let the coordinated playAt start cleanly.
    if (this.othersWatching()) {
      const el = this.element()
      if (el && (this.cannotSync || this.mutedFallback)) return this.userGesture()
      this.holdUntil = this.clock.now() + HOLD_MS
      return Promise.resolve()
    }
    this.holdUntil = this.clock.now() + HOLD_MS
    return this.startPlay()
  }

  userPause(): void {
    if (!this.canControl()) return
    this.tell(this.room!, false)
    this.holdUntil = this.clock.now() + HOLD_MS
    const el = this.element()
    if (!el) return
    if (this.probing) this.endProbe(this.probing, 'abort')
    this.cancelPlay()
    this.pause(el)
  }

  private othersWatching(): boolean {
    return this.members.some((m) => !sameId(m.user_id, this.userId) && m.connected && m.watching && !m.cant_play)
  }

  userSeek(seconds: number): void {
    if (!this.canControl()) return
    const el = this.element()
    if (!el) return
    // `seconds` is on the element's timeline (the seek bar); the room gets the stream's.
    const position = roomMs(seconds * 1000, timelineOffsetMs(el))
    // Without the line nobody would follow, and the room would take this device back.
    if (!this.socket.send({ t: 'seek', position_ms: Math.round(position) })) return
    if (this.probing) this.endProbe(this.probing, 'abort')
    this.holdUntil = this.clock.now() + HOLD_MS
    this.seekTo(el, position)
  }

  userSkip(by: number): number {
    const el = this.element()
    if (!el) return 0
    if (!this.canControl()) return el.currentTime
    const to = seekTo(el.currentTime, by, el.duration)
    this.userSeek(to)
    return to
  }

  /** Debug: the room's time, this device's time (ms on the stream's timeline), and playback rate now. Null with no
      element or no title. */
  syncSample(): { roomMs: number; localMs: number; rate: number } | null {
    const el = this.el
    const room = this.room
    if (!el || !room || room.item_id === null || el === this.staleEl) return null
    const duration = Number.isFinite(el.duration) ? roomMs(el.duration * 1000, timelineOffsetMs(el)) : undefined
    return { roomMs: expectedPosition(room, this.clock.serverNow(), duration), localMs: this.position(el), rate: el.playbackRate || 1 }
  }

  /** A failure before the element plays (for example /playback refused). */
  reportFailure(reason: string): void {
    this.socket.send({ t: 'cant_play', reason })
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    if (this.stepTimer) clearInterval(this.stepTimer)
    if (this.reportTimer) clearInterval(this.reportTimer)
    if (this.stallTimer) clearTimeout(this.stallTimer)
    if (this.wakeTimer) clearTimeout(this.wakeTimer)
    if (this.probing) this.endProbe(this.probing, 'abort')
    this.dropAct(false)
    this.cancelPlay()
    document.removeEventListener('visibilitychange', this.wake)
    window.removeEventListener('pageshow', this.wake)
    const el = this.el
    if (el) {
      for (const t of EVENTS) el.removeEventListener(t, this)
      if (this.rvfc !== null) el.cancelVideoFrameCallback?.(this.rvfc)
    }
    this.el = null
  }
}
