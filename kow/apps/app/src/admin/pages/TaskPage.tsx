import { useParams } from 'react-router'
import { ApiError, ErrorPanel, Surface, useNow } from '@kow/shared'
import { Crumb } from '../components/Crumb'
import { JobReportActions } from '../components/JobReportActions'
import { CopyButton } from '../components/CopyButton'
import { Link } from '../router'
import { useJob, useRetryTask, useTask } from '../api/queries/jobs'
import { useLibraries } from '../api/queries/libraries'
import { LiveLogPanel } from '../components/LiveLog'
import { StatePill } from './LibraryStatus'
import { PRIORITY_LABEL, jobTitle } from './jobsModel'
import { taskKindName } from './taskWords'
import { momentSeconds, when } from '../dates'
import '../components/ListPage.css'
import './pages.css'
import './JobPage.css'

const STATE_WORD: Record<string, string> = { pending: 'Waiting', running: 'Running', failed: 'Failed', canceled: 'Canceled' }
/** A task state in the shapes a job uses: a waiting task is drawn like a queued job. */
const STATE_SHAPE: Record<string, string> = { pending: 'queued' }

/** A task that works on a file has the whole path as its label. The title is the file's name; the path goes under it. */
const pathOf = (label: string | undefined) => (label?.startsWith('/') ? label : undefined)

/** A task error as moss joins it: `<what>: <detail>; <detail>; …`. ffmpeg's details carry the memory address of their
    context (`[vost#4:0/rawvideo @ 0x78facb0c00]`), noise to a reader, so the page drops it. The copy keeps the raw text. */
export function errorParts(text: string): { summary: string; path?: string; details: string[] } {
  const parts = text.split('; ')
  const first = parts[0] ?? ''
  const cut = first.indexOf(': [')
  const head = cut >= 0 ? first.slice(0, cut) : first
  // `segments: extract /a/b.mkv`: the file goes on a line of its own.
  const slash = head.indexOf(' /')
  const summary = slash >= 0 ? head.slice(0, slash) : head
  const path = slash >= 0 ? head.slice(slash + 1) : undefined
  const details = [...(cut >= 0 ? [first.slice(cut + 2)] : []), ...parts.slice(1)]
  return { summary, path, details: details.map((line) => line.replace(/ @ 0x[0-9a-f]+/gi, '')) }
}

function Time({ iso, now }: { iso: string; now: Date }) {
  return <time dateTime={iso} title={momentSeconds(iso)}>{when(iso, now)}</time>
}

export function TaskPage() {
  const { id } = useParams()
  const now = useNow()
  const query = useTask(id)
  const retry = useRetryTask()
  const task = query.data
  const job = useJob(task?.job_id).data
  const libraries = useLibraries().data?.items
  // Without the libraries a job cannot say which one it works on, so its link waits for them.
  const jobName = job && libraries && jobTitle({ job, library: libraries.find((lib) => lib.id === job.key) })
  const path = pathOf(task?.label)
  const notFound = query.error instanceof ApiError && query.error.status === 404
  const live = task?.state === 'pending' || task?.state === 'running'
  const error = task?.last_error ? errorParts(task.last_error) : undefined

  return (
    <div className="list-page job-page job-detail task-page">
      <div className="kow-page-title">
        <div className="title-stack">
          <Crumb to={task?.job_id ? `/jobs/${task.job_id}` : '/jobs'}>
            {jobName ?? (task?.job_id ? 'Job' : 'Jobs')}
          </Crumb>
          <div className="job-heading">
            <h1>{task ? path?.split('/').at(-1) || task.label || taskKindName(task.kind) : 'Task'}</h1>
            {task && <StatePill state={STATE_SHAPE[task.state] ?? task.state} label={STATE_WORD[task.state]} />}
          </div>
          {task && (
            <>
              {path && <p className="job-about task-path">{path}</p>}
              <p className="job-duration">{taskKindName(task.kind)} · attempt {task.attempts} of {task.max_attempts}</p>
            </>
          )}
        </div>
        {task && (
          <div className="job-heading-actions">
            {task.state === 'failed' && (
              <button className="btn primary" type="button" disabled={retry.isPending} onClick={() => retry.mutate(task.id)}>
                {retry.isPending ? 'Retrying…' : 'Retry task'}
              </button>
            )}
            {task.job_id && <JobReportActions jobId={task.job_id} />}
          </div>
        )}
      </div>

      {query.isPending && <p className="drawer-note" role="status">Loading the task…</p>}
      {notFound && (
        <p className="empty">
          <span>Task not found. kownip removes a task once it succeeds.</span>
          <Link className="btn" to={task?.job_id ? `/jobs/${task.job_id}` : '/jobs'}>Back to jobs</Link>
        </p>
      )}
      {query.isError && !notFound && <ErrorPanel error={query.error} title="Couldn't load the task" onRetry={() => void query.refetch()} />}
      {task && (
        <div className="job-body">
          <div className={`job-overview${error ? '' : ' task-overview-single'}`}>
            {error && (
              <Surface as="section" variant="data" className="job-summary task-error" aria-label="Last error">
                <div className="task-error-head">
                  <h2>Last error</h2>
                  <CopyButton value={task.last_error ?? ''} label="Copy the error" />
                </div>
                <p className="task-error-summary">
                  {error.summary}
                  {error.path && <span className="task-error-path">{error.path}</span>}
                </p>
                {error.details.length > 0 && (
                  <ol className="task-error-lines">
                    {error.details.map((line, index) => <li key={`${index}-${line}`}>{line}</li>)}
                  </ol>
                )}
                {task.state === 'failed' && task.retry_at && (
                  <p className="drawer-note">Retries automatically <Time iso={task.retry_at} now={now} />.</p>
                )}
                {task.state === 'pending' && task.attempts > 0 && (
                  <p className="drawer-note">Next attempt <Time iso={task.run_after} now={now} />.</p>
                )}
              </Surface>
            )}
            <Surface as="section" variant="data" className="job-facts" aria-label="Details">
              <h2>Details</h2>
              <dl className="facts">
                <div><dt>Kind</dt><dd>{taskKindName(task.kind)}</dd></div>
                <div><dt>Priority</dt><dd>{PRIORITY_LABEL[task.priority]}{task.aged ? ' (aged)' : ''}</dd></div>
                <div><dt>Attempts</dt><dd>{task.attempts} of {task.max_attempts}</dd></div>
                <div><dt>Created</dt><dd><Time iso={task.created_at} now={now} /></dd></div>
                {task.started_at && <div><dt>Started</dt><dd><Time iso={task.started_at} now={now} /></dd></div>}
                {task.finished_at && <div><dt>Finished</dt><dd><Time iso={task.finished_at} now={now} /></dd></div>}
                {task.job_id && (
                  <div><dt>Job</dt><dd><Link to={`/jobs/${task.job_id}`}>{jobName ?? 'Open the job'}</Link></dd></div>
                )}
                <div>
                  <dt>Key</dt>
                  <dd className="task-key"><span className="task-mono">{task.key}</span><CopyButton icon value={task.key} label="Copy the key" /></dd>
                </div>
              </dl>
            </Surface>
          </div>

          {live && (
            <div className="job-detail-log" data-material="data">
              <LiveLogPanel flat key={task.id} title="Live task log" target={{ type: 'task', id: task.id }} />
            </div>
          )}
        </div>
      )}
    </div>
  )
}
