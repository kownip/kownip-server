import type { Job } from '../api/queries/jobs'
import type { Library } from '../api/queries/libraries'
import type { components } from '@kow/shared'
import { isMetadataResult, isScanResult, timeSpan } from './librariesModel'

/** One row of the jobs table: the job and the library it runs on, if that library still exists. */
export interface JobRow {
  job: Job
  library: Library | undefined
}

/** A finished job can run again; a scan or metadata job needs its library to still exist. */
export const canRerun = (row: JobRow): boolean =>
  !['queued', 'running', 'paused'].includes(row.job.state) && (row.job.kind === 'reindex' || row.library !== undefined)

export const KIND_WORD: Record<Job['kind'], string> = {
  scan: 'Scan', metadata: 'Metadata', reindex: 'Search reindex', 'title-search': 'Title search', 'title-move': 'Title move',
  'request-search': 'Request search', 'wanted-missing': 'Missing search', 'wanted-cutoff': 'Cutoff search', 'rss-sync': 'RSS sync',
  'usenet-health': 'Usenet health check', 'download-client-redownload': 'Client redownload',
  export_strm: '.strm export', segments: 'Intro and credits detection', 'segments.now': 'Intro and credits detection (now)',
  'segments.community': 'Community segments',
  'tasks.prune': 'Job history cleanup', 'metadata.sweep': 'Title data cleanup', 'logs.purge': 'Log cleanup',
  'db.backup': 'Database snapshot', 'usenet.layouts': 'Usenet post list check', 'downloads.refresh': 'Download queue refresh',
  'downloads.held': 'Waiting release check', 'requests.sweep': 'Request search sweep',
  reread: 'Read files again',
}

/** Every state a job presents as. */
export type JobStateKey = 'running' | 'queued' | 'paused' | 'succeeded' | 'failed' | 'canceled'
export type JobFilter = 'all' | Job['kind'] | JobStateKey

/** The state a job presents as: moss's `completed` shows as "Succeeded". The raw job keeps its own word. */
export function jobStateKey(state: string): string {
  return state === 'completed' ? 'succeeded' : state
}

const STATE_LABEL: Record<JobStateKey, string> = {
  running: 'Running',
  queued: 'Queued',
  paused: 'Paused',
  succeeded: 'Succeeded',
  failed: 'Failed',
  canceled: 'Canceled',
}

const titleCase = (state: string) =>
  state.replace(/[_-]+/g, ' ').replace(/\b[a-z]/g, (letter) => letter.toUpperCase())

/** A state's readable label; an unknown one is title-cased, so a state is never blank. */
export function jobStateLabel(state: string): string {
  const key = jobStateKey(state)
  return STATE_LABEL[key as JobStateKey] ?? (titleCase(key) || 'Unknown')
}

/** Issues first when sorting, then the finished states; anything unknown goes last. */
const STATE_RANK: Record<JobStateKey, number> = {
  running: 0,
  queued: 1,
  paused: 2,
  failed: 3,
  canceled: 4,
  succeeded: 5,
}

export const jobStateRank = (state: string): number =>
  STATE_RANK[jobStateKey(state) as JobStateKey] ?? 6

export const FILTER_LABEL: Record<JobFilter, string> = {
  all: 'All jobs',
  scan: 'Scans',
  metadata: 'Metadata',
  reindex: 'Search reindexes',
  'title-search': 'Title searches',
  'title-move': 'Title moves',
  'request-search': 'Request searches',
  'wanted-missing': 'Missing searches',
  'wanted-cutoff': 'Cutoff searches',
  'rss-sync': 'RSS syncs',
  'usenet-health': 'Usenet health checks',
  'download-client-redownload': 'Client redownloads',
  export_strm: '.strm exports',
  segments: 'Intro and credits detection',
  'segments.now': 'Intro and credits detection (now)',
  'segments.community': 'Community segments',
  'tasks.prune': 'Job history cleanups',
  'metadata.sweep': 'Title data cleanups',
  'logs.purge': 'Log cleanups',
  'db.backup': 'Database snapshots',
  'usenet.layouts': 'Usenet post list checks',
  'downloads.refresh': 'Download queue refreshes',
  'downloads.held': 'Waiting release checks',
  'requests.sweep': 'Request search sweeps',
  reread: 'Files read again',
  running: 'Running',
  queued: 'Queued',
  paused: 'Paused',
  failed: 'Failed',
  succeeded: 'Succeeded',
  canceled: 'Canceled',
}
export const FILTER_GROUPS: JobFilter[][] = [
  ['all'],
  ['scan', 'metadata', 'reindex'],
  ['running', 'queued', 'paused', 'failed', 'succeeded', 'canceled'],
]

/** `?show=` as a filter; a word that names none shows every job. */
export const jobFilterOf = (value: string | null): JobFilter => FILTER_GROUPS.flat().find((id) => id === value) ?? 'all'

export const matchesFilter = (job: Job, filter: JobFilter) =>
  filter === 'all' || job.kind === filter || jobStateKey(job.state) === filter

/** A provider job (`changes:tmdb`) is keyed by the provider, not a library. */
export const providerOf = (job: Job): string | undefined =>
  job.key.startsWith('changes:') ? job.key.slice('changes:'.length) : undefined

/** What a job runs on, for a kind whose key is not a library, a title or a request: moss sets no subject for these. */
const KIND_TARGET: Partial<Record<Job['kind'], string>> = {
  reindex: 'Search index',
  'wanted-missing': 'Monitored titles',
  'wanted-cutoff': 'Monitored titles',
  'rss-sync': 'Enabled indexers',
  'usenet-health': 'Usenet streams',
  'download-client-redownload': 'A removed download client',
  export_strm: 'Every library',
  'segments.community': 'Community databases',
  'tasks.prune': 'Job history',
  'metadata.sweep': 'Stored title data',
  'logs.purge': 'Stored logs',
  'db.backup': 'The database',
  'usenet.layouts': 'Usenet post lists',
  'downloads.refresh': 'Download clients',
  'downloads.held': 'Releases that wait before a download',
  'requests.sweep': 'Wanted requests',
}

/** A detect-now job from a moss that sends no subject: what its key (`series:<id>`, `file:<id>`, …) names. */
const NOW_TARGET: Record<string, string> = { series: 'A series', season: 'A season', movie: 'A movie', file: 'A file' }

/** What a job runs on: the subject moss names (a title or a request), its library, "TMDB changes" for a provider
    job, what a kind without a library works through ("Enabled indexers"), else a removed library. */
export function jobTarget(job: Job, library: Library | undefined): string {
  if (job.subject) return job.subject
  if (library) return library.name
  const fixed = KIND_TARGET[job.kind]
  if (fixed) return fixed
  if (job.kind === 'request-search') return 'A request'
  if (job.kind === 'title-search' || job.kind === 'title-move') return 'A title'
  if (job.kind === 'segments.now') return NOW_TARGET[job.key.split(':')[0] ?? ''] ?? 'A title'
  const provider = providerOf(job)
  return provider ? `${provider.toUpperCase()} changes` : 'Removed library'
}

export const jobTitle = (row: JobRow) => `${KIND_WORD[row.job.kind]} · ${jobTarget(row.job, row.library)}`

/** When a job started; a queued job has not, so it shows when it was queued. */
export const jobStart = (job: Job): string => job.started_at ?? job.created_at

/** Elapsed seconds; a running job counts up to `now`. */
export function elapsedSeconds(job: Job, now: Date): number {
  const end = job.finished_at ? new Date(job.finished_at).getTime() : now.getTime()
  return Math.max(0, Math.round((end - new Date(jobStart(job)).getTime()) / 1000))
}

export const formatElapsed = timeSpan

const num = (n: number) => n.toLocaleString('en-GB')

export type SearchResult = components['schemas']['TitleSearchJobResult']
export type SearchRecord = SearchResult['searches'][number]
export type WantedResult = components['schemas']['WantedJobResult']

/** A search's counts: a title or request search (`searches`), or a Wanted job (`titles`). */
export const isSearchCounts = (r: Job['progress'] | Job['result']): r is SearchResult | WantedResult =>
  !!r && 'wanted' in r && 'searched' in r && 'grabbed' in r

/** A title or request search, with the list of its searches. */
export const isSearchResult = (r: Job['progress'] | Job['result']): r is SearchResult =>
  isSearchCounts(r) && 'searches' in r

/** What one search was for: "Season 1 pack", "S01E04", or "Movie". */
export function searchLabel(s: SearchRecord): string {
  const pad = (n: number | undefined) => String(n ?? 0).padStart(2, '0')
  if (s.kind === 'season') return s.season === 0 ? 'Specials pack' : `Season ${s.season ?? 0} pack`
  if (s.kind === 'episode') return `S${pad(s.season)}E${pad(s.episode)}`
  return 'Movie'
}

/** How one search ended, in words. */
export function searchOutcome(s: SearchRecord): string {
  switch (s.outcome) {
    case 'grabbed': return s.release_title ? `Grabbed: ${s.release_title}` : 'Grabbed'
    case 'held': return s.release_title ? `Waits before the download: ${s.release_title}` : 'Found, waits before the download'
    case 'no_results': return 'Not found'
    case 'nothing_accepted': return 'Nothing accepted'
    case 'grab_failed': return s.message ? `Grab failed: ${s.message}` : 'Grab failed'
  }
}

/** "episodes" or "items": what a search's counts are of. */
function searchUnit(r: SearchResult | WantedResult): string {
  if (!('searches' in r) || r.searches.length === 0) return 'items'
  return r.searches.every((s) => s.kind !== 'movie') ? 'episodes' : 'items'
}

type Schemas = components['schemas']

/** What a job does, said before it has a result: a queued job, or one that ended with nothing to report. */
export const KIND_ABOUT: Record<Job['kind'], string> = {
  scan: 'Finds new, changed and removed files, and reads each new file',
  metadata: 'Matches titles to TMDB and TVDB and fetches their details',
  reindex: 'Rebuilds the search index from the library',
  'title-search': 'Searches the indexers for the wanted items of one title',
  'title-move': 'Moves a title\'s files to a new folder or library',
  'request-search': 'Searches the indexers for what a request asks for',
  'wanted-missing': 'Searches for monitored items that have no file',
  'wanted-cutoff': 'Searches for better releases of items below their quality cutoff',
  'rss-sync': 'Reads the newest releases of every indexer and grabs wanted ones',
  'usenet-health': 'Checks that the articles of Usenet streams are still there',
  'download-client-redownload': 'Removes the files of a gone download client and searches again',
  export_strm: 'Writes a .strm file for every title, for other players',
  segments: 'Finds intros, recaps and credits in new or changed episodes and movies',
  'segments.now': 'Finds intros, recaps and credits in this title now',
  'segments.community': 'Fetches intro and credits times from the community databases',
  'tasks.prune': 'Deletes the history of old finished jobs',
  'metadata.sweep': 'Deletes stored title data that no library uses',
  'logs.purge': 'Deletes stored logs older than the log retention',
  'db.backup': 'Saves the daily copy of the database',
  'usenet.layouts': 'Keeps the Usenet post lists in step with the library',
  'downloads.refresh': 'Reads the download clients\' queues and imports finished downloads',
  'downloads.held': 'Downloads the best waiting release of each item when its delay is over',
  'requests.sweep': 'Searches again for wanted requests not searched recently',
  reread: 'Reads files again for details that an older version of kownip did not read',
}

const parts = (...p: (string | false | undefined)[]) => p.filter(Boolean).join(' · ')
/** "1 file", "3 files": a count with its noun. */
const count = (n: number, one: string, many = `${one}s`) => `${num(n)} ${n === 1 ? one : many}`

/** The result in the words of the trade, or undefined while the job has reported nothing. The result's schema follows
    the job's kind (see `Job.result` in the spec), so the kind picks the reading. */
export function resultSummary(job: Job): string | undefined {
  const { done, failed } = job.tasks
  if (job.kind === 'reread' && job.finished_at && done + failed > 0) {
    return parts(`${count(done, 'file')} read again`, failed > 0 && `${num(failed)} could not be read`)
  }
  const r = job.result
  if (!r) return undefined
  if (isScanResult(r)) {
    return parts(`${num(r.found)} found`, `${num(r.added)} added`, `${num(r.updated)} updated`,
      r.removed > 0 && `${num(r.removed)} removed`, r.failed.length > 0 && `${num(r.failed.length)} failed`)
  }
  if (isMetadataResult(r)) {
    return parts(`${num(r.matched)} matched`, `${num(r.unmatched)} unmatched`,
      r.skipped > 0 && `${num(r.skipped)} skipped`, r.failed > 0 && `${num(r.failed)} failed`)
  }
  if (isSearchCounts(r)) {
    const found = parts(r.grabbed > 0 && `${num(r.grabbed)} grabbed`, r.held > 0 && `${num(r.held)} waiting before the download`, r.nothing_found > 0 && `${num(r.nothing_found)} not found`,
      r.failed > 0 && `${num(r.failed)} failed`)
    return found || (r.wanted === 0 ? 'Nothing was wanted' : `${num(r.searched)} searched, nothing grabbed`)
  }
  switch (job.kind) {
    case 'reindex': {
      const p = r as Schemas['MetadataProgress']
      return `${num(p.done)} of ${count(p.total, 'title')} indexed`
    }
    case 'title-move': {
      const m = r as Schemas['TitleMoveJobResult']
      return parts(`${num(m.moved)} of ${count(m.total, 'file')} moved`, m.unchanged > 0 && `${num(m.unchanged)} already in place`,
        m.sidecars_moved > 0 && `${count(m.sidecars_moved, 'other file')} moved`, m.failed > 0 && `${num(m.failed)} failed`,
        m.folder_removed && 'old folder removed')
    }
    case 'rss-sync': {
      const x = r as Schemas['RssSyncJobResult']
      const read = x.indexers.filter((i) => i.outcome === 'read').length
      return parts(`${num(read)} of ${num(x.indexers.length)} indexers read`, count(x.new_items, 'new release'),
        x.matched > 0 && `${num(x.matched)} for wanted items`, `${num(x.grabbed)} grabbed`,
        x.held > 0 && `${num(x.held)} waiting before the download`, x.nothing_accepted > 0 && `${num(x.nothing_accepted)} nothing accepted`, x.failed > 0 && `${num(x.failed)} failed`)
    }
    case 'usenet-health': {
      const u = r as Schemas['UsenetHealthJobResult']
      return parts(`${count(u.checked, 'file')} checked`, `${num(u.healthy)} healthy`, u.missing > 0 && `${num(u.missing)} missing articles`,
        u.inconclusive > 0 && `${num(u.inconclusive)} undecided`, u.left > 0 && `${num(u.left)} left for later`)
    }
    case 'download-client-redownload': {
      const d = r as Schemas['DownloadClientRedownloadJobResult']
      return parts(`${num(d.removed)} of ${count(d.files, 'file')} removed`, `${count(d.searched, 'title')} searched again`,
        d.failed > 0 && `${num(d.failed)} could not be removed`)
    }
    case 'export_strm': {
      const e = r as Schemas['StrmExportJobResult']
      if (e.state === 'off') return 'The .strm export is off'
      if (e.state === 'error') return e.message || 'The export failed'
      return parts(`${count(e.written, 'file')} written`, `${count(e.removed, 'old file')} removed`,
        e.errors.length > 0 && `${num(e.errors.length)} failed`)
    }
    case 'tasks.prune': {
      const p = r as Schemas['PruneJobResult']
      if (p.jobs + p.tasks + p.log_lines === 0) return 'Nothing to delete'
      return `Deleted ${parts(`${count(p.jobs, 'job')}`, `${count(p.tasks, 'task')}`, `${count(p.log_lines, 'log line')}`)}`
    }
    case 'metadata.sweep': {
      const w = r as Schemas['TitleSweepJobResult']
      return parts(w.refreshed > 0 && `${count(w.refreshed, 'title')} refreshed`, w.deleted > 0 && `${count(w.deleted, 'title')} deleted`,
        w.failed > 0 && `${num(w.failed)} failed`) || 'No stored title data was stale'
    }
    case 'logs.purge': {
      const l = r as Schemas['LogPurgeJobResult']
      return parts(l.by_age > 0 && `${count(l.by_age, 'log line')} deleted for age`, l.by_size > 0 && `${count(l.by_size, 'log line')} deleted for size`,
        l.issues > 0 && `${count(l.issues, 'resolved issue')} deleted`) || 'Nothing to delete'
    }
    case 'db.backup': {
      const b = r as Schemas['SnapshotJobResult']
      return parts(`Wrote ${b.path.split(/[\\/]/).pop()}`, b.removed > 0 && `${count(b.removed, 'old snapshot')} deleted`)
    }
    case 'usenet.layouts': {
      const u = r as Schemas['PostListsJobResult']
      return parts(`${count(u.kept, 'post list')} kept`, u.removed > 0 && `${num(u.removed)} removed`, u.adopted > 0 && `${num(u.adopted)} taken over`,
        u.waiting > 0 && `${num(u.waiting)} waiting for their library`, u.partials > 0 && `${num(u.partials)} half-written removed`,
        u.failed > 0 && `${num(u.failed)} failed`)
    }
    case 'downloads.refresh': {
      const d = r as Schemas['DownloadRefreshJobResult']
      return parts(`${count(d.checked, 'open download')} checked`, d.imported > 0 && `${num(d.imported)} imported`,
        d.failed > 0 && `${num(d.failed)} failed`, d.lost > 0 && `${num(d.lost)} gone from their client`)
    }
    case 'downloads.held': {
      const h = r as Schemas['HeldReleasesJobResult']
      return parts(h.grabbed > 0 && `${num(h.grabbed)} sent to a download client`, h.failed > 0 && `${num(h.failed)} did not start and will be tried again`,
        h.dropped > 0 && `${num(h.dropped)} no longer needed`, h.waiting > 0 && `${num(h.waiting)} still waiting`) || 'No release waits'
    }
    case 'requests.sweep': {
      const s = r as Schemas['RequestSweepJobResult']
      return s.searched === 0 ? 'No wanted request was due for a search' : parts(`${count(s.searched, 'request')} searched again`, `${num(s.grabbed)} grabbed`)
    }
    case 'segments':
    case 'segments.now':
    case 'segments.community': {
      const g = r as Schemas['SegmentsJobResult']
      return parts(`${count(g.files, 'file')} checked`, `${num(g.with_segments)} with segments`,
        `${count(g.segments, 'segment')} found`)
    }
  }
  return undefined
}

/** One specific line about a job, never a bare placeholder: its progress while it runs, its error when it failed, its
    result when it has one, else what this kind of job does (and, when it finished, that there was nothing to do). */
export function jobDescription(job: Job): string {
  if (job.state === 'running') {
    const v = progressView(job)
    const so_far = resultSummary(job)
    if (v && so_far && v.text !== so_far) return `${v.text} · ${so_far}`
    if (v) return v.text
    return so_far ?? `Starting: ${KIND_ABOUT[job.kind].toLowerCase()}`
  }
  if (job.state === 'failed') return job.error ? `Failed: ${job.error}` : `Failed: ${KIND_ABOUT[job.kind].toLowerCase()}`
  const result = resultSummary(job)
  if (result) return result
  if (jobStateKey(job.state) === 'succeeded') {
    // Only its planning task ran: nothing had changed. More tasks ran on a server that does not report their result.
    return job.tasks.total > 1
      ? `${count(job.tasks.done, 'task')} done. ${KIND_ABOUT[job.kind]}.`
      : `Nothing to do. ${KIND_ABOUT[job.kind]}.`
  }
  return `${KIND_ABOUT[job.kind]}.`
}

export type JobSortKey = 'job' | 'kind' | 'started' | 'elapsed' | 'state'

/** Where a job's progress stands, in words and, once there is a count, a bar. */
export interface ProgressView {
  /** "Walking files · 120 found". */
  text: string
  /** Set from the task counters (scan probing, metadata); the walk knows no total, so it has none. */
  bar?: { done: number; total: number }
}

/** A running job's progress. A scan is first the walk (words and a found count, no bar), then its task counters;
    a metadata job reports its own done and total. `undefined` before the job has reported anything. */
export function progressView(job: Job): ProgressView | undefined {
  const p = job.progress
  const t = job.tasks
  if (p && 'phase' in p) {
    if (p.phase === 'walking') return { text: `Walking files · ${num(p.found)} found` }
    if (p.phase === 'cleaning') return { text: `Cleaning up · ${num(p.found)} files found` }
  }
  if (isSearchCounts(p)) {
    if (p.wanted === 0) return { text: 'Looking for what is wanted' }
    const unit = searchUnit(p)
    return {
      text: `Searching · ${num(p.searched)} of ${num(p.wanted)} ${unit} searched · ${num(p.grabbed)} grabbed`,
      bar: { done: p.searched, total: p.wanted },
    }
  }
  if (p && 'done' in p) return p.total > 0 ? { text: `${num(p.done)} of ${num(p.total)} matched`, bar: { done: p.done, total: p.total } } : { text: 'Matching metadata' }
  if (job.kind === 'scan' && t.total > 0) {
    const failed = t.failed > 0 ? ` · ${num(t.failed)} failed` : ''
    return { text: `Reading files · ${num(t.done)} of ${num(t.total)}${failed}`, bar: { done: t.done, total: t.total } }
  }
  if (job.kind === 'reread' && t.total > 0) {
    const failed = t.failed > 0 ? ` · ${num(t.failed)} could not be read` : ''
    return { text: `Reading files again · ${num(t.done)} of ${num(t.total)}${failed}`, bar: { done: t.done, total: t.total } }
  }
  if (job.kind === 'metadata' && t.total > 0) {
    return { text: `Matching metadata · ${num(t.done)} of ${num(t.total)} done`, bar: { done: t.done, total: t.total } }
  }
  if ((job.kind === 'segments' || job.kind === 'segments.now' || job.kind === 'segments.community') && t.total > 0) {
    return { text: `Detecting segments · ${num(t.done)} of ${num(t.total)} done`, bar: { done: t.done, total: t.total } }
  }
  if (t.total > 0) return { text: `${num(t.done)} of ${num(t.total)} tasks done`, bar: { done: t.done, total: t.total } }
  return undefined
}

/** How a priority reads: a person asked for it, kownip started it by itself, or it waits until nothing else runs. */
export const PRIORITY_LABEL: Record<Job['priority'], string> = {
  requested: 'Asked for',
  normal: 'Automatic',
  background: 'Automatic',
  idle: 'When idle',
}
