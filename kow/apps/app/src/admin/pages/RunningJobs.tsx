import { Link } from '../router'
import { Progress } from '../components/JobProgress'
import { elapsedSeconds, formatElapsed, jobTarget, jobTitle, type JobRow } from './jobsModel'
import './RunningJobs.css'

const SHOWN = 4

/** The jobs moss is running right now, each with its progress and a link to its page. Quiet when nothing runs. */
export function RunningJobs({ rows, now }: { rows: JobRow[]; now: Date }) {
  const shown = rows.slice(0, SHOWN)
  return (
    <section className="running-jobs" aria-label="Running Jobs">
      <h2>Running Now{rows.length > 0 ? ` · ${rows.length}` : ''}</h2>
      {rows.length === 0 ? (
        <p className="rj-none">Nothing is running.</p>
      ) : (
        <ul>
          {shown.map((row) => (
            <li key={row.job.id}>
              <Link className="rj-title" to={`/jobs/${row.job.id}`}>{jobTitle(row)}</Link>
              <span className="rj-bar"><Progress job={row.job} library={jobTarget(row.job, row.library)} /></span>
              <span className="rj-time">{formatElapsed(elapsedSeconds(row.job, now))}</span>
            </li>
          ))}
        </ul>
      )}
      {rows.length > SHOWN && <p className="rj-more">and {rows.length - SHOWN} more in the table below</p>}
    </section>
  )
}
