// The topics of Discover: a type of title, a language, a time and a genre, in any mix ("French Noir Series", "Films Before 1980").
// The address has the open one, and the person pins those they come back to (the `discover` preference on moss).
import { defineKey, type DiscoverTopic } from '@kow/shared'

type Type = DiscoverTopic['type']
type Era = NonNullable<DiscoverTopic['era']>

export const TYPES: readonly { type: Type; name: string }[] = [
  { type: 'anime', name: 'Anime' },
  { type: 'series', name: 'Series' },
  { type: 'films', name: 'Films' },
  { type: 'cartoons', name: 'Cartoons' },
]
const ERAS: readonly Era[] = ['2020s', '2010s', '2000s', '1990s', '1980s', 'before-1980']
/** The most that moss keeps. */
export const MAX_PINS = 20

const isRecord = (raw: unknown): raw is Record<string, unknown> => typeof raw === 'object' && raw !== null && !Array.isArray(raw)

/** What fits of a topic from the address or from moss; nothing without a type. */
export function parseTopic(raw: unknown): DiscoverTopic | undefined {
  if (!isRecord(raw)) return undefined
  const type = TYPES.find((one) => one.type === raw.type)?.type
  if (!type) return undefined
  const era = ERAS.find((one) => one === raw.era)
  const { language, genre } = raw
  return {
    type,
    ...(typeof language === 'string' && /^[a-z]{2}$/.test(language) && { language }),
    ...(era && { era }),
    ...(typeof genre === 'string' && genre.trim() && genre.length <= 40 && { genre }),
  }
}

export const topicKey = ({ type, language, era, genre }: DiscoverTopic): string => [type, language, era, genre].map((part) => part ?? '').join('/')

const languageName = (code: string): string => new Intl.DisplayNames(['en'], { type: 'language' }).of(code) ?? code

/** "French Noir Series", "1980s Films", "Films Before 1980". */
export function topicName({ type, language, era, genre }: DiscoverTopic): string {
  const old = era === 'before-1980'
  const name = TYPES.find((one) => one.type === type)!.name
  return [!old && era, language && languageName(language), genre, name, old && 'Before 1980'].filter(Boolean).join(' ')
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
  const pins = raw.pinned.map(parseTopic).filter((pin) => pin !== undefined)
  return { ...rest, pinned: [...new Map(pins.map((pin) => [topicKey(pin), pin])).values()] }
}

/** The pins and the view, as this browser last knew them. moss holds them for the user (`preferences/follow/docs.ts`). */
export const DISCOVER_CHOICES = defineKey<DiscoverChoices | null>('kow.discover', null, parseChoices)
