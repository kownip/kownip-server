import { queryOptions, useQueryClient } from '@tanstack/react-query'
import { POLL, getDiscover, type DiscoverAnswer, type DiscoverTopic } from '@kow/shared'
import { sameStudios } from '../discover/topics'

/** The rows of the Discover page, or of one topic of it. Asked again while moss makes the first page. Rows that are on the screen
    stay as they are while moss makes newer ones: those come the next time the page opens. */
export const discoverQuery = (topic?: DiscoverTopic) =>
  queryOptions({
    queryKey: ['discover', topic?.type ?? '', topic?.genre ?? '', topic?.language ?? '', topic?.era ?? '', topic?.studio ?? '', topic?.rating ?? ''],
    queryFn: () => getDiscover(topic),
    refetchInterval: (query) => (waiting(query.state.data) ? POLL.live : false),
  })

/** Whether moss makes the person's first page now, so there is nothing to show yet. */
export const waiting = (page: DiscoverAnswer | undefined) => page?.status === 'building' && page.rows.length === 0

/** The genres of a type. Each page of the type has the same ones, so they stay on the screen while another page comes. */
export function useGenres(type: DiscoverTopic['type'] | undefined, page: DiscoverAnswer | undefined): DiscoverAnswer['genres'] {
  const client = useQueryClient()
  if (page) return page.genres
  return client.getQueriesData<DiscoverAnswer>({ queryKey: ['discover', type] }).find(([, known]) => known)?.[1]?.genres ?? []
}

/** The studios of a genre, in the same way: those of another genre with the same ones, until the page is here. */
export function useStudios(topic: DiscoverTopic | undefined, page: DiscoverAnswer | undefined): DiscoverAnswer['studios'] {
  const client = useQueryClient()
  if (page) return page.studios
  const known = client.getQueriesData<DiscoverAnswer>({ queryKey: ['discover', topic?.type ?? ''] })
  return known.find(([key, answer]) => answer && sameStudios(topic?.genre, String(key[2]) || undefined))?.[1]?.studios ?? []
}
