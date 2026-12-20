import { expect, test } from 'vitest'
import { glassFrame } from './Fields'

const read = ({ translate, scale }: { translate: string; scale: string }) => ({ at: parseFloat(translate), long: Number(scale.split(' ')[0]) })

test('the glass rests on its option at its own size', () => {
  expect(read(glassFrame(1, 2, 0, 0))).toEqual({ at: 100, long: 1 })
})
test('it gets longer while it is fast', () => {
  expect(read(glassFrame(1, 3, -60, 1200)).long).toBeGreaterThan(1.1)
})
test('the wall of the bar stops it and makes it shorter', () => {
  const { at, long } = read(glassFrame(1, 2, 12, 100))
  expect(long).toBeLessThan(1)
  expect(at + (long * 100) / 2).toBeLessThan(160) // its far side does not go far past the bar's end
})
