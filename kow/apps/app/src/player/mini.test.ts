import { expect, test } from 'vitest'
import { freeSpot, type Taken } from './mini'

const PHONE = [384, 673] as const
const spot = (taken: Taken[], from: { x: number; y: number } | null = null) => freeSpot(220, from, ...PHONE, taken)

test('the card stands in the bottom right corner when nothing is there, and stays where the person left it', () => {
  expect(spot([])).toEqual({ x: 148, y: 533, w: 220 })
  expect(spot([], { x: 20, y: 200 })).toEqual({ x: 20, y: 200, w: 220 })
})

test('the card leaves the pinned buttons of a form, and the row of actions of a title', () => {
  const footer = { x: 0, y: 610, w: 384, h: 63, main: true }
  const actions = { x: 14, y: 390, w: 356, h: 160 }
  const close = { x: 10, y: 22, w: 42, h: 42, main: true }
  expect(spot([footer, close])).toEqual({ x: 148, y: 16, w: 220 })
  expect(spot([footer, close], { x: 100, y: 540 })).toEqual({ x: 148, y: 16, w: 220 })
  expect(spot([actions, close])).toEqual({ x: 148, y: 16, w: 220 })
})

test('with controls everywhere the card covers a small one, not a main one', () => {
  const rows = Array.from({ length: 10 }, (_, i) => ({ x: 0, y: i * 60, w: 384, h: 50 }))
  const box = spot([...rows, { x: 0, y: 600, w: 384, h: 73, main: true }])
  expect(box.y + (220 * 9) / 16).toBeLessThanOrEqual(601)
})
