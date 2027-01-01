import { Link } from '../router'
import type { Queue } from '../api/queries/jobs'
import { runningWords } from '../pages/taskWords'
import './RunningTasks.css'

export type RunningTask = Queue['running_tasks'][number]

/** The running tasks of one job, a quiet line each: what it does and on what, a link to the task and a button that
    points the live log at it. */
export function RunningTaskList({ tasks, selectedId, onLog }: {
  tasks: RunningTask[]
  selectedId?: string
  onLog: (task: RunningTask) => void
}) {
  return (
    <ul className="running-list">
      {tasks.map((task) => {
        const { title, about } = runningWords(task)
        return (
          <li key={task.id} data-selected={task.id === selectedId ? '' : undefined}>
            <span className="rt-identity">
              <span className="rt-title">{title}</span>
              {about && <span className="rt-about">{about}</span>}
            </span>
            <span className="rt-actions">
              <Link className="btn" to={`/tasks/${task.id}`} aria-label={`Details: ${title}`}>Details</Link>
              <button type="button" className="btn" aria-pressed={task.id === selectedId} aria-label={`Task Log: ${title}`} onClick={() => onLog(task)}>
                Task Log
              </button>
            </span>
          </li>
        )
      })}
    </ul>
  )
}
