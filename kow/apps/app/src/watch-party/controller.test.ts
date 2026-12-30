import { describe, expect, it } from 'vitest'
import {
  BUFFERED_LEAD, DRIFT_CONFIRM, HARD_SEEK, MAX_LEAD, NUDGE_LIMIT, OFFSET_REST, PLAY_GRACE, READY_TOL, RELAND_CONFIRM, START_TOL,
  expectedPosition, initialState, step,
  type Effect, type Input, type LocalPlayer, type State,
} from './controller'
import type { Room } from './protocol'

const room = (o: Partial<Room> = {}): Room => ({
  rev: 1, name: 'r', item_id: 1, file_id: 1, phase: 'playing', position_ms: 10_000, anchor: 1000,
  settings: {} as Room['settings'], host: 1, waiting_on: [], queue: [], requests: [], suggested: [], ...o,
})

type Over = Partial<Omit<Input, 'local'>> & { local?: Partial<Input['local']> }

// Playing room: expected position is 10000 + (serverNow - 1000).
const input = (o: Over = {}): Input => {
  const { local, ...rest } = o
  return {
    room: room(), gate: 'normal', serverNow: 21_000,
    local: { positionMs: 30_000, paused: false, canPlay: true, bufferedAheadMs: 10_000, seeking: false, ...local },
    seekEstimateMs: 2200, extraLeadMs: 0, ...rest, // a lead of 3000
  }
}
// Local position that gives the wanted drift at serverNow 21000 (expected 30000).
const withDrift = (d: number) => ({ positionMs: 30_000 - d })

class Run {
  state: State = initialState
  step(i: Input, now: number): Effect[] {
    const r = step(this.state, i, now)
    this.state = r.state
    return r.effects
  }
}
const kinds = (e: Effect[]) => e.map((x) => x.kind)

describe('scheduled start', () => {
  const sched = room({ anchor: 5000 })
  it('pauses a player that is already playing and still emits playAt in the same step', () => {
    // The host pressed Play: the element plays before the room's start instant arrives.
    const e = new Run().step(input({ room: sched, serverNow: 4990, local: { positionMs: 10_000, paused: false } }), 0)
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'playAt', serverMs: 5000, positionMs: 10_000 }])
  })
  it('does not emit playAt in that step when the playing player is far from the start position', () => {
    const e = new Run().step(input({ room: sched, serverNow: 4990, local: { positionMs: 20_000, paused: false } }), 0)
    expect(kinds(e)).toEqual(['pause', 'seek'])
  })
})

describe('drift prompt', () => {
  const prompted = (): Run => {
    const r = new Run()
    r.step(input({ local: withDrift(2000) }), 0)
    r.step(input({ local: withDrift(2000) }), 3000)
    return r
  }
  it('a new rev with the same phase, position and anchor keeps the state', () => {
    const r = prompted()
    r.step(input({ local: withDrift(2000), answer: 'stay' }), 3100)
    r.step(input({ room: room({ rev: 2 }), local: withDrift(2000) }), 3200)
    expect(r.step(input({ room: room({ rev: 2 }), local: withDrift(2000) }), 9000)).toEqual([])
  })
  it('a Sync answered while in sync does not land', () => {
    const r = prompted()
    expect(kinds(r.step(input({ local: withDrift(0), answer: 'sync' }), 3100))).toEqual(['closePrompt'])
  })
  it('closes an open prompt when gate leaves normal without a key change', () => {
    const r = prompted()
    const e = r.step(input({ gate: 'catch_up', local: withDrift(0) }), 3100)
    expect(kinds(e)).toContain('closePrompt')
    expect(r.state.prompt).toBeNull()
  })
})

describe('landing', () => {
  const catchUp = (o: Over = {}) =>
    input({ gate: 'catch_up', local: withDrift(HARD_SEEK), ...o })
  it('re-targets with doubled lead when the room passes T, up to the cap', () => {
    const r = new Run()
    r.step(catchUp(), 0) // lead 3000, T 33000
    const slow = { positionMs: 33_000, paused: true, bufferedAheadMs: 0 }
    // expected = 33000 at serverNow 24000
    expect(r.step(catchUp({ serverNow: 23_999, local: slow }), 1)).toEqual([])
    let e = r.step(catchUp({ serverNow: 24_000, local: slow }), 2)
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 33_000 + 6000 }])
    // T = 39000; expected passes it at serverNow 30000: lead 12000
    e = r.step(catchUp({ serverNow: 30_000, local: slow }), 3)
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 39_000 + 12_000 }])
    e = r.step(catchUp({ serverNow: 42_000, local: slow }), 4) // expected 51000
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 51_000 + 24_000 }])
    e = r.step(catchUp({ serverNow: 66_000, local: slow }), 5) // expected 75000
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 75_000 + MAX_LEAD }])
    e = r.step(catchUp({ serverNow: 96_000, local: slow }), 6) // expected 105000
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 105_000 + MAX_LEAD }])
  })
})

describe('joining', () => {
  const join = (o: Over = {}) => input({ gate: 'joining', ...o })
  it('lands, plays and then confirms in_sync', () => {
    const r = new Run()
    r.step(join({ local: { paused: true, positionMs: 0 } }), 0) // T = 33000
    const ready = { paused: true, positionMs: 33_000, bufferedAheadMs: 6000 }
    expect(kinds(r.step(join({ serverNow: 22_000, local: ready }), 100))).toEqual(['playAt'])
    const playing = (t: number) => join({ serverNow: 24_000 + t, local: { positionMs: 33_000 + t } })
    expect(r.step(playing(0), 3000)).toEqual([])
    expect(r.step(playing(1999), 4999)).toEqual([])
    expect(kinds(r.step(playing(2000), 5000))).toEqual(['send'])
  })
  it('confirms in_sync in whole milliseconds: moss refuses a fraction, and the member would stay `joining`', () => {
    const r = new Run()
    const playing = (t: number) => join({ serverNow: 21_000.5 + t, local: { positionMs: 30_000.906 + t } })
    r.step(playing(0), 0)
    expect(r.step(playing(2000), 2000)).toEqual([{ kind: 'send', msg: { t: 'in_sync', position_ms: 32_001, at: 23_001 } }])
  })
  it('resets inSyncSent across room key changes so a joining client can retry after a pause', () => {
    const r = new Run()
    const playing = (t: number, rm = room()) => join({ room: rm, serverNow: 21_000 + t, local: { positionMs: 30_000 + t } })
    r.step(playing(0), 0)
    expect(kinds(r.step(playing(2000), 2000))).toEqual(['send'])
    expect(r.state.inSyncSent).toBe(true)
    // Room pauses before in_sync is accepted on server, then resumes with a new anchor.
    r.step(join({ room: room({ phase: 'paused', position_ms: 32_000, anchor: 23_000 }), serverNow: 23_000, local: { positionMs: 32_000, paused: true } }), 2100)
    expect(r.state.inSyncSent).toBe(false)
    const resumed = room({ phase: 'playing', position_ms: 32_000, anchor: 24_000 })
    r.step(join({ room: resumed, serverNow: 25_000, local: { positionMs: 33_000, paused: false } }), 3000)
    expect(kinds(r.step(join({ room: resumed, serverNow: 27_000, local: { positionMs: 35_000, paused: false } }), 5000))).toEqual(['send'])
  })
})

describe('start residual', () => {
  const playing = { positionMs: 30_000, paused: false }
  const late = (ms: number) => input({ gate: 'normal', startResidualMs: ms, local: playing })
  it('lands once more when the start was over NUDGE_LIMIT off, from a room start', () => {
    const r = new Run()
    const sched = room({ anchor: 5000 })
    r.step(input({ room: sched, serverNow: 4000, local: { positionMs: 10_000, paused: true } }), 0)
    const e = r.step(input({ room: sched, serverNow: 5800, startResidualMs: NUDGE_LIMIT + 1, local: { positionMs: 10_200, paused: false } }), 800)
    expect(kinds(e)).toEqual(['pause', 'seek'])
    expect(r.state.relanded).toBe(true)
    expect(r.state.landing).not.toBeNull()
  })
  it('never re-lands for a small start residual (<= NUDGE_LIMIT) without rate control, and nudges immediately with rate control', () => {
    expect(new Run().step(input({ gate: 'normal', startResidualMs: 60, startTolMs: 30, local: playing }), 0)).toEqual([])
    expect(new Run().step(input({ gate: 'normal', startResidualMs: 150, local: playing }), 0)).toEqual([])
    expect(new Run().step(input({ gate: 'normal', startResidualMs: -450, local: playing }), 0)).toEqual([])
    expect(new Run().step(input({ gate: 'normal', canRate: true, startResidualMs: 60, startTolMs: 30, local: { ...playing, positionMs: 29_940 } }), 0)).toEqual([{ kind: 'rate', rate: 1.015 }])
  })
  it('lands once more for a joining guest when far off (> NUDGE_LIMIT)', () => {
    const r = new Run()
    const e = r.step(input({ gate: 'joining', startResidualMs: NUDGE_LIMIT + 100, local: playing }), 0)
    expect(kinds(e)).toEqual(['pause', 'seek'])
  })
  it('does nothing when the residual is within NUDGE_LIMIT', () => {
    const r = new Run()
    expect(r.step(late(START_TOL), 0)).toEqual([])
    expect(r.step(late(-60), 100)).toEqual([])
    expect(r.step(late(NUDGE_LIMIT), 200)).toEqual([])
    expect(r.state.landing).toBeNull()
  })
  it('re-lands when the local player is ahead by more than NUDGE_LIMIT', () => {
    expect(kinds(new Run().step(late(-(NUDGE_LIMIT + 50)), 0))).toEqual(['pause', 'seek'])
  })
  it('does not re-land a second time for the same landing', () => {
    const r = new Run()
    r.step(late(NUDGE_LIMIT + 100), 0)
    // the re-landing plays, then reports another large residual
    const l = r.state.landing!
    const at = { positionMs: l.targetMs, paused: true, bufferedAheadMs: 9000 }
    expect(kinds(r.step(input({ serverNow: 21_000, local: at }), 100))).toEqual(['playAt'])
    r.step(input({ serverNow: 21_000 + l.leadMs, startResidualMs: NUDGE_LIMIT + 200, local: playing }), 200)
    expect(r.state.relanded).toBe(true)
    expect(kinds(r.step(late(NUDGE_LIMIT + 200), 300))).toEqual([])
  })
  // A re-land whose play() did not take effect, and one that ends far from the room: both must end.
  const relandAndPlay = () => {
    const r = new Run()
    r.step(late(NUDGE_LIMIT + 100), 0) // T = 30000 + LEAD, played after the next step
    const l = r.state.landing!
    const at = { positionMs: l.targetMs, paused: true, bufferedAheadMs: 9000 }
    expect(kinds(r.step(input({ serverNow: 21_000, local: at }), 100))).toEqual(['playAt'])
    return { r, l, at }
  }
  it('lands again, with a longer lead, when the re-land never starts playing', () => {
    const { r, l, at } = relandAndPlay()
    // The room is at T + PLAY_GRACE and the element is still paused.
    const serverNow = 21_000 + (l.targetMs - 30_000) + PLAY_GRACE
    expect(r.step(input({ serverNow: serverNow - 1, local: at }), 200)).toEqual([])
    const e = r.step(input({ serverNow, local: at }), 300)
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: l.targetMs + PLAY_GRACE + 2 * l.leadMs }])
    expect(r.state.landing).toMatchObject({ played: false, leadMs: 2 * l.leadMs })
  })
  it('corrects an offset of HARD_SEEK or more after a re-land after RELAND_CONFIRM, without the prompt', () => {
    const { r, l } = relandAndPlay()
    const off = (serverNow: number) => input({ serverNow, local: { positionMs: expectedPosition(room(), serverNow) - 4000, paused: false } }) // it plays, 4 s behind the room
    expect(r.step(off(21_000 + l.leadMs), 200)).toEqual([])
    expect(r.step(off(21_000 + l.leadMs + 500), 700)).toEqual([])
    const e = r.step(off(21_000 + l.leadMs + 1000), 200 + RELAND_CONFIRM)
    expect(kinds(e)).toEqual(['pause', 'seek'])
    expect(r.state.relanded).toBe(true) // and no third re-land from the start check
  })
  it('does not correct an offset after a re-land that is gone within RELAND_CONFIRM', () => {
    const { r, l } = relandAndPlay()
    const t = 21_000 + l.leadMs
    const at = (serverNow: number, d: number) => input({ serverNow, local: { positionMs: expectedPosition(room(), serverNow) - d, paused: false } })
    expect(r.step(at(t, 4000), 200)).toEqual([])
    expect(r.step(at(t + 500, 0), 700)).toEqual([])
    expect(r.step(at(t + 1200, 4000), 1400)).toEqual([])
  })
  it('keeps the prompt for a drift that no landing of ours caused', () => {
    const r = new Run()
    expect(r.step(input({ local: withDrift(4000) }), 0)).toEqual([])
    expect(kinds(r.step(input({ local: withDrift(4000) }), DRIFT_CONFIRM))).toEqual(['prompt'])
  })
})

describe('drift hardening', () => {
  it('recovers immediately when local is paused in normal or catch_up gate after anchor', () => {
    // Already near expected: starts playing immediately without a disruptive multi-second landing seek.
    const r = new Run()
    expect(kinds(r.step(input({ gate: 'normal', local: { paused: true, positionMs: 30_000 } }), 0))).toEqual(['playAt'])
    const c = new Run()
    expect(kinds(c.step(input({ gate: 'catch_up', local: { paused: true, positionMs: 30_000 } }), 0))).toEqual(['playAt'])
    // Far behind expected: falls back to a full landing (pause + seek).
    const far = new Run()
    expect(kinds(far.step(input({ gate: 'normal', local: { paused: true, positionMs: 10_000 } }), 0))).toEqual(['pause', 'seek'])
  })

  it('stops nudging and rests when drift crosses zero instead of flipping fast to slow', () => {
    const r = new Run()
    const e = r.step(input({ canRate: true, local: { ...withDrift(-150), rate: 1.04 } }), 1000)
    expect(e).toEqual([{ kind: 'rate', rate: 1 }])
    expect(r.state.nudge.restUntil).toBeGreaterThan(1000)
  })

  it('solo watcher in normal gate resets rate, closes open prompt, and never nudges or prompts', () => {
    const r = new Run()
    r.step(input({ local: withDrift(2500) }), 0)
    r.step(input({ local: withDrift(2500) }), DRIFT_CONFIRM)
    expect(r.state.prompt).not.toBeNull()
    const e = r.step(input({ solo: true, canRate: true, local: { ...withDrift(2500), rate: 1.05 } }), DRIFT_CONFIRM + 500)
    expect(e).toEqual([{ kind: 'closePrompt' }, { kind: 'rate', rate: 1 }])
    expect(r.state.prompt).toBeNull()
  })

  it('uses short BUFFERED_LEAD instead of multi-second seekEstimate when the target is already buffered', () => {
    const r = new Run()
    const e = r.step(input({
      gate: 'catch_up',
      seekEstimateMs: 8000,
      local: { positionMs: 25_000, paused: false, expectedBufferedAheadMs: 15_000 },
    }), 0)
    expect(e).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 30_000 + BUFFERED_LEAD }])
  })

  it('holds one steady nudge rate as drift shrinks instead of stepping down every 500 ms', () => {
    const r = new Run()
    // Already nudging at 1.05x while drift drops from 200ms -> 120ms -> 60ms: stays steady at 1.05x until < RATE_STOP.
    expect(r.step(input({ canRate: true, local: { ...withDrift(140), rate: 1.05 } }), 500)).toEqual([])
    expect(r.step(input({ canRate: true, local: { ...withDrift(80), rate: 1.05 } }), 1000)).toEqual([])
    expect(r.step(input({ canRate: true, local: { ...withDrift(15), rate: 1.05 } }), 1500)).toEqual([{ kind: 'rate', rate: 1 }])
  })
})

describe('an offset between READY_TOL and HARD_SEEK', () => {
  // The element `ms` behind the room, `now` ms after the start of the run.
  const off = (ms: number, now: number, o: Over = {}) => input({ serverNow: 21_000 + now, ...o, local: { positionMs: 30_000 + now - ms, ...o.local } })
  const land = (r: Run, from: number) => {
    const seen: string[][] = []
    for (let t = 0; t <= RELAND_CONFIRM; t += 500) seen.push(kinds(r.step(off(1100, from + t), from + t)))
    return seen
  }
  // The landing plays and ends `ms` behind the room. Returns the time after it.
  const landed = (r: Run, now: number, ms: number): number => {
    const l = r.state.landing!
    const at = { positionMs: l.targetMs, paused: true }
    expect(kinds(r.step(input({ serverNow: 21_000 + now, local: at }), now))).toEqual(['playAt'])
    const then = now + l.leadMs + 1000
    expect(r.step(off(ms, then, { measuring: true }), then)).toEqual([])
    expect(r.step(off(ms, then + 500), then + 500)).toEqual([])
    return then + 500
  }

  it.each(['normal', 'catch_up'] as const)('a device that cannot change its rate lands after RELAND_CONFIRM (%s gate)', (gate) => {
    const r = new Run()
    expect(r.step(off(1100, 0, { gate }), 0)).toEqual([])
    expect(r.step(off(1100, 500, { gate }), 500)).toEqual([])
    expect(kinds(r.step(off(1100, RELAND_CONFIRM, { gate }), RELAND_CONFIRM))).toEqual(['pause', 'seek'])
  })
  it('a device that can change its rate is nudged, with no seek', () => {
    const r = new Run()
    const seen = new Set<string>()
    for (let t = 0; t <= 5000; t += 500) for (const k of kinds(r.step(off(1100, t, { canRate: true }), t))) seen.add(k)
    expect([...seen]).toEqual(['rate'])
  })
  it('an offset that is gone within RELAND_CONFIRM, or is within READY_TOL, moves nothing', () => {
    const r = new Run()
    for (const [t, ms] of [[0, 1100], [500, 1100], [900, 0], [1400, 1100], [1900, READY_TOL], [2400, -READY_TOL], [9000, READY_TOL]] as const) {
      expect(r.step(off(ms, t), t), `at ${t}`).toEqual([])
    }
  })
  it('waits while a start error is measured: the start check decides', () => {
    const r = new Run()
    for (let t = 0; t <= 3000; t += 500) expect(r.step(off(1100, t, { measuring: true }), t)).toEqual([])
  })
  it('a sole watcher is left alone: moss moves the room to it', () => {
    const r = new Run()
    for (let t = 0; t <= 3000; t += 500) expect(r.step(off(1100, t, { solo: true }), t)).toEqual([])
  })
  it('a landing that misses is not repeated', () => {
    const r = new Run()
    expect(land(r, 0).at(-1)).toEqual(['pause', 'seek'])
    const t = landed(r, RELAND_CONFIRM, 1100)
    for (let i = 0; i < 400; i++) expect(r.step(off(1100, t + i * 500), t + i * 500)).toEqual([])
  })
  it('a landing that worked allows the next one after OFFSET_REST, and no sooner', () => {
    const r = new Run()
    expect(land(r, 0).at(-1)).toEqual(['pause', 'seek'])
    const t = landed(r, RELAND_CONFIRM, 0)
    expect(land(r, t + 500).flat()).toEqual([]) // pushed off again at once: it waits for the rest
    expect(r.step(off(1100, t + OFFSET_REST - 1), t + OFFSET_REST - 1)).toEqual([])
    expect(kinds(r.step(off(1100, t + OFFSET_REST), t + OFFSET_REST))).toEqual(['pause', 'seek'])
  })
  it('a device that loses its rate control after a landing that worked still lands', () => {
    const r = new Run()
    expect(land(r, 0).at(-1)).toEqual(['pause', 'seek'])
    const l = r.state.landing!
    r.step(input({ serverNow: 22_000, local: { positionMs: l.targetMs, paused: true } }), 1000)
    const t = 1000 + l.leadMs + 1500
    r.step(off(0, t, { canRate: true }), t) // in the room, and nudged
    const later = t + OFFSET_REST
    expect(land(r, later).at(-1)).toEqual(['pause', 'seek']) // its clock jumped at a change of the rate
  })
})

describe('the end of the media', () => {
  // moss's duration comes from the file and can be longer than the media the element plays (30 s here).
  it('an element that ended before the room stays on its last frame in every gate: no play, no landing', () => {
    for (const gate of ['normal', 'catch_up', 'joining'] as const) {
      const e = new Run().step(input({ gate, durationMs: 30_000, serverNow: 22_400, local: { positionMs: 30_000, paused: true } }), 0)
      expect(e, gate).toEqual([])
    }
  })

  it('a paused element before the end still starts with the room', () => {
    const e = new Run().step(input({ durationMs: 60_000, local: { positionMs: 30_000, paused: true } }), 0)
    expect(kinds(e)).toContain('playAt')
  })

  it('an ended room past the end of the media holds at the media end, and does not seek for ever', () => {
    const ended = room({ phase: 'ended', position_ms: 31_400 })
    expect(new Run().step(input({ room: ended, durationMs: 30_000, local: { positionMs: 30_000, paused: true } }), 0)).toEqual([])
    expect(new Run().step(input({ room: ended, durationMs: 30_000, local: { positionMs: 20_000, paused: true } }), 0))
      .toEqual([{ kind: 'seek', toMs: 30_000 }])
  })

  // moss ends a title by its own clock, so no element is exactly there. A pause would leave it just before its end, and
  // its title would never be over: no Up next, and not watched.
  const over = (positionMs: number, local: Partial<LocalPlayer> = {}) =>
    new Run().step(input({ room: room({ phase: 'ended', position_ms: 30_000 }), durationMs: 30_000, local: { positionMs, paused: false, ended: false, ...local } }), 0)

  it('an element that is a little behind when the room ends plays on to its own end', () => {
    expect(over(29_950)).toEqual([])
    expect(over(28_100)).toEqual([])
    expect(over(29_000, { rate: 1.05 })).toEqual([{ kind: 'rate', rate: 1 }])
  })

  it('an element that stands just before its end when the room ends is started for the rest', () => {
    expect(over(29_950, { paused: true })).toEqual([{ kind: 'finish' }])
    expect(over(29_950, { paused: true, seeking: true })).toEqual([])
  })

  it('an element that has ended is not started again', () => {
    expect(over(30_000, { paused: true, ended: true })).toEqual([])
    expect(over(29_980, { paused: true, ended: true })).toEqual([])
  })

  it('an element far from the end goes there', () => {
    expect(over(20_000)).toEqual([{ kind: 'pause' }, { kind: 'seek', toMs: 30_000 }])
  })
})
