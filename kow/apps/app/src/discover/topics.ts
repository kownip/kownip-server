// The topics of Discover: shows or movies, a genre, a language and a time, in any mix ("French Noir Shows", "Movies Before 1980").
// The address has the open one, and the person pins those they come back to (the `discover` preference on moss).
import { defineKey, type DiscoverTopic } from '@kow/shared'

type Type = DiscoverTopic['type']
type Era = NonNullable<DiscoverTopic['era']>

export const TYPES: readonly { type: Type; name: string }[] = [
  { type: 'movies', name: 'Movies' },
  { type: 'shows', name: 'Shows' },
]
const ERAS: readonly Era[] = ['2020s', '2010s', '2000s', '1990s', '1980s', 'before-1980']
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
  const era = ERAS.find((one) => one === raw.era)
  const named = typeof raw.genre === 'string' && raw.genre.trim() ? genreId(raw.genre, old?.inside) : old?.inside
  const genre = named && /^[a-z-]{1,40}$/.test(named) ? named : undefined
  const language = typeof raw.language === 'string' && /^[a-z]{2}$/.test(raw.language) && speaks(genre, raw.language) ? raw.language : undefined
  return { type, ...(genre && { genre }), ...(language && { language }), ...(era && { era }) }
}

/** The topic with another genre. A language that the genre does not have goes. */
export function withGenre({ language, ...topic }: DiscoverTopic, genre: string | undefined): DiscoverTopic {
  return { ...topic, genre, ...(language && speaks(genre, language) && { language }) }
}

export const topicKey = ({ type, genre, language, era }: DiscoverTopic): string => [type, genre, language, era].map((part) => part ?? '').join('/')

/** The query of the address that opens a topic. */
export const topicSearch = (topic: DiscoverTopic | undefined): string =>
  new URLSearchParams(Object.entries(topic ?? {}).filter((entry): entry is [string, string] => Boolean(entry[1]))).toString()

/** Whether it is more than a type: a tab of its own. */
export const isNarrow = ({ genre, language, era }: DiscoverTopic): boolean => Boolean(genre || language || era)

export const languageName = (code: string): string => new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code

export const eraName = (id: string): string => (id === 'before-1980' ? 'Before 1980' : id)

/** The names that the words of their id do not give. */
const GENRE_NAMES: [id: string, name: string][] = [
  ['action-adventure', 'Action & Adventure'], ['sci-fi-fantasy', 'Sci-Fi & Fantasy'], ['post-apocalyptic', 'Post-Apocalyptic'], ['slice-of-life', 'Slice of Life'],
]

/** "Noir", "Adventure Anime". A pin has only the id, and its tab is there before moss has answered. */
export function genreName(id: string): string {
  const [known, name] = GENRE_NAMES.find(([known]) => id === known || id.startsWith(`${known}-`)) ?? ['', '']
  const words = id.slice(known.length).split('-').filter(Boolean).map((word) => word[0]!.toUpperCase() + word.slice(1))
  return [name, ...words].filter(Boolean).join(' ')
}

/** "French Noir Shows", "1980s Movies", "Movies Before 1980". */
export function topicName({ type, genre, language, era }: DiscoverTopic): string {
  const old = era === 'before-1980'
  const name = TYPES.find((one) => one.type === type)!.name
  return [!old && era, language && languageName(language), genre && genreName(genre), name, old && eraName(era)].filter(Boolean).join(' ')
}

/** How the page shows its titles: a band of tiles for each row, all of them mixed, or a line for each row. */
export const VIEWS = ['bands', 'wall', 'shelves'] as const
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
