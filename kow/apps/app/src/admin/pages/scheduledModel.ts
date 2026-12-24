import type { Schedule, ScheduleRun } from '../api/queries/jobs'
import { describeInterval, describeSchedule } from './scheduleModel'
import { when } from '../dates'

const plural = (n: number, unit: string) => `${n} ${unit}${n === 1 ? '' : 's'}`

/** How often a schedule runs, in words, for every form moss sends: "Every day" for "24h0m0s", "Every 6 hours", "Every day at
    03:00", "Manual only". A text that is none of these is shown as stored; an interval moss gives only as `cadence_s` is
    read from that. */
export function howOften(schedule: Pick<Schedule, 'schedule' | 'cadence_s'>): string {
  const words = describeSchedule(schedule.schedule)
  const { cadence_s: seconds } = schedule
  if (words !== schedule.schedule.trim() || seconds === null || seconds <= 0) return words
  return describeInterval(seconds)
}

/** When the pass last ran. moss only knows runs since it started. */
export const lastRunText = (schedule: Pick<Schedule, 'last_run'>, now: Date) =>
  schedule.last_run ? when(schedule.last_run, now) : 'Not run since kownip started'

/** When it runs next, or why it does not: moss says "no next run" with `null` and a reason. */
export const nextRunText = (schedule: Pick<Schedule, 'next_run' | 'next_run_reason'>, now: Date) =>
  schedule.next_run ? when(schedule.next_run, now) : schedule.next_run_reason ? `None planned (${schedule.next_run_reason})` : 'None planned'

/** What "Run now" did, in words, for the jobs moss started or raised. */
export function runSummary(run: ScheduleRun): string {
  if (run.jobs.length === 0) return 'Nothing to run right now.'
  const moved = run.jobs.filter((job) => job.promoted).length
  if (moved === run.jobs.length) return run.jobs.length === 1 ? 'Already running, moved to the front.' : `Already running, moved ${plural(moved, 'job')} to the front.`
  return run.jobs.length === 1 ? 'Started.' : `Started ${plural(run.jobs.length, 'job')}.`
}
