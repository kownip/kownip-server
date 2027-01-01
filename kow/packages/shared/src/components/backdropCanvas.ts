// Paints the backdrop once into a canvas, blending the three glows and the left vignette in floating
// point and dithering before rounding to 8 bits, so there are no colour bands where fields overlap.
const FIELD = { k: 3.2, peak: 0.62 }
/** The left vignette, as `paintBackdrop` draws it: how black it is, and at which px from the left edge. */
const VIGNETTE = [[0.75, 0], [0.35, 160], [0, 420]] as const

type Rgba = [number, number, number, number]
export type Blob = { cx: number; cy: number; rx: number; ry: number }

/**
 * A CSS colour string as 0-255 channels and a 0-1 alpha. Reads hex (#rgb, #rgba, #rrggbb, #rrggbbaa),
 * rgb() and rgba(), and color(srgb ...). The production build minifies the --backdrop-* tokens from
 * rgba() to 8-digit hex, so hex must be read too.
 */
export function parseColor(text: string): Rgba {
  const t = text.trim()
  const hex = /^#([\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/i.exec(t)?.[1]
  if (hex) {
    const pairs = hex.length <= 4 ? [...hex].map((c) => c + c) : (hex.match(/../g) ?? [])
    const [r = 0, g = 0, b = 0, a = 255] = pairs.map((p) => parseInt(p, 16))
    return [r, g, b, a / 255]
  }
  const n = (t.replace(/^color\(\s*srgb/i, '').match(/[\d.]+%?/g) ?? []).map((s) =>
    s.endsWith('%') ? parseFloat(s) / 100 : parseFloat(s),
  )
  const scale = t.startsWith('color(') ? 255 : 1
  return [(n[0] ?? 0) * scale, (n[1] ?? 0) * scale, (n[2] ?? 0) * scale, n[3] ?? 1]
}

/** The three glow boxes, with fixed pixel sizes and offsets, grown by the blur reach. */
export function blobs(vw: number, vh: number): Blob[] {
  const small = vw <= 1200
  const pad = small ? 450 : 600
  const boxes = small
    ? [
        { w: 660, h: 480, x: -0.12 * vw, y: -0.12 * vh },
        { w: 600, h: 460, x: vw + 0.16 * vw - 600, y: 0.3 * vh },
        { w: 660, h: 480, x: 0.1 * vw, y: vh + 0.18 * vh - 480 },
      ]
    : [
        { w: 900, h: 640, x: -0.08 * vw, y: -0.16 * vh },
        { w: 800, h: 600, x: vw + 0.1 * vw - 800, y: 0.2 * vh },
        { w: 880, h: 620, x: 0.22 * vw, y: vh + 0.26 * vh - 620 },
      ]
  return boxes.map((b) => ({ cx: b.x + b.w / 2, cy: b.y + b.h / 2, rx: b.w / 2 + pad, ry: b.h / 2 + pad }))
}

/** How much of a field's colour lies at `d2`, the square of the distance from its middle (1 is its edge), in a window `w` px wide. */
export function fieldStrength(d2: number, w: number): number {
  const edge = Math.exp(-FIELD.k)
  return d2 >= 1 ? 0 : ((w <= 600 ? 0.7 : 1) * FIELD.peak * (Math.exp(-FIELD.k * d2) - edge)) / (1 - edge)
}

/** The same picture as `paintBackdrop`, as a CSS background with no script for each pixel and no dither. `colors` are the
    three fields, bottom first; the ground is black. The opening fades it in over a page whose backdrop is not painted yet. */
export function backdropCss(colors: readonly string[], w: number, h: number): string {
  const steps = 14
  const fields = blobs(w, h).map((f, i) => {
    const [r, g, b, a] = parseColor(colors[i] ?? '')
    const stops = Array.from({ length: steps + 1 }, (_, n) => `rgba(${r},${g},${b},${+(a * fieldStrength((n / steps) ** 2, w)).toFixed(4)})`)
    return `radial-gradient(${f.rx}px ${f.ry}px at ${f.cx}px ${f.cy}px,${stops.join()})`
  })
  return [`linear-gradient(90deg,${VIGNETTE.map(([a, x]) => `rgba(0,0,0,${a}) ${x}px`).join()})`, ...fields.reverse()].join() + ' #000'
}

export function paintBackdrop(canvas: HTMLCanvasElement, root: HTMLElement) {
  const w = Math.max(1, window.innerWidth)
  const h = Math.max(1, window.innerHeight)
  const ctx = canvas.getContext('2d')
  if (!ctx) return
  canvas.width = w
  canvas.height = h

  const style = getComputedStyle(root)
  const tokens = [1, 2, 3].map((i) => parseColor(style.getPropertyValue(`--backdrop-${i}`)))
  const ground = parseColor(getComputedStyle(canvas.parentElement ?? root).backgroundColor)
  const edge = Math.exp(-FIELD.k)
  const strength = ((w <= 600 ? 0.7 : 1) * FIELD.peak) / (1 - edge)
  // The falloff is exp(-k(dx² + dy²)), which is the product of one value for the column and one for the row. So exp() runs
  // once for each column and row and not for each pixel: a title's page repaints this when it opens and closes.
  const falloff = (size: number, center: number, radius: number) =>
    Float64Array.from({ length: size }, (_, i) => Math.exp(-FIELD.k * ((i + 0.5 - center) / radius) ** 2))
  const layers = blobs(w, h).map((f, i) => {
    const [r, g, b, a] = tokens[i] ?? ([0, 0, 0, 0] as Rgba)
    return { r, g, b, a: a * strength, cols: falloff(w, f.cx, f.rx), rows: falloff(h, f.cy, f.ry) }
  })
  // the left vignette: black at .75 -> .35 at 160px -> 0 at 420px
  const kept = Float64Array.from({ length: w }, (_, x) => 1 - (x < 160 ? 0.75 - (0.4 * x) / 160 : x < 420 ? (0.35 * (420 - x)) / 260 : 0))

  // Triangular dither of about one level, so rounding never lines up into bands. Each row starts at a random place in the
  // table, which is much faster than two random numbers for each pixel and shows no pattern.
  const noise = Float64Array.from({ length: w + 4096 }, () => Math.random() + Math.random() - 1)

  const img = ctx.createImageData(w, h)
  const px = img.data
  let o = 0
  for (let y = 0; y < h; y++) {
    const start = Math.floor(Math.random() * 4096)
    for (let x = 0; x < w; x++) {
      let r = ground[0], g = ground[1], b = ground[2]
      for (const f of layers) {
        const fall = f.cols[x]! * f.rows[y]! - edge
        if (fall <= 0) continue
        const a = f.a * fall
        r += (f.r - r) * a
        g += (f.g - g) * a
        b += (f.b - b) * a
      }
      const keep = kept[x]!
      const n = noise[start + x]!
      px[o++] = r * keep + n
      px[o++] = g * keep + n
      px[o++] = b * keep + n
      px[o++] = 255
    }
  }
  ctx.putImageData(img, 0, 0)
}
