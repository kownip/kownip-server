// What the jobs and the libraries both read from a job: the shape of its result, and how long it took.
import type { components } from '@kow/shared'
import type { Job } from '../api/queries/jobs'

export type ScanResult = components['schemas']['ScanResult']
export type MetadataResult = components['schemas']['MetadataResult']

/** Narrow a job result by its shape; the drawer reads counts from the matching variant. */
export const isScanResult = (r: Job['result']): r is ScanResult => !!r && 'added' in r
// An RSS sync result also has `matched`, but not `skipped`.
export const isMetadataResult = (r: Job['result']): r is MetadataResult => !!r && 'matched' in r && 'skipped' in r

const pad = (n: number) => String(n).padStart(2, '0')

/** A time span in its two largest units: "48 s", "3 m 09 s", "1 h 05 m". */
export function timeSpan(seconds: number): string {
  const m = Math.floor(seconds / 60)
  if (m >= 60) return `${Math.floor(m / 60)} h ${pad(m % 60)} m`
  return m ? `${m} m ${pad(seconds % 60)} s` : `${seconds} s`
}

export const duration = (startIso: string, endIso: string) =>
  timeSpan(Math.max(0, Math.round((new Date(endIso).getTime() - new Date(startIso).getTime()) / 1000)))
