/* The server log and its files. Admin only. */
import { keepPreviousData, skipToken, useQuery } from '@tanstack/react-query'
import { POLL, api, apiUrl, errorFromResponse, fetchOrNetworkError, getConfig, requestInfo, type ApiQuery, type components } from '@kow/shared'
import { pagesFor } from '../../components/pageCount'

export type LogRow = components['schemas']['LogRow']
export type LogStatus = components['schemas']['LogStatus']

/** The filters of the Logs page. Empty strings mean "any". */
export interface LogFilter {
  level: '' | 'debug' | 'info' | 'warn' | 'error'
  /** How far back: `1h`, `24h`, `7d`, or empty for all. Text search needs one. */
  since: '' | '1h' | '24h' | '7d'
  requestId: string
  job: string
  q: string
}

export const EMPTY_FILTER: LogFilter = { level: '', since: '', requestId: '', job: '', q: '' }

const SINCE_MS: Record<Exclude<LogFilter['since'], ''>, number> = { '1h': 3_600_000, '24h': 86_400_000, '7d': 604_800_000 }

/** The query of `GET /api/v1/admin/logs`. A text search with no time range searches the last 24 hours, because the server
    needs a window for it. */
export function logQuery(filter: LogFilter, offset: number, limit: number, now: Date): ApiQuery<'get', '/api/v1/admin/logs'> {
  const since = filter.since || (filter.q.trim() ? '24h' : '')
  return {
    level: filter.level || undefined,
    from: since ? new Date(now.getTime() - SINCE_MS[since]).toISOString() : undefined,
    request_id: filter.requestId.trim() || undefined,
    job: filter.job.trim() || undefined,
    q: filter.q.trim() || undefined,
    offset,
    limit,
  }
}

/** The longest text and the longest id that moss takes in a filter. */
export const LOG_TEXT_MAX = 200
export const LOG_ID_MAX = 128

/** The rows a page of the log can have (moss gives 500 at most). */
export const LOG_PAGE_SIZES = [25, 50, 100, 500] as const

/** One page of the stored log, newest first, by its number (from 1). The answer holds the number of the page its rows are from, which is the old one until the new rows arrive. */
export function useLogs(filter: LogFilter, page: number, size: number) {
  const query = useQuery({
    queryKey: ['logs', filter, size, page],
    queryFn: async () => ({ ...(await api.get('/api/v1/admin/logs', { query: logQuery(filter, (page - 1) * size, size, new Date()) })), page }),
    placeholderData: keepPreviousData,
    // New rows arrive on the newest page; an older page stays as it was read.
    refetchInterval: page === 1 ? POLL.active : false,
  })
  return { query, pages: pagesFor(query.data?.total ?? 0, size) }
}

export function useLogStatus() {
  return useQuery({
    queryKey: ['log-status'],
    queryFn: () => api.get('/api/v1/admin/logs/status'),
    refetchInterval: POLL.slow,
  })
}

/** The server writes to its log files all the time, and no action here tells when: opening the list, or a file, reads it
    as it is then. */
export function useLogFiles() {
  return useQuery({
    queryKey: ['log-files'],
    staleTime: 0,
    queryFn: () => api.get('/api/v1/admin/logs/files'),
  })
}

/** Where the browser downloads a log file. */
export const logFileHref = (name: string) => `${getConfig().apiBase}${apiUrl('/api/v1/admin/logs/files/{name}', { path: { name }, query: { download: '1' } })}`

/** A log file as text, not JSON: the last `tail` lines. */
export async function getLogFile(name: string, tail: number): Promise<string> {
  const path = apiUrl('/api/v1/admin/logs/files/{name}', { path: { name }, query: { tail } })
  const info = requestInfo('GET', path)
  const res = await fetchOrNetworkError(`${getConfig().apiBase}${path}`, { headers: { Accept: 'text/plain' } }, info)
  const text = await res.text()
  if (!res.ok) {
    let payload: unknown
    try {
      payload = JSON.parse(text)
    } catch {
      payload = undefined
    }
    throw errorFromResponse(res, payload, info)
  }
  return text
}

export function useLogFile(name: string | undefined, tail: number) {
  return useQuery({
    queryKey: ['log-file', name, tail],
    staleTime: 0,
    queryFn: name === undefined ? skipToken : () => getLogFile(name, tail),
  })
}
