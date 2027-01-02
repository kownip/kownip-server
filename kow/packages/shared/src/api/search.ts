import { withImageWidth } from './images'
import { api, type ApiAnswer } from './client'
import type { components } from './schema'
import { clearStored, defineKey, readStored, writeStored } from '../storage'
import { STORAGE_KEYS } from '../storageKeys'

/* moss search (spec 0.27.0); the shapes come from the spec. */

/** The kinds moss searches today. moss may add more; a client skips hits of kinds it does not know. */
export type SearchKind = 'movie' | 'series' | 'episode' | 'library' | 'setting'

export type SearchHit = components['schemas']['SearchHit']
export type AdminSearchHit = components['schemas']['AdminSearchHit']

/** The longest search text moss takes (`q`, at most this many characters). Every search box takes at most this. */
export const SEARCH_MAX = 200

/** `q` as moss takes it: without the outer spaces, cut to [`SEARCH_MAX`]. Text from the address can be longer. */
export const searchText = (q: string): string => [...q.trim()].slice(0, SEARCH_MAX).join('')

/** moss matches letters and digits only. A text with none (an emoji, punctuation) finds nothing, and moss refuses
    it online, so no search is sent for it. */
const searchable = (q: string): boolean => /[\p{L}\p{Nd}]/u.test(q)

export interface SearchParams {
  q: string
  kinds?: SearchKind[]
  libraryId?: string
  /** 1 to 50; moss defaults to 20. */
  limit?: number
  cursor?: string
}

/** One page of search hits, best first. moss filters them to what the signed-in user may see. */
export const searchCatalog = ({ q, kinds, libraryId, limit, cursor }: SearchParams): Promise<ApiAnswer<'get', '/api/v1/search'>> =>
  // The kinds go in one value (`movie,series`).
  searchable(q)
    ? api.get('/api/v1/search', { query: { q: searchText(q), kind: kinds?.length ? [kinds.join(',')] : undefined, library_id: libraryId || undefined, limit: limit || undefined, cursor: cursor || undefined } })
    : Promise.resolve({ items: [], next_cursor: null })

/** A poster URL a page can load: moss paths get the API base, provider URLs (discovery hits) stay on their host. With
    `width`, the picture is asked for at that width (see images.ts). */
export function posterSrc(url: string | undefined, apiBase: string, width?: number): string | undefined {
  if (!url) return undefined
  const src = /^https?:\/\//.test(url) ? url : `${apiBase}${url}`
  return width ? withImageWidth(src, width) : src
}

/** Asks moss to search the metadata providers (TMDB) for `q`. moss stores what they return, so later type-ahead
    finds it too. Answers 429 `rate_limited` (with `retryAfter`) and 403 `online_search_disabled` per its policy. */
export const searchOnline = ({ q, kinds, year }: { q: string; kinds?: ('movie' | 'series')[]; year?: number }): Promise<ApiAnswer<'get', '/api/v1/search/online'>> =>
  searchable(q)
    ? api.get('/api/v1/search/online', { query: { q: searchText(q), kind: kinds, year: year || undefined } })
    : Promise.resolve({ items: [], providers: [] })

export type DiscoverAnswer = ApiAnswer<'get', '/api/v1/discover'>

/** A part of Discover: shows or movies, and only what is of one genre, in one language or from one time. */
export type DiscoverTopic = components['schemas']['DiscoverTopic']

/** The person's Discover page: rows of titles like what they watch, then what is popular on streaming services. With a topic, a
    row for each genre of its type, or the titles of its one genre in a few rows. */
export const getDiscover = (topic?: DiscoverTopic) =>
  api.get('/api/v1/discover', { query: topic ? { type: topic.type, genre: topic.genre, studio: topic.studio, language: topic.language, era: topic.era, rating: topic.rating } : {} })

export const getTitleMetadata = (id: string) => api.get('/api/v1/metadata/{id}', { path: { id } })

/** A film's or series' stored record with what its provider says now: a backdrop, the cast and crew, the ids and the
    seasons. moss asks the provider, so it can be slow or fail. */
export const getTitleDetails = (id: string) => api.get('/api/v1/metadata/{id}/details', { path: { id } })

/** A season of a series with its episodes, as its provider lists them: also of a series that no library has. */
export const getTitleSeason = (id: string, number: number) => api.get('/api/v1/metadata/{id}/seasons/{number}', { path: { id, number } })

/** What TMDB recommends beside a film or series, as search hits. */
export const listSimilarTitles = (id: string) => api.get('/api/v1/metadata/{id}/similar', { path: { id } })

export type SettingArea = ApiAnswer<'get', '/api/v1/search/areas'>['items'][number]
type SettingAreaKey = SettingArea['keys'][number]

/** The settings areas and keys the signed-in user may search, for suggestions. */
export const listSettingAreas = () => api.get('/api/v1/search/areas')

/** Completions for a query typed in the dotted form (`playback.`, `user.play`). A bare `.`, `user.` or `admin.`
    suggests areas; `<area>.` and `<area>.<start>` suggest keys of that area (`playback.audio_language`). Nothing
    for a query without a dot. At most `max`. */
export function settingSuggestions(areas: SettingArea[], query: string, max = 5): string[] {
  const q = query.trim().toLowerCase()
  if (!q.includes('.')) return []
  const parts = q.split('.')
  let scope: 'user' | 'admin' | undefined
  if (parts.length > 1 && (parts[0] === 'user' || parts[0] === 'admin')) scope = parts.shift() as 'user' | 'admin'
  if (parts[0] === 'settings' && parts.length > 1) parts.shift()
  const [area = '', ...rest] = parts
  const start = rest.join(' ').trim()
  const inScope = (k: SettingAreaKey) => !scope || k.scope === scope
  const prefix = scope ? `${scope}.` : ''
  if (parts.length === 1 || area === '') {
    // Still typing the area (`.`, `user.`, `admin.` or `user.play`).
    return areas.filter((a) => a.area.startsWith(area) && a.keys.some(inScope)).map((a) => `${prefix}${a.area}.`).slice(0, max)
  }
  const found = areas.find((a) => a.area === area) ?? areas.find((a) => a.area.startsWith(area))
  if (!found) return []
  const words = start.split(/\s+/).filter(Boolean)
  return found.keys
    .filter(inScope)
    .filter((k) => words.every((w) => k.key.replace(/_/g, ' ').split(' ').some((x) => x.startsWith(w)) || k.label.toLowerCase().includes(w)))
    .map((k) => `${prefix}${found.area}.${k.key}`)
    .slice(0, max)
}

export const adminSearch = (q: string, limit = 5): Promise<ApiAnswer<'get', '/api/v1/admin/search'>> =>
  searchable(q) ? api.get('/api/v1/admin/search', { query: { q: searchText(q), limit } }) : Promise.resolve({ items: [] })

/** Recent searches: newest first, de-duplicated, capped. They follow the user (moss key `recent-searches`). */
export const RECENT_MAX = 8
export const RECENT_SEARCHES = defineKey<string[]>(STORAGE_KEYS.recentSearches, [], (raw) =>
  Array.isArray(raw) ? raw.filter((x): x is string => typeof x === 'string').slice(0, RECENT_MAX) : undefined)

export const recentSearches = (): string[] => readStored(RECENT_SEARCHES)

export function rememberSearch(q: string): string[] {
  const query = q.trim()
  if (!query) return recentSearches()
  const next = [query, ...recentSearches().filter((r) => r.toLowerCase() !== query.toLowerCase())].slice(0, RECENT_MAX)
  writeStored(RECENT_SEARCHES, next)
  return next
}

/** The person clears the list. An empty list, not a removed key: it is a value, and it follows the user to other devices. */
export function clearRecentSearches() {
  writeStored(RECENT_SEARCHES, [])
}

/** Drops the list from this browser only, when a session ends: it is not sent to moss, so the person's list there stays. */
export function forgetRecentSearches() {
  clearStored(RECENT_SEARCHES)
}

/** Where each user setting is edited: the preferences section, its tab and the row to highlight. */
const USER_SETTING_ROWS: Record<string, string> = {
  'user.settings.playback.audio_language': '/preferences/player?tab=audio&setting=audio-lang',
  'user.settings.playback.subtitle_language': '/preferences/player?tab=subtitles&setting=sub-lang',
  'user.settings.playback.autoplay_next_episode': '/preferences/player?tab=video&setting=autoplay-next',
  'user.settings.playback.seek_seconds': '/preferences/player?tab=video&setting=seek-seconds',
  'user.settings.playback.quality': '/preferences/player?tab=video&setting=quality',
  'user.settings.playback.hide_controls_seconds': '/preferences/player?tab=video&setting=hide-controls',
  'user.settings.playback.skip_buttons': '/preferences/player?tab=video&setting=skip-buttons',
  'user.settings.playback.remember_volume': '/preferences/player?tab=video&setting=remember-volume',
  'user.settings.subtitles.style': '/preferences/player?tab=subtitles&setting=sub-style',
  'user.settings.appearance.scheme': '/preferences/appearance?tab=theme&setting=accent',
}

/** Where a settings hit opens. A server setting (`admin.settings.*`) opens the admin settings page, which finds
    its tab and row from `setting`. A user setting opens its preferences row; one this client has no row for
    opens the preferences page. */
export function settingHitPath(id: string): string {
  if (id.startsWith('admin.')) return `/admin/settings?${new URLSearchParams({ setting: id })}`
  return USER_SETTING_ROWS[id] ?? '/preferences'
}

/** Where a hit opens in the client, built from its kind and ids (moss returns no URLs). Undefined for a kind
    this client does not know. */
export function searchHitPath(hit: SearchHit): string | undefined {
  if (hit.discovery) return `/discover/${hit.id}`
  switch (hit.kind) {
    case 'movie':
    case 'series':
      return `/title/${hit.id}`
    case 'episode':
      return hit.parent ? `/title/${hit.parent.id}?episode=${hit.id}` : undefined
    case 'library':
      return `/library/${hit.id}`
    case 'setting':
      return settingHitPath(hit.id)
    default:
      return undefined
  }
}
