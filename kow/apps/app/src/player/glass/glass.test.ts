import { afterEach, expect, test, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import { readStored } from '@kow/shared'
import { blurHeight, canvasScale, pictureIn, samePanes, sizeOf, unturned } from './geometry'
import { BALANCED, PLAYER_GLASS, PRESETS, REFERENCE, glassParams, plainLook, presetOf, setPlayerGlass } from './settings'
import { Pace } from './support'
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

test('pace: only frames that the video loses more than without the glass count', () => {
  const run = (bare: number, glazed: number) => {
    const pace = new Pace()
    pace.counted({ total: 0, dropped: 0 }, false)
    pace.counted({ total: 100, dropped: bare }, false)
    return pace.counted({ total: 200, dropped: bare + glazed }, true)
  }
  expect(run(0, 5)).toBe(false)
  expect(run(0, 20)).toBe(true)
  expect(run(30, 30)).toBe(false) // a video that is too heavy by itself
})

test('pace: without a count of the bare video there is no verdict, and a new video starts again', () => {
  const pace = new Pace()
  pace.counted({ total: 0, dropped: 0 }, true)
  expect(pace.counted({ total: 100, dropped: 90 }, true)).toBe(false)
  expect(pace.counted({ total: 3, dropped: 3 }, true)).toBe(false)
})

/** A video whose time and frame callbacks the test gives. */
function film() {
  const v = document.createElement('video')
  const state = { currentTime: 0, paused: false, asked: [] as (() => void)[] }
  Object.defineProperties(v, { currentTime: { get: () => state.currentTime }, paused: { get: () => state.paused } })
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
