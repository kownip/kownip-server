import type { ErrorDescription } from './errors'
import { api } from './client'
import { recentFailures } from './request'

/** What kow knows about itself, for a report or an issue. */
export interface ClientInfo {
  build: string
  route: string
  userAgent: string
}

/** This kow build and where the person is. */
export function clientInfo(): ClientInfo {
  return {
    // No build version is stamped into kow yet; the Vite mode is the best there is.
    build: (import.meta as { env?: { MODE?: string } }).env?.MODE ?? 'dev',
    route: typeof location === 'undefined' ? '' : location.hash || '/',
    userAgent: typeof navigator === 'undefined' ? '' : navigator.userAgent,
  }
}

/** The client part of the error report, as text. No bodies, no query values. */
export function clientReport(error: ErrorDescription, opts: { admin: boolean; server?: string }): string {
  const lines: string[] = []
  const client = clientInfo()
  lines.push('# kownip error report', '')
  lines.push('## Error', '')
  lines.push(`title: ${error.title}`)
  lines.push(`message: ${error.message}`)
  if (error.code) lines.push(`code: ${error.code}`)
  if (error.status) lines.push(`status: ${error.status}`)
  if (error.requestId) lines.push(`request id: ${error.requestId}`)
  lines.push(`kind: ${error.kind}`)
  lines.push(`time: ${error.at.toISOString()}`)
  if (error.details !== undefined) lines.push(`details: ${JSON.stringify(error.details)}`)
  if (error.context?.length) lines.push('', '## What kownip knows', '', ...error.context)
  if (error.request) {
    lines.push('', '## Request', '')
    lines.push(`${error.request.method} ${error.request.path}`)
    if (error.request.queryKeys.length) lines.push(`query keys: ${error.request.queryKeys.join(', ')}`)
  }
  lines.push('', '## Client', '')
  lines.push(`app build: ${client.build}`)
  lines.push(`route: ${client.route}`)
  lines.push(`browser: ${client.userAgent}`)
  lines.push(`admin: ${opts.admin ? 'yes' : 'no'}`)
  if (opts.server) lines.push(`server: ${opts.server}`)
  const failures = recentFailures()
  if (failures.length) {
    lines.push('', '## Recent failed requests', '')
    for (const f of failures) {
      lines.push(`${f.at.toISOString()} ${f.method} ${f.path} ${f.status ?? '-'} ${f.code}${f.requestId ? ` ${f.requestId}` : ''}`)
    }
  }
  return `${lines.join('\n')}\n`
}

/** Admin only: the server's report for a request (its log rows, its job, the end of the log file). */
export const getDiagnosticsReport = (requestId: string) => api.get('/api/v1/admin/diagnostics/report', { query: { request_id: requestId } })

/** Admin only: the server's report for a job. */
export const getJobReport = (jobId: string) => api.get('/api/v1/admin/diagnostics/report', { query: { job: jobId } })

/** The longest `client.details` the server takes. */
const DETAILS_MAX = 4000

/** What an issue is sent with. */
export interface IssueToSend {
  /** The failed request. Left out for an error the browser met on its own, or a problem a viewer reports. */
  requestId?: string
  /** The film, series or episode the issue is about. */
  itemId?: string
  note: string
  /** The error message kow showed, or the problem the viewer picked. */
  message: string
  /** What kow knows, as lines of text. */
  context?: readonly string[]
}

/** Sends an issue to the admin. The server builds the report (with the title's files when `itemId` is set); kow sends
    the ids, the note and what it knows about itself. */
export const sendIssue = ({ requestId, itemId, note, message, context }: IssueToSend) => {
  const client = clientInfo()
  const details = context?.join('\n').slice(0, DETAILS_MAX)
  return api.post('/api/v1/issues', {
    body: {
      ...(requestId ? { request_id: requestId } : {}),
      ...(itemId ? { item_id: itemId } : {}),
      ...(note.trim() ? { note: note.trim() } : {}),
      client: {
        build: client.build.slice(0, 300),
        route: client.route.slice(0, 300),
        user_agent: client.userAgent.slice(0, 300),
        message: message.slice(0, 300),
        ...(details ? { details } : {}),
      },
    },
  })
}

/** A file name for a report about `id`. */
export const reportFileName = (id: string | undefined) =>
  `kow-report-${(id ?? new Date().toISOString()).replace(/[^A-Za-z0-9_-]/g, '').slice(0, 64)}.txt`
