import { expect, test } from 'vitest'
import { indexAt, joinPieces, readSup } from './pgs'
import { readSets, set, sup } from './supFixture'

const piece = (position: number, bytes: Uint8Array) => ({ ...readSup(bytes), position, end: (position + 1) * 10 })
const pictureAt = (doc: { buffer: ArrayBuffer; times: number[] }, t: number) => readSets(doc.buffer)[indexAt(doc.times, t)]?.picture

test('joins the segments in time order, whatever the order they came in', () => {
  const doc = joinPieces([piece(1, sup(set(12, 2), set(14))), piece(0, sup(set(3, 1), set(5)))], 1)
  expect(readSets(doc.buffer).map((s) => s.ticks)).toEqual(doc.times)
  expect([1, 3, 6, 12, 15].map((t) => pictureAt(doc, t))).toEqual([undefined, 1, undefined, 2, undefined])
})

test('a picture goes on over the border to a held segment, and ends at the border to one that is not held', () => {
  const long = piece(0, sup(set(8, 1)))
  expect(pictureAt(joinPieces([long, piece(1, sup(set(12)))], 1), 11)).toBe(1)
  expect(pictureAt(joinPieces([long, piece(1, sup())], 1), 11)).toBe(1)
  const hole = joinPieces([long, piece(2, sup(set(25, 3)))], 1)
  expect([9, 11, 26, 31].map((t) => pictureAt(hole, t))).toEqual([1, undefined, 3, undefined])
})

test('a damaged end costs only its own display set', () => {
  const good = set(3, 1)
  expect(readSup(sup(good, set(5, 2).slice(0, -4)))).toEqual({ bytes: sup(good), times: [3 * 90_000] })
  expect(readSup(sup([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14])).times).toEqual([])
})
