// Where the tiles of a band go. They are staggered as on a floor at home: no straight line cuts through a band and no four
// corners meet (decision 19). The patterns are made by scripts/dev/discover-tiles.py. Too few titles for one of them stand in lines.
import { PATTERNS } from './patterns'

/** x, y, width and height, in units of the band. */
export type Tile = readonly [x: number, y: number, width: number, height: number]
export type Size = 'phone' | 'tablet' | 'desktop'
export type Patterns = Record<Size, { width: number; height: number; patterns: readonly (readonly Tile[])[] }>
/** The tiles are largest first: the titles that fit best get the most room. */
export interface Band { width: number; height: number; tiles: readonly Tile[] }

export const sizeFor = (width: number): Size => (width < 640 ? 'phone' : width < 1080 ? 'tablet' : 'desktop')

/** The most tiles in a line. */
const LINE: Record<Size, number> = { phone: 2, tablet: 4, desktop: 5 }
/** The widths of a line's tiles, in turn, when it is 4 high: a wide picture, then a poster. */
const TURNS = [7, 3]

/** A number that stays the same for the same text: what varies from band to band does not change while the page is open. */
export function seedOf(text: string): number {
  let hash = 7
  for (const char of text) hash = (hash * 31 + char.codePointAt(0)!) % 1_000_003
  return hash
}

const mirror = ({ width, height, tiles }: Band): Band => ({ width, height, tiles: tiles.map(([x, y, w, h]) => [width - x - w, y, w, h]) })

/** Lines of wide and narrow tiles, each line as wide as the band. */
function lines(count: number, size: Size): Band {
  const { width } = PATTERNS[size]
  const rows = Math.ceil(count / LINE[size])
  const tiles: Tile[] = []
  let y = 0
  for (let row = 0; row < rows; row++) {
    const many = Math.ceil((count - tiles.length) / (rows - row))
    const widths = Array.from({ length: many }, (_, i) => TURNS[(i + row) % TURNS.length]!)
    const unit = width / widths.reduce((sum, w) => sum + w, 0)
    let x = 0
    for (const w of widths) {
      tiles.push([x, y, w * unit, 4 * unit])
      x += w * unit
    }
    y += 4 * unit
  }
  return { width, height: y, tiles: tiles.sort((a, b) => b[2] * b[3] - a[2] * a[3]) }
}

/** The tiles for a band of at most `count` titles. */
export function bandFor(count: number, size: Size, seed: number): Band {
  const { width, height, patterns } = PATTERNS[size]
  const most = Math.max(0, ...patterns.map((tiles) => tiles.length).filter((length) => length <= count))
  const pool = patterns.filter((tiles) => tiles.length === most)
  const band = pool.length > 0 ? { width, height, tiles: pool[seed % pool.length]! } : lines(count, size)
  return Math.floor(seed / 7) % 2 ? mirror(band) : band
}

/** How many tiles of a band count as large. */
const LARGE = 5
/** The votes that a score is worth: as on moss (`taste::quality`), a few high votes do not win. */
const MIDDLE = 6.5
const MIDDLE_VOTES = 200

interface Rated { id: string; showcase?: { rating?: { value: number; votes: number } } }
const quality = ({ showcase }: Rated): number => {
  const { value, votes } = showcase?.rating ?? { value: MIDDLE, votes: 0 }
  return (value * votes + MIDDLE * MIDDLE_VOTES) / (votes + MIDDLE_VOTES)
}

/** The titles of a band, one for each tile (largest first). They are the first of `items`: those that fit best. Four of the five
    large tiles go to the best rated of them, and one to a title of the lower half, so that it has a chance too. `best` always
    has a tile, and it is neither the largest nor a small one: it is found, not handed out. */
export function placed<T extends Rated>(items: readonly T[], best: string | undefined, tiles: readonly Tile[], seed: number): T[] {
  const gem = items.find((item) => item.id === best)
  const others = items.filter((item) => item !== gem).slice(0, tiles.length - (gem ? 1 : 0))
  const byScore = [...others].sort((a, b) => quality(b) - quality(a))
  const large = Math.min(LARGE, Math.floor(others.length / 2))
  const lower = byScore.slice(Math.ceil(byScore.length / 2))
  const chance = large === LARGE ? lower[seed % lower.length] : undefined
  const top = byScore.filter((item) => item !== chance).slice(0, large - (chance ? 1 : 0))
  if (chance) top.splice(seed % LARGE, 0, chance)
  const out = [...top, ...others.filter((item) => !top.includes(item))]
  if (gem) {
    const middle = tiles.flatMap(([, , w, h], i) => (i > 0 && w * h >= 12 && w * h < 24 ? [i] : []))
    out.splice(middle[seed % middle.length] ?? Math.min(1, tiles.length - 1), 0, gem)
  }
  return out
}
