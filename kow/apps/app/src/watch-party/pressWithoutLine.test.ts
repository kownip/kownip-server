// A play or pause that the person presses while the line to the room is gone, and what becomes of it after the return.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { Clock } from './clock'
import { Driver, type DriverSocket } from './driver'
import type { ClientMsg, Member, Room } from './protocol'
import { expectWire, makeMember, makeRoom } from './testing'

/** Plays as the time goes. */
class Video extends EventTarget {
  duration = 600
  readyState = 4
  seeking = false
  muted = false
  volume = 1
  playbackRate = 1
  error = null
  buffered = { length: 1, start: () => 0, end: () => 600 }
  private from = { at: 0, wall: 0 }
  paused = true
  get currentTime() { return this.paused ? this.from.at : Math.min(this.duration, this.from.at + (Date.now() - this.from.wall) / 1000) }
  set currentTime(at: number) { this.from = { at, wall: Date.now() } }
  get ended() { return this.currentTime >= this.duration }
  pause() { if (this.paused) return; this.currentTime = this.currentTime + 0; const at = this.currentTime; this.paused = true; this.from.at = at; this.dispatchEvent(new Event('pause')) }
  play() { if (this.paused) { this.paused = false; this.from.wall = Date.now(); this.dispatchEvent(new Event('play')); this.dispatchEvent(new Event('playing')) } return Promise.resolve() }
}

/** `gone`: the socket is closed. `dead`: it is open, and nothing arrives any more. */
class Line implements DriverSocket {
  state: 'up' | 'gone' | 'dead' = 'up'
  sent: ClientMsg[] = []
  private asked = false
  send(m: ClientMsg) {
    expectWire(m)
    if (this.state === 'gone') return false
    if (this.state === 'dead') { this.asked ||= m.t === 'play' || m.t === 'pause'; return true }
    this.sent.push(m)
    return true
  }
  refreshClock() {}
  unheard() { return this.asked }
  back() { this.state = 'up'; this.asked = false; this.sent = [] }
  /** What the room heard, without the reports and the like that every player sends. */
  get acts() { return this.sent.filter((m) => m.t === 'play' || m.t === 'pause' || m.t === 'seek') }
}

let video: Video, line: Line, driver: Driver, room: Room
const ME = 'u1:d1'
const me = (o: Partial<Member> = {}) => makeMember({ id: ME, user_id: 'u1', ...o })
const friend = (o: Partial<Member> = {}) => makeMember({ id: 'u2:d9', user_id: 'u2', ...o })
const members = (list: Member[]) => driver.handle({ t: 'members', members: list })
const welcome = (next: Room) => { room = next; driver.handle({ t: 'welcome', member_id: ME, user_id: 'u1', server_now: Date.now(), room: next }) }
const state = (next: Room) => { room = next; driver.handle({ t: 'state', room: next }) }
const playing = (atMs: number, o: Partial<Room> = {}) => makeRoom({ phase: 'playing', position_ms: atMs, anchor: Date.now(), rev: 5, ...o })
const paused = (atMs: number, o: Partial<Room> = {}) => makeRoom({ phase: 'paused', position_ms: atMs, rev: 5, ...o })
const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms)
/** The connection is new, and the room knows this device again after `here`. */
const back = async (next: Room, list: Member[] = [me()]) => {
  line.back()
  welcome(next)
  members(list.map((m) => (m.id === ME ? { ...m, watching: false } : m)))
  await wait(300)
  expect(line.acts, 'nothing before the room shows this device in its place').toEqual([])
  members(list)
  await wait(300)
}

const start = async (next: Room, list: Member[] = [me()]) => {
  video.currentTime = next.position_ms / 1000
  video.dispatchEvent(new Event('loadeddata'))
  welcome(next)
  members(list)
  await wait(1000)
  expect(video.paused).toBe(next.phase !== 'playing')
  line.sent = []
}

beforeEach(() => {
  localStorage.clear()
  vi.useFakeTimers()
  vi.setSystemTime(1_000_000)
  video = new Video()
  line = new Line()
  const clock = new Clock(() => Date.now())
  for (let i = 0; i < 5; i++) clock.sample(1000, 1010, 1010, 1020)
  driver = new Driver(line, clock)
  driver.warmUp = false
  driver.attach(() => video as unknown as HTMLVideoElement)
})
afterEach(() => { driver.dispose(); vi.useRealTimers() })

test('a pause without a line stands, and the room hears it once, at the place of the player', async () => {
  await start(playing(60_000))
  line.state = 'gone'
  driver.userPause()
  await wait(8000)
  expect(video.paused).toBe(true)
  expect(video.currentTime).toBeCloseTo(61, 0)
  await back(room)
  expect(line.sent.filter((m) => m.t === 'report' || m.t === 'pause')).toEqual([
    { t: 'report', position_ms: Math.round(video.currentTime * 1000), at: expect.any(Number) },
    { t: 'pause', seen_rev: 5 },
  ])
  state(paused(61_000, { rev: 6, changed_by: 'u1', changed_by_device: ME }))
  await wait(5000)
  expect(video.paused).toBe(true)
  expect(line.acts).toHaveLength(1)
})

test('a play without a line stands, and the room goes to the place of the player first', async () => {
  await start(paused(60_000))
  line.state = 'gone'
  await driver.userPlay()
  await wait(8000)
  expect(video.paused).toBe(false)
  await back(room)
  expect(line.acts).toEqual([{ t: 'seek', position_ms: expect.any(Number) }, { t: 'play', seen_rev: 5 }])
  // The answer to the seek is a paused room. It is not the answer to the play.
  state(paused(68_000, { rev: 6, changed_by: 'u1', changed_by_device: ME }))
  await wait(200)
  expect(video.paused).toBe(false)
  state(playing(68_500, { rev: 7, changed_by: 'u1', changed_by_device: ME }))
  await wait(3000)
  expect(video.paused).toBe(false)
  expect(line.acts).toHaveLength(2)
})

test('the last press counts', async () => {
  await start(playing(60_000), [me(), friend()])
  line.state = 'gone'
  driver.userPause()
  await wait(3000)
  await driver.userPlay() // the friend plays on, and the way back needs no server
  await wait(5000)
  expect(video.paused).toBe(false)
  await back(room, [me(), friend()])
  expect(line.acts).toEqual([])
})

test('with others the pause goes without a place, with the present rev after a pause and play of the room itself', async () => {
  await start(playing(60_000), [me(), friend()])
  line.state = 'gone'
  driver.userPause()
  await wait(8000)
  await back(playing(69_000, { rev: 6 }), [me(), friend()])
  expect(line.sent.filter((m) => m.t === 'report' || m.t === 'pause')).toEqual([{ t: 'pause', seen_rev: 6 }])
})

test("the room's own pause after a long cut is no change: the play still counts", async () => {
  await start(playing(60_000))
  line.state = 'gone'
  driver.userPause()
  await wait(1000)
  await driver.userPlay()
  await wait(35_000)
  await back(paused(60_500, { rev: 6 }))
  expect(line.acts.map((m) => m.t)).toEqual(['seek', 'play'])
})

test('the host whose role went to a friend and came back has changed nothing of the film: the pause still counts', async () => {
  await start(playing(60_000), [me(), friend()])
  const seen = room
  line.state = 'gone'
  driver.userPause()
  await wait(8000)
  await back({ ...seen, rev: 7 }, [me(), friend()])
  expect(line.acts).toEqual([{ t: 'pause', seen_rev: 7 }])
})

test('a friend who paused and played on meanwhile has changed the film', async () => {
  await start(playing(60_000), [me(), friend()])
  line.state = 'gone'
  driver.userPause()
  await wait(8000)
  await back(playing(67_500, { rev: 7, changed_by: 'u2', changed_by_device: 'u2:d9' }), [me(), friend()])
  expect(line.acts).toEqual([])
})

test.each<[string, () => Room, () => Member[]]>([
  ['somebody else has changed the room', () => playing(20_000, { rev: 6, changed_by: 'u2', changed_by_device: 'u2:d9' }), () => [me(), friend()]],
  ['two changes of the film, and nobody can tell whose the first was', () => playing(66_000, { rev: 7 }), () => [me()]],
  ['the room does it already', () => paused(61_000, { rev: 6 }), () => [me()]],
  ['the title is another one', () => playing(1000, { item_id: 'm2' }), () => [me()]],
  ['the person may not control any more', () => playing(69_000, { host: 'u2', settings: { ...makeRoom().settings, control: 'host' } }), () => [me(), friend()]],
  ['the person watches on another device', () => playing(69_000), () => [me({ watching: false }), me({ id: 'u1:tv' })]],
])('a pause without a line is dropped: %s', async (_why, next, list) => {
  await start(playing(60_000), [me(), friend()])
  line.state = 'gone'
  driver.userPause()
  await wait(8000)
  await back(next(), list())
  expect(line.acts).toEqual([])
  const now = room
  if (now.phase === 'playing' && now.item_id === 'm1' && list()[0]!.watching) {
    await wait(12_000)
    expect(video.paused, 'the player follows the room again').toBe(false)
  }
  expect(line.acts).toEqual([])
})

test('a pause on a line that is dead but open stands, and goes again after the return', async () => {
  await start(playing(60_000))
  line.state = 'dead'
  driver.userPause()
  await wait(6000)
  expect(video.paused).toBe(true)
  await back(room)
  expect(line.acts).toEqual([{ t: 'pause', seen_rev: 5 }])
})

test('a second cut before the answer sends the pause again', async () => {
  await start(playing(60_000))
  line.state = 'gone'
  driver.userPause()
  await wait(3000)
  await back(room)
  expect(line.acts).toHaveLength(1)
  await back(room)
  expect(line.acts).toHaveLength(1)
  expect(video.paused).toBe(true)
})

test('a pause that the server had time to hear counts for two seconds, as before', async () => {
  await start(playing(60_000), [me(), friend()])
  driver.userPause()
  await wait(1900)
  expect(video.paused).toBe(true)
  await wait(6000)
  expect(video.paused).toBe(false)
  expect(line.acts).toHaveLength(1)
})

test('a seek without a line is not done and not kept', async () => {
  await start(playing(60_000))
  line.state = 'gone'
  driver.userSeek(300)
  expect(video.currentTime).toBeCloseTo(61, 0)
  await back(room)
  expect(line.acts).toEqual([])
})

test('a stream that opens anew before the room heard the pause opens at the place of the pause', async () => {
  await start(playing(60_000))
  line.state = 'gone'
  driver.userPause()
  await wait(1000)
  expect(driver.startsAt()).toBeCloseTo(61, 0)
})

test('a stream that opened again without a line is told after the return: alone the room then waits for it', async () => {
  await start(playing(60_000))
  line.state = 'gone'
  video.dispatchEvent(new Event('emptied'))
  video.readyState = 0
  await wait(1000)
  video.readyState = 4
  video.dispatchEvent(new Event('loadeddata'))
  await wait(1000)
  await back(room)
  expect(line.sent.filter((m) => m.t === 'restarting')).toHaveLength(1)
  await back(room)
  expect(line.sent.filter((m) => m.t === 'restarting')).toHaveLength(0)
})

test('a stream that opened again on a dead line is told after the return', async () => {
  await start(playing(60_000))
  line.state = 'dead'
  video.dispatchEvent(new Event('emptied'))
  video.readyState = 0
  await wait(1000)
  await back(room)
  expect(line.sent.filter((m) => m.t === 'restarting')).toHaveLength(1)
})

test('a stall that was said without a line is said again after the return', async () => {
  await start(playing(60_000))
  line.state = 'gone'
  video.readyState = 2
  await wait(2000)
  await back(room)
  await wait(1000)
  expect(line.sent.filter((m) => m.t === 'buffering')).toHaveLength(1)
})

test('a player that stands a moment before its end when the room ends plays the rest', async () => {
  await start(playing(598_000))
  await wait(500)
  video.pause()
  video.currentTime = 599.9
  state(makeRoom({ phase: 'ended', position_ms: 600_000, rev: 6 }))
  await wait(300)
  expect(video.ended).toBe(true)
  await wait(3000)
  expect(video.currentTime).toBe(600)
})
