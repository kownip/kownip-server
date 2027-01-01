import { defineKey, type components } from '@kow/shared'

/** What moss says about a title for its badges (`TitleBadges`), with the age rating, which is a field of the title. */
export interface BadgeFacts extends Partial<Schemas['TitleBadges']> { content_rating?: string }
type Schemas = components['schemas']

export type BadgeId = NonNullable<Schemas['BadgesPreference']['show']>[number]
export type BadgeCorner = NonNullable<Schemas['BadgesPreference']['corner']>
export type BadgeLook = NonNullable<Schemas['BadgesPreference']['look']>

/** The badges on posters, as the person set them. `show` holds the badges that are on, in their order. */
export interface BadgeSettings { enabled: boolean; show: BadgeId[]; corner: BadgeCorner; look: BadgeLook; ratingIn: Partial<Record<BadgePlace, boolean>> }
/** Where the star rating has a switch of its own. Every other poster goes by `show`. */
export type BadgePlace = keyof NonNullable<Schemas['BadgesPreference']['ratingIn']>

/** Every badge, in the order the settings list those that are off. */
export const BADGES: readonly { id: BadgeId; name: string; about: string }[] = [
  { id: 'resolution', name: 'Quality', about: 'The size of the picture: 4K, 1080p, 720p or SD.' },
  { id: 'unwatched', name: 'Unwatched Episodes', about: 'How many episodes of a series you have not watched.' },
  { id: 'new', name: 'New', about: 'Added in the last 14 days, and you have not started it.' },
  { id: 'hdr', name: 'HDR', about: 'Dolby Vision (DV), HDR10+, HDR10 or HLG.' },
  { id: 'audio', name: 'Sound', about: 'Dolby Atmos, 7.1 or 5.1.' },
  { id: 'rating', name: 'Star Rating', about: 'The score of the title, from the service that your server uses. Discover and Home have their own switch below.' },
  { id: 'content_rating', name: 'Age Rating', about: 'For example PG-13 or TV-MA.' },
  { id: 'status', name: 'Series Status', about: 'Whether a series goes on or has ended.' },
  { id: 'multi_audio', name: 'Several Languages', about: 'The title has sound in two or more languages.' },
]
const IDS = BADGES.map((badge) => badge.id)
export const CORNERS: readonly BadgeCorner[] = ['top-left', 'top-right', 'bottom-left']
export const LOOKS: readonly BadgeLook[] = ['dark', 'light', 'accent']

export const DEFAULT_BADGES: BadgeSettings = { enabled: true, show: ['resolution', 'unwatched', 'new'], corner: 'top-right', look: 'dark', ratingIn: {} }

/** Whether the star rating shows in `place`. In Discover it does until the person turns it off: there they choose something new
    (decision 19). On Home it goes by the other posters until they set it. */
export const ratingShows = ({ show, ratingIn }: BadgeSettings, place?: BadgePlace): boolean =>
  (place && ratingIn[place]) ?? (place === 'discover' || show.includes('rating'))

/** The settings as they are in `place`. A rating that only shows there comes first. */
export function settingsIn(settings: BadgeSettings, place?: BadgePlace): BadgeSettings {
  const on = ratingShows(settings, place)
  if (on === settings.show.includes('rating')) return settings
  return { ...settings, show: on ? ['rating', ...settings.show] : settings.show.filter((id) => id !== 'rating') }
}

/** The badges in `raw` that this client knows, each one once. Not a list: undefined. */
export const parseShow = (raw: unknown): BadgeId[] | undefined => (Array.isArray(raw) ? [...new Set(raw)].filter((id): id is BadgeId => IDS.includes(id as BadgeId)) : undefined)

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)

/** The parts of stored badge choices that fit; one that does not fit is left out, and so has its default. */
export function parseBadges(raw: unknown): Partial<BadgeSettings> | undefined {
  if (!isRecord(raw)) return undefined
  const show = parseShow(raw.show)
  const corner = CORNERS.find((one) => one === raw.corner)
  const look = LOOKS.find((one) => one === raw.look)
  const places = isRecord(raw.ratingIn) ? raw.ratingIn : undefined
  const ratingIn = places && Object.fromEntries((['discover', 'home'] as const).flatMap((place) => (typeof places[place] === 'boolean' ? [[place, places[place]]] : [])))
  return { ...(typeof raw.enabled === 'boolean' && { enabled: raw.enabled }), ...(show && { show }), ...(corner && { corner }), ...(look && { look }), ...(ratingIn && { ratingIn }) }
}

/** What the person chose about the badges, as this browser last knew it. moss holds it for the user (`preferences/follow/docs.ts`).
    `null` until moss has answered once: a poster then has no badge, so that it never shows one that the person turned off. Read it
    with `useBadgeSettings`. */
export const BADGE_CHOICES = defineKey<Partial<BadgeSettings> | null>('kow.badges', null, parseBadges)

/** One badge on a poster: what it shows, and what it says to a screen reader. */
export interface Badge { id: BadgeId; text: string; label: string }

const RESOLUTION = { '2160p': '4K', '1080p': '1080p', '720p': '720p', sd: 'SD' } as const
const HDR = { dolby_vision: ['DV', 'Dolby Vision'], hdr10plus: ['HDR10+', 'HDR10+'], hdr10: ['HDR10', 'HDR10'], hlg: ['HLG', 'HLG'] } as const
const AUDIO = { atmos: ['Atmos', 'Dolby Atmos'], '7.1': ['7.1', '7.1 sound'], '5.1': ['5.1', '5.1 sound'] } as const
const STATUS = { returning: ['Returning', 'returning series'], ended: ['Ended', 'series ended'], canceled: ['Canceled', 'series canceled'] } as const
/** The services as people know them. moss names any other one; the badge then says that name as it is. */
const SOURCES: Record<string, string> = { tmdb: 'TMDB', tvdb: 'TheTVDB', imdb: 'IMDb' }

const of = <K extends string, V>(values: Record<K, V>, key: K | undefined): V | undefined => (key === undefined ? undefined : values[key])
const pair = (id: BadgeId, value: readonly [string, string] | undefined): Badge | undefined => value && { id, text: value[0], label: value[1] }

/** The badge `id` of a title, or undefined when the server does not know it or it does not apply. */
function badge(id: BadgeId, facts: BadgeFacts, now: number): Badge | undefined {
  switch (id) {
    case 'resolution': {
      const text = of(RESOLUTION, facts.resolution)
      return text && { id, text, label: text }
    }
    case 'hdr': return pair(id, of(HDR, facts.hdr))
    case 'audio': return pair(id, of(AUDIO, facts.audio))
    case 'status': return pair(id, of(STATUS, facts.status))
    case 'multi_audio': return facts.multi_audio ? { id, text: 'Multi', label: 'several audio languages' } : undefined
    case 'content_rating': return facts.content_rating ? { id, text: facts.content_rating, label: `rated ${facts.content_rating}` } : undefined
    case 'rating': {
      if (!facts.rating) return undefined
      const score = facts.rating.value.toFixed(1)
      return { id, text: score, label: `${score} on ${SOURCES[facts.rating.source] ?? facts.rating.source}` }
    }
    case 'unwatched': {
      const count = facts.unwatched
      return count ? { id, text: count > 99 ? '99+' : String(count), label: `${count} unwatched ${count === 1 ? 'episode' : 'episodes'}` } : undefined
    }
    case 'new': return facts.new_until && Date.parse(facts.new_until) > now ? { id, text: 'New', label: 'new' } : undefined
  }
}

/** The badges of a title that the person wants to see, in their order. */
export const badgesOf = (facts: BadgeFacts | undefined, settings: BadgeSettings, now = Date.now()): Badge[] =>
  facts && settings.enabled ? settings.show.flatMap((id) => badge(id, facts, now) ?? []) : []

/** The facts in a saved copy of Home, or undefined when they are not whole: the card then shows no badges until moss answers. */
export function parseFacts(raw: unknown): BadgeFacts | undefined {
  if (!isRecord(raw)) return undefined
  const has = (values: object, key: unknown) => key === undefined || (typeof key === 'string' && Object.hasOwn(values, key))
  const { rating, unwatched, new_until: until, multi_audio: multi, content_rating: age } = raw
  const whole = has(RESOLUTION, raw.resolution) && has(HDR, raw.hdr) && has(AUDIO, raw.audio) && has(STATUS, raw.status)
    && (rating === undefined || (isRecord(rating) && typeof rating.source === 'string' && typeof rating.value === 'number'))
    && (unwatched === undefined || typeof unwatched === 'number') && (until === undefined || typeof until === 'string')
    && (multi === undefined || typeof multi === 'boolean') && (age === undefined || typeof age === 'string')
  return whole ? raw : undefined
}
