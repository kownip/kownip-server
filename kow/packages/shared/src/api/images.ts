/* Sized pictures: moss's `w` query parameter (spec `ImageWidth`) snaps up to 320, 640, 960, 1280 or 1920 and never
   upscales, so asking for the width a layout needs saves the bytes of the stored original. */

export const IMAGE_WIDTHS = [320, 640, 960, 1280, 1920] as const

/* A picture that no library holds comes from TMDB itself, and the size is a part of its path. moss names the original where it
   cannot know how large it will be drawn: often 3840 wide, and ten times the bytes. An address that names a size keeps it. */
const TMDB_ORIGINAL = /^(https:\/\/image\.tmdb\.org\/t\/p\/)original(\/.+\.(?:jpe?g|png|webp))$/i
/** TMDB lists these for backdrops, and serves them for stills and logos too. */
const TMDB_WIDTHS = [300, 780, 1280] as const

/** The smallest size that holds `width`, or the original. 300 counts as the 320 of moss. */
function atTmdb(url: string, width: number): string {
  const size = TMDB_WIDTHS.find((w) => w * 1.1 >= width)
  return size ? url.replace(TMDB_ORIGINAL, `$1w${size}$2`) : url
}

/** moss pictures take `w` (a path, or an absolute URL under the server's `/images/`); a provider's URL (a discovery hit) does not. */
const sizable = (url: string) => !/^https?:\/\//.test(url) || url.includes('/images/')

/** The smallest width moss serves that holds `px` device pixels, at most 1920 (a wider screen gets the largest copy). */
export function snapImageWidth(px: number): number {
  return IMAGE_WIDTHS.find((w) => w >= px) ?? IMAGE_WIDTHS[IMAGE_WIDTHS.length - 1]!
}

/** The width to ask for a picture that is `cssPx` wide on this screen. */
export const imageWidthFor = (cssPx: number, dpr = typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1) => snapImageWidth(Math.ceil(cssPx * dpr))

/** The width of a backdrop, which fills the window and may be drawn taller than wide: it covers a hero about 70% of the
    window's height, so on a phone it is wider than the window. */
export const backdropImageWidth = () => typeof window === 'undefined' ? 1280 : imageWidthFor(Math.max(window.innerWidth, (window.innerHeight * 0.7 * 16) / 9))

/** `url` with `w=<width>`, keeping any query it has (`?v=3` becomes `?v=3&w=640`). An original at TMDB gets one of TMDB's sizes;
    any other provider's address stays as it is. */
export function withImageWidth(url: string, width: number): string
export function withImageWidth(url: string | undefined, width: number): string | undefined
export function withImageWidth(url: string | undefined, width: number): string | undefined {
  if (!url) return url
  if (!sizable(url)) return atTmdb(url, width)
  return `${url}${url.includes('?') ? '&' : '?'}w=${width}`
}

/** A `srcset` of every width moss serves, for an `<img>` whose `sizes` says how wide it is drawn. */
export function imageSrcSet(url: string | undefined): string | undefined {
  if (!url || !sizable(url)) return undefined
  return IMAGE_WIDTHS.map((w) => `${withImageWidth(url, w)} ${w}w`).join(', ')
}
