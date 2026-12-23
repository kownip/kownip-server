import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, render } from '@testing-library/react'
import PgsLayer from './PgsLayer'
import type { SubtitleSegments } from './feed'
import { readSets, set, sup } from './supFixture'

// libpgs 0.9.0 as it is: it draws only when the index changes, and a load does not reset the index drawn last
// (pgsRendererImpl.ts). A load ends when the test lets it.
const pgs = vi.hoisted(() => ({
  shown: undefined as number | undefined, draws: 0, loads: [] as number[], hold: false, refuse: false, let: [] as (() => void)[], disposed: 0,
}))
vi.mock('libpgs', () => ({
  PgsRenderer: class {
    sets: { ticks: number; picture?: number }[] = []
    last = 0
    async loadFromBuffer(buffer: ArrayBuffer) {
      pgs.loads.push(buffer.byteLength)
      if (pgs.hold) await new Promise<void>((resolve) => pgs.let.push(resolve))
      if (pgs.refuse) throw new Error('Unsupported segment type')
      this.sets = readSets(buffer)
    }
    renderAtTimestamp(t: number) {
      const ticks = t * 90_000
      let index = -1
      if (this.sets.length && ticks < this.sets.at(-1)!.ticks) for (const s of this.sets) { if (s.ticks > ticks) break; index++ }
      if (index === this.last) return
      this.last = index
      pgs.draws++
      pgs.shown = this.sets[index]?.picture
    }
    dispose() { pgs.disposed++ }
  },
}))

let n = 0
const track = (): SubtitleSegments => { n++; return { playlist_url: `/p${n}/index-t3.m3u8`, segment_url: `/p${n}/seg-{index}-t3.sup`, lookback_ms: 30000 } }
const LENGTH = 10
const COUNT = 200
const PLAYLIST = `#EXTM3U\n${Array.from({ length: COUNT }, (_, i) => `#EXTINF:${LENGTH},\nseg-${i}-t3.sup\n`).join('')}#EXT-X-ENDLIST\n`

type Answer = Uint8Array | Response | number | 'away'
/** The server: what it answers for a segment now (`undefined`: no pictures), and the segments asked for. */
function serve(answer: (index: number) => Answer | Promise<Answer> | undefined, playlist = 200) {
  const asked: number[] = []
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
    const url = String(input)
    if (url.endsWith('.m3u8')) return new Response(PLAYLIST, { status: playlist })
    const index = Number(/seg-(\d+)/.exec(url)![1])
    asked.push(index)
    const a = await Promise.race([answer(index), new Promise<never>((_, reject) => init!.signal!.addEventListener('abort', () => reject(init!.signal!.reason)))])
    if (a === 'away') throw new TypeError('Failed to fetch')
    if (a instanceof Response) return a
    return typeof a === 'number' ? new Response('no', { status: a }) : new Response((a ?? new Uint8Array()) as BodyInit)
  })
  return asked
}
function video(at = 0, ready = 4) {
  const el = document.createElement('video')
  const state = { at, ready, seeking: false }
  Object.defineProperties(el, {
    currentTime: { get: () => state.at },
    readyState: { get: () => state.ready },
    seeking: { get: () => state.seeking },
    requestVideoFrameCallback: { value: () => 1 },
    cancelVideoFrameCallback: { value: () => {} },
  })
  document.body.append(el)
  const wait = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms) })
  return {
    ref: { current: el }, el, state, wait,
    to: async (t: number) => { state.at = t; el.dispatchEvent(new Event('timeupdate')); await wait() },
    fire: async (name: string) => { el.dispatchEvent(new Event(name)); await wait() },
  }
}
async function mount(v: ReturnType<typeof video>, segments = track()) {
  const onFail = vi.fn()
  const view = render(<PgsLayer video={v.ref} segments={segments} onFail={onFail} />)
  await v.wait()
  return { onFail, ...view }
}

beforeEach(() => {
  vi.useFakeTimers()
  Object.assign(pgs, { shown: undefined, draws: 0, loads: [], hold: false, refuse: false, let: [], disposed: 0 })
})
afterEach(() => { cleanup(); vi.useRealTimers(); vi.restoreAllMocks(); document.body.replaceChildren() })

test('shows the picture of the moment, at the start, over a segment border, and after a seek back', async () => {
  serve((i) => i === 0 ? sup(set(3, 1), set(8, 2)) : i === 1 ? sup(set(12), set(15, 3)) : undefined)
  const v = video(4)
  await mount(v)
  expect(pgs.shown).toBe(1)
  await v.to(11)
  expect(pgs.shown).toBe(2)
  await v.to(13)
  expect(pgs.shown).toBeUndefined()
  await v.to(16)
  expect(pgs.shown).toBe(3)
  await v.to(4)
  expect(pgs.shown).toBe(1)
})

// The segment under the playhead comes late: until then the screen is cleared at its border, by a blank that has the index its
// first picture gets.
async function lateSegment() {
  let late: Answer = 503
  serve((i) => (i === 0 ? sup(set(3, 1)) : i === 1 ? late : undefined))
  const v = video(11)
  await mount(v)
  expect(pgs.shown).toBeUndefined()
  expect(pgs.draws).toBeGreaterThan(0)
  late = sup(set(10.5, 8))
  return v
}

test('draws again after a load that puts another picture at the index drawn last', async () => {
  const v = await lateSegment()
  await v.wait(2000)
  expect(pgs.shown).toBe(8)
})

test('draws again when a seek during the load goes to the index drawn last', async () => {
  const v = await lateSegment()
  pgs.hold = true
  await v.wait(2000)
  expect(pgs.let).toHaveLength(1)
  await v.to(4)
  pgs.hold = false
  pgs.let.splice(0).forEach((go) => go())
  await v.wait()
  expect(pgs.shown).toBe(1)
})

test('segments that arrive during a load share the next one', async () => {
  serve((i) => sup(set(i * LENGTH + 1, i + 1)))
  const v = video(65)
  pgs.hold = true
  await mount(v)
  expect(pgs.loads).toHaveLength(1)
  pgs.hold = false
  pgs.let.splice(0).forEach((go) => go())
  await v.wait()
  expect(pgs.loads.length).toBeLessThanOrEqual(3)
  expect(pgs.shown).toBe(7)
})

test('holds only the segments near the playhead, and asks again after a seek back', async () => {
  const size = set(0, 1).length
  const asked = serve((i) => sup(set(i * LENGTH + 1, i + 1)))
  const v = video(0)
  await mount(v)
  for (let t = 0; t <= 600; t += 5) await v.to(t)
  expect(pgs.shown).toBe(60)
  expect(pgs.loads.at(-1)! / size).toBeLessThan(15)
  const before = asked.filter((i) => i === 0).length
  await v.to(2)
  expect(asked.filter((i) => i === 0)).toHaveLength(before + 1)
  expect(pgs.shown).toBe(1)
})

test('twenty minutes without a picture is not a failure', async () => {
  serve((i) => (i === 113 ? sup(set(1135, 5)) : undefined))
  const v = video(0)
  const { onFail } = await mount(v)
  for (let t = 0; t <= 1136; t += 8) await v.to(t)
  expect(onFail).not.toHaveBeenCalled()
  expect(pgs.shown).toBe(5)
})

test('waits for the video: nothing is asked before its first picture, nor during a seek', async () => {
  const asked = serve(() => undefined)
  const v = video(0, 1)
  await mount(v)
  await v.fire('loadeddata')
  expect(globalThis.fetch).not.toHaveBeenCalled()
  v.state.ready = 4
  await v.fire('canplay')
  expect(asked).toEqual([0, 1, 2])
  Object.assign(v.state, { seeking: true, ready: 1, at: 1000 })
  await v.fire('seeking')
  expect(asked).toHaveLength(3)
  Object.assign(v.state, { seeking: false, ready: 4 })
  await v.fire('canplay')
  expect(asked.slice(3, 6)).toEqual([100, 101, 102])
})

test('a busy server and a network that is away are waited out, for as long as it takes', async () => {
  let answer: Answer = 503
  serve((i) => (i === 0 ? answer : undefined))
  const v = video(4)
  const { onFail } = await mount(v)
  await v.wait(60_000)
  answer = 'away'
  await v.wait(60_000)
  expect(onFail).not.toHaveBeenCalled()
  answer = sup(set(3, 1))
  await v.wait(2000)
  expect(pgs.shown).toBe(1)
})

test('a busy server says when to ask again', async () => {
  const asked = serve((i) => (i === 0 ? new Response('busy', { status: 503, headers: { 'Retry-After': '5' } }) : undefined))
  const v = video(4)
  await mount(v)
  const first = () => asked.filter((i) => i === 0).length
  await v.wait(4900)
  expect(first()).toBe(1)
  await v.wait(200)
  expect(first()).toBe(2)
})

test('a seek does not wait for the segments of the old place', async () => {
  serve((i) => (i < 10 ? new Promise<Answer>(() => {}) : i === 100 ? sup(set(1003, 7)) : undefined))
  const v = video(4)
  await mount(v)
  await v.to(1004)
  expect(pgs.shown).toBe(7)
})

test.each([413, 500, 404])('one segment that answers %i costs only its own pictures', async (status) => {
  serve((i) => (i === 1 ? status : sup(set(i * LENGTH + 1, i + 1))))
  const v = video(5)
  const { onFail } = await mount(v)
  expect(pgs.shown).toBe(1)
  await v.to(15)
  expect(pgs.shown).toBeUndefined()
  await v.to(25)
  expect(pgs.shown).toBe(3)
  expect(onFail).not.toHaveBeenCalled()
})

test('segments that are all too large do not fail the track', async () => {
  serve(() => 413)
  const v = video(5)
  const { onFail } = await mount(v)
  for (let t = 5; t < 100; t += 5) await v.to(t)
  expect(onFail).not.toHaveBeenCalled()
})

test('a track that cannot be read fails once: no playlist, no segment, or bytes that never come', async () => {
  serve(() => undefined, 404)
  const none = await mount(video(5))
  expect(none.onFail.mock.calls).toEqual([['broken']])
  vi.restoreAllMocks()
  serve(() => 500)
  const bad = await mount(video(5))
  expect(bad.onFail.mock.calls).toEqual([['broken']])
  vi.restoreAllMocks()
  serve(() => 502)
  const v = video(5)
  const gone = await mount(v)
  expect(gone.onFail).not.toHaveBeenCalled()
  await v.wait(20_000)
  expect(gone.onFail).not.toHaveBeenCalled()
  await v.wait(20_000)
  expect(gone.onFail.mock.calls).toEqual([['broken']])
})

test('a refused link is not a bad track', async () => {
  serve(() => 403)
  const { onFail } = await mount(video(5))
  expect(onFail.mock.calls).toEqual([['refused']])
})

test('a document that libpgs cannot read is a failure', async () => {
  serve(() => sup(set(1, 1)))
  pgs.refuse = true
  const { onFail } = await mount(video(5))
  expect(onFail.mock.calls).toEqual([['broken']])
})

test('leaves nothing behind', async () => {
  serve(() => new Promise<Answer>(() => {}))
  const v = video(5)
  const { unmount } = await mount(v)
  expect(v.el.nextElementSibling).toHaveClass('pl-pgs')
  const signals = vi.mocked(globalThis.fetch).mock.calls.slice(1).map(([, init]) => init!.signal!)
  unmount()
  expect(signals.length).toBeGreaterThan(0)
  expect(signals.every((s) => s.aborted)).toBe(true)
  expect(document.querySelector('.pl-pgs')).toBeNull()
  expect(pgs.disposed).toBe(1)
})
