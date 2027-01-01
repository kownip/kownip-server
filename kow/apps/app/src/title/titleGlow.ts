// The glow behind a title's page, in the colours of its backdrop.
import { useGlow, type Glow } from '@kow/shared'
import { usePictureReading } from './pictureReading'

const SIZE = { w: 32, h: 18 }
const HUES = 12
/** The glow is as strong as in the palettes (tokens/schemes.css): the same alphas, and no colour lighter than their
    lightest, so the text over it keeps its contrast. */
const ALPHAS = [0.4, 0.36, 0.3] as const
const BRIGHTEST = 215
const MAX_LUMINANCE = 0.3
const GREY: Rgb = [128, 128, 128]

type Rgb = readonly [number, number, number]

const linear = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4)
const encoded = (l: number) => 255 * (l <= 0.0031308 ? l * 12.92 : 1.055 * l ** (1 / 2.4) - 0.055)
const luminance = ([r, g, b]: Rgb) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)

/** An average from a picture is dull and can be dark. This keeps its hue, makes it clearer and gives it the glow's brightness. */
function asLight([r, g, b]: Rgb): Rgb {
  const dull = Math.min(r, g, b) / 2
  const scale = BRIGHTEST / (Math.max(r, g, b) - dull)
  const lit: Rgb = [(r - dull) * scale, (g - dull) * scale, (b - dull) * scale]
  const dim = Math.min(1, MAX_LUMINANCE / luminance(lit))
  return [encoded(linear(lit[0]) * dim), encoded(linear(lit[1]) * dim), encoded(linear(lit[2]) * dim)]
}

/** The picture's main colours, strongest first: at most three, each of a clearly different hue. Empty for a grey picture. */
function mainColors(data: Uint8ClampedArray): Rgb[] {
  const hues = Array.from({ length: HUES }, (_, hue) => ({ hue, r: 0, g: 0, b: 0, sum: 0 }))
  for (let i = 0; i < data.length; i += 4) {
    const r = data[i]!, g = data[i + 1]!, b = data[i + 2]!
    const max = Math.max(r, g, b), chroma = max - Math.min(r, g, b)
    if (chroma < 16) continue // its hue is noise
    const sixth = max === r ? ((g - b) / chroma + 6) % 6 : max === g ? (b - r) / chroma + 2 : (r - g) / chroma + 4
    const bin = hues[Math.floor((sixth / 6) * HUES) % HUES]!
    bin.r += r * chroma; bin.g += g * chroma; bin.b += b * chroma; bin.sum += chroma
  }
  const found: typeof hues = []
  for (const bin of hues.sort((a, b) => b.sum - a.sum)) {
    if (found.length === 3 || bin.sum === 0 || bin.sum < (found[0]?.sum ?? 0) * 0.06) break
    const apart = (other: number) => { const d = Math.abs(bin.hue - other); return Math.min(d, HUES - d) }
    if (found.every((f) => apart(f.hue) >= 2)) found.push(bin)
  }
  return found.map(({ r, g, b, sum }) => [r / sum, g / sum, b / sum])
}

/** The glow's three colours from a picture's pixels. The strongest is at the bottom and the next on the right: those two
    show behind the episodes. A picture with fewer colours uses them again, and a grey picture gives a grey glow. */
export function glowOf(data: Uint8ClampedArray): Glow {
  const main = mainColors(data).map(asLight)
  const pick = (n: number) => main[n % main.length] ?? GREY
  const css = (n: number, alpha: number) => `rgba(${pick(n).map(Math.round).join(', ')}, ${alpha})`
  return [css(2, ALPHAS[0]), css(1, ALPHAS[1]), css(0, ALPHAS[2])]
}

/** Gives the glow behind the page the colours of this picture. Until it has loaded, and without one, the glow has the person's palette. */
export function useTitleGlow(picture: string | undefined) {
  useGlow(usePictureReading(picture, SIZE, glowOf).value)
}
