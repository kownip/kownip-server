import { expect, test } from 'vitest'
import { MAX_ORDER, bounded, isRowShown, moveRow, orderRows, showRow } from './rowOrder'

const FIXED = ['row:continue', 'row:just_added', 'row:top_rated']
const ALL = [...FIXED, 'collection:c1', 'library:l1', 'library:l2', 'library:l3']
const seen = (...rows: string[]) => new Set(rows)

/** Every order of a few rows. */
const orders = <T,>(items: readonly T[]): T[][] => items.length === 0 ? [[]] : items.flatMap((item, i) => orders(items.toSpliced(i, 1)).map((rest) => [item, ...rest]))

test('with nothing saved the order is the default order', () => {
  expect(orderRows([], ALL)).toEqual(ALL)
})

test('a saved order that names every row is used as it is', () => {
  const mine = ['library:l3', 'row:top_rated', 'library:l1', 'row:continue', 'collection:c1', 'library:l2', 'row:just_added']
  expect(orderRows(mine, ALL)).toEqual(mine)
})

test('a new row goes directly after the row that precedes it by default', () => {
  expect(orderRows(['library:l2', ...FIXED, 'collection:c1', 'library:l1'], ALL)).toEqual(['library:l2', 'library:l3', ...FIXED, 'collection:c1', 'library:l1'])
  // A new collection is between the fixed rows and the libraries by default, so it follows the last fixed row.
  expect(orderRows(['row:top_rated', 'library:l1', 'row:just_added', 'row:continue', 'library:l2', 'library:l3'], ALL))
    .toEqual(['row:top_rated', 'collection:c1', 'library:l1', 'row:just_added', 'row:continue', 'library:l2', 'library:l3'])
})

test('several new rows keep their default order among themselves', () => {
  expect(orderRows(['library:l1', 'row:just_added', 'row:continue', 'row:top_rated', 'collection:c1'], ALL).slice(0, 3)).toEqual(['library:l1', 'library:l2', 'library:l3'])
})

test('a new first row goes directly before the row that follows it by default', () => {
  expect(orderRows(['library:l1', 'row:top_rated', 'row:just_added'], ['row:continue', 'row:just_added', 'row:top_rated', 'library:l1']))
    .toEqual(['library:l1', 'row:top_rated', 'row:continue', 'row:just_added'])
})

test('for every saved part of an order: each row is there once, and the saved rows keep their order', () => {
  const rows = ALL.slice(0, 5)
  for (const order of orders(rows)) {
    for (let n = 0; n <= order.length; n++) {
      const saved = order.slice(0, n)
      const merged = orderRows(saved, rows)
      expect([...merged].sort()).toEqual([...rows].sort())
      expect(merged.filter((id) => saved.includes(id))).toEqual(saved)
      // The merge is stable: what it gives, it gives again.
      expect(orderRows(merged, rows)).toEqual(merged)
    }
  }
})

test('the id of a library that is gone keeps its place, so the library comes back to it', () => {
  const saved = ['library:l1', 'library:gone', 'row:continue', 'row:just_added', 'row:top_rated']
  expect(orderRows(saved, [...FIXED, 'library:l1'])).toEqual(saved)
  const moved = moveRow(saved, [...FIXED, 'library:l1'], seen(...FIXED, 'library:l1'), 'row:top_rated', 0)
  expect(moved).toEqual(['row:top_rated', 'library:l1', 'library:gone', 'row:continue', 'row:just_added'])
})

test('a move puts the row at its new place among the rows on screen, for every pair of places', () => {
  const shown = ALL.filter((id) => id !== 'row:continue')
  for (let from = 0; from < shown.length; from++) {
    for (let to = 0; to < shown.length; to++) {
      const row = shown[from]!
      const next = orderRows(moveRow([], ALL, new Set(shown), row, to), ALL)
      expect(next.filter((id) => id !== 'row:continue')).toEqual(shown.toSpliced(from, 1).toSpliced(to, 0, row))
      expect(next.filter((id) => id !== row)).toEqual(ALL.filter((id) => id !== row))
    }
  }
})

test('a move past an end, of a row that is not shown, or to its own place changes nothing', () => {
  const saved = ['library:l1']
  for (const [row, to] of [['row:continue', -1], ['library:l3', ALL.length], ['library:none', 0], ['row:just_added', 1]] as const) {
    expect(moveRow(saved, ALL, new Set(ALL), row, to)).toBe(saved)
  }
})

test('an order stays inside the limit of moss: ids of rows that are gone leave first, from the end', () => {
  const gone = Array.from({ length: MAX_ORDER }, (_, i) => `library:gone${i}`)
  const next = bounded([...gone, ...ALL], ALL)
  expect(next).toHaveLength(MAX_ORDER)
  expect(next.slice(-ALL.length)).toEqual(ALL)
  expect(next[0]).toBe('library:gone0')
  const many = Array.from({ length: MAX_ORDER + 5 }, (_, i) => `library:l${i}`)
  expect(bounded(many, many)).toEqual(many.slice(0, MAX_ORDER))
})

test('each row shows until it is turned off, and turned on again it is as if it was never changed', () => {
  expect(ALL.filter((row) => !isRowShown({}, row))).toEqual([])
  const off = showRow({ 'library:gone': false }, ALL, 'library:l2', false)
  expect(ALL.filter((row) => !isRowShown(off, row))).toEqual(['library:l2'])
  expect(showRow(off, ALL, 'library:l2', true)).toEqual({ 'library:gone': false })
})

test('the rows that are off stay inside the limit of moss: the ids of rows that are gone leave first', () => {
  const gone = Object.fromEntries(Array.from({ length: MAX_ORDER - 1 }, (_, i) => [`library:gone${i}`, false]))
  const next = showRow(showRow(gone, ALL, 'library:l1', false), ALL, 'library:l2', false)
  expect(Object.keys(next)).toHaveLength(MAX_ORDER)
  expect(ALL.filter((row) => !isRowShown(next, row))).toEqual(['library:l1', 'library:l2'])
})
