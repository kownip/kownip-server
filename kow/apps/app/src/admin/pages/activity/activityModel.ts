/* The Activity page's words and figures, from the answer of `GET /admin/queue`. */
import type { QueueEntry } from '../../api/queries/downloads'
import type { Queue } from '../../api/queries/jobs'
import type { ChartColor, ChartSeries, Column } from '../../components/charts'
import { statusWord } from '../acquisition/queueModel'
import { hm, when } from '../librariesModel'
import { runningJobTitle, runningWords, type QueueTask } from '../taskWords'

export type Work = Queue['work'][number]
export type WorkId = Work['id']
export type RunningTask = Queue['running_tasks'][number]

/** One fixed hue per kind of work: the same in the chart, in the kind's row and beside a running task. */
export const WORK_COLOR: Record<WorkId, ChartColor> = {
  files: '1', details: '2', download_checks: '3', intros: '4', heavy: '5', other: '6',
}

const num = (n: number) => n.toLocaleString()
const tasks = (n: number) => `${num(n)} ${n === 1 ? 'task' : 'tasks'}`

export const waitingOf = (queue: Queue) => queue.work.reduce((sum, work) => sum + work.waiting, 0)
export const onHold = (queue: Queue) => queue.work.filter((work) => work.state === 'on_hold')

/** The whole server in a sentence or two: "3 tasks running, 46 waiting. One kind of work is on hold." */
export function stateSentence(queue: Queue): string {
  const waiting = waitingOf(queue)
  const held = onHold(queue).length
  const first = queue.running > 0
    ? `${tasks(queue.running)} running, ${waiting > 0 ? num(waiting) : 'nothing'} waiting.`
    : waiting > 0 ? `Nothing is running, ${tasks(waiting)} waiting.` : 'Nothing is running or waiting.'
  if (held === 0) return first
  return `${first} ${held === 1 ? 'One kind of work is' : `${num(held)} kinds of work are`} on hold.`
}

/** How many tasks may run at once and how many do; undefined when moss gives no size. */
export function slots(queue: Queue): { used: number; capacity: number; text: string } | undefined {
  const lane = queue.lanes.find((l) => l.name === 'workers')
  if (!lane || lane.capacity <= 0) return undefined
  return { used: lane.used, capacity: lane.capacity, text: `${num(lane.used)} of ${num(lane.capacity)} at once` }
}

/** Why a kind of work does nothing now, and until when. */
export function holdText(hold: Work['hold']): string {
  const until = hold?.until ? hm(new Date(hold.until)) : undefined
  switch (hold?.reason) {
    case 'quiet_hours': return until ? `On hold until quiet hours, ${until}` : 'On hold until quiet hours'
    case 'transcoding': return 'On hold while a stream is transcoded'
    case 'unavailable': return until ? `On hold until ${until}, a service did not answer` : 'On hold, a service did not answer'
    case undefined: return 'On hold'
  }
}

/** A kind's state in words. */
export function stateText(work: Work): string {
  switch (work.state) {
    case 'working': return work.held > 0 ? `Working, ${num(work.held)} on hold` : 'Working'
    case 'on_hold': return holdText(work.hold)
    case 'waiting': return 'Waiting for its turn'
    case 'idle': return 'Nothing to do'
  }
}

/** One row of Running now: a job with many tasks is one row, and any other task is its own. */
export interface RunningRow {
  key: string
  to: string
  work: WorkId
  title: string
  detail: string
  /** The job's tasks, when it has more than one. */
  progress?: { done: number; total: number }
  started_at: string
}

/** How many of a job's running subjects a row names. */
const NAMED = 2

const subjectsOf = (list: RunningTask[]) => {
  const all = [...new Set(list.flatMap((t) => (t.subject && t.subject !== t.job?.subject ? [t.subject] : [])))]
  return all.length > NAMED ? `${all.slice(0, NAMED).join(', ')} and ${num(all.length - NAMED)} more` : all.join(', ')
}

export function runningRows(list: RunningTask[]): RunningRow[] {
  const groups = new Map<string, RunningTask[]>()
  for (const task of list) {
    const key = task.job_id ?? task.id
    groups.set(key, [...(groups.get(key) ?? []), task])
  }
  return [...groups].map(([key, group]) => {
    const first = group[0]!
    const { job } = first
    const whole = job && job.total > 1 ? runningJobTitle(job) : undefined
    const words = runningWords(first)
    return {
      key,
      to: first.job_id ? `/jobs/${first.job_id}` : `/tasks/${first.id}`,
      work: first.work,
      title: whole ?? words.title,
      detail: [whole ? subjectsOf(group) || words.about : words.about, group.some(askedFor) && 'a person asked for this'].filter(Boolean).join(' · '),
      progress: job && job.total > 1 ? { done: job.done, total: job.total } : undefined,
      started_at: first.started_at,
    }
  })
}

const askedFor = (task: QueueTask) => task.priority === 'requested'

/** Downloads that are done and on their way into the library. */
export const importing = (items: QueueEntry[]) =>
  items.filter((entry) => ['Importing', 'Adding to library'].includes(statusWord(entry))).length

const HOUR_MS = 3_600_000

export interface Finished { series: ChartSeries[]; columns: Column[]; done: number; failed: number }

/** The last 24 hours for the chart: a column per hour, a part per kind that finished something, and the failures marked
    over the column. The kinds keep their order and their hue whatever else is in the chart. */
export function finishedChart(queue: Queue, now: Date): Finished {
  const seen = new Set(queue.finished.flatMap((hour) => hour.work.filter((w) => w.done > 0).map((w) => w.id)))
  const kinds = queue.work.filter((work) => seen.has(work.id))
  const columns = queue.finished.map(({ start, work }) => {
    const from = new Date(start)
    return {
      key: start,
      label: hm(from),
      long: `${when(start, now)} to ${hm(new Date(from.getTime() + HOUR_MS))}`,
      values: kinds.map((kind) => work.find((w) => w.id === kind.id)?.done ?? 0),
      failed: work.reduce((sum, w) => sum + w.failed, 0),
    }
  })
  return {
    series: kinds.map((kind) => ({ id: kind.id, name: kind.name, color: WORK_COLOR[kind.id] })),
    columns,
    done: columns.reduce((sum, c) => sum + c.values.reduce((a, b) => a + b, 0), 0),
    failed: columns.reduce((sum, c) => sum + c.failed, 0),
  }
}
