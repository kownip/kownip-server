import { afterEach, expect, test, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import { readStored } from '@kow/shared'
import { blurHeight, canvasScale, pictureIn, samePanes, sizeOf, unturned } from './geometry'
import { BALANCED, PLAYER_GLASS, PRESETS, REFERENCE, glassParams, plainLook, presetOf, setPlayerGlass } from './settings'
import { Pace, anotherFilm, glassLimit, retryGlass, setGlassLimit } from './support'
import { videoSource } from './sources'

afterEach(() => { localStorage.clear(); vi.useRealTimers(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

const store = (value: unknown) => { localStorage.setItem(PLAYER_GLASS.key, JSON.stringify(value)); window.dispatchEvent(new StorageEvent('storage', { key: PLAYER_GLASS.key })) }

test('settings: on and Balanced at first, and a wrong field gets its default without the loss of the others', () => {
  expect(readStored(PLAYER_GLASS)).toEqual({ on: true, ...BALANCED })
  store({ on: false, blur: 10, light: 400, shadow: 'much' })
  expect(readStored(PLAYER_GLASS)).toEqual({ ...BALANCED, on: false, blur: 10 })
})

test('settings: a preset sets each value and leaves the switch', () => {
  setPlayerGlass({ on: false })
  for (const { name, look } of PRESETS) {
    setPlayerGlass(look)
    expect(presetOf(readStored(PLAYER_GLASS))).toBe(name)
    expect(readStored(PLAYER_GLASS).on).toBe(false)
  }
  setPlayerGlass({ blur: 35 })
  expect(presetOf(readStored(PLAYER_GLASS))).toBeUndefined()
})

test('params: a transparency of 80 and 50 for the others is the look of the library, and Balanced is clearer', () => {
  const p = glassParams({ transparency: 80, blur: 50, bending: 50, light: 50, shadow: 50 })
  expect(p).toMatchObject({ bend: 1, light: 1, shadow: 0.25 })
  expect(p.tint).toBeCloseTo(0.2)
  expect(p.sigma * REFERENCE).toBeCloseTo(2.1 ** 2)
  const [clear, balanced, frosted] = ['Clear', 'Balanced', 'Frosted'].map((name) => glassParams(PRESETS.find((preset) => preset.name === name)!.look))
  for (const field of ['tint', 'sigma', 'cover'] as const) {
    expect(balanced![field]).toBeLessThan(p[field])
    expect(balanced![field]).toBeGreaterThan(clear![field])
    expect(balanced![field]).toBeLessThan(frosted![field])
  }
})

test('params: more transparency gives less tint and less dark under the icon, with no jump', () => {
  const at = (transparency: number) => glassParams({ ...BALANCED, transparency })
  for (let t = 5; t <= 100; t += 5) {
    expect(at(t).tint).toBeLessThan(at(t - 5).tint)
    expect(at(t).cover).toBeLessThan(at(t - 5).cover)
    expect(at(t - 5).cover - at(t).cover).toBeLessThan(0.08)
  }
  expect(at(100)).toMatchObject({ tint: 0, cover: 0.35 })
})

test('the plain buttons do not change at the default, and follow the transparency in both directions', () => {
  expect(plainLook(BALANCED)).toEqual({ scrim: 1, veil: 0 })
  expect(plainLook({ ...BALANCED, transparency: 100 })).toEqual({ scrim: 0.35, veil: 0 })
  expect(plainLook({ ...BALANCED, transparency: 0 })).toEqual({ scrim: 1, veil: 0.9 })
})

test('geometry: the picture in its box, with bars at the sides, and above and below', () => {
  expect(pictureIn({ x: 0, y: 0, w: 3440, h: 1440 }, 1920, 1080)).toEqual({ x: 440, y: 0, w: 2560, h: 1440 })
  expect(pictureIn({ x: 10, y: 0, w: 390, h: 844 }, 1920, 1080)).toEqual({ x: 10, y: 312.3125, w: 390, h: 219.375 })
  expect(pictureIn({ x: 1, y: 2, w: 3, h: 4 }, 0, 0)).toEqual({ x: 1, y: 2, w: 3, h: 4 })
  expect(sizeOf({ x: 0, y: 0, w: 1400, h: 788 })).toBeCloseTo(REFERENCE, 0)
})

test('geometry: a turned button has its own size, not the size of the box around it', () => {
  const rect = { x: 0, y: 0, w: 100, h: 100 }
  expect(unturned(rect, 'none')).toBe(rect)
  expect(unturned(rect, 'matrix(0.9, 0, 0, 0.9, 0, 0)')).toBe(rect)
  const { w, x } = unturned(rect, `matrix(${Math.SQRT1_2}, ${Math.SQRT1_2}, ${-Math.SQRT1_2}, ${Math.SQRT1_2}, 0, 0)`)
  expect(w).toBeCloseTo(100 / Math.SQRT2)
  expect(x + w / 2).toBeCloseTo(50)
})

test('geometry: the canvas has the pixels of the screen, and never more than a 4K canvas', () => {
  expect(canvasScale(1400, 788, 2)).toBe(2)
  const k = canvasScale(3440, 1440, 3)
  expect(3440 * k * 1440 * k).toBeCloseTo(3840 * 2160, -1)
})

test('geometry: a stronger blur reads a smaller picture, never larger than the video', () => {
  expect(blurHeight(788, 4.2, 1080)).toBe(563)
  expect(blurHeight(788, 14, 1080)).toBeLessThan(200)
  expect(blurHeight(788, 0, 2160)).toBe(900)
  expect(blurHeight(788, 1, 360)).toBe(360)
  expect(samePanes([{ x: 0, y: 0, w: 1, h: 1, alpha: 1 }], [{ x: 0, y: 0, w: 1, h: 1, alpha: 0.9 }])).toBe(false)
})

test('pace: one slow drawing is no reason to stop, more than half of the last 24 is', () => {
  const pace = new Pace()
  for (let i = 0; i < 100; i++) expect(pace.drew('cpu', i % 3 ? 1 : 40)).toBe(false)
  let slow = 0
  while (!pace.drew('gpu', 12)) { pace.drew('cpu', 0.2); slow++ }
  expect(slow).toBe(23)
})

/** Counts of one steady stretch: each step is [frames, lost, with the glass]. */
const steady = (...steps: [number, number, boolean][]) => {
  const pace = new Pace()
  let total = 0, dropped = 0
  const steady = { total, dropped }
  pace.counted({ total, dropped, steady }, false)
  return steps.map(([frames, lost, glass]) => pace.counted({ total: total += frames, dropped: dropped += lost, steady }, glass))
}

test('pace: only frames that the video loses more than without the glass count, in two windows after each other', () => {
  expect(steady([100, 0, false], [48, 4, true], [48, 9, true], [48, 9, true])).toEqual([false, false, false, true]) // 10% is still allowed
  expect(steady([100, 30, false], [48, 16, true], [48, 16, true], [48, 16, true])).not.toContain(true) // a video that is too heavy by itself
  expect(steady([100, 0, false], [48, 20, true], [48, 0, true], [48, 20, true], [48, 0, true])).not.toContain(true) // something else was busy
})

test('pace: a device that is too slow is caught in the second window, about 4 seconds of film', () => {
  // The glass costs a third of the frames, also when the controls hide between the two windows.
  expect(steady([240, 1, false], [48, 16, true], [48, 16, true]).at(-1)).toBe(true)
  expect(steady([240, 1, false], [48, 16, true], [72, 0, false], [24, 8, true], [24, 8, true]).at(-1)).toBe(true)
})

test('pace: without a count of the bare video there is no verdict, and another video or stream starts again', () => {
  expect(steady([48, 40, true], [48, 40, true], [48, 40, true])).not.toContain(true)
  for (const next of [{ total: 3, dropped: 0, kind: 'a' }, { total: 200, dropped: 0, kind: 'b' }]) {
    const pace = new Pace(), steady = { total: 0, dropped: 0 }
    pace.counted({ total: 0, dropped: 0, steady, kind: 'a' }, false)
    pace.counted({ total: 100, dropped: 0, steady, kind: 'a' }, false)
    pace.counted({ ...next, steady }, true)
    for (let i = 1; i < 5; i++) expect(pace.counted({ total: next.total + i * 48, dropped: i * 40, steady, kind: next.kind }, true)).toBe(false)
  }
})

test('pace: only the frames since the play became steady count', () => {
  const pace = new Pace()
  pace.counted({ total: 0, dropped: 0 }, false) // the film starts
  // The controls hid before the film was steady: what it loses without the glass is known all the same.
  pace.counted({ total: 150, dropped: 30, steady: { total: 100, dropped: 30 } }, false)
  const lossy = (i: number) => pace.counted({ total: 150 + i * 48, dropped: 30 + i * 16, steady: { total: 100, dropped: 30 } }, true)
  expect([lossy(1), lossy(2)]).toEqual([false, true])
})

test('limit: the first "too slow" ends with the film, the second one stays, and the switch starts again', () => {
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ getExtension: () => null } as never)
  retryGlass()
  expect(glassLimit()).toBeNull()
  setGlassLimit('slow')
  expect(glassLimit()).toBe('slow')
  anotherFilm()
  expect(glassLimit()).toBeNull()
  setGlassLimit('slow')
  anotherFilm()
  expect(glassLimit()).toBe('slow')
  retryGlass()
  setGlassLimit('slow')
  anotherFilm()
  expect(glassLimit()).toBeNull()
  setGlassLimit('unsupported')
  anotherFilm()
  expect(glassLimit()).toBe('unsupported')
})

/** A video whose time and frame callbacks the test gives. */
function film() {
  const v = document.createElement('video')
  const state = { currentTime: 0, paused: false, seeking: false, readyState: 4, total: undefined as number | undefined, dropped: 0, asked: [] as (() => void)[] }
  for (const name of ['currentTime', 'paused', 'seeking', 'readyState'] as const) Object.defineProperty(v, name, { get: () => state[name] })
  Object.assign(v, { getVideoPlaybackQuality: () => (state.total === undefined ? undefined : { totalVideoFrames: state.total, droppedVideoFrames: state.dropped }) })
  Object.assign(HTMLVideoElement.prototype, {
    requestVideoFrameCallback: (fn: () => void) => state.asked.push(fn),
    cancelVideoFrameCallback: (id: number) => { state.asked[id - 1] = () => {} },
  })
  return { v, state, frame: () => { state.currentTime += 0.04; state.asked.at(-1)!() } }
}
afterEach(() => { for (const name of ['requestVideoFrameCallback', 'cancelVideoFrameCallback']) delete (HTMLVideoElement.prototype as unknown as Record<string, unknown>)[name] })

test('source: one call for each video frame, and none after the end', () => {
  vi.useFakeTimers()
  const { v, frame, state } = film()
  const fresh = vi.fn()
  const end = videoSource(v).watch(fresh)
  frame(); frame()
  expect(fresh).toHaveBeenCalledTimes(2)
  end()
  state.asked.forEach((fn) => fn())
  v.dispatchEvent(new Event('seeked'))
  vi.advanceTimersByTime(5000)
  expect(fresh).toHaveBeenCalledTimes(2)
})

test('source: a browser that loses the frame request is asked on each screen frame while the film plays', () => {
  vi.useFakeTimers()
  const { v, state } = film()
  const fresh = vi.fn()
  const end = videoSource(v).watch(fresh)
  state.currentTime = 1 // the film moves on, and no frame comes
  vi.advanceTimersByTime(1000)
  for (let i = 0; i < 5; i++) { state.currentTime += 0.04; vi.advanceTimersToNextFrame() }
  expect(fresh).toHaveBeenCalledTimes(5)
  vi.advanceTimersToNextFrame() // the same time: the same frame
  expect(fresh).toHaveBeenCalledTimes(5)
  end()
})

test('source: it goes back to the frame callbacks as soon as one comes', () => {
  vi.useFakeTimers()
  const { v, state, frame } = film()
  const fresh = vi.fn()
  const end = videoSource(v).watch(fresh)
  for (let s = 0; s < 3; s++) for (let i = 0; i < 63; i++) { state.currentTime += 0.016; vi.advanceTimersToNextFrame() }
  expect(fresh.mock.calls.length).toBeGreaterThan(110) // two seconds of looking, after the one that proved the loss
  frame()
  fresh.mockClear()
  for (let i = 0; i < 40; i++) { state.currentTime += 0.016; vi.advanceTimersToNextFrame() }
  expect(fresh).not.toHaveBeenCalled()
  frame()
  expect(fresh).toHaveBeenCalledTimes(1)
  end()
})

test('source: a jump that loads for 8 seconds, and sound without new pictures, are not a lost request', () => {
  vi.useFakeTimers()
  const { v, state, frame } = film()
  const fresh = vi.fn()
  const end = videoSource(v).watch(fresh)
  Object.assign(state, { currentTime: 800, seeking: true, readyState: 1 })
  vi.advanceTimersByTime(8000)
  Object.assign(state, { seeking: false, readyState: 4 })
  v.dispatchEvent(new Event('seeked'))
  fresh.mockClear()
  Object.assign(state, { total: 297 })
  frame() // the count is known from here on
  fresh.mockClear()
  for (let i = 0; i < 150; i++) { state.currentTime += 0.016; vi.advanceTimersToNextFrame() }
  expect(fresh).not.toHaveBeenCalled()
  end()
})

test('source and pace: stops of a slow network give no verdict, and a device that is too slow gets one after them', () => {
  vi.useFakeTimers()
  const { v, state } = film()
  state.total = 0
  const source = videoSource(v), pace = new Pace()
  source.follow!(() => {})
  /** Plays for `s` seconds, counted each 2 seconds as the engine does. `lose`: of each 6 frames. True: a verdict. */
  const play = (s: number, glass: boolean, lose = 0) => {
    let slow = false
    for (let t = 0; t < s * 4; t++) {
      state.currentTime += 0.25
      state.total! += 6
      state.dropped += lose
      vi.advanceTimersByTime(250)
      v.dispatchEvent(new Event('timeupdate'))
      if (t % 8 === 7) slow = pace.counted(source.frames!()!, glass) || slow
    }
    return slow
  }
  play(20, false)
  // Measured at 2.5 Mbit/s: 4 seconds of film, a stop of 4 seconds, and 42 of the 46 frames that then come at once are too late. The same
  // stops lose the same frames with the glass off.
  for (let stop = 0; stop < 8; stop++) {
    expect(play(4, true)).toBe(false)
    state.readyState = 2
    v.dispatchEvent(new Event('waiting'))
    vi.advanceTimersByTime(4000)
    state.total! += 46
    state.dropped += 42
    expect(pace.counted(source.frames!()!, true)).toBe(false)
    state.readyState = 4
    expect(pace.counted(source.frames!()!, true)).toBe(false) // the frames are lost before the browser says `playing`
    v.dispatchEvent(new Event('playing'))
  }
  expect(play(10, true)).toBe(false)
  expect(play(6, true, 2)).toBe(true)
})

test('source: the play is steady 3 seconds after a break, and not while it waits, jumps or lacks pictures, or the page is hidden', () => {
  vi.useFakeTimers()
  const { v, state } = film()
  state.total = 0
  const source = videoSource(v)
  const run = () => source.frames!()!.steady
  /** Plays on for `ms`, with 24 new pictures a second or none. */
  const play = (ms: number, pictures = true) => {
    for (let t = 0; t < ms; t += 250) {
      state.currentTime += 0.25
      if (pictures) state.total! += 6
      vi.advanceTimersByTime(250)
      v.dispatchEvent(new Event('timeupdate'))
    }
  }
  expect(run()).toBeUndefined() // nobody follows it
  const changed = vi.fn()
  const end = source.follow!(changed)
  play(2500)
  expect(run()).toBeUndefined()
  play(500)
  const first = run()
  expect(first).toBeDefined()
  play(5000)
  expect(run()).toBe(first)
  for (const type of ['waiting', 'seeking', 'seeked', 'playing', 'resize', 'ratechange', 'loadstart']) {
    const before = run()
    v.dispatchEvent(new Event(type))
    expect(run(), type).toBeUndefined()
    play(3250)
    expect(run(), type).toBeDefined()
    expect(run(), type).not.toBe(before)
  }
  expect(changed).toHaveBeenCalledTimes(1)
  for (const away of [{ readyState: 2 }, { seeking: true }, { paused: true }]) {
    const back = { readyState: 4, seeking: false, paused: false }
    Object.assign(state, away)
    expect(run()).toBeUndefined()
    Object.assign(state, back)
  }
  play(500, false)
  expect(run()).toBeUndefined()
  play(3500)
  expect(run()).toBeDefined()
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
  expect(run()).toBeUndefined()
  hidden.mockReturnValue(false)
  document.dispatchEvent(new Event('visibilitychange'))
  expect(run()).toBeUndefined()
  end()
})

test('source: a seek in a paused film is read at once and once more, then nothing runs', () => {
  vi.useFakeTimers()
  const { v, state } = film()
  state.paused = true
  const fresh = vi.fn()
  const end = videoSource(v).watch(fresh)
  v.dispatchEvent(new Event('seeked'))
  expect(fresh).toHaveBeenCalledTimes(1)
  vi.advanceTimersByTime(250)
  expect(fresh).toHaveBeenCalledTimes(2)
  expect(vi.getTimerCount()).toBe(0)
  end()
})

test('the buttons drop all of their own paint under the glass, the scrim of the sampler too', () => {
  const css = readFileSync('src/player/glass/glass.css', 'utf8')
  const rule = /\[data-glass\] \.pl-btn\[data-material="control"\] \{([^}]*)\}/.exec(css)![1]!
  // The sampler writes --pl-scrim on each button itself, so only its factor can turn it off from here.
  for (const off of ['--mat-control-fill: transparent', '--mat-control-blur: none', '--mat-control-line: transparent', '--mat-control-edge: transparent', '--pl-scrim-share: 0', '--pl-veil: 0']) expect(rule).toContain(off)
})
