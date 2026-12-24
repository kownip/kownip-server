import type { CSSProperties, ReactNode } from 'react'
import type { Job } from '../api/queries/jobs'
import {
  StateCanceledIcon,
  StateCheckIcon,
  StateDotIcon,
  StateRingIcon,
  StateRunningIcon,
  StateTriangleIcon,
} from '@kow/shared'
import { jobState, jobStateKey, jobStateLabel } from './jobsModel'
import { progressPercent, type LibraryProgressView, type StatusKind } from './librariesModel'

const num = (n: number) => n.toLocaleString('en-GB')

export const Dash = ({ title }: { title?: string }) => (
  <span className="dash" aria-label="none" title={title}>—</span>
)

/** The running state's pill: a half-filled ring, so the shape says running without colour. With a `percent`, the ring
    shows the share done and the number follows the label; both are for the eye, the progress line holds the values. */
export function RunPill({ children, percent }: { children: ReactNode; percent?: number }) {
  return (
    <span className="pill">
      {percent === undefined
        ? <StateRunningIcon />
        : <span className="pill-ring" aria-hidden="true" style={{ '--pill-p': percent / 100 } as CSSProperties} />}
      <span className="pill-label">{children}</span>
      {percent !== undefined && <span className="pill-pct">{percent}%</span>}
    </span>
  )
}

/** The words under a running library's name: "346 of 3,640", then " · 1 failed" in the negative colour; with no
    total yet, the walk's own words. `percent` adds the share at the end, for a screen where the pill has no room. */
export function ProgressNote({ progress, percent }: { progress: LibraryProgressView; percent?: boolean }) {
  const { counts } = progress
  if (!counts) return <span className="library-card-progress-note">{progress.walk}</span>
  return (
    <span className="library-card-progress-note">
      {num(counts.done)} of {num(counts.total)}
      {counts.failed > 0 && <> · <span className="neg-text">{num(counts.failed)} failed</span></>}
      {percent && <> · {progressPercent(counts)}%</>}
    </span>
  )
}

/** The library state's words; the cell's title keeps the full label when a column is narrow. */
export function statusLabel(kind: StatusKind, job: Job | undefined): string {
  if (kind === 'running') {
    if (job?.kind === 'metadata') return 'Matching metadata'
    if (job?.kind === 'segments' || job?.kind === 'segments.now' || job?.kind === 'segments.community') {
      return 'Detecting segments'
    }
    return 'Scanning'
  }
  if (kind === 'new') return 'Not scanned yet'
  if (kind === 'failed') return 'Failed files'
  if (kind === 'healthy') return 'Healthy'
  return 'Scanned'
}

/** The library state, in the same words and shapes the live page has always used. */
export function StatusPill({ kind, job, percent }: { kind: StatusKind; job: Job | undefined; percent?: number }) {
  if (kind === 'running') return <RunPill percent={percent}>{statusLabel(kind, job)}</RunPill>
  if (kind === 'new') {
    return (
      <span className="pill">
        <StateRingIcon />
        <span className="pill-label">{statusLabel(kind, job)}</span>
      </span>
    )
  }
  if (kind === 'failed') {
    return (
      <span className="pill neg">
        <StateTriangleIcon />
        <span className="pill-label">{statusLabel(kind, job)}</span>
      </span>
    )
  }
  if (kind === 'healthy') {
    return (
      <span className="pill">
        <StateCheckIcon />
        <span className="pill-label">{statusLabel(kind, job)}</span>
      </span>
    )
  }
  return (
    <span className="pill">
      <StateDotIcon />
      <span className="pill-label">{statusLabel(kind, job)}</span>
    </span>
  )
}

function JobShape({ state }: { state: string }) {
  const key = jobStateKey(state)
  if (key === 'succeeded') return <StateDotIcon />
  if (key === 'failed' || key === 'partly-failed') return <StateTriangleIcon />
  if (key === 'canceled') return <StateCanceledIcon />
  if (key === 'running') return <StateRunningIcon />
  // Queued, paused and anything else: a hollow circle, distinct from the running half-ring.
  return <StateRingIcon />
}

const STATE_TONE: Record<string, string> = { failed: ' neg', 'partly-failed': ' warn' }

/** A job or task state as a pill: its shape and a word (`label`, or the job state's own). */
export function StatePill({ state, label }: { state: string; label?: string }) {
  return (
    <span className={`pill${STATE_TONE[jobStateKey(state)] ?? ''}`}>
      <JobShape state={state} />
      <span className="pill-label">{label ?? jobStateLabel(state)}</span>
    </span>
  )
}

/** A job's state, in the table and on its page. */
export function JobPill({ job }: { job: Job }) {
  return <StatePill state={jobState(job)} />
}
