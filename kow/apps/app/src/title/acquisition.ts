// A title's downloads and requests, for the title page: what moss is fetching for each episode (or the film), the
// actions on it, and the pure mapping from the server's list to one episode's status. The components are in
// AcquisitionStatus.tsx.
import { useCallback, useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query'
import { ApiError, POLL, useAcquisition, useAuth, useErrorToast, useToast, type components } from '@kow/shared'
import { downloadsChanged, titleFilesChanged } from '../changed'
import { titleAcquisitionKeys, titleAcquisitionQuery, pauseGrab, removeGrab, resumeGrab, retryGrabImport, type GrabRemoval, type TitleAcquisitionList } from '../queries/downloads'
import { continueKeys, seriesEpisodesKeys, seriesProgressKeys, titleKeys } from '../queries/titles'
import { cancelRequest, approveRequest, declineRequest, searchRequest } from '../queries/requests'
import { formatBytes } from '../bytes'

type Schemas = components['schemas']
/** What the download client says about a grab now. `checking`: the built-in Usenet engine checks the release
    before it is usable; `step` and `step_percent` say how far. */
export type DownloadLive = Schemas['DownloadLive']
/** `searching`: a search runs now. `reason`: what the last search found. `next_search_at`: when moss searches again. */
export type TitleAcquisitionRequest = Schemas['TitleAcquisitionRequest']
/** `importing`: moss places the file now. `imported`: placed; the library scan has not made the playable file yet.
    `researching`: the grab failed (state `failed` or `removed`) and moss searches for another release now. */
export type TitleAcquisitionGrab = Schemas['TitleAcquisitionGrab']
/** One request or grab: a whole season or film when `episodes` is empty, else those episodes of the season. */
export type TitleAcquisition = Schemas['TitleAcquisition']

/** How often the list is read while something is on the way. Tests make it short. */
export const acquisitionTiming: { pollMs: number } = { pollMs: POLL.watch }

/** Read again every few seconds while anything is on the way; stop when nothing is. */
export const pollInterval = (data: TitleAcquisitionList | undefined): number | false => (data && data.items.length > 0 ? acquisitionTiming.pollMs : false)

/** The title's downloads and requests. Off when nobody is signed in, and without acquisition. */
export function useTitleAcquisition(titleId: string | undefined) {
  const { state } = useAuth()
  const acquisition = useAcquisition()
  return useQuery({
    ...titleAcquisitionQuery(titleId ?? ''),
    enabled: acquisition && !!titleId && state.status === 'signedIn',
    refetchOnWindowFocus: true,
    refetchInterval: (query) => pollInterval(query.state.data),
  })
}

/** After an action that can start or end a download somewhere. */
export function refreshAcquisition(client: QueryClient) {
  downloadsChanged(client)
  return client.invalidateQueries({ queryKey: titleAcquisitionKeys.all })
}

/* ---- one episode's status ---- */

export type ActivityKind =
  | 'requested' | 'searching' | 'not_found' | 'queued' | 'verifying' | 'downloading' | 'paused' | 'stalled' | 'failed'
  | 'import_failed' | 'importing' | 'adding'

export interface EpisodeActivity {
  kind: ActivityKind
  item: TitleAcquisition
  grab: TitleAcquisitionGrab | null
  request: TitleAcquisitionRequest | null
  /** 0 to 1: how far the download is, or how far the check is while it verifies. */
  progress?: number
  totalBytes?: number
  downloadedBytes?: number
  etaSeconds?: number
  /** Bytes a second, from what is left and the time left. */
  speed?: number
  /** The client's note (stalled, failed), its error (queued), or the check's step (verifying). */
  message?: string
  /** The episode is in the library and this grab replaces its file. */
  upgrading: boolean
  /** The status is for an episode of a series, not a film. */
  series?: boolean
  /** Verifying: the engine waits for the Usenet provider and tries again in `etaSeconds`. */
  providerWait?: boolean
  /** Queued or verifying: the engine works on a few releases at once and this one waits for its turn. */
  turnWait?: boolean
  /** The engine's own word for the stage (`Waiting to verify`, `Repairing`), shown in place of the stage's name. */
  word?: string
  /** Searching: the last release failed, for this reason, and moss looks for another. Its grab is over, so the
      activity has none. */
  failure?: string
}

/** The step the built-in Usenet engine shows while the provider is down and it waits to try again. */
export const PROVIDER_WAIT_STEP = 'Waiting for the Usenet provider'

/** The steps the built-in Usenet engine shows while a release waits for its turn, each with what it waits for. */
export const TURN_WAIT_STEPS: Readonly<Record<string, string>> = {
  'Waiting to verify': 'Other releases are checked first',
  'Waiting to download': 'Other releases are downloaded first',
}

/** The steps of the built-in Usenet engine that are more than a check, each with what it does. */
export const WORK_STEPS: Readonly<Record<string, string>> = {
  Repairing: 'Rebuilding the missing parts',
  Extracting: 'Unpacking the archive',
}

/** Whether the item covers the episode (or the film, when both are null). An item with no episodes covers the whole
    season, but its grab only covers the episodes the release holds (`grab.episodes`; empty when unknown, then the
    whole season). A series request with no season (`season` null, no grab, until moss splits it per season) covers
    every season but the specials. */
function matches(item: TitleAcquisition, season: number | null, number: number | null): boolean {
  if (item.season === null) return season === null || (season !== 0 && number !== null && !item.grab)
  if (item.season !== season) return false
  if (number === null) return true
  if (item.episodes.length > 0) return item.episodes.includes(number)
  const held = item.grab?.episodes ?? []
  return held.length === 0 || held.includes(number)
}

/** What moss is doing for one episode (season and number) or the film (both null), or null when nothing. An owned
    episode only has a status while a grab replaces its file. A grab that failed while moss searches for another
    release is Searching, with the failure; a grab already found by that search wins over it. The stage follows moss's
    states only. */
export function episodeActivity(items: readonly TitleAcquisition[], season: number | null, number: number | null, owned: boolean): EpisodeActivity | null {
  const hits = items.filter((item) => matches(item, season, number))
  const item = hits.find((i) => i.grab && !i.grab.researching) ?? hits.find((i) => i.grab) ?? hits[0]
  if (!item) return null
  const { grab, request: req } = item
  if (grab?.researching) {
    if (owned) return null
    return { item, grab: null, request: req, upgrading: false, series: season !== null, kind: 'searching', failure: grab.message ?? 'The release failed' }
  }
  if (owned && !grab) return null
  const base = { item, grab, request: req, upgrading: owned && !!grab, series: season !== null }
  if (!grab) {
    if (!req) return null
    switch (req.state) {
      case 'pending': return { ...base, kind: 'requested' }
      case 'wanted': return { ...base, kind: req.searching ? 'searching' : 'not_found' }
      case 'available': return { ...base, kind: 'adding' }
      default: return { ...base, kind: 'queued' }
    }
  }
  const live = grab.live
  const total = live?.total_bytes ?? undefined
  const remaining = live?.remaining_bytes ?? undefined
  const sized = total !== undefined && total > 0 && remaining !== undefined
  const progress = sized ? Math.min(1, Math.max(0, 1 - remaining / total)) : undefined
  const eta = live?.eta_seconds ?? undefined
  const numbers = {
    progress,
    totalBytes: total,
    downloadedBytes: sized ? Math.max(0, total - remaining) : undefined,
    etaSeconds: eta ?? undefined,
    speed: remaining !== undefined && remaining > 0 && eta !== undefined && eta > 0 ? remaining / eta : undefined,
  }
  switch (grab.state) {
    case 'import_failed': return { ...base, kind: 'import_failed', message: grab.message ?? undefined }
    case 'imported': return { ...base, kind: 'adding' }
    case 'importing':
    case 'completed': return { ...base, kind: 'importing' }
  }
  const turn = live?.step ? TURN_WAIT_STEPS[live.step] : undefined
  if (live?.step && turn && (live.status === 'queued' || live.status === 'checking')) {
    return { ...base, kind: live.status === 'queued' ? 'queued' : 'verifying', turnWait: true, word: live.step, totalBytes: total }
  }
  switch (live?.status) {
    case 'completed': return { ...base, kind: 'importing' }
    case 'checking': {
      if (live.step === PROVIDER_WAIT_STEP) {
        return { ...base, kind: 'verifying', providerWait: true, totalBytes: total, etaSeconds: eta && eta > 0 ? eta : undefined, message: live.step }
      }
      const step = live.step_percent
      const work = live.step ? WORK_STEPS[live.step] : undefined
      return {
        ...base, kind: 'verifying', totalBytes: total, etaSeconds: eta && eta > 0 ? eta : undefined, message: work ?? live.step ?? undefined,
        ...(work && live.step ? { word: live.step } : {}),
        progress: typeof step === 'number' ? Math.min(1, Math.max(0, step / 100)) : undefined,
      }
    }
    case 'paused': return { ...base, ...numbers, kind: 'paused' }
    case 'warning': return { ...base, ...numbers, kind: 'stalled', message: live.message ?? undefined }
    case 'failed': return { ...base, ...numbers, kind: 'failed', message: live.message ?? grab.message ?? undefined }
    case 'downloading': return { ...base, ...numbers, kind: 'downloading' }
    default: return { ...base, ...numbers, kind: 'queued', message: grab.client_error ?? undefined }
  }
}

/** Kinds that show how far the download (or the check) is. */
export const hasProgress = (a: EpisodeActivity) => a.progress !== undefined && (a.kind === 'downloading' || a.kind === 'paused' || a.kind === 'stalled' || a.kind === 'verifying')

/** How a status shows its bar: filled to the progress, hatched while moss works with no end to show, or not at all. */
export type BarMode = 'progress' | 'indeterminate' | 'none'
export function barMode(a: EpisodeActivity): BarMode {
  if (a.kind === 'searching' || a.kind === 'importing' || a.kind === 'adding') return 'indeterminate'
  if (a.turnWait) return 'none'
  if (a.kind === 'verifying') return a.progress !== undefined ? 'progress' : 'indeterminate'
  return hasProgress(a) ? 'progress' : 'none'
}

/* ---- the whole title ---- */

/** The stages, the one that is said for the whole title first: what moves before what waits. */
const STAGES: readonly ActivityKind[] = ['downloading', 'verifying', 'importing', 'adding', 'queued', 'paused', 'stalled', 'failed', 'import_failed', 'searching', 'requested', 'not_found']

/** What moss does to fetch a title, for its large button: the furthest stage of its requests and downloads, and how many are in it. Several
    downloads in one stage count as their average. */
export function titleArrival(items: readonly TitleAcquisition[]): { a: EpisodeActivity; count: number } | null {
  const all = items.flatMap((item) => episodeActivity([item], item.season, null, false) ?? [])
  const stage = STAGES.find((kind) => all.some((a) => a.kind === kind))
  const there = all.filter((a) => a.kind === stage)
  const first = there[0]
  if (!first) return null
  const known = there.flatMap((a) => a.progress ?? [])
  return { a: { ...first, progress: known.length ? known.reduce((sum, p) => sum + p, 0) / known.length : undefined, ...(there.length > 1 ? { etaSeconds: undefined } : {}) }, count: there.length }
}

/** What went wrong, when something did: the client's or moss's own words. */
export const problemOf = (a: EpisodeActivity) => (a.kind === 'failed' || a.kind === 'import_failed' || a.kind === 'stalled' || (a.kind === 'queued' && !!a.message) ? a.message : a.failure)

/* ---- words ---- */

/** "4 min", "1 h 5 min", "under 1 min". */
export function duration(seconds: number): string {
  const min = Math.round(seconds / 60)
  if (min < 1) return 'under 1 min'
  if (min < 60) return `${min} min`
  const h = Math.floor(min / 60)
  const rest = min % 60
  return rest ? `${h} h ${rest} min` : `${h} h`
}
/** "just now", "12 min ago", "2 h ago", "3 d ago". */
export function ago(iso: string, now = Date.now()): string {
  const s = (now - new Date(iso).getTime()) / 1000
  if (!Number.isFinite(s) || s < 60) return 'just now'
  if (s < 3600) return `${Math.floor(s / 60)} min ago`
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`
  return `${Math.floor(s / 86400)} d ago`
}
/** "in 12 min", "in 5 h", "in 2 d", or "soon" when the time is under a minute away or past. */
export function until(iso: string, now = Date.now()): string {
  const s = (new Date(iso).getTime() - now) / 1000
  if (!Number.isFinite(s) || s < 60) return 'soon'
  if (s < 3600) return `in ${Math.round(s / 60)} min`
  if (s < 86400) return `in ${Math.round(s / 3600)} h`
  return `in ${Math.round(s / 86400)} d`
}
export const percent = (p: number) => `${Math.floor(p * 100)}%`
const capital = (t: string) => t.charAt(0).toUpperCase() + t.slice(1)

/** The stage in a few words: "Downloading 42%", "Verifying", "Not found yet"… The one list of stage names for the
    title page; the admin portal uses the same words. */
export function activityLabel(a: EpisodeActivity): string {
  const pc = a.progress !== undefined ? percent(a.progress) : ''
  if (a.word) return a.word
  switch (a.kind) {
    case 'requested': return 'Waiting for Approval'
    case 'searching': return 'Searching'
    case 'not_found': return 'Not Found Yet'
    case 'queued': return a.grab ? `${a.upgrading ? 'Upgrade Sent' : 'Sent'} to ${a.grab.client_name}` : 'Sent to the Download Client'
    case 'verifying': return 'Verifying'
    case 'downloading': return `${a.upgrading ? 'Upgrading' : 'Downloading'}${pc ? ` ${pc}` : ''}`
    case 'paused': return pc ? `Paused · ${pc}` : 'Paused'
    case 'stalled': return pc ? `Stalled · ${pc}` : 'Stalled'
    case 'failed': return 'Download Failed'
    case 'import_failed': return 'Import Failed'
    case 'importing': return 'Importing'
    case 'adding': return 'Adding to Library'
  }
}

/** "Requested by Sam", "Requested by you", or "" when the requester is not known. */
function requesterLine(r: TitleAcquisitionRequest | null): string {
  if (!r) return ''
  if (r.mine) return 'Requested by you'
  return r.requested_by ? `Requested by ${r.requested_by}` : ''
}

/** "6 of 12 episodes": how many aired episodes of a series request are here. Empty for a film or a single episode. */
export function episodesLine(r: { episodes_total: number | null; episodes_covered: number | null } | null | undefined): string {
  if (!r || r.episodes_total === null || r.episodes_total <= 1) return ''
  return `${r.episodes_covered ?? 0} of ${r.episodes_total} episodes`
}

/** "No releases were found · Tries again in 5 h". */
export function notFoundLine(r: Pick<TitleAcquisitionRequest, 'reason' | 'next_search_at'> | null, now = Date.now()): string {
  const reason = r?.reason ? capital(r.reason) : ''
  const next = r?.next_search_at ? `Tries again ${until(r.next_search_at, now)}` : ''
  return [reason, next].filter(Boolean).join(' · ') || 'Waiting for the next search'
}

/** The stage's one detail line, the same in every place that shows the stage. A series request adds its episode count:
    first while moss looks for a release, last while a download runs. */
export function detailLine(a: EpisodeActivity, now = Date.now()): string {
  const count = episodesLine(a.request)
  const line = stageDetail(a, now)
  if (!count) return line
  const parts = a.grab ? [line, count] : [count, line]
  return parts.filter(Boolean).join(' · ')
}

function stageDetail(a: EpisodeActivity, now: number): string {
  if (a.turnWait && a.word) return TURN_WAIT_STEPS[a.word] ?? ''
  switch (a.kind) {
    case 'requested': return requesterLine(a.request)
    case 'searching': return a.failure ? 'The last release failed · looking for another' : 'Searching indexers…'
    case 'not_found': return notFoundLine(a.request, now)
    case 'queued': return a.message ?? (a.grab ? `Waiting in ${a.grab.client_name}` : 'Waiting for the client')
    case 'verifying': return [a.message ?? 'Checking the release', a.progress !== undefined ? percent(a.progress) : '', etaLine(a)].filter(Boolean).join(' · ')
    case 'downloading': return [downloadedLine(a), a.speed !== undefined ? speedLine(a) : ''].filter(Boolean).join(' · ')
    case 'paused': return downloadedLine(a)
    case 'stalled': return a.message ?? 'The download does not move'
    case 'failed': return a.message ?? 'The client stopped the download'
    case 'import_failed': return a.message ?? 'The download could not be imported'
    case 'importing': return 'Adding the file to your library'
    case 'adding': return 'Reading the file…'
  }
}

/** "by you · 12 min ago", "by Sam · 2 h ago", or "Automatic search" when nobody asked. */
export function requestedLine(a: EpisodeActivity, now = Date.now()): string {
  const r = a.request
  if (!r) return 'Automatic Search'
  return `by ${r.mine ? 'you' : r.requested_by ?? 'someone'} · ${ago(r.created_at, now)}`
}

/** "590 MB of 1.4 GB", or the size alone. */
export function downloadedLine(a: EpisodeActivity): string {
  if (a.downloadedBytes !== undefined && a.totalBytes !== undefined) return `${formatBytes(a.downloadedBytes)} of ${formatBytes(a.totalBytes)}`
  const size = a.totalBytes ?? a.grab?.size ?? undefined
  return size ? formatBytes(size) : '—'
}

export const speedLine = (a: EpisodeActivity) => (a.speed !== undefined ? `${formatBytes(a.speed)}/s` : '—')
/** "4 min left", or "retrying in 2 min" while the engine waits for the Usenet provider. */
export function etaLine(a: EpisodeActivity): string {
  if (a.etaSeconds === undefined || a.etaSeconds <= 0) return ''
  return a.providerWait ? `retrying in ${duration(a.etaSeconds)}` : `${duration(a.etaSeconds)} left`
}

/** The three lines of a row's status lane: the label, the faint text at the right, and the faint line under the bar. */
export function laneText(a: EpisodeActivity, now = Date.now()): { label: string; side: string; sub: string } {
  const side = a.kind === 'downloading' ? etaLine(a) : ''
  return { label: activityLabel(a), side, sub: detailLine(a, now) }
}

/** "This episode", "Season 1", "3 episodes", "This movie", or "All seasons" for a series request that moss has not split
    per season yet. */
export function scopeLine(item: TitleAcquisition, series = false): string {
  if (item.season === null) return series ? 'All Seasons' : 'This Movie'
  if (item.episodes.length === 0) return item.season === 0 ? 'Specials' : `Season ${item.season}`
  return item.episodes.length === 1 ? 'This Episode' : `${item.episodes.length} episodes`
}

/* ---- tone and steps, for the status pill and the status dialog ---- */

/** The tint of a status: `look` while moss looks for a release, `wait` while a person must act, `bytes` while the
    download runs, `check` while it is checked, `move` while it goes into the library, `hold` when it is paused or
    stuck, `fail` when it failed. Green stays for "in the library" only. */
export type StatusTone = 'look' | 'wait' | 'bytes' | 'check' | 'move' | 'hold' | 'fail'
export function statusTone(kind: ActivityKind): StatusTone {
  switch (kind) {
    case 'searching':
    case 'not_found': return 'look'
    case 'requested': return 'wait'
    case 'verifying': return 'check'
    case 'importing':
    case 'adding': return 'move'
    case 'paused':
    case 'stalled': return 'hold'
    case 'failed':
    case 'import_failed': return 'fail'
    default: return 'bytes'
  }
}

/** One stage on the way to the library: done, the one moss is at, the one that failed, or one still to come. */
export interface StatusStep { key: string; label: string; state: 'done' | 'now' | 'failed' | 'todo'; at?: string; note?: string }

/** The stages of a request or a download, in order, with the time of each one moss records: requested (for a request),
    searched, grabbed, downloaded, verified, imported, in the library. */
export function statusSteps(a: EpisodeActivity, now = Date.now()): StatusStep[] {
  const req = a.request
  const grab = a.grab
  const order = ['requested', 'searched', 'grabbed', 'downloaded', 'verified', 'imported', 'library']
  const at: Record<ActivityKind, string> = {
    requested: 'requested', searching: 'searched', not_found: 'searched', queued: 'downloaded', downloading: 'downloaded',
    paused: 'downloaded', stalled: 'downloaded', failed: 'downloaded', verifying: 'verified', importing: 'imported',
    adding: 'imported', import_failed: 'imported',
  }
  const current = order.indexOf(at[a.kind])
  const failed = a.kind === 'failed' || a.kind === 'import_failed'
  const stateOf = (key: string): StatusStep['state'] => {
    const i = order.indexOf(key)
    if (i < current) return 'done'
    if (i > current) return 'todo'
    return failed ? 'failed' : 'now'
  }
  const source = grab ? [grab.indexer_name, grab.quality_name ?? grab.quality].filter(Boolean).join(' · ') : ''
  const steps: StatusStep[] = []
  if (req) steps.push({ key: 'requested', label: req.state === 'pending' ? 'Waiting for Approval' : 'Requested', state: stateOf('requested'), at: req.created_at, note: requesterLine(req) })
  steps.push(
    { key: 'searched', label: a.kind === 'not_found' ? 'Not Found Yet' : a.kind === 'searching' ? 'Searching' : 'Searched', state: grab ? 'done' : stateOf('searched'), at: req?.searched_at ?? undefined, note: a.kind === 'not_found' ? notFoundLine(req, now) : a.failure },
    { key: 'grabbed', label: 'Grabbed', state: grab ? 'done' : 'todo', at: grab?.created_at, note: source || undefined },
    { key: 'downloaded', label: a.kind === 'failed' ? 'Download Failed' : 'Downloaded', state: stateOf('downloaded'), note: grab ? [downloadedLine(a), grab.client_name].filter((t) => t && t !== '—').join(' · ') : undefined },
    { key: 'verified', label: 'Verified', state: stateOf('verified') },
    { key: 'imported', label: a.kind === 'import_failed' ? 'Import Failed' : 'Imported', state: stateOf('imported') },
    { key: 'library', label: 'In the Library', state: 'todo' },
  )
  return steps
}

/* ---- actions ---- */

/** The actions on a request or a download. Each one reads the list again when it ends, and says why in a toast when
    it fails. */
export function useAcquisitionActions(titleId: string) {
  const client = useQueryClient()
  const toast = useToast()
  const showError = useErrorToast()
  const run = useCallback(async (call: () => Promise<unknown>, failure: string, done?: string) => {
    try {
      await call()
      if (done) toast(done)
      return true
    } catch (err) {
      if (err instanceof ApiError && err.code === 'pause_unsupported') toast('This download client cannot pause.')
      else showError(err, failure)
      return false
    } finally {
      // Waited for, so that a button that shows "Searching" until this ends goes straight to the new state.
      await refreshAcquisition(client)
    }
  }, [client, toast, showError])

  /** Show the new state at once, before moss answers. */
  const setLive = useCallback((grabId: string, status: DownloadLive['status']) => {
    client.setQueryData(titleAcquisitionQuery(titleId).queryKey, (old) => old && {
      items: old.items.map((item) => (item.grab?.id === grabId
        ? { ...item, grab: { ...item.grab, live: { total_bytes: null, remaining_bytes: null, eta_seconds: null, message: null, seeding: false, step: null, step_percent: null, ...item.grab.live, status } } }
        : item)),
    })
  }, [client, titleId])

  return {
    pause: (grabId: string) => { setLive(grabId, 'paused'); return run(() => pauseGrab(grabId), "Couldn't pause the download") },
    resume: (grabId: string) => { setLive(grabId, 'downloading'); return run(() => resumeGrab(grabId), "Couldn't resume the download") },
    /** Block this release and let moss search for another one. */
    retry: (grabId: string) => {
      markCanceled(grabId)
      return run(() => removeGrab(grabId, { blocklist: 'search' }), "Couldn't remove the release", 'Searching for another release…')
    },
    /** Try again to import a finished download that moss could not import (see `retryGrabImport`). */
    retryImport: (grabId: string, anyway: boolean) => run(() => retryGrabImport({ id: grabId, anyway }), "Couldn't retry the import", 'Trying the import again…'),
    /** Cancel the download as Sonarr removes one (see `GrabRemoval`). moss cancels the request itself when the release
        is not blocked. */
    cancelDownload: (grabId: string, how: Required<GrabRemoval>) => {
      markCanceled(grabId)
      const done = how.blocklist === 'search' ? 'Searching for another release…' : how.blocklist === 'only' ? 'Download canceled and release blocked' : 'Download canceled'
      return run(() => removeGrab(grabId, how), "Couldn't cancel the download", done)
    },
    cancelRequest: (requestId: string, done = 'Request canceled') => run(() => cancelRequest(requestId), "Couldn't cancel the request", done),
    approve: (requestId: string) => run(() => approveRequest(requestId), "Couldn't approve the request", 'Request approved'),
    decline: (requestId: string) => run(() => declineRequest(requestId), "Couldn't decline the request", 'Request declined'),
    searchNow: (requestId: string) => run(() => searchRequest(requestId), "Couldn't start the search", 'Searching…'),
  }
}
export type AcquisitionActions = ReturnType<typeof useAcquisitionActions>

/* ---- imports: a grab that ends ---- */

/** Grabs canceled from this page: their end is not an import. */
const canceled = new Set<string>()
const markCanceled = (grabId: string) => canceled.add(grabId)

/** Episodes added to the library while this page was open ("season-number"), per title, for this session. */
const added = new Map<string, Set<string>>()
const addedKey = (season: number | null, number: number | null) => `${season ?? 'film'}-${number ?? 'all'}`

/** Tests only. */
export function resetImports() { canceled.clear(); added.clear() }

/** Watches the list for grabs that end. When one goes (moss imported the file), the episode list, the watch progress
    and Continue watching are read again, so the row turns into a playable one. Returns whether an episode was added
    in this session ("Added just now"). */
export function useImportRefresh(titleId: string, data: TitleAcquisitionList | undefined) {
  const client = useQueryClient()
  const seen = useRef(new Map<string, TitleAcquisition>())
  const [, bump] = useState(0)
  useEffect(() => {
    if (!data) return
    const now = new Map<string, TitleAcquisition>()
    for (const item of data.items) if (item.grab) now.set(item.grab.id, item)
    const gone = [...seen.current].filter(([id]) => !now.has(id))
    seen.current = now
    if (!gone.length) return
    titleFilesChanged(client)
    // A failed grab that moss searched again for is gone without an import.
    const imported = gone.filter(([id, item]) => !canceled.has(id) && !item.grab?.researching)
    if (imported.length) {
      const set = added.get(titleId) ?? new Set<string>()
      for (const [, item] of imported) {
        if (item.episodes.length === 0) set.add(addedKey(item.season, null))
        for (const n of item.episodes) set.add(addedKey(item.season, n))
      }
      added.set(titleId, set)
      bump((n) => n + 1)
    }
    void client.invalidateQueries({ queryKey: seriesEpisodesKeys.series(titleId) })
    void client.invalidateQueries({ queryKey: seriesProgressKeys.series(titleId) })
    void client.invalidateQueries({ queryKey: continueKeys.series(titleId) })
    void client.invalidateQueries({ queryKey: titleKeys.one(titleId) })
  }, [client, data, titleId])
  return useCallback((season: number | null, number: number | null) => {
    const set = added.get(titleId)
    return !!set && (set.has(addedKey(season, number)) || set.has(addedKey(season, null)))
  }, [titleId])
}
