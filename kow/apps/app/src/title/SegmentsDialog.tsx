// Intro and credits of an episode or a series, for an administrator. It answers three questions in order: where are they,
// what if they are wrong or missing (check the episode or the series now), and does kownip check the series by itself.
// A check is a job: the dialog follows it, also when the dialog was closed and opened again. The times are edited in a
// view of the dialog (SegmentsEditor).
import { useState } from 'react'
import { useNavigate } from 'react-router'
import { ApiError, LockIcon, PencilIcon, ScanIcon, Segmented, isActiveState, slideTo, useErrorToast, type Job, type components } from '@kow/shared'
import { loadAdmin } from '../adminChunk'
import { detectKey, useDetectSegments, useSegmentFile, useSegmentScope, useSegmentSeries, useSetSeriesScope, type DetectTarget, type SegmentKind } from '../queries/segments'
import { KIND_LABEL, KIND_ORDER, clockOf, includeOf, ruleOf, segmentPaths, timelineBlocks, type SeriesRule } from '../segments'
import { SegmentsEditor } from './SegmentsEditor'
import { TitleDialog } from './TitleDialog'
import './SegmentsDialog.css'

/** The portal's Segments pages. */
const PATHS = segmentPaths('/admin/library/settings/segments')

export interface SegmentsEpisode {
  id: string
  season: number
  /** The episode as the dialog names it: `S1 · E4 · Pilot`. */
  name: string
  /** The file that plays, whose times show. */
  fileId: string
  /** How many versions of the episode there are. */
  fileCount: number
}

/** A check in words: where it is, then how it ended. `handedOver`: see useDetectSegments. */
export function checkText(job: Job, handedOver = false): string {
  if (handedOver) return 'The scheduled check is reading these episodes now. New times show here when it finds them.'
  const { total, done, failed } = job.tasks
  switch (job.state) {
    case 'queued': return 'Waiting for its turn…'
    case 'paused': return 'Paused'
    case 'running': return total > 1 ? `Checking… ${done} of ${total} steps done` : 'Checking…'
    case 'failed': return 'The check failed. Open the job to see why.'
    case 'canceled': return 'The check was canceled.'
    case 'completed': {
      const found = job.result as components['schemas']['SegmentsJobResult'] | null | undefined
      if (!found?.files) return failed > 0 ? 'kownip could not check this. Open the job to see why.' : 'Done. The times are up to date.'
      const now = `Done. ${found.with_segments} of ${found.files} ${found.files === 1 ? 'video has' : 'videos have'} times now.`
      return failed > 0 ? `${now} Some of the check failed: open the job to see why.` : now
    }
  }
}

export function SegmentsDialog({ series, episode, onClose }: {
  /** `library_id` is not known until the title has loaded. */
  series: { id: string; title: string; library_id?: string }
  /** The episode it opened from. Without it the dialog is about the series. */
  episode?: SegmentsEpisode
  onClose: () => void
}) {
  const navigate = useNavigate()
  const open = (to: string) => { onClose(); void slideTo(navigate, to, 'fade', loadAdmin) }
  const [editing, setEditing] = useState(false)
  const [foot, setFoot] = useState<HTMLDivElement | null>(null)
  const file = useSegmentFile(episode?.fileId)
  const name = episode ? `${series.title} · ${episode.name}` : series.title
  const duration = file.data?.duration_ms
  const toTimes = () => setEditing(false)
  if (episode && editing && file.data && duration) {
    return (
      <TitleDialog title="Change Times" description={name} className="sgd-wide" onClose={toTimes}
        back={{ label: 'Back to Intro and Credits', onBack: toTimes }} footer={<div className="sge-foot" ref={setFoot} />}>
        <SegmentsEditor file={{ ...file.data, duration_ms: duration }} versions={episode.fileCount} foot={foot} onDone={toTimes}
          onAdvanced={() => open(episode.fileCount > 1 ? PATHS.item(episode.id, name) : PATHS.file(episode.fileId, { series: series.id, label: name }))} />
      </TitleDialog>
    )
  }
  return (
    <TitleDialog title="Intro/Credits" description={name} onClose={onClose}>
      <div className="sgd">
        {episode
          ? <EpisodeTimes fileId={episode.fileId} onEdit={() => setEditing(true)} />
          : <SeriesTimes id={series.id} onOpen={() => open(PATHS.series(series.id))} />}
        <Check series={series} episode={episode} onOpenJob={(id) => open(`/admin/jobs/${encodeURIComponent(id)}`)} />
        <AutomaticCheck series={series} />
      </div>
    </TitleDialog>
  )
}

/** The episode as a bar with its intro and credits on it, and their times under it. */
function EpisodeTimes({ fileId, onEdit }: { fileId: string; onEdit: () => void }) {
  const file = useSegmentFile(fileId)
  if (file.isError) return <p className="tdf-note" role="alert">The times could not be loaded.</p>
  if (!file.data) return <p className="tdf-note">Loading…</p>
  const { segments, locked_kinds: locked, duration_ms: duration } = file.data
  const kinds = KIND_ORDER.filter((k) => locked.includes(k) || segments.some((s) => s.kind === k))
  const times = (kind: SegmentKind) => segments.filter((s) => s.kind === kind)
    .map((s) => `${clockOf(s.start_ms)} to ${s.end_ms === null ? 'the end' : clockOf(s.end_ms)}`).join(', ')
  return (
    <section className="sgd-part" aria-label="Times in This Episode">
      {/* The list under the bar says the same in words. */}
      <div className="sgd-bar" aria-hidden="true">
        {timelineBlocks(segments, duration).map((b, i) => <i key={i} data-kind={b.kind} style={{ left: `${b.left}%`, width: `${b.width}%` }} />)}
      </div>
      <div className="sgd-under">
        {kinds.length === 0 ? <p className="sgd-empty">kownip has not found an intro or credits in this episode yet.</p> : (
          <dl className="sgd-times">
            {kinds.map((k) => (
              <div key={k} data-kind={k}>
                <dt>{KIND_LABEL[k]}{locked.includes(k) && <span className="sgd-lock" role="img" aria-label="set by hand" title="Set by hand. A check does not change it."><LockIcon /></span>}</dt>
                <dd>{times(k) || 'No skip button'}</dd>
              </div>
            ))}
          </dl>
        )}
        <button type="button" className="btn sgd-small" disabled={!duration} title={duration ? undefined : 'kownip does not know the length of this video yet.'} onClick={onEdit}><PencilIcon />{kinds.length === 0 ? 'Set Times' : 'Change Times'}</button>
      </div>
    </section>
  )
}

/** How many of the series' videos have an intro and credits. */
function SeriesTimes({ id, onOpen }: { id: string; onOpen: () => void }) {
  const series = useSegmentSeries(id)
  if (series.isError) return <p className="tdf-note" role="alert">The times could not be loaded.</p>
  if (!series.data) return <p className="tdf-note">Loading…</p>
  const videos = series.data.episodes
  const having = (kind: SegmentKind) => videos.filter((v) => v.segments.some((s) => s.kind === kind)).length
  return (
    <section className="sgd-part" aria-label="Times in This Series">
      <div className="sgd-under">
        {videos.length === 0 ? <p className="sgd-empty">There are no videos to check yet.</p> : (
          <dl className="sgd-times">
            {(['intro', 'credits'] as const).map((k) => (
              <div key={k} data-kind={k}><dt>{KIND_LABEL[k]}</dt><dd>{having(k)} of {videos.length} {videos.length === 1 ? 'video' : 'videos'}</dd></div>
            ))}
          </dl>
        )}
        <button type="button" className="btn sgd-small" onClick={onOpen}>See Every Episode</button>
      </div>
    </section>
  )
}

/** "Check again": the episode (with its season) or the entire series, and the job that does it. */
function Check({ series, episode, onOpenJob }: { series: { id: string; library_id?: string }; episode?: SegmentsEpisode; onOpenJob: (id: string) => void }) {
  const showError = useErrorToast()
  const ofSeries: DetectTarget = { kind: 'series', id: series.id }
  // moss compares the episodes of regular seasons only: it finds nothing in a special.
  const special = episode?.season === 0
  const ofEpisode: DetectTarget | undefined = episode && !special ? { kind: 'file', id: episode.fileId } : undefined
  const detect = useDetectSegments(ofEpisode ? [ofEpisode, ofSeries] : [ofSeries], series.library_id)
  const job = detect.job
  const active = !!job && isActiveState(job.state)
  const start = (target: DetectTarget) => detect.mutate(target, {
    onError: (err) => showError(err instanceof ApiError && err.code === 'detection_off'
      ? new Error('Detection is off on this server. Turn it on in the Library settings, under Segments.')
      : err, "Couldn't start the check"),
  })
  const button = (target: DetectTarget, label: string, primary: boolean) => (
    <button type="button" className={`btn${primary ? ' primary' : ''}`} disabled={detect.isPending || (active && job.key === detectKey(target))} onClick={() => start(target)}>
      {primary && <ScanIcon />}{label}
    </button>
  )
  return (
    <section className="sgd-part" aria-label="Check Again">
      <h3>Wrong or missing?</h3>
      <p className="sgd-about">
        {special ? 'kownip cannot find these in a special. You can set the times by hand, or check the regular seasons.'
          : episode ? 'kownip can check again. It compares episodes with each other, so it checks the whole season.'
          : 'kownip can check every season again.'}
        {' '}Times set by hand stay as they are.
      </p>
      <div className="sgd-acts">
        {ofEpisode && button(ofEpisode, 'Check This Episode', true)}
        {button(ofSeries, 'Check the Entire Series', !ofEpisode)}
      </div>
      {job && (
        <div className="sgd-job" data-material="well">
          <div className="sgd-job-text" role="status">
            {job.subject && <b>{job.subject}</b>}
            <span>{checkText(job, detect.handedOver)}</span>
          </div>
          <button type="button" className="btn sgd-small" onClick={() => onOpenJob(job.id)}>Open Job</button>
          {active && <div className="sgd-progress" aria-hidden="true"><i style={{ width: `${job.tasks.total > 0 ? (job.tasks.done / job.tasks.total) * 100 : 0}%` }} /></div>}
        </div>
      )}
    </section>
  )
}

const AUTO_LABEL: Record<SeriesRule, string> = { library: 'Same As Library', include: 'Always', exclude: 'Never' }

/** Whether kownip checks the series by itself: as its library says, always, or never. It saves at once. */
function AutomaticCheck({ series }: { series: { id: string; title: string } }) {
  const scope = useSegmentScope()
  const set = useSetSeriesScope()
  const showError = useErrorToast()
  const saved = ruleOf(scope.data?.series.find((s) => s.series_id === series.id)?.include)
  return (
    <section className="sgd-part sgd-auto" aria-label="Automatic Checks">
      <h3>Check {series.title} automatically?</h3>
      {scope.isError ? <p className="tdf-note" role="alert">The setting could not be loaded.</p> : (
        <Segmented
          label={`Check ${series.title} automatically`}
          options={['library', 'include', 'exclude']}
          labels={AUTO_LABEL}
          value={set.isPending ? ruleOf(set.variables.include) : saved}
          disabled={!scope.data || set.isPending}
          onChange={(v) => set.mutate({ seriesId: series.id, include: includeOf(v as SeriesRule) }, { onError: (err) => showError(err, "Couldn't change the setting") })}
        />
      )}
    </section>
  )
}
