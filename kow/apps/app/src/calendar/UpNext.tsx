// The column beside the month and the week on a very wide window: the series that come back first.
import { Link } from 'react-router'
import { SkeletonBar } from '@kow/shared'
import { episodePath, nextDay, relativeDay, releaseCode, type Day, type UpcomingSeries } from './model'
import { Art, OPEN_EPISODE } from './parts'

const MOST = 8

export function UpNext({ series, today }: { series: readonly UpcomingSeries[] | undefined; today: Day }) {
  return (
    <aside className="cal-next" aria-label="Up Next">
      <h2 className="cal-day-head">Up Next</h2>
      {!series && <div className="cal-rows">{[0, 1, 2, 3].map((i) => <div className="cal-next-row" key={i}><span className="sk cal-art cal-art-sk" /><span className="cal-row-text"><SkeletonBar width="70%" /><SkeletonBar width="40%" /></span></div>)}</div>}
      {series?.length === 0 && <p className="cal-note">No dates are known yet.</p>}
      {!!series?.length && (
        <ul className="cal-rows">
          {series.slice(0, MOST).map((entry) => {
            const { id, title, poster_url, next_episode: next } = entry
            return (
            <li key={id}>
              <Link className="cal-next-row" to={episodePath(next)} state={OPEN_EPISODE}>
                <Art url={poster_url} width={36} />
                <span className="cal-row-text">
                  <span className="cal-row-title">{title}</span>
                  <span className="cal-row-what"><span className="cal-code">{releaseCode({ season: next.season_number, episodes: [next] })}</span></span>
                </span>
                <span className="cal-next-when">{relativeDay(nextDay(entry), today)}</span>
              </Link>
            </li>
            )
          })}
        </ul>
      )}
    </aside>
  )
}
