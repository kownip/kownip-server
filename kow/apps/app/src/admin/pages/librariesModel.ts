import type { components } from '@kow/shared'
import type { Job, LibraryCounts } from '../api/queries/jobs'
import type { Library } from '../api/queries/libraries'
import { progressView } from './jobsModel'

export type ScanResult = components['schemas']['ScanResult']
export type MetadataResult = components['schemas']['MetadataResult']
export type StatusKind = 'running' | 'new' | 'failed' | 'healthy' | 'ok'

/** One row of the live libraries table: the library, its state and the jobs that decide them. */
export interface LibraryRow {
  lib: Library
  kind: StatusKind
  running: Job | undefined
  scan: Job | undefined
}

/** What a library holds, in the words the table uses. moss calls a show library `shows`. */
export const KIND_LABEL: Record<Library['kind'], string> = { movies: 'Movies', shows: 'Shows' }

/** Narrow a job result by its shape; the drawer reads counts from the matching variant. */
export const isScanResult = (r: Job['result']): r is ScanResult => !!r && 'added' in r
// An RSS sync result also has `matched`, but not `skipped`.
export const isMetadataResult = (r: Job['result']): r is MetadataResult => !!r && 'matched' in r && 'skipped' in r

/** The schedule text of a library: its `scan_schedule`, or the interval as a duration for a moss that predates it. */
export function scheduleOf(lib: Pick<Library, 'scan_interval_s' | 'scan_schedule'>): string {
  if (lib.scan_schedule) return lib.scan_schedule
  const n = lib.scan_interval_s
  if (n <= 0) return 'manual'
  return n % 3600 === 0 ? `${n / 3600}h` : n % 60 === 0 ? `${n / 60}m` : `${n}s`
}

const pad = (n: number) => String(n).padStart(2, '0')

/** A time span in its two largest units: "48 s", "3 m 09 s", "1 h 05 m". */
export function timeSpan(seconds: number): string {
  const m = Math.floor(seconds / 60)
  if (m >= 60) return `${Math.floor(m / 60)} h ${pad(m % 60)} m`
  return m ? `${m} m ${pad(seconds % 60)} s` : `${seconds} s`
}

export const duration = (startIso: string, endIso: string) =>
  timeSpan(Math.max(0, Math.round((new Date(endIso).getTime() - new Date(startIso).getTime()) / 1000)))

/** The most recent finished scan for a library: the latest-scan call, else the jobs list. */
export function lastFinishedScan(libraryId: string, latest: Job | null | undefined, jobs: Job[]): Job | undefined {
  const finished = (j: Job) => j.kind === 'scan' && j.key === libraryId && j.state !== 'running' && !!j.result
  const pool = [...(latest ? [latest] : []), ...jobs].filter(finished)
  pool.sort((a, b) => (b.finished_at ?? '').localeCompare(a.finished_at ?? ''))
  return pool[0]
}

const JOB_PRIORITY: Partial<Record<Job['kind'], number>> = {
  scan: 0,
  metadata: 1,
  segments: 2,
  'segments.community': 3,
}

const jobRank = (kind: Job['kind']) => JOB_PRIORITY[kind] ?? 4
const jobTimeMs = (iso: string | undefined) => (iso ? Date.parse(iso) || 0 : 0)
const isActiveJob = (state: Job['state']) => state === 'running' || state === 'queued' || state === 'paused'

/** The primary running job for a library, preferring scan over metadata over segment detection. */
export function runningJob(libraryId: string, jobs: Job[]): Job | undefined {
  const running = jobs.filter((j) => j.key === libraryId && j.kind !== 'reindex' && j.state === 'running')
  if (running.length === 0) return undefined
  running.sort((a, b) => jobRank(a.kind) - jobRank(b.kind))
  return running[0]
}

/** What a running library shows, as data: the UI words it (the card's subtitle, the pill and the progress line). */
export interface LibraryProgressView {
  key: string
  /** The name of the progress line for assistive technology. */
  label: string
  /** Set once a total is known: the tasks done of all that the active jobs hold, and the ones that failed. */
  counts?: { done: number; total: number; failed: number }
  /** The walk of the scan, which has no total: "Walking files · 120 found". Set when `counts` is not. */
  walk?: string
}

/** The share done, a whole number from 0 to 100. */
export const progressPercent = ({ done, total }: { done: number; total: number }): number =>
  total > 0 ? Math.min(100, Math.max(0, Math.round((done / total) * 100))) : 0

/** Combined progress across all active jobs for a library (scan walk + probes, metadata, segments), keeping
    sibling jobs that finished within the active batch so the bar never jumps backwards. */
export function libraryProgress(libraryId: string, libraryName: string, jobs: Job[]): LibraryProgressView | undefined {
  const libJobs = jobs.filter((j) => j.key === libraryId && j.kind !== 'reindex')
  const running = libJobs.filter((j) => j.state === 'running')
  if (running.length === 0) return undefined

  const primary = runningJob(libraryId, running) ?? running[0]!
  const batchStartMs = Math.min(...running.map((j) => jobTimeMs(j.started_at ?? j.created_at)))
  const byKind = new Map<Job['kind'], Job>()
  for (const job of libJobs) {
    const active = isActiveJob(job.state)
    const finishedInBatch = !active && jobTimeMs(job.finished_at) >= batchStartMs
    if (!active && !finishedInBatch) continue
    const prev = byKind.get(job.kind)
    if (!prev || (active && !isActiveJob(prev.state))) byKind.set(job.kind, job)
  }

  const batch = [...byKind.values()]
  const batchKey = `${libraryId}:${batchStartMs}`
  const label = `${libraryName} progress`
  const primaryView = progressView(primary)
  if (primary.kind === 'scan' && primaryView && !primaryView.bar) {
    return { key: batchKey, label, walk: primaryView.text }
  }

  let done = 0
  let total = 0
  let failed = 0
  for (const job of batch) {
    const view = progressView(job)
    if (!view?.bar) continue
    done += view.bar.done
    total += view.bar.total
    failed += job.tasks.failed
  }
  if (total <= 0) {
    return primaryView ? { key: batchKey, label, walk: primaryView.text } : undefined
  }
  return { key: batchKey, label, counts: { done, total, failed } }
}

/** The library's state. `healthy` needs known counts: with none, a scanned library stays `ok`. */
export function statusOf(
  lib: Library,
  jobs: Job[],
  scan: Job | undefined,
  counts?: Pick<LibraryCounts, 'unmatched' | 'unprobed'>,
): StatusKind {
  if (runningJob(lib.id, jobs)) return 'running'
  if (!lib.last_scan_at) return 'new'
  const r = scan?.result
  if (isScanResult(r) && r.failed.length) return 'failed'
  const waiting = jobs.some((j) => j.key === lib.id && j.kind !== 'reindex' && ['queued', 'running', 'paused'].includes(j.state))
  if (counts && !waiting && counts.unmatched === 0 && counts.unprobed === 0) return 'healthy'
  return 'ok'
}
