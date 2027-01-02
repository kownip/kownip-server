import { backdropImageWidth, getConfig, imageWidthFor, posterSrc } from '@kow/shared'
import { readHeroScale } from '../cardSize'

/* The pictures of a title page, asked of moss at the width each is drawn (see images.ts in shared). The title page and
   the prefetch that decodes the hero use the same functions, so they load the same address once. */

/** A backdrop or a full-width still: the hero. */
export const heroSrc = (url?: string) => posterSrc(url, getConfig().apiBase, backdropImageWidth())
/** The clear art over the hero (at most 640px wide and no wider than the window, times the window's scale: TitleDetail.css zooms the hero's text by
    --hero-scale, as Home does). */
export const logoSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(Math.min(window.innerWidth, 640 * readHeroScale())))
/** An episode's thumbnail in a list: 168px wide at its widest. */
export const thumbSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(168))
/** The still at the top of the episode details, as wide as the details (at most 640px). */
export const sheetStillSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(Math.min(window.innerWidth, 640)))
/** The still at the top of an episode's page, across the whole window. */
export const pageStillSrc = (url?: string) => posterSrc(url, getConfig().apiBase, imageWidthFor(window.innerWidth))
