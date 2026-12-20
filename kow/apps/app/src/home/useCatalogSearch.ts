import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useDebounced, type SearchHit } from '@kow/shared'
import { quickSearchQuery } from '../queries/search'

/** Enough hits for the Titles and Libraries groups of the search pane. */
const LIMIT = 20

export interface CatalogSearch {
  titles: SearchHit[]
  libraries: SearchHit[]
  /** Entries of moss's user settings registry. */
  settings: SearchHit[]
  /** A hit's title is the whole query, so "Search online" is not offered. */
  exact: boolean
  loading: boolean
  failed: boolean
}

/** Type-ahead over moss `GET /api/v1/search`. moss ranks the hits and filters them to what the user may see;
    this only splits them into the pane's groups. An empty query asks nothing. */
export function useCatalogSearch(query: string): CatalogSearch {
  const q = query.trim()
  const debounced = useDebounced(q)
  const res = useQuery({
    ...quickSearchQuery(debounced, LIMIT),
    enabled: debounced !== '',
    placeholderData: keepPreviousData,
  })
  const items = q && res.data ? res.data.items : []
  return {
    titles: items.filter((h) => h.kind === 'movie' || h.kind === 'series' || h.kind === 'episode'),
    libraries: items.filter((h) => h.kind === 'library'),
    settings: items.filter((h) => h.kind === 'setting'),
    exact: items.some((h) => h.tier === 'exact' && h.kind !== 'library'),
    loading: q !== '' && (q !== debounced || res.isFetching),
    failed: res.isError,
  }
}
