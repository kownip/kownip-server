import { type Grab, type QueueEntry } from '../../api/queries/downloads'
import { clock, daysAgo } from '../../dates'
import { PROVIDER_WAIT_STEP, TURN_WAIT_STEPS, WORK_STEPS } from '../../../title/acquisition'
import { formatBytes, formatBytesOf } from '../../../bytes'

// --- download: queue, history, blocklist -------------------------------------------------

/** `1 h 5 min`, `4 min`, `30 s`; empty when unknown. */
export function duration(seconds?: number | null): string {
  if (seconds == null) return ''
  if (seconds < 60) return `${Math.round(seconds)} s`
  const minutes = Math.round(seconds / 60)
  if (minutes < 60) return `${minutes} min`
  const hours = Math.floor(minutes / 60)
  return minutes % 60 ? `${hours} h ${minutes % 60} min` : `${hours} h`
}

/** `3 min left`, `1 h 5 min left`, `under a minute left`; empty when unknown. */
export function timeLeft(seconds?: number | null): string {
  if (seconds == null) return ''
  return seconds < 60 ? 'under a minute left' : `${duration(seconds)} left`
}

type QueueRow = QueueEntry

type QueueLive = NonNullable<QueueEntry['live']>

/** True while the built-in Usenet engine waits for its provider; `eta_seconds` is the time to the next try. */
export const providerWait = (live: QueueLive | null | undefined): boolean => live?.status === 'checking' && live.step === PROVIDER_WAIT_STEP

/** What the release waits for while the built-in Usenet engine works on others first, else undefined. */
export const turnWait = (live: QueueLive | null | undefined): string | undefined =>
  live?.step && (live.status === 'checking' || live.status === 'queued') ? TURN_WAIT_STEPS[live.step] : undefined

/** The word of a check: the engine's own for a repair or an extraction, else Verifying. */
const checkWord = (live: QueueLive): string => (live.step && WORK_STEPS[live.step] ? live.step : 'Verifying')

/** The seconds left, as the client estimates them. Null while the engine waits for its provider (`eta_seconds` is then
    the time to the next try), and when the client gives no estimate. */
export const secondsLeft = (live: QueueLive | null | undefined): number | null => (!live || providerWait(live) ? null : live.eta_seconds)

/** The time left, or empty while the engine waits for its provider (the status says when it tries again). */
export const queueEta = (entry: QueueEntry): string => duration(secondsLeft(entry.live))

/** The client's word for a download, in the stage names of the title page. */
const liveLabel = (entry: QueueRow, live: QueueLive): string => {
  if (live.step && turnWait(live)) return live.step
  switch (live.status) {
    case 'queued': return `Sent to ${entry.client_name}`
    case 'checking':
      if (providerWait(live)) return ['Verifying', live.step, live.eta_seconds ? `retrying in ${duration(live.eta_seconds)}` : ''].filter(Boolean).join(' · ')
      return [checkWord(live), checkWord(live) === live.step ? '' : live.step, typeof live.step_percent === 'number' ? `${Math.floor(live.step_percent)}%` : ''].filter(Boolean).join(' · ')
    case 'downloading': return 'Downloading'
    case 'paused': return 'Paused'
    case 'completed': return 'Importing'
    case 'failed': return 'Download failed'
    case 'warning': return 'Stalled'
  }
}

/** What a queue row says about its download, with the same stage names as the title page: moss's import state first,
    then the client's word, else why the client could not say. */
export function queueStatus(entry: QueueEntry): string {
  const row = entry
  if (row.state === 'import_failed') return 'Import failed'
  if (row.state === 'importing') return 'Importing'
  if (row.state === 'imported') return 'Adding to library'
  if (row.live?.seeding) return 'Seeding'
  if (row.state === 'completed') return 'Importing'
  if (row.live) return liveLabel(row, row.live)
  if (row.client_error) return 'Client not reached'
  return 'Not in the client'
}

/** `50% of 2.0 GB`; empty when the client gives no size, and while the release is checked (the status has the
    check's percent). */
export function progress(entry: QueueEntry): string {
  const live = entry.live
  if (!live?.total_bytes || live.status === 'checking' || turnWait(live)) return ''
  const done = live.total_bytes - (live.remaining_bytes ?? 0)
  return `${Math.floor((done / live.total_bytes) * 100)}% of ${formatBytes(live.total_bytes)}`
}

// --- download rows: the cells the queue, the history and one request's downloads share -------------------

/** The colour of a status: green while it moves, amber when it waits on something, red when it needs you. */
export type StatusTone = 'positive' | 'warning' | 'negative' | 'muted'

/** `The Movie (2021)` for a film, the show's name for an episode; the release name when the grab has no target. */
export function targetTitle(g: Pick<Grab, 'target' | 'release_title'>): string {
  const t = g.target
  if (!t) return g.release_title
  return t.kind === 'movie' && t.year ? `${t.title} (${t.year})` : t.title
}

const two = (n: number) => String(n).padStart(2, '0')

/** The Episode cell. `main` is `3x12`, `2x01–10`, `Season 2` or `Film`; `absolute` is the anime number of one episode;
    `sub` is the episode's title or `10 episodes`. Null when the grab has no target. */
export interface EpisodeLabel { main: string; absolute?: number; sub?: string }

export function episodeLabel(target: Grab['target']): EpisodeLabel | null {
  if (!target) return null
  if (target.kind === 'movie') return { main: 'Movie' }
  const episodes = [...(target.episodes ?? [])].sort((a, b) => a.number - b.number)
  const season = target.season
  if (episodes.length === 0) return season != null ? { main: `Season ${season}` } : null
  const prefix = season != null ? `${season}x` : 'E'
  const first = episodes[0]!
  if (episodes.length === 1) {
    return { main: `${prefix}${two(first.number)}`, ...(first.absolute != null ? { absolute: first.absolute } : {}), ...(first.title ? { sub: first.title } : {}) }
  }
  const last = episodes[episodes.length - 1]!
  return { main: `${prefix}${two(first.number)}–${two(last.number)}`, sub: `${episodes.length} episodes` }
}

/** Sorts films first, then by season and first episode. */
export const episodeSort = (target: Grab['target']): number => {
  if (!target || target.kind === 'movie') return -1
  const numbers = (target.episodes ?? []).map((e) => e.number)
  return (target.season ?? 0) * 10_000 + (numbers.length ? Math.min(...numbers) : 0)
}

/** The status word of a queue row: `queueStatus` with the check's step and the client's name moved to the line under it. */
export function statusWord(entry: QueueEntry): string {
  const status = queueStatus(entry)
  const live = entry.live
  if (live && !turnWait(live) && status === liveLabel(entry, live)) {
    if (live.status === 'checking') return checkWord(live)
    if (live.status === 'queued') return 'Sent to client'
  }
  return status
}

/** The tone of a queue row, in the order `queueStatus` reads it. */
export function statusTone(entry: QueueEntry): StatusTone {
  if (entry.state === 'import_failed') return 'negative'
  if (entry.state === 'importing' || entry.state === 'imported') return 'positive'
  if (entry.live?.seeding) return 'muted'
  if (entry.state === 'completed') return 'positive'
  const live = entry.live
  if (!live) return entry.client_error ? 'negative' : 'muted'
  switch (live.status) {
    case 'downloading':
    case 'completed': return 'positive'
    case 'paused':
    case 'warning': return 'warning'
    case 'checking': return providerWait(live) ? 'warning' : 'muted'
    case 'failed': return 'negative'
    case 'queued': return 'muted'
  }
}

/** The percent of a queue row: the download's while the client knows the size, the check's step while it checks.
    Null when neither is known, or when the row shows an error. */
export function progressPercent(entry: QueueEntry): number | null {
  if (entry.state === 'import_failed') return null
  const live = entry.live
  if (!live || turnWait(live)) return null
  if (live.status === 'checking') return !providerWait(live) && typeof live.step_percent === 'number' ? Math.floor(live.step_percent) : null
  if (!live.total_bytes) return null
  return Math.floor(((live.total_bytes - (live.remaining_bytes ?? 0)) / live.total_bytes) * 100)
}

/** What joins the parts of a status detail. The status cell breaks the line between parts, never inside one. */
export const DETAIL_SEP = ' · '

/** The line under a queue row's status bar: the sizes and the time left, the check's step, the client's name while the
    download waits in it, or the error (`error`) that replaces the bar. The parts are joined with `DETAIL_SEP`. */
export function statusDetail(entry: QueueEntry): { text: string; error: boolean } {
  if (entry.state === 'import_failed') return { text: entry.message ?? '', error: true }
  const live = entry.live
  if (!live) return entry.client_error ? { text: entry.client_error, error: true } : { text: '', error: false }
  if (live.status === 'failed') return { text: live.message ?? '', error: true }
  const turn = turnWait(live)
  if (turn) return { text: turn, error: false }
  if (live.status === 'checking') {
    const retry = providerWait(live) && live.eta_seconds ? `retrying in ${duration(live.eta_seconds)}` : ''
    return { text: [(live.step && WORK_STEPS[live.step]) || live.step, retry].filter(Boolean).join(DETAIL_SEP), error: false }
  }
  if (live.status === 'queued') return { text: [entry.client_name, live.total_bytes ? formatBytes(live.total_bytes) : ''].filter(Boolean).join(DETAIL_SEP), error: false }
  const size = live.total_bytes ? formatBytesOf(live.total_bytes - (live.remaining_bytes ?? 0), live.total_bytes) : ''
  const why = live.status === 'warning' ? live.message ?? '' : ''
  return { text: [size, why || timeLeft(secondsLeft(live))].filter(Boolean).join(DETAIL_SEP), error: false }
}

/** The counts of the queue's summary line. `needsYou`: failed imports, unreachable clients, failed or stalled downloads. */
export function queueSummary(items: QueueEntry[]): { total: number; downloading: number; needsYou: number; bytesLeft: number } {
  let downloading = 0
  let needsYou = 0
  let bytesLeft = 0
  for (const e of items) {
    if (statusWord(e) === 'Downloading') downloading++
    if (e.state === 'import_failed' || (!e.live && e.client_error) || e.live?.status === 'failed' || e.live?.status === 'warning') needsYou++
    bytesLeft += e.live?.remaining_bytes ?? 0
  }
  return { total: items.length, downloading, needsYou, bytesLeft }
}

/** The counts of the history's summary line, over the loaded rows. `failed` counts failed downloads and imports. */
export function historySummary(items: Grab[]): { total: number; imported: number; failed: number; removed: number; lost: number } {
  const count = (...states: Grab['state'][]) => items.filter((g) => states.includes(g.state)).length
  return { total: items.length, imported: count('imported'), failed: count('failed', 'import_failed'), removed: count('removed'), lost: count('lost') }
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

/** The Date of a download table row, in Sonarr's order: `11:11 AM` today, `Yesterday`, else `Dec 12 2021`. The clock is
    the browser's. The cell's hover text has the whole date and time. */
export function rowDate(iso: string, now = new Date()): string {
  const d = new Date(iso)
  const days = daysAgo(d, now)
  if (days === 0) return clock(d)
  if (days === 1) return 'Yesterday'
  return `${MONTHS[d.getMonth()]} ${d.getDate()} ${d.getFullYear()}`
}

/** The title page of the library row the grab was started from, with the hero open. Null when the target names no
    row (an old grab, or one made before the title was in the library). */
export function titleHref(target: Grab['target']): string | null {
  return target?.title_id ? `/title/${encodeURIComponent(target.title_id)}` : null
}

/** The title page of the series, focused on the grab's first episode (a season pack's lowest one). Null for a film, a
    whole season or a target without the row ids. */
export function episodeHref(target: Grab['target']): string | null {
  const base = titleHref(target)
  if (!base || target?.kind !== 'episode') return null
  const first = [...(target.episodes ?? [])].sort((a, b) => a.number - b.number)[0]
  return first?.id ? `${base}?episode=${encodeURIComponent(first.id)}` : null
}
