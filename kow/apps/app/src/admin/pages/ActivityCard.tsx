import { Surface, ChevronIcon } from '@kow/shared'
import { Link } from '../router'
import { useSchedulerQueue } from '../api/queries/jobs'
import { Meter } from '../components/charts'
import { ACTIVITY_PATH } from '../components/navItems'
import { holdText, onHold, slots, stateSentence } from './activity/activityModel'
import './ActivityCard.css'

/** The Jobs page's summary of the Activity page, and the link to it. */
export function ActivityCard() {
  const { data, isError } = useSchedulerQueue()
  const size = data && slots(data)
  return (
    <Link className="activity-card-link" to={ACTIVITY_PATH} aria-label="Open Activity">
      <Surface variant="data" className="activity-card">
        <div className="ac-head">
          <h2>Activity</h2>
          <span className="ac-open">Open <ChevronIcon aria-hidden="true" /></span>
        </div>
        <p className="ac-state">{data ? stateSentence(data) : isError ? "Couldn't load the activity." : 'Loading…'}</p>
        {size && (
          <div className="ac-slots">
            <span>{size.text}</span>
            <Meter label="Tasks at Once" value={size.used} max={size.capacity} text={size.text} />
          </div>
        )}
        {data && onHold(data).map((work) => <p key={work.id} className="ac-note">{work.name}: {holdText(work.hold)}</p>)}
      </Surface>
    </Link>
  )
}
