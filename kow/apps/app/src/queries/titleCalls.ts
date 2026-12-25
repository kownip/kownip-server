import { ApiError, api, type components } from '@kow/shared'
import type { BadgeFacts } from '../badges/model'

/* The calls behind `titles.ts`: movies, series and episodes. They are a module of their own so that a test can replace
   them. */

export type Movie = components['schemas']['Movie']
export type Series = components['schemas']['Series']
export type Episode = components['schemas']['Episode']
export type SeasonDetail = components['schemas']['SeasonDetail']
export type VideoFile = components['schemas']['VideoFile']
export type ContinueItem = components['schemas']['ContinueItem']

/** What moss says of an id alone: the kind, and the movie, series or episode. */
export type Item = components['schemas']['Item']
/** A title page's answer. */
export type LoadedTitle = Exclude<Item, { kind: 'episode' }>
/** What the player can play. */
export type PlayableItem = Exclude<Item, { kind: 'series' }>

const isNotFound = (err: unknown) => err instanceof ApiError && err.status === 404

export const loadMovie = (id: string, priority?: RequestPriority) => api.get('/api/v1/movies/{id}', { path: { id }, priority })
export const loadSeries = (id: string, priority?: RequestPriority) => api.get('/api/v1/series/{id}', { path: { id }, priority })
export const loadEpisode = (id: string, priority?: RequestPriority) => api.get('/api/v1/episodes/{id}', { path: { id }, priority })

/** The detail of a title whose kind is known. */
export const loadDetail = (kind: 'movie' | 'series', id: string, priority?: RequestPriority) =>
  api.get(kind === 'movie' ? '/api/v1/movies/{id}' : '/api/v1/series/{id}', { path: { id }, priority })

/** An item whose kind is not known, in one request. */
const loadAny = (id: string) => api.get('/api/v1/items/{id}', { path: { id } })
const wrongKind = (what: string) => new ApiError(404, 'not_found', `${what} not found`)

/** A title id is a movie or a series. */
export async function loadTitle(id: string): Promise<LoadedTitle> {
  const item = await loadAny(id)
  if (item.kind === 'episode') throw wrongKind('title')
  return item
}

/** An item id is a movie or an episode. */
export async function loadItem(id: string): Promise<PlayableItem> {
  const item = await loadAny(id)
  if (item.kind === 'series') throw wrongKind('item')
  return item
}

/** Every season and episode of a series, the ones the server does not hold included. */
export const loadSeriesEpisodes = (id: string) => api.get('/api/v1/series/{id}/episodes', { path: { id } })

/** One season with its cast and crew, or null for a season that only the provider's guide lists (moss answers 404). */
export async function loadSeason(seriesId: string, number: number): Promise<SeasonDetail | null> {
  try {
    return await api.get('/api/v1/series/{id}/seasons/{number}', { path: { id: seriesId, number } })
  } catch (err) {
    if (!isNotFound(err)) throw err
    return null
  }
}

export const loadSeriesProgress = (id: string) => api.get('/api/v1/series/{id}/progress', { path: { id } })

export const loadLibrary = (id: string) => api.get('/api/v1/libraries/{id}', { path: { id } })

export const loadContinue = (limit?: number, priority?: RequestPriority) => api.get('/api/v1/continue-watching', { query: { limit }, priority })
/** Takes a movie, or the whole series of an episode, off Continue watching. Every place and watched mark stays. */
export const removeFromContinue = (id: string) => api.delete('/api/v1/continue-watching/{id}', { path: { id } })
export const putBackOnContinue = (id: string) => api.put('/api/v1/continue-watching/{id}', { path: { id } })

/** A title to offer on another title's page: its id, name, year and poster. */
export interface MoreTitle { id: string; title: string; year?: number; poster?: string; kind: 'movie' | 'series'; badges: BadgeFacts }

export async function loadMore(libraryId: string): Promise<MoreTitle[]> {
  const { items } = await api.get('/api/v1/libraries/{id}/titles', { path: { id: libraryId }, query: { limit: 24 } })
  return items.map((t) => ({ id: t.id, title: t.title, year: t.year, kind: t.kind, poster: t.poster_url, badges: { ...t.badges, content_rating: t.content_rating } }))
}

/** The files of a movie or an episode, and which of the two the item is. An episode also names its series. */
export interface ItemFiles { kind: 'movie' | 'episode'; files: VideoFile[]; seriesId?: string }

/** The files of a movie or an episode, for the player's menus and messages. The player is given an item id and not its
    kind. */
export async function loadFiles(id: string): Promise<ItemFiles> {
  const item = await loadItem(id)
  return item.kind === 'movie' ? { kind: 'movie', files: item.movie.files } : { kind: 'episode', files: item.episode.files, seriesId: item.episode.series_id }
}
