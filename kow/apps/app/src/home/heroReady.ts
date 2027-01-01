// The hero's details for a title: moss's detail, and the backdrop and the clear art loaded and decoded, so a page shows
// them at once. Shared by the wide billboard and the phone hero.
import { queryOptions, skipToken, type QueryClient } from '@tanstack/react-query'
import { backdropImageWidth, getConfig, imageWidthFor, posterSrc, withImageWidth } from '@kow/shared'
import { readHeroScale } from '../cardSize'
import { heroArtQuery } from '../queries/titles'
import { readHomeCopy, type SavedHero } from './homeCopy'
import type { HeroDetail, Title } from './model'

/** The hero's text, the art as a CSS background (left out when there is no backdrop), and the clear art; `backdrop` and `logo` are the pictures' addresses with
    no width (what the saved copy keeps), loaded and decoded at the widths `heroBackdropSrc` and `heroLogoSrc` give. */
export type ReadyHero = { detail?: { tagline?: string; overview?: string }; art?: string; logo?: string; backdrop?: string }

/** The backdrop and the clear art of a title, asked of moss at the width this window draws them (the clear art grows
    with the window: HomePage.css zooms the hero's text by --hero-scale). */
export const heroBackdropSrc = (url?: string) => withImageWidth(url, backdropImageWidth())
export const heroLogoSrc = (url?: string) => withImageWidth(url, imageWidthFor(640 * readHeroScale()))

const artOf = (backdrop?: string) => backdrop ? `url("${heroBackdropSrc(backdrop)}")` : undefined

export const heroReadyKey = (kind: Title['kind'] | undefined, id: string | undefined) => ['home-hero-ready', kind, id] as const

/** What the saved copy keeps of a hero, and the hero it makes again. */
export const savedHero = (hero: ReadyHero): SavedHero => ({ backdrop: hero.backdrop, logo: hero.logo, tagline: hero.detail?.tagline, overview: hero.detail?.overview })
export const readyFromSaved = (hero: SavedHero): ReadyHero => ({ detail: { tagline: hero.tagline, overview: hero.overview }, art: artOf(hero.backdrop), logo: hero.logo, backdrop: hero.backdrop })

/** The addresses of a title's backdrop and clear art, with no width. */
export type HeroPictures = { backdrop?: string; logo?: string }

/** The pictures in moss's detail of a title. */
export const picturesOf = (detail?: { backdrop_url?: string; logo_url?: string }): HeroPictures =>
  ({ backdrop: posterSrc(detail?.backdrop_url, getConfig().apiBase), logo: posterSrc(detail?.logo_url, getConfig().apiBase) })

/** What the hero shows of a title: from its Continue watching entry when the card carries it, else from moss's detail.
    Both go through here, so a title's hero is the same whichever row prepared it (they share one ready-hero entry). An
    empty text is no text: the detail sends "" where the entry leaves the field out. */
export async function heroPictures(client: QueryClient, t: Title, priority?: RequestPriority): Promise<HeroPictures & { detail?: { tagline?: string; overview?: string } }> {
  const detail: HeroDetail | undefined = t.hero ?? await client.fetchQuery(heroArtQuery(t, priority)).catch(() => undefined)
  return { ...picturesOf(detail), detail: detail && { tagline: detail.tagline || undefined, overview: detail.overview || undefined } }
}

export async function prepareHero(client: QueryClient, t: Title): Promise<ReadyHero> {
  const { backdrop, logo, detail } = await heroPictures(client, t, 'high')
  const load = (url?: string) => !url ? Promise.resolve(false) : new Promise<boolean>((resolve) => {
    const image = new Image()
    image.fetchPriority = 'high'
    const finish = (ok: boolean) => { window.clearTimeout(timer); image.onload = null; image.onerror = null; resolve(ok) }
    const timer = window.setTimeout(() => finish(false), 10_000)
    image.onload = () => { void (image.decode?.() ?? Promise.resolve()).then(() => finish(true), () => finish(false)) }
    image.onerror = () => finish(false)
    image.src = url
  })
  const [hasBackdrop, hasLogo] = await Promise.all([load(heroBackdropSrc(backdrop)), load(heroLogoSrc(logo))])
  return { detail, art: artOf(hasBackdrop ? backdrop : undefined), logo: hasLogo ? logo : undefined, backdrop: hasBackdrop ? backdrop : undefined }
}

/** A title's hero, ready to show. With no title the query does not run. */
export const heroReadyQuery = (client: QueryClient, t: Title | undefined) => queryOptions({
  queryKey: heroReadyKey(t?.kind, t?.id),
  queryFn: t ? () => prepareHero(client, t) : skipToken,
  staleTime: 60_000,
})

/** Puts the saved heroes in the query cache, as old (they load again once a page asks for them), unless moss's answer is already there. */
export function seedHeroes(client: QueryClient, scope: string) {
  for (const [id, hero] of Object.entries(readHomeCopy(scope)?.heroes ?? {})) {
    const [kind, titleId] = [id.slice(0, id.indexOf(':')) as Title['kind'], id.slice(id.indexOf(':') + 1)]
    const key = heroReadyKey(kind, titleId)
    if (!client.getQueryData(key)) client.setQueryData(key, readyFromSaved(hero), { updatedAt: 0 })
  }
}
