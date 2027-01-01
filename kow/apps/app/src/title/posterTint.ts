// The colour a picture leans to, for tinting the panel it sits in (the season details take it from the season's poster).
import { usePictureReading } from './pictureReading'

const SIZE = { w: 12, h: 18 }

/** The picture's main colour as `rgb(r g b)`: the average of its pixels, each weighted by how vivid it is, so a poster's
    key colour wins over its black and white areas. Undefined until the picture has loaded, and for a grey picture. */
export function tintOf(data: Uint8ClampedArray): string | undefined {
  let r = 0, g = 0, b = 0, sum = 0
  for (let i = 0; i < data.length; i += 4) {
    const pr = data[i]!, pg = data[i + 1]!, pb = data[i + 2]!
    const max = Math.max(pr, pg, pb), min = Math.min(pr, pg, pb)
    // Chroma, less for pixels near black or white, where the hue is noise.
    const w = (max - min) * (1 - Math.abs((max + min) / 255 - 1))
    r += pr * w; g += pg * w; b += pb * w; sum += w
  }
  if (sum < 1) return undefined
  return `rgb(${Math.round(r / sum)} ${Math.round(g / sum)} ${Math.round(b / sum)})`
}

export function usePosterTint(url: string | undefined): string | undefined {
  return usePosterTintState(url).color
}

/** The picture's tint, and whether the reading is over: `done` once the picture has loaded or failed (a picture with
    no tint, a tainted canvas or a load error ends with no colour). A panel that shows its art and tint together waits
    for it. */
export function usePosterTintState(url: string | undefined): { color?: string; done: boolean } {
  const { value, done } = usePictureReading(url, SIZE, tintOf)
  return { color: value, done }
}
