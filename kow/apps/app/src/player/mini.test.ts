import { expect, test } from 'vitest'
import { clampWidth, freeSpot, sizeIndex, sizes, type Taken } from './mini'

const PHONE = [384, 673] as const
const spot = (taken: Taken[], from: { x: number; y: number } | null = null) => freeSpot(340, from, ...PHONE, taken)

test('the card stands in the bottom right corner when nothing is there, and stays where the person left it', () => {
  expect(spot([])).toEqual({ x: 28, y: 466, w: 340 })
  expect(spot([], { x: 20, y: 200 })).toEqual({ x: 20, y: 200, w: 340 })
})

test('the card leaves the pinned buttons of a form, and the close button, title and actions of a title sheet', () => {
  const footer: Taken = { x: 0, y: 610, w: 384, h: 63, rank: 'main' }
  const close: Taken = { x: 10, y: 22, w: 42, h: 42, rank: 'main' }
  const title: Taken = { x: 14, y: 296, w: 356, h: 34, rank: 'heading' }
  const actions: Taken = { x: 14, y: 390, w: 356, h: 130, rank: 'control' }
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
  const rows = Array.from({ length: 10 }, (_, i) => ({ x: 0, y: i * 60, w: 384, h: 50, rank: 'control' as const }))
  const box = spot([...rows, { x: 0, y: 600, w: 384, h: 73, rank: 'main' }])
  expect(box.y + (340 * 9) / 16).toBeLessThanOrEqual(601)
})

test('no place is free around a tall title picture: the card covers a part of the picture, never the close button', () => {
  const close = { x: 10, y: 22, w: 42, h: 42, rank: 'main' } as const
  const picture = { x: 57, y: 237, w: 268, h: 89 }
  const actions = [{ x: 14, y: 419, w: 356, h: 44, rank: 'main' }, { x: 14, y: 480, w: 356, h: 65, rank: 'control' }, { x: 14, y: 595, w: 356, h: 32, rank: 'control' }] as const
  // The picture is a heading, and a button (it opens the title's information).
  const box = spot([close, { ...picture, rank: 'heading' }, { ...picture, rank: 'control' }, ...actions])
  expect(box.y).toBeGreaterThanOrEqual(64)
  expect(box.y).toBeLessThan(80) // the place that leaves most of the picture
})
