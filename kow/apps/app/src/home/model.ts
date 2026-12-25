import type { BadgeFacts } from '../badges/model'

/** The fields of a movie or series that the Home hero shows. moss's detail and its Continue watching entry both have them. */
export interface HeroDetail { backdrop_url?: string; logo_url?: string; tagline?: string; overview?: string }

/** A card on Home: a title or a continue-watching entry, built from moss answers in `useHomeRows.ts`. */
export interface Title {
  id: string
  title: string
  /** Left out until moss knows it. */
  year?: number
  kind: 'movie' | 'series'
  genres: string[]
  hue: number
  meta: string
  offline?: boolean
  /** The poster URL (resolve with posterSrc). Without it the card shows its placeholder: the title on its own tint. */
  poster?: string
  /** A movie with a file. A title that leaves it out is treated as playable. */
  playable?: boolean
  /** What the badges on the poster can say. A continue-watching card has none: its picture is a scene, and its bar and its
      line of text say where you are. */
  badges?: BadgeFacts
  /** For a continue-watching card: the item to play (the movie, or the episode it is on). */
  playId?: string
  /** `pos`: the part that was watched, 0 to 1. `at`: the saved place, in ms; 0 for a next episode that was not started. */
  resume?: { label: string; pos: number; at: number; left: string }
  /** For a continue-watching card: what the hero shows, from moss's entry (the series' for an episode), so the hero reads
      no title detail for it. A title without it asks moss for its detail, which has the same fields. */
  hero?: HeroDetail
  /** Set on a card that came from the saved copy of Home. What it says (the item, the place, the time left) is from the
      last visit: Play asks moss again before it plays. */
  saved?: boolean
}

/** What Play does with a title: it goes on with what was started, else it starts from the beginning. */
export const playVerb = (t: Title) => (t.resume && t.resume.at > 0 ? 'Resume' : 'Play')

/** How many cards a row shows before it ends in the "Browse all" card. */
export const MAX_ROW = 8

/** The hero's background for a title with no backdrop: a wide wash of the title's own tint. */
export const wash = (hue: number) => `radial-gradient(120% 140% at 75% 0%, oklch(var(--title-tint) ${hue}), oklch(var(--title-tint-deep) ${hue}))`
