import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useDebounced, type AdminSearchHit } from '@kow/shared'
import { adminSearchQuery } from '../queries/search'

/** Where a moss admin search hit opens. moss names pages and settings by registry key (`admin.pages.users`,
    `admin.settings.jobs.concurrency`); this maps them to the admin portal's routes. */
export function adminHitPath(hit: AdminSearchHit): string {
  switch (hit.kind) {
    case 'page': {
      const page = hit.id.replace(/^admin\.pages\./, '')
      if (page === 'activity' || page === 'streams') return '/admin/dashboard'
      return `/admin/${page}`
    }
    case 'setting':
      return '/admin/settings'
    case 'user':
      return `/admin/users/${encodeURIComponent(hit.id)}`
    case 'file':
      return '/admin/library'
    case 'job':
      return `/admin/jobs/${hit.id}`
    default:
      return '/admin/dashboard'
  }
}

/** The admin hits for the search pane: moss `GET /api/v1/admin/search`. It asks only when `enabled` (the user is an
    admin) and the query is not empty. */
export function useAdminSearch(query: string, enabled: boolean): { hits: AdminSearchHit[]; failed: boolean } {
  const q = query.trim()
  const debounced = useDebounced(q)
  const res = useQuery({
    ...adminSearchQuery(debounced),
    enabled: enabled && debounced !== '',
    placeholderData: keepPreviousData,
  })
  return { hits: enabled && q && res.data ? res.data.items : [], failed: enabled && res.isError }
}
