// Pure sync logic: room snapshot and local player in, effects out.
import type { GateState, Room } from './protocol'

export const HARD_SEEK = 2000
export const DRIFT_CONFIRM = 3000
export const DRIFT_PROMPT = 5000
export const STAY_STEP = 5000
export const LAND_BUFFER = 5000
export const BUFFERED_LEAD = 600 // short landing lead when the room's target position is already buffered locally
export const MIN_LEAD = 1000
// The lead covers the seek estimate (seek to enough buffer, learned on this device) times this, plus the margin.
export const LEAD_FACTOR = 1.25
export const LEAD_MARGIN = 250
export const MAX_LEAD = 30_000
export const READY_TOL = 500
// At least two frames of 23.976 fps video (41.7 ms/frame), so a paused seek landing one frame off still settles.
export const SETTLE = 100
/** After the room pauses from play, the wait before a device seeks to the room's position. A quick pause and play
    seeks nothing, and the correction comes after the picture stops, not with the press. */
export const PAUSE_SETTLE = 300
export const SYNC_CONFIRM = 2000
export const START_TOL = 100
export const RELAND_CONFIRM = 1000 // an offset after our own landing must last this long before it is corrected
export const END_MARGIN = 250 // a landing stays this far before the end of the media
/** When the room ends its title, an element this near its own end ends too, by itself. */
export const NEAR_END = 2000
export const PLAY_GRACE = 2000 // a landing that has not started playing this long after its target instant has failed
// Small drift is corrected by playing a little faster or slower, which people do not notice (the browser keeps the
// pitch). The rate is 1 + drift / RATE_WINDOW, at most MAX_NUDGE from 1 (proportional): the drift halves in about
// 2.8 s and moves at most 50 ms each second. A nudge starts when the smoothed drift stays above RATE_START for
// NUDGE_CONFIRM, and stops below RATE_STOP. After a nudge the rate stays at 1 for NUDGE_REST: the speed does not go up
// and down all the time, and drift below RATE_START is accepted.
export const MAX_NUDGE = 0.05
export const RATE_WINDOW = 4000
export const RATE_START = 100
export const RATE_STOP = 20
export const NUDGE_CONFIRM = 1000
export const NUDGE_REST = 10_000
/** Minimum playback-rate step while already nudging so the audio time-stretcher is not reset every 500 ms. */
export const RATE_STEP = 0.01
/** The weight of a new drift reading in the smoothed drift (one reading each step). */
export const DRIFT_SMOOTH = 0.3
// A start error up to this is nudged away on a device that can change the rate, instead of a re-land (pause and seek).
export const NUDGE_LIMIT = 500
// A device that cannot change its rate (WebKit, some TVs, or the nudge is turned off) lands when it stays more than
// READY_TOL off for RELAND_CONFIRM: nothing else brings it back. After any landing it must first be in the room again,
// and then this long: a device whose landing misses stays where it is and does not seek again and again.
export const OFFSET_REST = 30_000

export interface LocalPlayer {
  positionMs: number
  paused: boolean
  canPlay: boolean // readyState >= HAVE_FUTURE_DATA
  bufferedAheadMs: number
  /** Buffered ms ahead of the room's expected position (when known); lets a buffered catch-up seek use BUFFERED_LEAD. */
  expectedBufferedAheadMs?: number
  seeking: boolean
  ended?: boolean // it has come to the end of its media
  rate?: number // the element's playback rate; 1 when unset
}

export interface Input {
  room: Room
  gate: GateState
  serverNow: number
  local: LocalPlayer
  seekEstimateMs: number
  extraLeadMs: number // minimum time of the loading animation
  durationMs?: number
  answer?: 'sync' | 'stay'
  startResidualMs?: number // set once per start: expected room position minus local, after a playAt start
  startTolMs?: number // the residual that is too large to keep; START_TOL when unset
  canRate?: boolean // the element follows a playback rate, and no start error is being measured now
  measuring?: boolean // a start error is being measured: its result comes as startResidualMs
  solo?: boolean // this device is the sole playable watching member in the room
}

export type Effect =
  | { kind: 'pause' }
  | { kind: 'seek'; toMs: number }
  | { kind: 'playAt'; serverMs: number; positionMs: number } // positionMs: room position at serverMs
  | { kind: 'finish' } // play the rest, up to the end of the media
  | { kind: 'send'; msg: SendMsg }
  | { kind: 'prompt'; driftMs: number }
  | { kind: 'closePrompt' }
  | { kind: 'rate'; rate: number }
  | { kind: 'wake'; afterMs: number } // step again after this time

type SendMsg =
  | { t: 'ready'; rev: number; position_ms: number }
  | { t: 'in_sync'; position_ms: number; at: number }

interface Landing {
  targetMs: number
  leadMs: number
  played: boolean
}

export interface State {
  key: string | null // phase, position and anchor of the room
  readyRev: number | null
  playAtRev: number | null
  landing: Landing | null
  driftSince: number | null
  prompt: { at: number; driftMs: number } | null
  stayBase: number | null
  syncSince: number | null
  inSyncSent: boolean
  relanded: boolean // this landing already re-landed after a late start
  offSince: number | null // local time since a device that cannot change its rate is more than READY_TOL off
  landAfter: number | null // it lands for that after this local time (null: at once). Infinity: its last landing has not brought it back yet
  pausedAt: number | null // local time when the room paused from play; the seek to its position waits PAUSE_SETTLE
  nudge: Nudge
}

/** The nudge's memory. */
export interface Nudge {
  avg: number | null // smoothed drift (ms)
  overSince: number | null // local time since the smoothed drift is above RATE_START
  restUntil: number | null // no new nudge before this local time
  now: boolean // a start error to nudge away: start at once, above RATE_STOP
}

const NO_NUDGE: Nudge = { avg: null, overSince: null, restUntil: null, now: false }

export const initialState: State = {
  key: null,
  readyRev: null,
  playAtRev: null,
  landing: null,
  driftSince: null,
  prompt: null,
  stayBase: null,
  syncSince: null,
  inSyncSent: false,
  relanded: false,
  offSince: null,
  landAfter: null,
  pausedAt: null,
  nudge: NO_NUDGE,
}

export function expectedPosition(room: Room, serverNow: number, durationMs?: number): number {
  if (room.phase !== 'playing' || serverNow < room.anchor) return room.position_ms
  const p = room.position_ms + Math.max(0, serverNow - room.anchor)
  return durationMs === undefined ? p : Math.min(p, durationMs)
}

export function landingLead(seekEstimateMs: number, extraLeadMs: number, factor = 1): number {
  const base = Math.max(MIN_LEAD, LEAD_FACTOR * seekEstimateMs + LEAD_MARGIN) + extraLeadMs
  return Math.min(MAX_LEAD, Math.max(MIN_LEAD, base * factor))
}

export function step(
  prev: State,
  input: Input,
  now: number,
): { state: State; effects: Effect[] } {
  const { room, local, serverNow } = input
  const effects: Effect[] = []
  let s: State = { ...prev }

  const key = `${room.phase}|${room.position_ms}|${room.anchor}`
  if (key !== s.key) {
    // The settle is for a picture that played: a device that was still landing seeks at once.
    const fromPlay = (s.key?.startsWith('playing|') ?? false) && s.landing === null
    s = { ...s, key, landing: null, driftSince: null, stayBase: null, syncSince: null, inSyncSent: false, relanded: false, offSince: null, landAfter: null, nudge: NO_NUDGE }
    s.pausedAt = room.phase === 'paused' && fromPlay ? now : null
    if (s.prompt) effects.push({ kind: 'closePrompt' })
    s.prompt = null
  }
  if (input.gate !== 'joining') s.inSyncSent = false
  if ((input.gate !== 'normal' || input.solo) && s.prompt) {
    effects.push({ kind: 'closePrompt' })
    s.prompt = null
    s.driftSince = null
  }

  // `pausing`: a pause effect of this step is not in the snapshot yet.
  const settled = (pausing = false): boolean =>
    (local.paused || pausing) &&
    !local.seeking &&
    local.canPlay &&
    Math.abs(local.positionMs - room.position_ms) <= SETTLE

  // The playback rate: 1, or a nudge toward the room (`drift` = expected minus local; above 0 the device is behind).
  const localRate = local.rate ?? 1
  const setRate = (rate: number): void => {
    if (Math.abs(rate - localRate) > 0.0005) effects.push({ kind: 'rate', rate })
  }
  const nudge = (drift: number): void => {
    if (!input.canRate) {
      s.nudge = NO_NUDGE
      setRate(1)
      return
    }
    const n = { ...s.nudge }
    n.avg = n.avg === null ? drift : n.avg + DRIFT_SMOOTH * (drift - n.avg)
    s.nudge = n
    // Compute the rate from smoothed drift so frame-clock jitter (e.g. iOS native HLS) cannot overcompensate.
    const rate = Math.round((1 + Math.max(-MAX_NUDGE, Math.min(MAX_NUDGE, n.avg / RATE_WINDOW))) * 1000) / 1000
    if (localRate !== 1) {
      // Hold one steady nudge rate until drift reaches RATE_STOP or crosses zero instead of stepping 1.05 -> 1.04 -> ... -> 1.01 -> 1.00,
      // which avoids repeated audio-pipeline resets while catching up. Only step up if drift grew much worse.
      const crossed = (localRate > 1 && drift <= 0) || (localRate < 1 && drift >= 0)
      const stronger = (localRate > 1 && rate > localRate) || (localRate < 1 && rate < localRate)
      if (Math.abs(drift) < RATE_STOP || crossed) {
        s.nudge = { ...NO_NUDGE, restUntil: now + NUDGE_REST }
        setRate(1)
      } else if (stronger && Math.abs(rate - localRate) >= RATE_STEP) {
        setRate(rate)
      }
      return
    }
    if (n.now) {
      n.now = false
      if (Math.abs(drift) >= RATE_STOP) setRate(rate)
      return
    }
    if (Math.abs(n.avg) <= RATE_START) { n.overSince = null; return }
    if (n.overSince === null) n.overSince = now
    if (now - n.overSince < NUDGE_CONFIRM || (n.restUntil !== null && now < n.restUntil)) return
    n.overSince = null
    setRate(rate)
  }

  // Pause and move to the room position. moss's duration comes from the file and can be longer than the media the
  // element plays (an ended room holds past it): the element can go no further than its own end, so it stops there.
  const holdAtRoomPosition = (): void => {
    setRate(1)
    if (!local.paused) effects.push({ kind: 'pause' })
    const target = input.durationMs === undefined ? room.position_ms : Math.min(room.position_ms, input.durationMs)
    const wait = s.pausedAt === null ? 0 : s.pausedAt + PAUSE_SETTLE - now
    if (wait > 0) {
      if (Math.abs(local.positionMs - target) > SETTLE) effects.push({ kind: 'wake', afterMs: wait })
      return
    }
    if (!local.seeking && Math.abs(local.positionMs - target) > SETTLE) {
      effects.push({ kind: 'seek', toMs: target })
    }
  }

  // moss ends a title by its own clock and by the length that it knows, so no element is exactly there. A pause or a seek
  // would leave the element just before its end, and its title would never be over. Near the end it runs on to it, and one
  // that has ended stays: a play would start it from 0. False: the element is far from its end, and goes there first.
  const endsWithRoom = (): boolean => {
    if (room.phase !== 'ended' || local.ended === undefined || input.durationMs === undefined) return false
    if (local.ended) return true
    if (input.durationMs - local.positionMs > NEAR_END) return false
    setRate(1)
    if (local.paused && !local.seeking) effects.push({ kind: 'finish' })
    return true
  }

  if (room.phase !== 'playing') {
    s.landing = null
    s.driftSince = null
    s.syncSince = null
    if (endsWithRoom()) return { state: s, effects }
    holdAtRoomPosition()
    if (room.phase !== 'ended' && room.phase !== 'idle' && settled() && s.readyRev !== room.rev) {
      effects.push({ kind: 'send', msg: { t: 'ready', rev: room.rev, position_ms: room.position_ms } })
      s.readyRev = room.rev
    }
    return { state: s, effects }
  }

  if (serverNow < room.anchor) {
    if (s.playAtRev === room.rev) return { state: s, effects }
    // A host that pressed Play is already playing: the pause below must not cost the start. The snapshot
    // still says "playing", and the next step comes after the anchor, so the start would be skipped.
    const pausing = !local.paused
    holdAtRoomPosition()
    if (settled(pausing)) {
      effects.push({ kind: 'playAt', serverMs: room.anchor, positionMs: room.position_ms })
      s.playAtRev = room.rev
    }
    return { state: s, effects }
  }

  const expected = expectedPosition(room, serverNow, input.durationMs)

  // A target past the end of the media can never be reached: keep it inside.
  const clampTarget = (ms: number): number =>
    input.durationMs === undefined ? ms : Math.max(Math.min(expected, input.durationMs), Math.min(ms, input.durationMs - END_MARGIN))

  const startLanding = (factor: number, relanding = false): void => {
    const needBuf = input.durationMs === undefined
      ? LAND_BUFFER
      : Math.min(LAND_BUFFER, Math.max(0, input.durationMs - expected - BUFFERED_LEAD - END_MARGIN))
    const bufferedTarget = factor === 1 && local.expectedBufferedAheadMs !== undefined && local.expectedBufferedAheadMs >= BUFFERED_LEAD + needBuf
    const leadMs = bufferedTarget
      ? Math.max(BUFFERED_LEAD, input.extraLeadMs)
      : landingLead(input.seekEstimateMs, input.extraLeadMs, factor)
    const targetMs = clampTarget(expected + leadMs)
    setRate(1)
    if (s.prompt) {
      effects.push({ kind: 'closePrompt' })
      s.prompt = null
    }
    effects.push({ kind: 'pause' }, { kind: 'seek', toMs: targetMs })
    s.landing = { targetMs, leadMs, played: false }
    s.driftSince = null
    s.offSince = null
    s.landAfter = Infinity
    s.syncSince = null
    s.nudge = NO_NUDGE
    s.relanded = relanding
  }

  // Playing, and less than HARD_SEEK off. The nudge carries the device to the room. A device without it keeps a small
  // offset, and lands for one above READY_TOL: that is not in sync, and it would stay so to the end of the title.
  const follow = (drift: number): void => {
    nudge(drift)
    if (Math.abs(drift) <= READY_TOL) return
    if (input.canRate || input.measuring) {
      s.offSince = null
      return
    }
    s.offSince ??= now
    if (now - s.offSince >= RELAND_CONFIRM && (s.landAfter === null || now >= s.landAfter)) startLanding(1, s.relanded)
  }

  if (s.landing) {
    const l = s.landing
    if (l.played) {
      if (!local.paused) {
        s.landing = null
      } else if (expected >= l.targetMs + PLAY_GRACE) {
        // play() never took effect (refused, or stuck on a stalled native player): the room is far ahead of
        // the target, so land again with a longer lead. Without this the landing waited for ever.
        const next = Math.min(MAX_LEAD, l.leadMs * 2)
        const targetMs = clampTarget(expected + next)
        effects.push({ kind: 'pause' }, { kind: 'seek', toMs: targetMs })
        s.landing = { targetMs, leadMs: next, played: false }
        return { state: s, effects }
      } else {
        return { state: s, effects }
      }
    } else {
      if (expected >= l.targetMs) {
        const next = Math.min(MAX_LEAD, l.leadMs * 2)
        const targetMs = clampTarget(expected + next)
        effects.push({ kind: 'pause' }, { kind: 'seek', toMs: targetMs })
        s.landing = { targetMs, leadMs: next, played: false }
      } else if (
        // Near the end there is less than LAND_BUFFER left to buffer: all of it is enough.
        local.bufferedAheadMs >= (input.durationMs === undefined ? LAND_BUFFER : Math.min(LAND_BUFFER, Math.max(0, input.durationMs - l.targetMs - END_MARGIN))) &&
        local.canPlay &&
        !local.seeking &&
        Math.abs(local.positionMs - l.targetMs) <= READY_TOL
      ) {
        effects.push({ kind: 'playAt', serverMs: serverNow + (l.targetMs - expected), positionMs: l.targetMs })
        s.landing = { ...l, played: true }
      }
      return { state: s, effects }
    }
  }

  // A start that came far late or early (> NUDGE_LIMIT): land once more, alone. Smaller start errors
  // (<= NUDGE_LIMIT) never trigger a disruptive pause-and-seek re-land: devices that can change the rate nudge them
  // away silently, and devices without rate control accept them. A sole watcher does neither: moss re-anchors to it.
  if (!(input.solo && input.gate === 'normal')) {
    if (
      input.startResidualMs !== undefined &&
      !s.relanded &&
      Math.abs(input.startResidualMs) > NUDGE_LIMIT
    ) {
      startLanding(1, true)
      return { state: s, effects }
    }
    if (input.canRate && input.startResidualMs !== undefined && Math.abs(input.startResidualMs) > (input.startTolMs ?? START_TOL)) {
      s.nudge = { ...NO_NUDGE, now: true } // a small start error: nudge it away now, with no wait and no rest
    }
  }

  const drift = expected - local.positionMs
  const abs = Math.abs(drift)
  if (abs <= READY_TOL) {
    s.offSince = null
    if (!input.measuring && s.landAfter === Infinity) s.landAfter = now + OFFSET_REST // the landing brought it back
  }

  // The media ended before moss's end of the title (its duration comes from the file and can be a little longer):
  // the room is past the end of what this element can play. Stay on the last frame until the room ends. A play() or
  // a landing here would start an ended element again from 0, and the title would replay.
  if (
    input.durationMs !== undefined && local.paused &&
    local.positionMs >= input.durationMs - END_MARGIN && expected >= input.durationMs - END_MARGIN
  ) {
    setRate(1)
    s.driftSince = null
    s.syncSince = null
    return { state: s, effects }
  }

  if (input.gate === 'joining') {
    if (local.paused || abs > READY_TOL) {
      startLanding(1)
      return { state: s, effects }
    }
    nudge(drift)
    if (s.syncSince === null) s.syncSince = now
    if (!s.inSyncSent && now - s.syncSince >= SYNC_CONFIRM) {
      // Whole milliseconds: moss refuses a fraction, and the member then stays `joining`.
      effects.push({ kind: 'send', msg: { t: 'in_sync', position_ms: Math.round(local.positionMs), at: Math.round(serverNow) } })
      s.inSyncSent = true
    }
    return { state: s, effects }
  }

  if (input.gate === 'catch_up') {
    if (local.paused) {
      if (s.playAtRev === room.rev && serverNow < room.anchor + PLAY_GRACE) return { state: s, effects }
      if (abs <= READY_TOL && local.canPlay && !local.seeking) {
        setRate(1)
        s.nudge = NO_NUDGE
        effects.push({ kind: 'playAt', serverMs: serverNow, positionMs: expected })
        s.playAtRev = room.rev
      } else {
        startLanding(1)
      }
    } else if (abs >= HARD_SEEK) {
      startLanding(1)
    } else {
      follow(drift)
    }
    return { state: s, effects }
  }

  // Normal gate, already playing.
  // Never leave a paused element stranded while the room plays past anchor (e.g. after a seek missed anchor).
  // If already paused and buffered within READY_TOL of expected, start immediately instead of seeking seconds ahead.
  if (local.paused) {
    if (s.playAtRev === room.rev && serverNow < room.anchor + PLAY_GRACE) return { state: s, effects }
    if (abs <= READY_TOL && local.canPlay && !local.seeking) {
      setRate(1)
      s.nudge = NO_NUDGE
      effects.push({ kind: 'playAt', serverMs: serverNow, positionMs: expected })
      s.playAtRev = room.rev
      return { state: s, effects }
    }
    startLanding(1)
    return { state: s, effects }
  }
  if (s.playAtRev === room.rev) s.playAtRev = null
  // Sole watching member: never rate-nudge or prompt against an empty room; moss re-anchors via report.
  if (input.solo) {
    setRate(1)
    s.driftSince = null
    s.offSince = null
    s.stayBase = null
    s.nudge = NO_NUDGE
    return { state: s, effects }
  }
  if (s.prompt) {
    const p = s.prompt
    if (abs < HARD_SEEK) {
      // The players came back together while the question was open (a seek that loaded slowly): the question is
      // stale, and "Sync" would pause a guest that is in sync for a landing it does not need.
      effects.push({ kind: 'closePrompt' })
      s.prompt = null
      s.driftSince = null
      s.stayBase = null
    } else if (input.answer === 'sync' || now - p.at >= DRIFT_PROMPT) {
      effects.push({ kind: 'closePrompt' })
      s.prompt = null
      startLanding(1)
    } else if (input.answer === 'stay') {
      effects.push({ kind: 'closePrompt' })
      s.stayBase = p.driftMs
      s.prompt = null
      s.driftSince = null
    }
    return { state: s, effects }
  }

  if (abs < HARD_SEEK) {
    s.driftSince = null
    s.stayBase = null
    follow(drift)
    return { state: s, effects }
  }
  setRate(1)
  // The guest did not choose this offset: its own landing missed. Land again soon, without the prompt
  // (relanded stays set, so the start check does not re-land a third time). The short confirm skips a
  // position that is wrong for a moment right after the play.
  if (s.relanded && s.stayBase === null) {
    s.driftSince ??= now
    if (now - s.driftSince >= RELAND_CONFIRM) startLanding(1, true)
    return { state: s, effects }
  }
  const threshold = s.stayBase === null ? HARD_SEEK : s.stayBase + STAY_STEP
  if (abs < threshold) {
    s.driftSince = null
    return { state: s, effects }
  }
  if (s.driftSince === null) s.driftSince = now
  if (now - s.driftSince >= DRIFT_CONFIRM) {
    effects.push({ kind: 'prompt', driftMs: drift })
    s.prompt = { at: now, driftMs: abs }
  }
  return { state: s, effects }
}
