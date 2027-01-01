// Pieces the Segments pages share: whether detection is on, the timeline bar, the kind chips and "Detect now".
import { ErrorIcon, LockIcon, useErrorToast, useToast } from '@kow/shared'
import { useSettings } from '../api/queries/settings'
import { useDetectSegments, type AdminSegment, type DetectTarget, type SegmentKind } from '../../queries/segments'
import { SEGMENTS_PATH } from '../components/navItems'
import { Link, useNavigate } from '../router'
import { settingsKey } from './settingsModel'
import { KIND_LABEL, KIND_ORDER, spanText, timelineBlocks } from './segmentsModel'

/** False when `KOWNIP_SEGMENTS_DETECT` is false; undefined while the settings load. moss's value in effect decides. */
export function useDetectionOn(): boolean | undefined {
  const settings = useSettings()
  if (!settings.data) return undefined
  const row = settings.data.items.find((s) => settingsKey(s.key) === 'KOWNIP_SEGMENTS_DETECT')
  return row?.value !== 'false'
}

/** The note shown while detection is off. */
export function DetectionOffNote() {
  return (
    <div className="banner" role="status">
      <ErrorIcon />
      <span>Detection is off. kownip finds no new segments. The player still skips the segments that are stored.</span>
      <Link className="btn" to={SEGMENTS_PATH}>Open Settings</Link>
    </div>
  )
}

/** The colour key of the timeline bars. */
export function KindLegend() {
  return (
    <ul className="seg-legend" aria-label="Colour Key">
      {KIND_ORDER.map((k) => <li key={k} data-kind={k}><i aria-hidden="true" />{KIND_LABEL[k]}</li>)}
    </ul>
  )
}

/** A file as one bar, with a block per segment. The blocks are decoration: the chips and the file page say the same in
    words. */
export function Timeline({ segments, durationMs }: { segments: readonly AdminSegment[]; durationMs: number | null }) {
  return (
    <span className="seg-timeline" aria-hidden="true">
      {timelineBlocks(segments, durationMs).map((b, i) => (
        <i key={i} data-kind={b.kind} data-locked={b.locked || undefined} style={{ left: `${b.left}%`, width: `${b.width}%` }} />
      ))}
    </span>
  )
}

/** The kinds a file has, as chips, with a lock on each locked kind. A locked kind with no segment (hidden by hand) shows
    struck through. */
export function KindChips({ segments, locked }: { segments: readonly AdminSegment[]; locked: readonly SegmentKind[] }) {
  const kinds = KIND_ORDER.filter((k) => segments.some((s) => s.kind === k) || locked.includes(k))
  if (kinds.length === 0) return <span className="seg-none">None Found</span>
  return (
    <span className="seg-chips">
      {kinds.map((k) => {
        const of = segments.filter((s) => s.kind === k)
        return (
          <span key={k} className="seg-chip" data-kind={k} data-empty={of.length === 0 || undefined} title={of.map(spanText).join(', ') || 'Hidden'}>
            {KIND_LABEL[k]}
            {of.length === 0 && <span className="sr"> (hidden)</span>}
            {locked.includes(k) && <span className="seg-lock" role="img" aria-label="locked"><LockIcon /></span>}
          </span>
        )
      })}
    </span>
  )
}

/** "Detect now" on a series, a season, a movie or a file. The job it starts opens from the toast. It runs outside the
    quiet hours and the budget, and also while detection is off. */
export function DetectNow({ target, label = 'Detect Now', name }: { target: DetectTarget; label?: string; name?: string }) {
  const detect = useDetectSegments()
  const toast = useToast()
  const showError = useErrorToast()
  const navigate = useNavigate()
  return (
    <button
      type="button"
      className="btn"
      aria-label={name ? `${label}: ${name}` : undefined}
      disabled={detect.isPending}
      onClick={() => detect.mutate(target, {
        onSuccess: (res) => toast(res.promoted ? 'Detection was already waiting. It runs next.' : 'Detection started.', {
          action: { label: 'Open Job', onClick: () => navigate(`/jobs/${encodeURIComponent(res.job_id)}`) },
        }),
        onError: (err) => showError(err, "Couldn't start detection"),
      })}
    >
      {detect.isPending ? 'Starting…' : label}
    </button>
  )
}
