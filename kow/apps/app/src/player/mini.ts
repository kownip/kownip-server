/** The corner card's size and place. It is 16:9. It starts DEFAULT wide, or as wide as the window less its margins when that is
    smaller (a small phone): PlayerHost.css has the same width for the card that nobody has moved. */
export const MIN = 220
export const SMALL = 260
export const DEFAULT = 340

export interface Box { x: number; y: number; w: number }

export const heightOf = (w: number) => (w * 9) / 16

/** The space between the card and the edge of the window. */
const EDGE = 16

/** The widest the card may be: half the window across and half down, but not less than its first size. */
export function maxWidth(vw: number, vh: number): number {
  return Math.floor(Math.max(Math.min(DEFAULT, vw - 2 * EDGE), Math.min(vw / 2, (vh / 2) * (16 / 9))))
}

/** The three sizes, small to large. In a small window they can coincide: a phone has a small and a large one. */
export const sizes = (vw: number, vh: number): [number, number, number] => {
  const max = maxWidth(vw, vh)
  return [Math.min(SMALL, max), Math.min(DEFAULT, max), max]
}

/** Which size a width is nearest to; of sizes that coincide, the largest, so the next one is a different width. */
export const sizeIndex = (w: number, vw: number, vh: number): 0 | 1 | 2 => {
  const all = sizes(vw, vh)
  return all.reduce<0 | 1 | 2>((best, s, i) => (Math.abs(s - w) <= Math.abs(all[best] - w) ? (i as 0 | 1 | 2) : best), 0)
}

export function clampWidth(w: number, vw: number, vh: number): number {
  return Math.round(Math.min(maxWidth(vw, vh), Math.max(MIN, w)))
}

/** How far apart the places are that `freeSpot` tries along a side of the window. */
const STEP = 16

/** What the card must not cover, the one that matters most first: a button that a person must be able to press (a close button, the
    pinned buttons, the first action), any other control, a heading. */
export const RANKS = ['main', 'control', 'heading'] as const
export interface Taken { x: number; y: number; w: number; h: number; rank: (typeof RANKS)[number] }

/** Where a card `width` wide covers nothing of a dialog: where it is (`from`) when that is free, else a corner, else a place along
    the right or left side. When no place is free, the one that covers least of the first rank, then of the next. `safe`: the notch
    and the home bar. */
export function freeSpot(width: number, from: { x: number; y: number } | null, vw: number, vh: number, taken: readonly Taken[], safe = { top: 0, bottom: 0 }): Box {
  const w = clampWidth(width, vw, vh)
  const h = heightOf(w)
  const right = vw - w - EDGE, top = safe.top + EDGE, bottom = vh - safe.bottom - h - EDGE
  const spots = [...(from ? [from] : []), { x: right, y: bottom }, { x: right, y: top }, { x: EDGE, y: bottom }, { x: EDGE, y: top }]
  for (let y = bottom - STEP; y > top; y -= STEP) spots.push({ x: right, y }, { x: EDGE, y })
  /** The area that the card covers of each rank. */
  const covered = (b: Box) => RANKS.map((rank) => taken.reduce((sum, t) => {
    const across = Math.min(b.x + b.w, t.x + t.w) - Math.max(b.x, t.x)
    const down = Math.min(b.y + h, t.y + t.h) - Math.max(b.y, t.y)
    return t.rank === rank && across > 0 && down > 0 ? sum + across * down : sum
  }, 0))
  let best: { box: Box; cost: number[] } | undefined
  for (const spot of spots) {
    const box = clampBox({ ...spot, w }, vw, vh)
    const cost = covered(box)
    const differs = best ? cost.findIndex((c, i) => c !== best!.cost[i]) : 0
    if (!best || (differs >= 0 && cost[differs]! < best.cost[differs]!)) best = { box, cost }
    if (cost.every((c) => c === 0)) break
  }
  return best!.box
}

/** Keeps the whole card inside the window. */
export function clampBox(b: Box, vw: number, vh: number): Box {
  const w = clampWidth(b.w, vw, vh)
  return {
    w,
    x: Math.round(Math.min(Math.max(0, vw - w), Math.max(0, b.x))),
    y: Math.round(Math.min(Math.max(0, vh - heightOf(w)), Math.max(0, b.y))),
  }
}
