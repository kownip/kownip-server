import { expect, test } from 'vitest'
import { clampWidth, freeSpot, sizeIndex, sizes, type Taken } from './mini'

const PHONE = [384, 673] as const
const spot = (taken: Taken[], from: { x: number; y: number } | null = null) => freeSpot(340, from, ...PHONE, taken)

test('the card stands in the bottom right corner when nothing is there, and stays where the person left it', () => {
  expect(spot([])).toEqual({ x: 28, y: 466, w: 340 })
  expect(spot([], { x: 20, y: 200 })).toEqual({ x: 20, y: 200, w: 340 })
})

test('the card leaves the pinned buttons of a form, and the close button, title and actions of a title sheet', () => {
  const footer = { x: 0, y: 610, w: 384, h: 63, main: true }
  const close = { x: 10, y: 22, w: 42, h: 42, main: true }
  const title = { x: 14, y: 296, w: 356, h: 34, main: true }
  const actions = { x: 14, y: 390, w: 356, h: 130 }
  const free = (taken: Taken[], from?: { x: number; y: number }) => {
    const box = spot(taken, from)
    for (const t of taken) expect(box.y >= t.y + t.h || box.y + (box.w * 9) / 16 <= t.y || box.x >= t.x + t.w || box.x + box.w <= t.x).toBe(true)
  }
  free([footer, close])
  free([footer, close], { x: 40, y: 460 })
  free([title, actions, close])
})

test('a phone has a large size, which is the first one, and a small one; a wide window has three', () => {
  expect(sizes(390, 844)).toEqual([260, 340, 340])
  expect(sizes(320, 568)).toEqual([260, 288, 288])
  expect(sizeIndex(340, 390, 844)).toBe(2)
  expect(clampWidth(340, 390, 844)).toBe(340)
  expect(sizes(1400, 860)).toEqual([260, 340, 700])
})

test('with controls everywhere the card covers a small one, not a main one', () => {
  const rows = Array.from({ length: 10 }, (_, i) => ({ x: 0, y: i * 60, w: 384, h: 50 }))
  const box = spot([...rows, { x: 0, y: 600, w: 384, h: 73, main: true }])
  expect(box.y + (340 * 9) / 16).toBeLessThanOrEqual(601)
})
