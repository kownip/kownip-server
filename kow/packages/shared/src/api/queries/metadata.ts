import { queryOptions, skipToken } from '@tanstack/react-query'
import { getTitleDetails, getTitleMetadata, getTitleSeason, listSimilarTitles } from '../search'

/** A title's stored provider record. An id of `undefined` gives a query that does not run. */
export const titleMetadataKeys = { all: ['title-metadata'] as const, one: (id: string | undefined) => ['title-metadata', id] as const }
export const titleMetadataQuery = (id: string | undefined) =>
  queryOptions({ queryKey: titleMetadataKeys.one(id), queryFn: id === undefined ? skipToken : () => getTitleMetadata(id) })

/** A title's details from its provider. Its key is apart from `titleMetadataKeys`, so a change to the stored record does
    not ask the provider again. A failure is not retried: moss has tried the provider already. */
export const titleDetailsQuery = (id: string) =>
  queryOptions({ queryKey: ['title-details', id] as const, queryFn: () => getTitleDetails(id), staleTime: 10 * 60_000, retry: false })

/** The episodes of a season and the titles like a title, also from the provider: kept and not retried, as its details are. */
export const titleSeasonQuery = (id: string, number: number) =>
  queryOptions({ queryKey: ['title-details', id, 'season', number] as const, queryFn: () => getTitleSeason(id, number), staleTime: 10 * 60_000, retry: false })
export const similarTitlesQuery = (id: string) =>
  queryOptions({ queryKey: ['title-details', id, 'similar'] as const, queryFn: () => listSimilarTitles(id), staleTime: 10 * 60_000, retry: false })
