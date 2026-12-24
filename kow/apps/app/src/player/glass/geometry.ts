/** A length or place in CSS pixels, from the top left of the glass canvas. */
export interface Box { x: number; y: number; w: number; h: number }
/** A button as the renderer draws it: a capsule in `x y w h`, faded to `alpha`. */
export interface Pane extends Box { alpha: number }

/** Where a picture of `w` x `h` lies in `box` (object-fit: contain). The rest of the box is black bars. */
export function pictureIn(box: Box, w: number, h: number): Box {
  if (!(w > 0) || !(h > 0)) return box
  const k = Math.min(box.w / w, box.h / h)
  return { x: box.x + (box.w - w * k) / 2, y: box.y + (box.h - h * k) / 2, w: w * k, h: h * k }
}

/** One number for the size of a picture: the root of its area. */
export const sizeOf = ({ w, h }: Box): number => Math.sqrt(Math.max(0, w * h))

/** The box of an element without its turn. A browser reports the upright box around a turned one, which is larger. The pane
    is round then (only the middle buttons turn), so one length is enough. */
export function unturned(rect: Box, transform: string): Box {
  const m = /^matrix\(([^,]+), ([^,]+),/.exec(transform)
  const a = Number(m?.[1] ?? 1), b = Number(m?.[2] ?? 0)
  if (!b) return rect
  const wider = (Math.abs(a) + Math.abs(b)) / Math.hypot(a, b)
  const w = rect.w / wider, h = rect.h / wider
  return { x: rect.x + (rect.w - w) / 2, y: rect.y + (rect.h - h) / 2, w, h }
}

const MAX_CANVAS = 3840 * 2160
/** Canvas pixels for each CSS pixel: the screen's own, less when the player would need more than a 4K canvas. */
export const canvasScale = (w: number, h: number, dpr: number): number => Math.min(dpr, Math.sqrt(MAX_CANVAS / Math.max(1, w * h)))

/** The height of the small picture that the blur reads and writes, for a canvas of `h` CSS pixels. A blur of 3 texels looks smooth, so a stronger blur
    takes fewer texels, and never more than the picture itself has. `sigma` is in CSS pixels. */
export function blurHeight(h: number, sigma: number, natural: number): number {
  const wanted = sigma > 0 ? (h * 3) / sigma : 900
  return Math.max(1, Math.round(Math.min(900, Math.max(120, wanted), natural || 900)))
}

export const samePanes = (a: Pane[], b: Pane[]): boolean =>
  a.length === b.length && a.every((p, i) => { const q = b[i]!; return p.x === q.x && p.y === q.y && p.w === q.w && p.h === q.h && p.alpha === q.alpha })
