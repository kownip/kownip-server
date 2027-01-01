import { afterEach, expect, test } from 'vitest'
import { cleanup, renderHook } from '@testing-library/react'
import { useGlow, type Glow } from '@kow/shared'
import { glowOf } from './titleGlow'

afterEach(cleanup)

type Rgb = [number, number, number]
/** Pixels in these colours, `n` of each. */
const picture = (...parts: [Rgb, number][]) => new Uint8ClampedArray(parts.flatMap(([rgb, n]) => Array.from({ length: n }, () => [...rgb, 255]).flat()))
const rgb = (css: string) => css.match(/[\d.]+/g)!.slice(0, 3).map(Number) as Rgb

test('the strongest color of the picture is at the bottom, the next on the right, the third at the top left', () => {
  const [top, right, bottom] = glowOf(picture([[20, 40, 120], 60], [[140, 30, 20], 30], [[20, 90, 30], 20])).map(rgb) as [Rgb, Rgb, Rgb]
  expect(Math.max(...bottom)).toBe(bottom[2])
  expect(Math.max(...right)).toBe(right[0])
  expect(Math.max(...top)).toBe(top[1])
})

test('a picture with one color gives that color to the whole glow, and a grey picture gives grey', () => {
  const blue = glowOf(picture([[20, 40, 120], 50], [[200, 200, 200], 50])).map(rgb)
  expect(new Set(blue.map(String)).size).toBe(1)
  for (const [r, g, b] of glowOf(picture([[10, 10, 10], 50], [[240, 240, 240], 50])).map(rgb)) expect([g, b]).toEqual([r, r])
})

test('a bright picture gives no glow lighter than the palettes, so the text keeps its contrast', () => {
  const linear = (c: number) => ((c / 255 + 0.055) / 1.055) ** 2.4
  const luminance = ([r, g, b]: Rgb) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
  const moss: Rgb = [110, 170, 70] // the strongest field of the default palette (tokens/schemes.css)
  expect(luminance(rgb(glowOf(picture([[255, 255, 60], 50]))[2]))).toBeLessThan(luminance(moss))
})

test('the glow goes back to the palette when the page closes', () => {
  const glow: Glow = ['red', 'green', 'blue']
  const color = () => document.documentElement.style.getPropertyValue('--backdrop-3')
  const page = renderHook(() => useGlow(glow))
  expect(color()).toBe('blue')
  page.unmount()
  expect(color()).toBe('')
  expect(document.documentElement.hasAttribute('data-glow')).toBe(false)
})
