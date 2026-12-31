// @vitest-environment node
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { SCHEMES } from '../scheme'
import { OPENING_COLORS } from './colors'
import { NAME_DOT, NAME_LETTERS } from './name'
import {
  CORE, GROUND, HIT, LEAVE, LOGO, playsOpening, PUFF, puffTrack, SHADE, SHIMMER, START, STILL_GROUND, STILL_LENGTH, STILL_LOGO, STROKE, unitFor,
  type Frame, type PageStart, type Track,
} from './script'

// Read from disk because vitest blanks imported CSS.
const read = (file: string) => readFileSync(new URL(file, import.meta.url), 'utf8')
const schemes = read('../tokens/schemes.css')
const nameIcon = read('../icons/KownipName.tsx')

/** A CSS timing function, solved by halving. */
function curve(ease: string | undefined, part: number): number {
  const [x1, y1, x2, y2] = ease === 'ease-out' ? [0, 0, 0.58, 1] : (ease?.match(/-?[\d.]+/g)?.map(Number) ?? [0, 0, 1, 1])
  const at = (a = 0, b = 0, s = 0) => 3 * (1 - s) ** 2 * s * a + 3 * (1 - s) * s * s * b + s ** 3
  let [low, high] = [0, 1]
  for (let i = 0; i < 40; i++) {
    const middle = (low + high) / 2
    if (at(x1, x2, middle) < part) low = middle
    else high = middle
  }
  return +at(y1, y2, (low + high) / 2).toFixed(9) // The halving leaves an error far below this.
}

/** What a browser shows of `track` at `time`, in ms of the script. */
function at(track: Track, key: Exclude<keyof Frame, 'at' | 'ease'>, time: number): number {
  const part = Math.min(1, Math.max(0, (time - track.from) / track.length))
  const eased = part === 0 || part === 1 ? part : curve(track.ease, part)
  const frames = track.frames.map((frame, i) => ({ ...frame, at: frame.at ?? i / (track.frames.length - 1) }))
  const usual = key === 'wide' || key === 'high' || key === 'opacity' ? 1 : 0
  if (eased >= 1) return frames.at(-1)![key] ?? usual
  const next = frames.findIndex((frame) => frame.at > eased)
  const [a, b] = [frames[next - 1]!, frames[next]!]
  const [from, to] = [a[key] ?? usual, b[key] ?? usual]
  return from + (to - from) * curve(a.ease, (eased - a.at) / (b.at - a.at))
}

describe('the opening, at the moments of its design', () => {
  it('paints the chevron in one stroke: the second arm starts when the first is whole', () => {
    const [first, second] = LOGO.strokes
    const drawn = (time: number) => [at(first!, 'x', time) / STROKE + 1, at(second!, 'x', time) / STROKE + 1]
    expect(drawn(START)).toEqual([0, -1])
    for (let time = 200; time <= 760; time += 10) {
      const [one, two] = drawn(time)
      if (two! > 0) expect(one).toBeCloseTo(1, 5)
      // The colour stands still while its window slides.
      expect(at(first!, 'x', time) + at(LOGO.back[0]!, 'x', time)).toBeCloseTo(0, 5)
    }
    expect(drawn(760)).toEqual([1, 1])
  })

  it('draws the line around the bar without a break, and it is gone when the glass is there', () => {
    const progress = (part: number, time: number) => {
      const track = LOGO.line[part]!
      const key = 'turn' in track.frames[0]! ? 'turn' : 'y'
      return 1 - at(track, key, time) / track.frames[0]![key]!
    }
    for (let time = 360; time <= 840; time += 10) {
      const parts = LOGO.line.map((_, i) => progress(i, time))
      parts.forEach((part, i) => { if (part > 0.001 && i) expect(parts[i - 1]).toBeCloseTo(1, 5) })
    }
    expect(LOGO.line.map((_, i) => progress(i, 840))).toEqual([1, 1, 1, 1, 1])
    expect([340, 360, 840, 1040].map((time) => at(LOGO.light, 'opacity', time))).toEqual([0, 1, 1, 0])
    expect(at(LOGO.glass, 'opacity', 700)).toBe(0)
    expect(at(LOGO.glass, 'opacity', 990)).toBe(1)
  })

  it('lets the chevron pull back, strike the glass at the hit and rest', () => {
    const x = (time: number) => at(LOGO.flight, 'x', time) + at(LOGO.recoil, 'x', time)
    expect(x(745)).toBeCloseTo(-62, 3)
    expect(x(1010)).toBeCloseTo(-94, 3)
    expect(x(HIT)).toBeCloseTo(8, 3)
    expect(Math.min(...[1120, 1150, 1180, 1200].map(x))).toBeLessThan(-4)
    expect(x(1650)).toBeCloseTo(0, 3)
  })

  it('squeezes the glass, brings the name out of it, and ends with everything in its place', () => {
    expect(Math.min(...[1100, 1110, 1120, 1130, 1140].map((time) => at(LOGO.bar, 'wide', time)))).toBeLessThan(0.75)
    expect(at(LOGO.name, 'x', 1112)).toBe(-236)
    for (const track of [LOGO.bar, LOGO.jolt]) {
      expect(['x', 'wide', 'high'].map((key) => at(track, key as 'x', LEAVE))).toEqual([0, 1, 1])
    }
    expect([LOGO.name, LOGO.lockup].map((track) => at(track, 'x', LEAVE))).toEqual([0, 0])
    expect(at(LOGO.sheen, 'y', LEAVE)).toBe(100)
  })

  it('opens the light at the hit only, and the backdrop is whole at the end', () => {
    for (const light of [puffTrack(PUFF), puffTrack(CORE, PUFF)]) {
      expect(at(light, 'opacity', HIT)).toBe(0)
      expect(Math.max(...[1120, 1140, 1160, 1200].map((time) => at(light, 'opacity', time)))).toBeGreaterThan(0.6)
      expect(at(light, 'opacity', 4000)).toBe(0)
      expect(Math.max(...light.frames.map((frame) => frame.wide!))).toBeLessThanOrEqual(1)
    }
    expect(at(GROUND, 'opacity', 1310)).toBe(0)
    expect(at(GROUND, 'opacity', 2540)).toBe(1)
    expect([1170, 1390, 2200, 2990].map((time) => at(SHADE, 'opacity', time))).toEqual([0, 1, 1, 0])
  })

  it('runs the light down the glass again about every 1.5 s', () => {
    expect(SHIMMER.length).toBe(1500)
    expect(at(SHIMMER, 'y', LEAVE)).toBe(-60)
    expect(at(SHIMMER, 'y', LEAVE + 700)).toBe(100)
  })

  it('moves nothing with reduced motion, and is whole before it may go', () => {
    for (const track of [STILL_LOGO, STILL_GROUND]) {
      expect(track.frames.map((frame) => Object.keys(frame))).toEqual([['opacity'], ['opacity']])
      expect(track.from + track.length).toBeLessThanOrEqual(START + STILL_LENGTH)
    }
  })

  it('is as wide as a phone and not much larger on a wide window', () => {
    expect([375, 390, 520, 3440].map((width) => +unitFor(width).toFixed(3))).toEqual([1, 1.04, 1.387, 1.387])
  })
})

describe('when it plays', () => {
  const fresh: PageStart = { hash: '', search: '', remembered: null, reload: false, automated: false }
  it.each(['', '#', '#/', '#/login'])('plays in a fresh tab at %j', (hash) => {
    expect(playsOpening({ ...fresh, hash })).toBe(true)
  })
  it.each(['#/title/1', '#/watch/1', '#/watch-party/ABCD', '#/login/code/1234', '#/login?next=%2Ftitle%2F1', '#/device/1234', '#/admin/setup', '#/authorize/1'])('does not play at %s', (hash) => {
    expect(playsOpening({ ...fresh, hash })).toBe(false)
  })
  it('plays once for a tab, not at a reload, and not for a page with a query', () => {
    expect(playsOpening({ ...fresh, remembered: 'seen' })).toBe(false)
    expect(playsOpening({ ...fresh, reload: true })).toBe(false)
    expect(playsOpening({ ...fresh, search: '?code=1' })).toBe(false)
  })
  it('a browser test sees it only when it asks', () => {
    expect(playsOpening({ ...fresh, automated: true })).toBe(false)
    expect(playsOpening({ ...fresh, automated: true, remembered: 'play' })).toBe(true)
    expect(playsOpening({ ...fresh, automated: true, remembered: 'play', hash: '#/title/1' })).toBe(false)
  })
})

describe('what it copies, because it is there before the app', () => {
  it.each(SCHEMES.map(({ id }) => id))('has the colours of %s from the tokens', (id) => {
    const block = schemes.split('}').find((part) => part.includes(`[data-swatch="${id}"]`)) ?? ''
    const token = (name: string) => new RegExp(`--${name}: ([^;]+);`).exec(block)?.[1]
    expect(OPENING_COLORS[id].logo).toEqual([1, 2, 3].map((n) => token(`logo-${n}`)))
    expect(OPENING_COLORS[id].backdrop).toEqual([1, 2, 3].map((n) => token(`backdrop-${n}`)))
  })
  it('has the outlines of the name from the logo', () => {
    const paths = [...nameIcon.matchAll(/<path d="([^"]+)" fill=("currentColor"|\{)/g)]
    expect(paths.filter(([, , fill]) => fill !== '{').map(([, d]) => d).join('')).toBe(NAME_LETTERS)
    expect(paths.filter(([, , fill]) => fill === '{').map(([, d]) => d).join('')).toBe(NAME_DOT)
  })
})
