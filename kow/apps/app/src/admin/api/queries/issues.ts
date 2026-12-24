/* The issues users send. Admin only. */
import { useEffect, useRef } from 'react'
import { queryOptions, skipToken, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { POLL, api, issueKeys, issueSummaryKeys, issuesKeys, on404, type components } from '@kow/shared'

export type Issue = components['schemas']['Issue']
export type IssueStatus = Issue['status']

export const issueSummaryQuery = () => queryOptions({ queryKey: issueSummaryKeys.all, queryFn: () => api.get('/api/v1/admin/issues/summary') })

export const issuesQuery = (status: IssueStatus | 'all') =>
  queryOptions({ queryKey: issuesKeys.list(status), queryFn: () => api.get('/api/v1/admin/issues', { query: { status, limit: 200 } }) })

export const issueQuery = (id: string | undefined) =>
  queryOptions({ queryKey: issueKeys.one(id), queryFn: id === undefined ? skipToken : () => api.get('/api/v1/admin/issues/{id}', { path: { id } }) })

/** The issue counts for the side rail badge: asked about every minute while the portal is open. */
export function useIssueSummary() {
  return useQuery({ ...issueSummaryQuery(), refetchInterval: POLL.idle })
}

/** The issue list. It has no timer of its own: it refetches when the badge's counts change. */
export function useIssues(status: IssueStatus | 'all') {
  const queryClient = useQueryClient()
  const summary = useIssueSummary().data
  const counts = summary ? `${summary.open}:${summary.total}` : undefined
  const seen = useRef(counts)
  useEffect(() => {
    if (counts === undefined) return
    if (seen.current !== undefined && seen.current !== counts) void queryClient.invalidateQueries({ queryKey: issuesKeys.all })
    seen.current = counts
  }, [counts, queryClient])
  return useQuery(issuesQuery(status))
}

/** Where the title of an issue opens in the app: a film or a series by its id, an episode on its series' page. Null
    when the title is gone. */
async function titlePathOf(id: string): Promise<string | null> {
  const item = await api.get('/api/v1/items/{id}', { path: { id } }).catch(on404(null))
  if (item?.kind === 'episode') return `/title/${encodeURIComponent(item.episode.series_id)}?episode=${encodeURIComponent(id)}`
  return item && `/title/${encodeURIComponent(id)}`
}

export const issueTitleQuery = (itemId: string | null | undefined) =>
  queryOptions({ queryKey: ['issue-title', itemId], queryFn: itemId ? () => titlePathOf(itemId) : skipToken, staleTime: Infinity, retry: false })

export function useIssue(id: string | undefined) {
  return useQuery(issueQuery(id))
}

function useIssueRefresh() {
  const queries = useQueryClient()
  return () => {
    void queries.invalidateQueries({ queryKey: issuesKeys.all })
    void queries.invalidateQueries({ queryKey: issueSummaryKeys.all })
  }
}

export function useSetIssueStatus() {
  const refresh = useIssueRefresh()
  const queries = useQueryClient()
  return useMutation({
    mutationFn: ({ id, status }: { id: string; status: IssueStatus }) =>
      api.patch('/api/v1/admin/issues/{id}', { path: { id }, body: { status } }),
    onSuccess: (issue) => {
      queries.setQueryData(issueKeys.one(issue.id), issue)
      refresh()
    },
  })
}

export function useDeleteIssue() {
  const refresh = useIssueRefresh()
  return useMutation({
    mutationFn: (id: string) => api.delete('/api/v1/admin/issues/{id}', { path: { id } }),
    onSuccess: refresh,
  })
}
