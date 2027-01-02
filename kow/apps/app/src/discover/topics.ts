// The topics of Discover: shows or movies, a genre, one studio of it, a language, a time and a rating, in any mix ("French Noir Shows",
// "MAPPA Anime Shows", "Fall 2026 Anime Shows", "Movies Before 1980").
// The address has the open one, and the person pins those they come back to (the `discover` preference on moss).
import { defineKey, type DiscoverTopic } from '@kow/shared'

type Type = DiscoverTopic['type']

export const TYPES: readonly { type: Type; name: string }[] = [
  { type: 'movies', name: 'Movies' },
  { type: 'shows', name: 'Shows' },
]
/** The latest releases, a season or some years. moss says which ones there are to choose from; a pin can have an older season. */
const ERA = /^(?:latest|(?:winter|spring|summer|fall)-(?:19|20)\d\d|(?:19|20)\d\d|20\d0s|19[89]0s|before-1980)$/
/** Two days that the person set, the first and the last: `2019-03-01..2020-02-29`. */
const DAYS = /^((?:19|20)\d\d-\d\d-\d\d)\.\.((?:19|20)\d\d-\d\d-\d\d)$/
const isDay = (day: string): boolean => { const at = new Date(`${day}T00:00:00Z`); return !Number.isNaN(at.getTime()) && at.toISOString().startsWith(day) }

/** The first and the last day of an era that the person set; nothing for another era, or when they are no days or in the wrong order. */
export function daysOf(era: string | undefined): [first: string, last: string] | undefined {
  const [, first, last] = DAYS.exec(era ?? '') ?? []
  return first && last && isDay(first) && isDay(last) && first <= last ? [first, last] : undefined
}
/** The lowest ratings to choose from, of 10. */
export const RATINGS = [8, 7, 6] as const
/** The most that moss keeps. */
export const MAX_PINS = 20

const isRecord = (raw: unknown): raw is Record<string, unknown> => typeof raw === 'object' && raw !== null && !Array.isArray(raw)

/** The types that an older kownip had, in its pins and links. Anime and cartoons are genres now. */
const OLD_TYPES: Record<string, { type: Type; inside?: string }> = {
  films: { type: 'movies' }, series: { type: 'shows' }, anime: { type: 'shows', inside: 'anime' }, cartoons: { type: 'shows', inside: 'cartoons' },
}

/** The id of a genre from its name, which older pins and links have: "Sci-Fi & Fantasy" is `sci-fi-fantasy`. */
function genreId(name: string, inside?: string): string {
  const id = name.trim().toLowerCase().replaceAll(' & ', '-').replaceAll(' ', '-')
  if (inside) return `${id === 'action-adventure' ? 'adventure' : id}-${inside}`
  return id === 'historical' ? 'history' : id
}

/** `anime` or `cartoons` for that genre and for one inside it (`adventure-anime`): the genre whose chip is chosen. */
export const outerGenre = (genre: string | undefined): string | undefined => /(?:^|-)(anime|cartoons)$/.exec(genre ?? '')?.[1] ?? genre

/** Whether two genres have the same studios: anime has its own, cartoons too, and all others share those of live action. */
export function sameStudios(a: string | undefined, b: string | undefined): boolean {
  const world = (genre: string | undefined) => { const outer = outerGenre(genre); return outer === 'anime' || outer === 'cartoons' ? outer : outer && 'live' }
  return world(a) !== undefined && world(a) === world(b)
}

/** Anime is only Japanese, and Japanese cartoons are anime. */
const speaks = (genre: string | undefined, language: string): boolean => {
  const outer = outerGenre(genre)
  return outer !== 'anime' && !(outer === 'cartoons' && language === 'ja')
}

/** What fits of a topic from the address or from moss; nothing without a type. */
export function parseTopic(raw: unknown): DiscoverTopic | undefined {
  if (!isRecord(raw)) return undefined
  const old = typeof raw.type === 'string' && Object.hasOwn(OLD_TYPES, raw.type) ? OLD_TYPES[raw.type] : undefined
  const type = old?.type ?? TYPES.find((one) => one.type === raw.type)?.type
  if (!type) return undefined
  const era = typeof raw.era === 'string' && (ERA.test(raw.era) || daysOf(raw.era)) ? raw.era : undefined
  // A number in a pin, text in the address.
  const rating = RATINGS.find((one) => String(one) === String(raw.rating))
  const named = typeof raw.genre === 'string' && raw.genre.trim() ? genreId(raw.genre, old?.inside) : old?.inside
  const genre = named && /^[a-z-]{1,40}$/.test(named) ? named : undefined
  const studio = genre && typeof raw.studio === 'string' && /^[a-z0-9-]{1,40}$/.test(raw.studio) ? raw.studio : undefined
  const language = typeof raw.language === 'string' && /^[a-z]{2}$/.test(raw.language) && speaks(genre, raw.language) ? raw.language : undefined
  return { type, ...(genre && { genre }), ...(studio && { studio }), ...(language && { language }), ...(era && { era }), ...(rating && { rating }) }
}

/** The topic with another genre. A language and a studio that the genre does not have go. */
export function withGenre({ language, studio, ...topic }: DiscoverTopic, genre: string | undefined): DiscoverTopic {
  return { ...topic, genre, ...(studio && sameStudios(topic.genre, genre) && { studio }), ...(language && speaks(genre, language) && { language }) }
}

export const topicKey = ({ type, genre, studio, language, era, rating }: DiscoverTopic): string => [type, genre, language, era, studio, rating].map((part) => part ?? '').join('/')

/** The query of the address that opens a topic. */
export const topicSearch = (topic: DiscoverTopic | undefined): string =>
  new URLSearchParams(Object.entries(topic ?? {}).flatMap(([name, value]) => (value ? [[name, String(value)]] : []))).toString()

/** Whether it is more than a type: a tab of its own. */
export const isNarrow = ({ genre, language, era, rating }: DiscoverTopic): boolean => Boolean(genre || language || era || rating)

export const languageName = (code: string): string => new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code

const words = (id: string): string => id.split('-').filter(Boolean).map((word) => word[0]!.toUpperCase() + word.slice(1)).join(' ')

const DATES = new Intl.DateTimeFormat('en-US', { dateStyle: 'medium', timeZone: 'UTC' })

/** "Fall 2026", "2019", "1990s", "Before 1980", "Mar 1, 2019 – Feb 29, 2020". */
export function eraName(id: string): string {
  const days = daysOf(id)
  // The spaces around its dash are thin ones.
  return days ? DATES.formatRange(new Date(days[0]), new Date(days[1])).replace(/\s*–\s*/, ' – ') : wordsOfEra(id)
}
const wordsOfEra = (id: string): string => (id === 'latest' ? 'Latest Releases' : /^\d/.test(id) ? id : words(id))

/** The names that the words of their id do not give. */
const GENRE_NAMES: [id: string, name: string][] = [
  ['action-adventure', 'Action & Adventure'], ['sci-fi-fantasy', 'Sci-Fi & Fantasy'], ['post-apocalyptic', 'Post-Apocalyptic'], ['slice-of-life', 'Slice of Life'],
]

/** "Noir", "Adventure Anime". A pin has only the id, and its tab is there before moss has answered. */
export function genreName(id: string): string {
  const [known, name] = GENRE_NAMES.find(([known]) => id === known || id.startsWith(`${known}-`)) ?? ['', '']
  return [name, words(id.slice(known.length))].filter(Boolean).join(' ')
}

/** The names that the words of their id do not give, as moss has them (`crates/search/src/discover/studio.rs`; `topics.test.ts` compares). */
const STUDIO_NAMES: Record<string, string> = {
  'a-1-pictures': 'A-1 Pictures', cloverworks: 'CloverWorks', 'comix-wave-films': 'CoMix Wave Films', mappa: 'MAPPA', 'production-ig': 'Production I.G',
  ufotable: 'ufotable', 'dreamworks-animation': 'DreamWorks Animation', 'hanna-barbera': 'Hanna-Barbera', 'warner-bros-animation': 'Warner Bros. Animation',
  'dc-studios': 'DC Studios', amc: 'AMC', 'apple-tv': 'Apple TV', bbc: 'BBC', 'disney-plus': 'Disney+', fx: 'FX', hbo: 'HBO', tvn: 'tvN',
}

/** "MAPPA", "Kyoto Animation". The tab of a pin is there before moss has answered, as with a genre. */
export const studioName = (id: string): string => STUDIO_NAMES[id] ?? words(id)

/** "French Noir Shows", "Fall 2026 Anime Shows", "Latest Movies", "1980s Movies", "Movies Before 1980", "Noir Movies Rated 8+". */
export function topicName({ type, genre, studio, language, era, rating }: DiscoverTopic): string {
  const last = era === 'before-1980' || daysOf(era) !== undefined
  const name = TYPES.find((one) => one.type === type)!.name
  return [era === 'latest' ? 'Latest' : !last && era && eraName(era), language && languageName(language), studio && studioName(studio), genre && genreName(genre), name, last && era && eraName(era), rating && `Rated ${rating}+`].filter(Boolean).join(' ')
}

/** How the page shows its titles: a band of tiles for each row, or a line for each. An older kownip had a third view, and who chose it gets bands. */
export const VIEWS = ['bands', 'shelves'] as const
export type View = (typeof VIEWS)[number]

export interface DiscoverChoices { pinned?: DiscoverTopic[]; view?: View }

function parseChoices(raw: unknown): DiscoverChoices | undefined {
  if (!isRecord(raw)) return undefined
  const view = VIEWS.find((one) => one === raw.view)
  const rest = view ? { view } : {}
  if (!Array.isArray(raw.pinned)) return rest
  // A type alone has a tab already.
  const pins = raw.pinned.map(parseTopic).filter((pin) => pin !== undefined && isNarrow(pin)) as DiscoverTopic[]
  return { ...rest, pinned: [...new Map(pins.map((pin) => [topicKey(pin), pin])).values()] }
}

/** The pins and the view, as this browser last knew them. moss holds them for the user (`preferences/follow/docs.ts`). */
export const DISCOVER_CHOICES = defineKey<DiscoverChoices | null>('kow.discover', null, parseChoices)
