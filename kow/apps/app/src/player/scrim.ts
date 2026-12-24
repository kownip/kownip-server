/** Relative luminance of an sRGB pixel, 0 to 1 (WCAG). */
export function luminance(r: number, g: number, b: number): number {
  const lin = (c: number) => { const s = c / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4 }
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/** The brightest picture a white icon may sit on and still keep about 3:1 contrast. */
export const LIMIT = 0.3
/** A dark layer is always there, so the pane keeps its shape on a mid-tone picture. */
const FLOOR = 0.1
export const CEIL = 0.62

/** How much black to lay under a glass button over a picture of luminance `l`: the floor while the picture is dark
    enough, then just enough to pull a bright one back to the limit. Black at alpha `a` scales sRGB by (1 - a), which
    is about (1 - a)^2.2 in light, so the alpha is the inverse of that. */
export function scrimFor(l: number): number {
  if (!(l > LIMIT)) return FLOOR
  return Math.min(CEIL, Math.max(FLOOR, 1 - (LIMIT / l) ** (1 / 2.2)))
}

/** The picture is read into a canvas of this size. */
export const GRID = { w: 64, h: 36 }

export interface Picture { px: Uint8ClampedArray; w: number; h: number }
type Edges = Pick<DOMRectReadOnly, 'left' | 'top' | 'right' | 'bottom'>

/** The scrim for a button at `button`, from the mean luminance of the cells behind it. The picture sits letterboxed inside
    the video element at `box` (object-fit: contain). Off the picture (the black bars) is dark: the floor. */
export function scrimAt({ px, w, h }: Picture, box: DOMRectReadOnly, button: Edges): number {
  const k = Math.min(box.width / w, box.height / h)
  const pw = w * k, ph = h * k
  const pl = box.left + (box.width - pw) / 2, pt = box.top + (box.height - ph) / 2
  const x0 = Math.max(0, Math.floor(((button.left - pl) / pw) * GRID.w)), x1 = Math.min(GRID.w, Math.ceil(((button.right - pl) / pw) * GRID.w))
  const y0 = Math.max(0, Math.floor(((button.top - pt) / ph) * GRID.h)), y1 = Math.min(GRID.h, Math.ceil(((button.bottom - pt) / ph) * GRID.h))
  let sum = 0, n = 0
  for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) { const i = (y * GRID.w + x) * 4; sum += luminance(px[i]!, px[i + 1]!, px[i + 2]!); n++ }
  return scrimFor(n ? sum / n : 0)
}
