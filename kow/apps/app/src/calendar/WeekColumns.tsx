// The week on a wide window: seven columns, with a picture of each release.
import { Link } from 'react-router'
import { SkeletonBar } from '@kow/shared'
import { daysOf, dayOfMonth, episodeTitle, longDay, releaseCode, releaseName, releasePath, VIEWS, weekdayName, type Day, type Release, type Weekday } from './model'
import { Art, StateMark } from './parts'

/** The picture of a release: the still of its first episode, else the art of the series. */
const still = ({ episodes, backdrop, poster }: Release) => episodes[0]!.still_url ?? backdrop ?? poster

function Card({ release }: { release: Release }) {
  const title = episodeTitle(release)
  return (
    <Link className="cal-card" to={releasePath(release)} aria-label={releaseName(release)} title={release.seriesTitle}>
      <Art wide url={still(release)} width={280} />
      <span className="cal-card-title">{release.seriesTitle}</span>
      <span className="cal-chip-code"><span className="cal-code">{releaseCode(release)}</span><StateMark release={release} /></span>
      {(title ?? release.premiere) && <span className="cal-card-what">{release.premiere ?? title}</span>}
    </Link>
  )
}

export function WeekColumns({ anchor, first, today, days, loading }: { anchor: Day; first: Weekday; today: Day; days: ReadonlyMap<Day, Release[]>; loading?: boolean }) {
  const week = daysOf(VIEWS.week.range(anchor, first))
  return (
    <div className="cal-weekview" data-material="panel" role="table" aria-label={VIEWS.week.title(anchor, first)} aria-busy={loading || undefined}>
      <div className="cal-week cal-weekdays" role="row">
        {week.map((day) => (
          <div key={day} role="columnheader" aria-label={longDay(day)} aria-current={day === today ? 'date' : undefined} data-today={day === today || undefined}>
            {weekdayName(day, 'short')} <span className="cal-day-n">{dayOfMonth(day)}</span>
          </div>
        ))}
      </div>
      <div className="cal-week" role="row">
        {week.map((day, column) => (
          <div key={day} className="cal-day" role="cell" aria-label={longDay(day)} data-quiet={day < today || undefined}>
            {loading && column % 3 !== 1 && <div className="cal-card"><span className="sk cal-art cal-art--wide" /><SkeletonBar width="80%" /><SkeletonBar width="50%" /></div>}
            {(days.get(day) ?? []).map((release) => <Card key={release.key} release={release} />)}
          </div>
        ))}
      </div>
    </div>
  )
}
