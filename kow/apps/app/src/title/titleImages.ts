import { backdropImageWidth, getConfig, imageWidthFor, posterSrc } from '@kow/shared'
import { readHeroScale } from '../cardSize'

/* The pictures of a title page, asked of moss at the width each is drawn (see images.ts in shared). The title page and
   the prefetch that decodes the hero use the same functions, so they load the same address once. */

/** A backdrop or a full-width still: the hero. */
export const heroSrc = (url?: string) => posterSrc(url, getConfig().apiBase, backdropImageWidth())
/** The width of a scene in a title's window, which is at most 1600px wide (--modal-w-title). A picture of 1280 still looks clear drawn half as
    wide again, and the next size is the original, with ten times the bytes: only a large window on a dense screen asks for it. */
export const sceneWidth = () => {
  const px = Math.min(window.innerWidth, 1600) * (window.devicePixelRatio || 1)
  return px > 1920 ? 1920 : 1280
}
/** The clear art over the hero (at most 640px wide and no wider than the window, times the window's scale: TitleDetail.css zooms the hero's text by
    --hero-scale, as Home does). */
export const logoSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(Math.min(window.innerWidth, 640 * readHeroScale())))
/** An episode's thumbnail in a list: 168px wide at its widest. */
export const thumbSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(168))
/** The still at the top of the episode details, as wide as the details (at most 640px). */
export const sheetStillSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(Math.min(window.innerWidth, 640)))
/** The still at the top of an episode's page, across the whole window. */
export const pageStillSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(window.innerWidth))
