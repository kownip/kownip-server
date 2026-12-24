/* The dashboard's words and numbers: what needs attention, how old a time is, how a rate, a duration and a stream are
   written, and how the metrics history is cut into the columns and points of the charts. */
import { libraryPath } from '../../router'
import { METADATA_SETTINGS } from '../../components/navItems'
import type { Dashboard as DashboardData, Job, LibraryCounts } from '../../api/queries/jobs'
import type { Library } from '../../api/queries/libraries'
import { jobState, jobTarget, KIND_WORD, progressView } from '../jobsModel'
import { dayNear } from '../../dates'

/** How old a timestamp is, in words: "3 min ago", "27 h ago", "5 d ago". Past two weeks the day says more than the age does:
    "Dec 1", with the year when it is another one. */
export function ago(iso: string, now: Date): string {
  const seconds = Math.max(0, Math.round((now.getTime() - new Date(iso).getTime()) / 1000))
  if (Number.isNaN(seconds)) return iso
  if (seconds < 60) return 'just now'
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60) return `${minutes} min ago`
  const hours = Math.floor(minutes / 60)
  if (hours < 48) return `${hours} h ago`
  const days = Math.floor(hours / 24)
  if (days <= 14) return `${days} d ago`
  return dayNear(iso, now)
}

export function uptime(seconds: number): string {
  const d = Math.floor(seconds / 86400)
  const h = Math.floor((seconds % 86400) / 3600)
  const m = Math.floor((seconds % 3600) / 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  return `${m}m`
}

export function sum(counts: LibraryCounts[], key: 'movies' | 'series' | 'files' | 'unprobed' | 'unmatched' | 'size_bytes'): number {
  return counts.reduce((n, c) => n + c[key], 0)
}

/** The bar of a running job, or undefined while it has no count yet. `jobDescription` says the same figures in words. */
export const progressOf = (job: Job) => (job.state === 'running' ? progressView(job)?.bar : undefined)

/** "Scan · Films". Without the library list the id stands in, never "Removed library". */
export function jobName(job: Job, libraries: Library[] | undefined): string {
  if (job.kind === 'reindex') return KIND_WORD.reindex // runs on the whole server, not a library
  if (!libraries) {
    const target = jobTarget(job, undefined)
    return `${KIND_WORD[job.kind]} · ${target === 'Removed library' ? job.key : target}`
  }
  return `${KIND_WORD[job.kind]} · ${jobTarget(job, libraries.find((l) => l.id === job.key))}`
}

export function pillClass(job: Pick<Job, 'state' | 'tasks'>): string {
  const state = jobState(job)
  if (state === 'succeeded') return 'pill positive'
  if (state === 'failed') return 'pill negative'
  if (state === 'running' || state === 'partly-failed') return 'pill warning'
  return 'pill neutral'
}

export const SECTION_NAME = { jobs: 'Jobs', resources: 'Server resources', metadata_providers: 'Metadata providers', streams: 'Active streams' } as const

export interface Attention {
  key: string
  tone: 'negative' | 'warning'
  text: string
  /** Where the problem is fixed. Absent when KOW has no page for it yet. */
  to?: string
  /** `to` is a page of the app rather than of the portal (a library's own page). */
  app?: boolean
}

/** Everything that needs a person, from what moss reported. A section moss could not build is an
    item too: "nothing needs attention" must never be said about data KOW does not have. */
export function attentionOf(data: DashboardData, libraries: Library[] | undefined): Attention[] {
  const items: Attention[] = []
  const name = (id: string) => libraries?.find((l) => l.id === id)?.name ?? 'Unknown library'

  if (data.health.status !== 'ok') {
    items.push({ key: 'db', tone: 'negative', text: 'Database is not answering' })
  }
  for (const job of data.jobs?.recent ?? []) {
    const where = jobName(job, libraries)
    if (job.state === 'failed') {
      items.push({ key: `job-${job.id}`, tone: 'negative', text: `${where} failed: ${job.error ?? 'no reason given'}`, to: `/jobs/${job.id}` })
    }
    const r = job.result
    if (r && 'added' in r && r.failed.length > 0) {
      items.push({ key: `scan-${job.id}`, tone: 'warning', text: `${r.failed.length.toLocaleString()} files failed in ${where}`, to: `/jobs/${job.id}` })
    }
    if (r && 'matched' in r && r.failed > 0) {
      items.push({ key: `meta-${job.id}`, tone: 'warning', text: `${r.failed.toLocaleString()} metadata lookups failed in ${where}`, to: `/jobs/${job.id}` })
    }
  }
  for (const c of data.library_counts ?? []) {
    if (c.unprobed > 0) {
      items.push({ key: `unprobed-${c.library_id}`, tone: 'warning', text: `${c.unprobed.toLocaleString()} not probed in ${name(c.library_id)}`, to: libraryPath(c.library_id), app: true })
    }
    if (c.unmatched > 0) {
      items.push({ key: `unmatched-${c.library_id}`, tone: 'warning', text: `${c.unmatched.toLocaleString()} not matched in ${name(c.library_id)}`, to: libraryPath(c.library_id), app: true })
    }
  }
  for (const root of data.resources?.library_roots ?? []) {
    if (!root.readable) {
      items.push({ key: `root-${root.library_id}`, tone: 'negative', text: `The root folder of ${name(root.library_id)} cannot be read`, to: libraryPath(root.library_id), app: true })
    }
  }
  for (const p of data.metadata_providers ?? []) {
    if (p.in_use && !p.configured) {
      items.push({ key: `provider-${p.name}`, tone: 'warning', text: `Metadata provider ${p.name.toUpperCase()} is not configured`, to: METADATA_SETTINGS })
    }
  }
  for (const section of ['jobs', 'resources', 'metadata_providers', 'streams'] as const) {
    if (data.unavailable.includes(section)) {
      items.push({ key: `no-${section}`, tone: 'warning', text: `${SECTION_NAME[section]} could not be read` })
    }
  }
  if (!data.libraries) {
    items.push({ key: 'no-libraries', tone: 'warning', text: 'The library list could not be loaded' })
  }
  if (!data.library_counts) {
    items.push({ key: 'no-counts', tone: 'warning', text: 'Library counts could not be read, so unprobed and unmatched items are unknown' })
  }
  return items
}
