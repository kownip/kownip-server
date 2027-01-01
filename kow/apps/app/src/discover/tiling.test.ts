// The rules of the tiles that the owner asked for: a whole floor, and no line that cuts straight through it.
import { expect, test } from 'vitest'
import { PATTERNS } from './patterns'
import { bandFor, mixed, placed, type Band, type Size } from './tiling'

const SIZES = Object.keys(PATTERNS) as Size[]

/** Which tile has each unit of the band. Fails when two tiles overlap. */
function floor({ width, height, tiles }: Band): number[][] {
  const grid = Array.from({ length: height }, () => Array<number>(width).fill(-1))
  tiles.forEach(([x, y, w, h], tile) => {
    for (let row = y; row < y + h; row++) for (let at = x; at < x + w; at++) {
      expect(grid[row]![at]).toBe(-1)
      grid[row]![at] = tile
    }
  })
  return grid
}

test.each(SIZES)('the tiles of every %s pattern fill the band, and no line cuts through it', (size) => {
  const { width, height, patterns } = PATTERNS[size]
  for (const tiles of patterns) {
    const grid = floor({ width, height, tiles })
    expect(grid.flat()).not.toContain(-1)
    for (let x = 1; x < width; x++) expect(grid.every((row) => row[x - 1] !== row[x])).toBe(false)
    for (let y = 1; y < height; y++) expect(grid[y]!.every((tile, x) => tile !== grid[y - 1]![x])).toBe(false)
    for (let y = 1; y < height; y++) for (let x = 1; x < width; x++) {
      const corner = new Set([grid[y - 1]![x - 1], grid[y - 1]![x], grid[y]![x - 1], grid[y]![x]])
      expect(corner.size).toBeLessThan(4)
    }
  }
})

test.each(SIZES)('a %s band has a tile for as many titles as there are, from 4 to 20', (size) => {
  for (let count = 4; count <= 20; count++) for (let seed = 0; seed < 30; seed++) {
    const { width, height, tiles } = bandFor(count, size, seed)
    expect(tiles.length).toBeLessThanOrEqual(count)
    expect(tiles.length).toBeGreaterThanOrEqual(Math.min(count, 11))
    const area = tiles.reduce((sum, [, , w, h]) => sum + w * h, 0)
    expect(area).toBeCloseTo(width * height)
  }
})

test('the best rated title always has a tile, and never the largest', () => {
  const items = Array.from({ length: 20 }, (_, i) => ({ id: `t${i}` }))
  for (const size of SIZES) for (let seed = 0; seed < 40; seed++) for (const best of ['t0', 't19']) {
    const { tiles } = bandFor(items.length, size, seed)
    const shown = placed(items, best, tiles, seed)
    expect(shown).toHaveLength(tiles.length)
    expect(new Set(shown).size).toBe(tiles.length)
    expect(shown.findIndex((item) => item.id === best)).toBeGreaterThan(0)
  }
})

test('the best rated titles have the large tiles, except one that a lower rated title gets', () => {
  // t0 has the lowest score and t19 the highest.
  const items = Array.from({ length: 20 }, (_, i) => ({ id: `t${i}`, showcase: { rating: { value: 6 + i / 10, votes: 1000 } } }))
  for (const size of SIZES) for (let seed = 0; seed < 40; seed++) {
    const { tiles } = bandFor(items.length, size, seed)
    const shown = items.slice(0, tiles.length)
    const large = placed(items, undefined, tiles, seed).slice(0, 5)
    const upper = shown.slice(-4)
    expect(large.filter((item) => upper.includes(item))).toHaveLength(4)
    expect(shown.slice(0, Math.floor(shown.length / 2))).toContain(large.find((item) => !upper.includes(item)))
  }
})

test('a wall has every title once, and its large ones are mostly the best rated, never the best of a row', () => {
  const film = (n: number) => ({ id: `t${n}`, showcase: { rating: { value: 5 + (n % 50) / 10, votes: 5000 } } })
  const rows = [0, 1, 2, 3].map((row) => ({ title: `Row ${row}`, best: `t${row * 15 + 4}`, items: Array.from({ length: 16 }, (_, i) => film(row * 15 + i)) }))
  const wall = mixed(rows, 3)
  expect(new Set(wall.map(({ item }) => item.id)).size).toBe(wall.length)
  expect(wall).toHaveLength(61)
  const large = wall.filter((one) => one.large)
  expect(large).toHaveLength(5)
  expect(large.some((one) => one.bestOf)).toBe(false)
  expect(large.filter(({ item }) => item.showcase.rating.value >= 8)).toHaveLength(4)
  expect(wall.find(({ item }) => item.id === 't4')?.bestOf).toBe('Row 0')
})
