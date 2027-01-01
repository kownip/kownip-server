import { queryOptions } from '@tanstack/react-query'
import { POLL, getDiscover, type DiscoverAnswer } from '@kow/shared'

/** The rows of the Discover page. Asked again while moss makes the first page. Rows that are on the screen stay as they are
    while moss makes newer ones: those come the next time the page opens. */
export const discoverQuery = () =>
  queryOptions({
    queryKey: ['discover'],
    queryFn: getDiscover,
    refetchInterval: (query) => (waiting(query.state.data) ? POLL.live : false),
  })

/** Whether moss makes the person's first page now, so there is nothing to show yet. */
export const waiting = (page: DiscoverAnswer | undefined) => page?.status === 'building' && page.rows.length === 0
