import { infiniteQueryOptions, queryOptions } from '@tanstack/react-query'
import { adminSearch, listSettingAreas, searchCatalog, searchOnline, type SearchKind } from '@kow/shared'

/** Keys of the catalog search: the quick pane on Home and the results page. `all` marks both old. `online` is
    what the metadata providers find. */
export const searchKeys = {
  all: ['search'] as const,
  online: ['search-online'] as const,
  quick: (q: string) => ['search', q] as const,
  series: (q: string) => ['search', 'series', q] as const,
  page: (q: string, kinds: string, libraryId: string) => ['search', 'page', q, kinds, libraryId] as const,
}

/** The first hits for the search pane on Home. */
export const quickSearchQuery = (q: string, limit: number) => queryOptions({ queryKey: searchKeys.quick(q), queryFn: () => searchCatalog({ q, limit }) })

/** The series of the library that match, for Add shows. A hit of a provider (`discovery`) is not in the library. */
export const seriesSearchQuery = (q: string) =>
  queryOptions({ queryKey: searchKeys.series(q), queryFn: () => searchCatalog({ q, kinds: ['series'], limit: 20 }), select: (page) => page.items.filter((hit) => hit.kind === 'series' && !hit.discovery) })

/** The catalog hits of the results page, a page at a time. */
export const searchPageQuery = (q: string, kinds: SearchKind[], libraryId: string) =>
  infiniteQueryOptions({
    queryKey: searchKeys.page(q, kinds.join(','), libraryId),
    queryFn: ({ pageParam }) => searchCatalog({ q, kinds, libraryId: libraryId || undefined, limit: 20, cursor: pageParam }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  })

/** What the metadata providers find. */
export const onlineSearchQuery = (q: string, kinds: ('movie' | 'series')[], year: number | undefined) =>
  queryOptions({ queryKey: [...searchKeys.online, q, kinds.join(','), year], queryFn: () => searchOnline({ q, kinds, year }), staleTime: 5 * 60_000 })

/** The portal's pages, settings, users, files and jobs. */
export const adminSearchQuery = (q: string) => queryOptions({ queryKey: ['admin-search', q], queryFn: () => adminSearch(q), staleTime: 15_000 })

/** The settings that a dotted query (`playback.`) can complete to. */
export const settingAreasQuery = () => queryOptions({ queryKey: ['setting-areas'], queryFn: listSettingAreas, staleTime: 5 * 60_000 })
