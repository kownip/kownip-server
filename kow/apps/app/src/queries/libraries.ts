import { infiniteQueryOptions, queryOptions, useMutation, useQueryClient } from '@tanstack/react-query'
import { api, describeError, jobsKeys, libraryKeys, scanKeys, useToast, type components } from '@kow/shared'
import { jobsChanged } from '../changed'

export type Library = components['schemas']['Library']
export type TitleSort = components['parameters']['TitleSort']

export const loadLibraryTitles = (id: string, query: { limit: number; sort?: TitleSort; looked_up?: boolean }, priority?: RequestPriority) =>
  api.get('/api/v1/libraries/{id}/titles', { path: { id }, query, priority })

/** A library's newest titles, for a poster strip. */
export const recentTitlesQuery = (libraryId: string, limit: number) =>
  queryOptions({
    queryKey: ['library-recent', libraryId, limit],
    queryFn: () => loadLibraryTitles(libraryId, { sort: 'added_desc', limit }),
    staleTime: 60_000,
  })

/** The titles of a library, a page at a time. `requested` adds the monitored titles that have no file yet. `find` is a
    title search: moss runs it over the whole library, with the other filters. */
export const allTitlesQuery = ({ id, sort, genre, collection, requested, find }: { id: string; sort: TitleSort; genre: string; collection: string; requested: boolean; find: string }) =>
  infiniteQueryOptions({
    queryKey: ['library-all', id, sort, genre, collection, requested, find],
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) => api.get('/api/v1/titles', {
      query: { limit: 50, cursor: pageParam, sort, requested, library_id: [id], genre: genre || undefined, collection_id: collection || undefined, q: find || undefined },
    }),
    getNextPageParam: (page) => page.next_cursor ?? undefined,
    staleTime: 60_000,
  })

/** The first page of a library's titles, for its genres: moss has no list of them. */
export const libraryGenresQuery = (id: string, requested: boolean) =>
  queryOptions({ queryKey: ['library-genres', id, requested], queryFn: () => api.get('/api/v1/titles', { query: { limit: 50, requested, library_id: [id] } }), staleTime: 60_000 })

/** The collections of a movie library. */
export const libraryCollectionsQuery = (id: string) =>
  queryOptions({
    queryKey: ['library-collections', id],
    queryFn: () => api.get('/api/v1/libraries/{id}/collections', { path: { id }, query: { limit: 100 } }),
    staleTime: 60_000,
  })

export const scanLibrary = (id: string) => api.post('/api/v1/libraries/{id}/scan', { path: { id } })
export const refreshLibraryMetadata = (id: string) => api.post('/api/v1/libraries/{id}/metadata/refresh', { path: { id } })

/** Scan one library from its page (an admin only). The portal has its own copy in `admin/api/queries/libraries.ts`; this
    one keeps the admin chunk out of the app's bundle. */
export function useScanLibrary() {
  const queryClient = useQueryClient()
  const toast = useToast()
  return useMutation({
    mutationFn: scanLibrary,
    onSuccess: (started, id) => {
      toast(started?.promoted ? 'Already running, moved to the front.' : 'Scan started.')
      jobsChanged(queryClient)
      void queryClient.invalidateQueries({ queryKey: jobsKeys.all })
      void queryClient.invalidateQueries({ queryKey: scanKeys.library(id) })
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all })
    },
    onError: (error) => toast(describeError(error, "Couldn't start the scan").message),
  })
}
