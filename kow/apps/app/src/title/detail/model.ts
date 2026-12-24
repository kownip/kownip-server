import { type ApiAnswer, type components } from '@kow/shared'
import { clock, type Progress } from '../playback'

export type Movie = components['schemas']['Movie']

export type Series = components['schemas']['Series']

/** A season chip: the number is its key, since a season only the guide lists has no id. */
/** A season as the chips and the season details read it. The guide's seasons carry the counts; the series' own carry the rest. */
export type Season = { number: number; title: string; overview?: string; air_date?: string; poster_url?: string; episode_count: number; available_count: number }

export type EpisodeListItem = components['schemas']['SeriesEpisodeItem']

/** An episode the server holds: only these have an id to play, mark watched or ask about. */
export type OwnedEpisode = EpisodeListItem & { id: string }

export const isOwned = (e: EpisodeListItem): e is OwnedEpisode => e.availability === 'available' && !!e.id

/** A season with at least one episode that the server holds. */
export const isHeldSeason = (s: Pick<Season, 'available_count'>) => s.available_count > 0

/** "3 seasons", for every place that counts them. The specials (season 0) are not a season. Undefined when there is none. */
export function seasonsText(seasons: readonly Pick<Season, 'number'>[]): string | undefined {
  const count = seasons.filter((s) => s.number > 0).length
  return count ? `${count} ${count === 1 ? 'season' : 'seasons'}` : undefined
}

/** The seasons and episodes of a series, as moss answers. */
type Guide = ApiAnswer<'get', '/api/v1/series/{id}/episodes'>

/** A guide without the episodes that the server does not hold, and without the seasons that this leaves empty. */
export const heldOnly = (guide: Guide): Guide => ({
  ...guide,
  seasons: guide.seasons.filter(isHeldSeason).map((s) => ({ ...s, episode_count: s.available_count })),
  items: guide.items.filter(isOwned),
})

export type Episode = components['schemas']['Episode']

/** Plays an item. `from` is the place in ms: 0 is the beginning, undefined the place that moss has saved. */
export type Play = (itemId: string, from: number | undefined, label: string, sub?: string, onNavigate?: () => void) => void

/* ---- small helpers ---- */

export const hue = (id: string) => [...id].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 7)

// A picture, or the plain ground colour when there is none (no drawn placeholder).
export const art = (_id: string, url?: string) => (url ? `url("${url}") center / cover` : 'var(--ground)')

/** "Series · S1 E2", or "Series · Special 2" for season 0. */
export const episodeEyebrow = (series: string, s: Season, e: { number: number }) => `${series} · ${s.number === 0 ? `Special ${e.number}` : `S${s.number} E${e.number}`}`

/** "Season 2", or "Specials" for season 0: for chips, buttons and lists, where a season's own name can be too long to tell
    the seasons apart. */
export const seasonLabel = (n: number) => (n === 0 ? 'Specials' : `Season ${n}`)

/** The season's own name ("Entertainment District Arc"), else its label. Only for a place with room for it. */
export const seasonName = (s: Season) => s.title || seasonLabel(s.number)

export const left = (p: Progress) => {
  const min = Math.max(1, Math.round((p.duration_ms - p.position_ms) / 60000))
  return `${min < 60 ? `${min} min` : clock(p.duration_ms - p.position_ms)} left`
}

/** How far in a saved position is, 0 to 1. */
export const share = (p: Progress) => p.position_ms / p.duration_ms

export const minutes = (s?: number) => (s ? `${Math.round(s / 60)} min` : '')

// A bare date (2025-04-18) is read as UTC midnight, so it is shown in UTC too: otherwise a western time zone shows the day before.
export const airDate = (d?: string) => (d ? new Date(d).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric', timeZone: d.length === 10 ? 'UTC' : undefined }) : '')

/** What an administrator sees of an episode's monitoring: whether the row is dimmed (its series, season or episode is
    not monitored). The Monitoring dialog changes the flags. */
/** Why search leaves an episode out: its own flag, its season's or the series' is off (the first that is). */
export type MonitorOff = 'series' | 'season' | 'episode'

export type RowMonitor = { unmonitored: boolean; off?: MonitorOff }

/** The words on the row of an episode that is not here: when it airs; for an administrator (monitoring applies),
    "Missing" when search wants it and "Not monitored" when it does not; for anyone else, "Not downloaded". */
export function notHereText(ep: EpisodeListItem, monitor: RowMonitor | undefined): string {
  const aired = airDate(ep.air_date)
  if (ep.availability === 'unaired') return aired ? `Airs ${aired}` : 'Not aired yet'
  if (!monitor) return 'Not downloaded'
  return monitor.unmonitored ? 'Not monitored' : 'Missing'
}

/* ---- the phone's episode list: compact rows, and a bottom sheet for the one tapped ---- */

/** "S1 · E4", or "Special 2" for season 0. */
export const episodePlace = (s: Season, n: number) => (s.number === 0 ? `Special ${n}` : `S${s.number} · E${n}`)

/** A link out of kownip, for the details' foot. */
export type Link = { label: string; href: string }

/** An episode's key in the list: its id, or "season-number" for one the server does not hold. */
export const episodeKey = (e: EpisodeListItem) => (isOwned(e) ? e.id : `${e.season_number}-${e.number}`)

/* ---- the movie's details and more from the library ---- */

export const language = (code: string) => { try { return new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code } catch { return code } }
