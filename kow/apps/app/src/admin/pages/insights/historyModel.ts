/* The words and rules of the History page and the title and person sheets: an episode, a session's length, the play
   method, and the History address a sheet links to. */
import type { InsightsEpisodeRef, InsightsHistoryItem, InsightsTitleRef } from '../../api/queries/insights'
import { formatDuration } from './insightsModel'
import { FILTER_KEYS } from './useInsightsView'

/** Sessions on one page of the History table. */
export const HISTORY_PAGE_SIZE = 50

/** The pages' own History filters, besides the range, the library and the user. */
export const HISTORY_KEYS = ['title_kind', 'title_id', 'client', 'method', 'result'] as const

/** "S01E02", with the number padded to two digits. */
export const episodeCode = (e: Pick<InsightsEpisodeRef, 'season' | 'number'>) =>
  `S${String(e.season).padStart(2, '0')}E${String(e.number).padStart(2, '0')}`

/** "S01E02 · Pilot", or the code alone when the episode has no title. */
export const episodeText = (e: InsightsEpisodeRef) => (e.title ? `${episodeCode(e)} · ${e.title}` : episodeCode(e))

/** What a history row names: the title, and for an episode its code and title after it. A title or episode that was
    removed from the library is said so. */
export function playedText(item: Pick<InsightsHistoryItem, 'title' | 'episode'>): { name: string; episode: string | null } {
  return { name: item.title ? item.title.title : 'Removed Title', episode: item.episode ? episodeText(item.episode) : null }
}

/** The episode of a history row on its show's title page in the app (`/title/<show>?episode=<episode>`), as the
    Download queue links one. Null for a movie, or when the show or the episode no longer exists. */
export function episodeHref(item: Pick<InsightsHistoryItem, 'title' | 'episode'>): string | null {
  if (!item.episode || item.title?.kind !== 'series') return null
  return `/title/${encodeURIComponent(item.title.id)}?episode=${encodeURIComponent(item.episode.id)}`
}

/** How long a session lasted, from its start to its end, or to its last request while it is open or never closed. */
export function sessionMs(item: Pick<InsightsHistoryItem, 'started_at' | 'last_seen_at' | 'ended_at'>): number {
  const end = Date.parse(item.ended_at ?? item.last_seen_at)
  return Math.max(0, end - Date.parse(item.started_at))
}


export const CLIENT_UNKNOWN = 'Unknown Client'

/** The furthest point a person reached, in words: "1 h 12 min of 2 h 3 min (58%)"; without a known length, the point
    alone. A show has no single length, so it gets the point of its last episode. */
export function reachedText(positionMs: number, durationMs: number): string {
  if (durationMs <= 0) return `Reached ${formatDuration(positionMs)}`
  const share = Math.min(100, Math.round((positionMs / durationMs) * 100))
  return `Reached ${formatDuration(positionMs)} of ${formatDuration(durationMs)} (${share}%)`
}

/** The History address that holds the sheet's range, library and user filters, narrowed to one title or one person. The
    range parameters are copied from the page that opens the sheet, so History shows the same days. */
export function historyHref(current: URLSearchParams, narrow: { title: Pick<InsightsTitleRef, 'kind' | 'id'> } | { userId: string }): string {
  const next = new URLSearchParams()
  for (const key of FILTER_KEYS) {
    const value = current.get(key)
    if (value !== null) next.set(key, value)
  }
  if ('title' in narrow) {
    next.set('title_kind', narrow.title.kind)
    next.set('title_id', narrow.title.id)
  } else {
    next.set('user', narrow.userId)
  }
  const query = next.toString()
  return `/playback${query ? `?${query}` : ''}`
}
