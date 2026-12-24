/* The Activity page (`/jobs/activity`), a page of Jobs: what kownip works on now, what waits and why, what comes next,
   and what it finished in the last 24 hours. */
import { useId, useState, type ReactNode } from 'react'
import {
  ChevronIcon, ClockIcon, ErrorIcon, ErrorPanel, PauseIcon, PulseIcon, SkeletonBar, StateDotIcon, StateRingIcon, StateTriangleIcon, Surface,
  useAcquisition, useNow, usePhone,
} from '@kow/shared'
import { Link } from '../../router'
import { useSchedulerQueue, useSchedules, type Queue } from '../../api/queries/jobs'
import { useDownloadQueue } from '../../api/queries/downloads'
import { ChartKey, ColumnChart, Meter } from '../../components/charts'
import { Crumb } from '../../components/Crumb'
import { LiveLogPanel } from '../../components/LiveLog'
import { DOWNLOAD_PATH, JOBS_PATH, JOBS_SETTINGS, SCHEDULED_PATH } from '../../components/navItems'
import { ProgressBar } from '../../components/ProgressBar'
import { Rows } from '../../components/Rows'
import { SectionGear, SectionNav } from '../../components/SectionNav'
import { SettingsToggle } from '../../components/SettingsToggle'
import { queueSummary } from '../acquisition/queueModel'
import { countTick } from '../insights/insightsModel'
import { Card } from '../insights/InsightsParts'
import { PRIORITY_LABEL, formatElapsed } from '../jobsModel'
import { nextRunText } from '../scheduledModel'
import { waitingTitle } from '../taskWords'
import { WORK_COLOR, finishedChart, importing, runningRows, slots, stateSentence, stateText, waitingOf, type RunningRow, type Work } from './activityModel'
import { clockSeconds } from '../../dates'
import { formatBytes } from '../../../bytes'
import '../../components/ListPage.css'
import '../pages.css'
import '../insights/Insights.css'
import './Activity.css'

const num = (n: number) => n.toLocaleString()

export function Activity() {
  const queue = useSchedulerQueue()
  const { data } = queue
  const acquisition = useAcquisition()
  const bar = usePhone()
  return (
    <div className="list-page page-head act-page">
      <div className="kow-page-title">
        <div className="title-stack">
          {/* Where the side rail is a bottom bar, the pages of Jobs are in a selector under the title instead. */}
          {!bar && <Crumb to={JOBS_PATH}>Jobs</Crumb>}
          <h1>Activity</h1>
        </div>
        <SettingsToggle open={false} page={JOBS_PATH} settings={JOBS_SETTINGS} title="Jobs settings" />
        <SectionGear page={JOBS_PATH} />
      </div>
      <p className="kow-page-lead act-lead">
        {data ? stateSentence(data) : queue.isError ? 'What kownip works on now.' : <SkeletonBar width="22rem" />}
      </p>
      <SectionNav page={JOBS_PATH} />

      {queue.isError && data && (
        <div className="banner" role="alert">
          <ErrorIcon />
          <span>Can't reach kownip. This is what it did at {clockSeconds(new Date(queue.dataUpdatedAt))}.</span>
          <button className="btn" type="button" onClick={() => void queue.refetch()}>Retry</button>
        </div>
      )}
      {queue.isError && !data ? (
        <ErrorPanel error={queue.error} title="Couldn't load the activity" onRetry={() => void queue.refetch()} />
      ) : (
        <div className="act-grid">
          <RunningNow queue={data} />
          <ByKind queue={data} />
          <Finished queue={data} />
          <UpNext queue={data} wide={!acquisition} />
          {acquisition && <Downloads />}
          <LiveLog />
        </div>
      )}
    </div>
  )
}

/** The lines of a card whose figures are on the way. */
function Loading({ lines }: { lines: number }) {
  return (
    <div className="act-loading" aria-hidden="true">
      {Array.from({ length: lines }, (_, i) => <SkeletonBar key={i} width={i % 2 === 0 ? '60%' : '40%'} />)}
    </div>
  )
}

/* --- Running now ------------------------------------------------------------------------------------------------ */

function RunningNow({ queue }: { queue: Queue | undefined }) {
  const size = queue && slots(queue)
  const rows = queue ? runningRows(queue.running_tasks) : []
  return (
    <Card
      title="Running now"
      actions={size && (
        <span className="act-slots">
          {size.text}
          <Meter label="Tasks at once" value={size.used} max={size.capacity} text={size.text} />
        </span>
      )}
    >
      {!queue ? <Loading lines={2} /> : rows.length === 0 ? <Resting waiting={waitingOf(queue)} /> : (
        <Rows label="Running now" className="act-running">
          {rows.map((row) => <Running key={row.key} row={row} />)}
        </Rows>
      )}
    </Card>
  )
}

function Running({ row }: { row: RunningRow }) {
  return (
    <li data-c={WORK_COLOR[row.work]}>
      <span className="act-name">
        <ChartKey color={WORK_COLOR[row.work]} />
        <span className="act-text">
          <Link className="act-link" to={row.to}>{row.title}</Link>
          {row.detail && <span className="act-sub">{row.detail}</span>}
        </span>
      </span>
      <span className="act-progress">
        {row.progress
          ? <ProgressBar done={row.progress.done} total={row.progress.total} label={`${row.title}: progress`} text={<span>{num(row.progress.done)} of {num(row.progress.total)} done</span>} />
          : <Elapsed since={row.started_at} />}
      </span>
    </li>
  )
}

/** How long a task runs. It counts by itself, so the page does not draw again each second. */
function Elapsed({ since }: { since: string }) {
  const now = useNow(1000)
  return <span className="act-elapsed">Running for {formatElapsed(Math.max(0, Math.round((now.getTime() - Date.parse(since)) / 1000)))}</span>
}

/** Nothing runs: the usual state of a server, so it says when work starts instead of looking like something is missing. */
function Resting({ waiting }: { waiting: number }) {
  return (
    <div className="act-resting">
      <span className="act-resting-icon" aria-hidden="true"><PulseIcon /></span>
      <span className="act-text">
        <strong>Nothing is running</strong>
        <span className="act-sub">
          {waiting > 0
            ? 'The waiting work starts when its turn comes. The list below says what each kind waits for.'
            : 'kownip starts work by itself when files change, a title needs details or a timer is due.'}
        </span>
      </span>
    </div>
  )
}

/* --- By kind of work -------------------------------------------------------------------------------------------- */

const STATE_ICON: Record<Work['state'], ReactNode> = {
  working: <StateDotIcon />, on_hold: <PauseIcon />, waiting: <ClockIcon />, idle: <StateRingIcon />,
}

/** A table: each kind with its colour, how many of its tasks run and wait, and its state. A narrow page drops the column
    heads and says the units beside the figures. */
function ByKind({ queue }: { queue: Queue | undefined }) {
  return (
    <Card title="By kind of work">
      {!queue ? <Loading lines={6} /> : (
        <div className="act-kinds" role="table" aria-label="By kind of work">
          <div className="act-kinds-head" role="row">
            {['Work', 'Running', 'Waiting', 'Status'].map((head) => <span key={head} role="columnheader">{head}</span>)}
          </div>
          {queue.work.map((work) => (
            <div key={work.id} className="act-kind" role="row" data-state={work.state}>
              <span className="act-kind-name" role="rowheader"><ChartKey color={WORK_COLOR[work.id]} />{work.name}</span>
              <span className="act-kind-n" role="cell">
                {num(work.running)}<span className="act-unit"> running</span>{work.limit !== null && <span className="act-limit">, up to {num(work.limit)}</span>}
              </span>
              <span className="act-kind-n" role="cell">{num(work.waiting)}<span className="act-unit"> waiting</span></span>
              <span className="act-state" role="cell">{STATE_ICON[work.state]}{stateText(work)}</span>
            </div>
          ))}
        </div>
      )}
    </Card>
  )
}

/* --- Finished in the last 24 hours ------------------------------------------------------------------------------ */

function Finished({ queue }: { queue: Queue | undefined }) {
  const now = useNow()
  const chart = queue && finishedChart(queue, now)
  return (
    <Card
      title="Finished in the last 24 hours"
      about={chart && chart.done + chart.failed > 0 && (
        <>
          {num(chart.done)} {chart.done === 1 ? 'task' : 'tasks'} finished
          {chart.failed > 0 && <>, <Link className="act-failed" to={`${JOBS_PATH}?show=failed`}><StateTriangleIcon />{num(chart.failed)} failed</Link></>}.
          {' '}A job counts in the hour it ended.
        </>
      )}
    >
      {!chart ? <Loading lines={4} /> : (
        <ColumnChart
          label="Tasks finished in each of the last 24 hours"
          category="Hour"
          series={chart.series}
          columns={chart.columns}
          format={num}
          tick={countTick}
          empty="No task finished in the last 24 hours."
        />
      )}
    </Card>
  )
}

/* --- Up next ---------------------------------------------------------------------------------------------------- */

function UpNext({ queue, wide }: { queue: Queue | undefined; wide: boolean }) {
  const waiting = queue ? waitingOf(queue) : 0
  return (
    <div className="act-half" data-wide={wide || undefined}>
      <Card title="Up next" actions={waiting > 0 && <span className="act-note">{num(waiting)} waiting</span>}>
        {!queue ? <Loading lines={3} /> : queue.next.length > 0 ? (
          <Rows label="Up next" className="act-pairs">
            {queue.next.map((task) => <li key={task.id}><span>{waitingTitle(task)}</span><span className="act-note">{PRIORITY_LABEL[task.priority]}</span></li>)}
          </Rows>
        ) : waiting > 0 ? (
          <p className="act-note">All waiting work is on hold, or waits to try again.</p>
        ) : <Planned />}
      </Card>
    </div>
  )
}

/** How many planned runs an idle server shows. */
const PLANNED = 4

/** Nothing waits: the next work is what the timers start. */
function Planned() {
  const schedules = useSchedules()
  const now = useNow()
  const planned = (schedules.data?.items ?? [])
    .flatMap((s) => (s.next_run ? [{ ...s, at: Date.parse(s.next_run) }] : []))
    .sort((a, b) => a.at - b.at)
    .slice(0, PLANNED)
  if (schedules.isPending) return <Loading lines={3} />
  return (
    <>
      <p className="act-note">
        Nothing is waiting. {planned.length > 0 ? 'The timers start the next work.' : schedules.isError ? "Couldn't read the timers." : 'No timer is set.'}
      </p>
      {planned.length > 0 && (
        <Rows label="Next timers" className="act-pairs">
          {planned.map((s) => <li key={s.id}><span>{s.label}</span><span className="act-note">{nextRunText(s, now)}</span></li>)}
        </Rows>
      )}
      <Link className="act-more" to={SCHEDULED_PATH}>All timers<ChevronIcon /></Link>
    </>
  )
}

/* --- Downloads -------------------------------------------------------------------------------------------------- */

/** The download queue in three figures. Only on a server with acquisition: the page leaves it out elsewhere. */
function Downloads() {
  const query = useDownloadQueue()
  const items = query.data?.items
  const sum = items && queueSummary(items)
  return (
    <div className="act-half">
      <Card title="Downloads" actions={<Link className="act-more" to={DOWNLOAD_PATH}>Open queue<ChevronIcon /></Link>}>
        {sum ? (
          <Rows label="Downloads" className="act-pairs">
            <li><span>Downloading</span><span className="act-fig">{num(sum.downloading)}{sum.bytesLeft > 0 && ` · ${formatBytes(sum.bytesLeft)} left`}</span></li>
            <li><span>Waiting to import</span><span className="act-fig">{num(importing(items))}</span></li>
            <li>
              <span>Needs attention</span>
              <span className="act-fig">{sum.needsYou > 0 ? <span className="act-attention"><StateTriangleIcon />{num(sum.needsYou)}</span> : 0}</span>
            </li>
          </Rows>
        ) : query.isError ? (
          <p className="act-note" role="alert">Couldn't read the download queue. <button type="button" className="btn" onClick={() => void query.refetch()}>Retry</button></p>
        ) : <Loading lines={3} />}
      </Card>
    </div>
  )
}

/* --- Live log --------------------------------------------------------------------------------------------------- */

/** What the running tasks write, folded. The stream opens with the card, so a closed one asks moss for nothing. */
function LiveLog() {
  const [open, setOpen] = useState(false)
  const id = useId()
  return (
    <Surface as="section" variant="data" className="act-log" aria-label="Live log">
      <button type="button" className="act-log-toggle" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>
        <h2>Live log</h2>
        <span className="act-note">{open ? 'Hide' : 'Show'}<ChevronIcon /></span>
      </button>
      <div id={id} hidden={!open}>{open && <LiveLogPanel bare title="Live log" target={{ type: 'all' }} />}</div>
    </Surface>
  )
}
