/* The widgets about the server's own work and its problems: Activity, Scheduled, Errors in the log, Open issues. */
import { CalendarIcon, IssuesIcon, JobsIcon, LogsIcon, useNow } from '@kow/shared'
import { Link } from '../../router'
import { useIssueSummary, useIssues } from '../../api/queries/issues'
import { useSchedulerQueue, useSchedules, type Queue, type Schedule } from '../../api/queries/jobs'
import { EMPTY_FILTER, useLogs } from '../../api/queries/logs'
import { ColumnChart } from '../../components/charts'
import { Rows } from '../../components/Rows'
import { ACTIVITY_PATH, ISSUES_PATH, SCHEDULED_PATH } from '../../components/navItems'
import { finishedChart, holdText, waitingOf, type Work } from '../activity/activityModel'
import { Item } from '../insights/InsightsParts'
import { count, countTick, plural } from '../insights/insightsModel'
import { howOften, nextRunText } from '../scheduledModel'
import type { WidgetSize } from './catalog'
import { ago } from './model'
import { QueryBody, QueryFigure, Widget } from './Widget'
import { momentText } from '../../dates'

/** How many rows a list asks for: more than the tallest cell shows. The cell cuts the rest. */
const ROWS = 12

const WORK_PILL: Record<Work['state'], { word: string; pill: string }> = {
  working: { word: 'Working', pill: 'pill positive' },
  on_hold: { word: 'On hold', pill: 'pill warning' },
  waiting: { word: 'Waiting', pill: 'pill neutral' },
  idle: { word: 'Idle', pill: 'pill neutral' },
}

/** The state of the whole server in a word: what runs, else why nothing does. */
function activityWord(queue: Queue): string {
  if (queue.running > 0) return `${queue.running.toLocaleString()} running`
  if (waitingOf(queue) === 0) return 'Idle'
  return queue.work.some((w) => w.state === 'waiting') ? 'Waiting' : 'On hold'
}
const waitingText = (queue: Queue) => {
  const waiting = waitingOf(queue)
  return waiting === 0 ? 'nothing waits' : `${plural(waiting, 'task', 'tasks')} waiting`
}

/** Activity: what kownip works on now. Medium adds the tasks finished in the last 24 hours, Large also the kinds of work
    that run or wait. */
export function ActivityWidget({ size }: { size: WidgetSize }) {
  const query = useSchedulerQueue()
  const now = useNow(60_000)
  if (size === 'small') {
    return (
      <QueryFigure query={query} what="the activity" title="Activity" to={ACTIVITY_PATH} icon={<JobsIcon />}>
        {(queue) => ({ value: activityWord(queue), note: waitingText(queue) })}
      </QueryFigure>
    )
  }
  // The tasks finished per hour, one colour per kind of work, as on the Activity page.
  const finished = query.data && finishedChart(query.data, now)
  return (
    <Widget
      title="Activity" range="last 24 h" to={ACTIVITY_PATH} linkLabel="Details" keys={finished?.series}
      stats={query.data && <>{activityWord(query.data)} <span aria-hidden="true">·</span> {waitingText(query.data)}</>}
    >
      <QueryBody query={query} what="the activity">
        {(queue) => {
          const busy = queue.work.filter((w) => w.state !== 'idle')
          const chart = finished && (
            <ColumnChart
              compact
              label="Tasks finished per hour, by kind of work"
              category="Hour"
              series={finished.series}
              columns={finished.columns}
              format={count}
              tick={countTick}
              empty="No task finished in the last 24 hours."
            />
          )
          if (size === 'medium' || busy.length === 0) return <div className="dash-stack">{chart}</div>
          return (
            <div className="dash-stack">
              {chart}
              <Rows label="Work that runs or waits">
                {busy.map((w) => (
                  <Item
                    key={w.id}
                    name={w.name}
                    desc={w.state === 'on_hold' ? holdText(w.hold) : `${w.running.toLocaleString()} running · ${w.waiting.toLocaleString()} waiting`}
                    end={<span className={WORK_PILL[w.state].pill}>{WORK_PILL[w.state].word}</span>}
                  />
                ))}
              </Rows>
            </div>
          )
        }}
      </QueryBody>
    </Widget>
  )
}

/** The planned work, the soonest first. A schedule with no next run is not here. */
const planned = (items: readonly Schedule[]) =>
  items.filter((s) => s.next_run !== null).sort((a, b) => Date.parse(a.next_run ?? '') - Date.parse(b.next_run ?? ''))

export function ScheduledWidget({ size }: { size: WidgetSize }) {
  const query = useSchedules()
  const now = useNow()
  if (size === 'small') {
    return (
      <QueryFigure query={query} what="the schedules" title="Scheduled" to={SCHEDULED_PATH} icon={<CalendarIcon />}>
        {({ items }) => {
          const next = planned(items)[0]
          return next ? { value: nextRunText(next, now), text: true, note: next.label } : { value: 'None', text: true, note: 'Nothing is planned.' }
        }}
      </QueryFigure>
    )
  }
  return (
    <Widget title="Scheduled" to={SCHEDULED_PATH} linkLabel="All schedules">
      <QueryBody query={query} what="the schedules">
        {({ items }) => {
          const next = planned(items)
          if (next.length === 0) return <p className="chart-empty chart-empty-list">Nothing is planned.</p>
          return (
            <Rows label="Next runs, soonest first">
              {next.slice(0, ROWS).map((s) => (
                <Item key={s.id} name={s.label} desc={howOften(s)} end={<span className="ins-muted ins-value">{nextRunText(s, now)}</span>} />
              ))}
            </Rows>
          )
        }}
      </QueryBody>
    </Widget>
  )
}

const LOG_FILTER = { ...EMPTY_FILTER, level: 'error', since: '24h' } as const
const LOGS_TO = '/logs?level=error&since=24h'

/** Errors in the log: how many the last 24 hours had, and the newest ones. */
export function LogErrorsWidget({ size }: { size: WidgetSize }) {
  const { query } = useLogs(LOG_FILTER, 1, 25)
  const now = useNow()
  if (size === 'small') {
    return (
      <QueryFigure query={query} what="the log" title="Errors in the log" to={LOGS_TO} icon={<LogsIcon />}>
        {({ total }) => ({ value: total.toLocaleString(), tone: total > 0 ? 'negative' : 'positive', note: 'in the last 24 h' })}
      </QueryFigure>
    )
  }
  return (
    <Widget title="Errors in the log" range="last 24 h" to={LOGS_TO} linkLabel="Logs" stats={query.data ? plural(query.data.total, 'error', 'errors') : undefined}>
      <QueryBody query={query} what="the log">
        {({ items }) => (items.length === 0 ? (
          <p className="chart-empty chart-empty-list">No errors in the last 24 hours.</p>
        ) : (
          <Rows label="Errors, newest first">
            {items.slice(0, ROWS).map((row) => (
              <Item
                key={row.id}
                name={<span title={row.message}>{row.message}</span>}
                end={<time className="ins-muted ins-value" dateTime={row.time} title={momentText(row.time)}>{ago(row.time, now)}</time>}
              />
            ))}
          </Rows>
        ))}
      </QueryBody>
    </Widget>
  )
}

function IssuesFigure() {
  const query = useIssueSummary()
  return (
    <QueryFigure query={query} what="the issues" title="Open issues" to={ISSUES_PATH} icon={<IssuesIcon />}>
      {({ open }) => ({ value: open.toLocaleString(), note: open === 0 ? 'No problem was reported.' : 'reported by people' })}
    </QueryFigure>
  )
}

function IssuesList() {
  const query = useIssues('open')
  const now = useNow()
  return (
    <Widget title="Open issues" to={ISSUES_PATH} linkLabel="All issues" stats={query.data ? `${query.data.items.length.toLocaleString()} open` : undefined}>
      <QueryBody query={query} what="the issues">
        {({ items }) => (items.length === 0 ? (
          <p className="chart-empty chart-empty-list">No open issues.</p>
        ) : (
          <Rows label="Open issues, newest first">
            {items.slice(0, ROWS).map((issue) => (
              <Item
                key={issue.id}
                name={<Link className="ins-link" to={ISSUES_PATH}>{issue.title}</Link>}
                desc={<>{issue.reporter_name} · <time dateTime={issue.created_at} title={momentText(issue.created_at)}>{ago(issue.created_at, now)}</time></>}
              />
            ))}
          </Rows>
        ))}
      </QueryBody>
    </Widget>
  )
}

/** Open issues. Small reads only the counts. */
export const IssuesWidget = ({ size }: { size: WidgetSize }) => (size === 'small' ? <IssuesFigure /> : <IssuesList />)
