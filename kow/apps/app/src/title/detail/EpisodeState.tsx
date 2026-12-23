import type { ReactNode } from 'react'
import { CalendarIcon, ClockIcon, DownloadIcon, PauseIcon, SearchIcon, WarningIcon } from '@kow/shared'
import { activityLabel, detailLine, hasProgress, type EpisodeActivity } from '../acquisition'
import { type EpisodeListItem, type RowMonitor, airDate, isOwned } from './model'

/** The colour of a state: the pill tones (running is the positive ink). */
export type StateTone = 'neutral' | 'running' | 'warning' | 'negative'

/** What the table's Status column shows for an episode:
    - `activity`: a download or a search runs. An icon, or a ring that fills with the progress.
    - `file`: the episode is here. Its quality as a badge.
    - `unaired`: not aired yet. A muted calendar.
    - `missing`: aired, not here, and search wants it. An amber triangle.
    - `none`: not here, and search does not want it (not monitored). A dash: nothing is missing. */
export type EpisodeState =
  | { kind: 'activity'; activity: EpisodeActivity['kind'] | 'search'; tone: StateTone; tip: string; progress?: number }
  | { kind: 'file'; text: string; tip: string }
  | { kind: 'unaired' | 'missing' | 'none'; tip: string }

const TONE: Record<EpisodeActivity['kind'], StateTone> = {
  requested: 'neutral', searching: 'running', not_found: 'warning', queued: 'running', verifying: 'running', downloading: 'running',
  paused: 'neutral', stalled: 'warning', failed: 'negative', import_failed: 'negative', importing: 'running', adding: 'running',
}

/** The state, first match wins: a download or search that runs, the file, not aired, then missing or not wanted. A
    `monitor` of undefined (no acquisition, or the flag is not known) counts as wanted. `quality` is the file's quality name. */
export function episodeState(ep: EpisodeListItem, acq: EpisodeActivity | null, searching: boolean, monitor: RowMonitor | undefined, quality: string | undefined): EpisodeState {
  if (acq) {
    const detail = detailLine(acq)
    return { kind: 'activity', activity: acq.kind, tone: TONE[acq.kind], tip: detail ? `${activityLabel(acq)} · ${detail}` : activityLabel(acq), ...(hasProgress(acq) ? { progress: acq.progress } : {}) }
  }
  if (searching) return { kind: 'activity', activity: 'search', tone: 'running', tip: 'Searching' }
  if (isOwned(ep)) return { kind: 'file', text: quality ?? 'File', tip: quality ? `In the library · ${quality}` : 'In the library' }
  if (ep.availability === 'unaired') { const d = airDate(ep.air_date); return { kind: 'unaired', tip: d ? `Airs ${d}` : 'Not aired yet' } }
  if (monitor?.unmonitored) return { kind: 'none', tip: 'Not monitored: search does not look for it' }
  return { kind: 'missing', tip: 'Missing: monitored and not in the library' }
}

/** The state as the cell shows it: an icon (named for a screen reader, with its words as the tip), or a badge. */
export function EpisodeStateMark({ state }: { state: EpisodeState }) {
  if (state.kind === 'file') return <span className="td-badge td-badge-res" title={state.tip}>{state.text}</span>
  if (state.kind === 'none') return <span className="td-state td-tnone" role="img" aria-label={state.tip} title={state.tip}>—</span>
  const tone: StateTone = state.kind === 'activity' ? state.tone : state.kind === 'missing' ? 'warning' : 'neutral'
  return <span className="td-state" data-tone={tone} role="img" aria-label={state.tip} title={state.tip}>{glyph(state)}</span>
}

function glyph(state: EpisodeState): ReactNode {
  if (state.kind === 'missing') return <WarningIcon />
  if (state.kind === 'unaired') return <CalendarIcon />
  if (state.kind !== 'activity') return null
  if (state.progress !== undefined && state.activity !== 'paused' && state.activity !== 'stalled') return <ProgressRing value={state.progress} />
  switch (state.activity) {
    case 'requested': case 'queued': return <ClockIcon />
    case 'search': case 'searching': return <SearchIcon />
    case 'paused': return <PauseIcon />
    case 'not_found': case 'stalled': case 'failed': case 'import_failed': return <WarningIcon />
    default: return <DownloadIcon />
  }
}

/** A ring that fills clockwise with the progress (0 to 1), drawn in the 20px icon frame. */
function ProgressRing({ value }: { value: number }) {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true" className="td-ring">
      <circle cx="10" cy="10" r="7" />
      <circle cx="10" cy="10" r="7" pathLength={100} strokeDasharray={`${Math.round(value * 100)} 100`} transform="rotate(-90 10 10)" data-fill />
    </svg>
  )
}
