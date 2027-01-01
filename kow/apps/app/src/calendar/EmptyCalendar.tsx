// The calendar with no series in it: what it does, and the series of the library that air soon, each one press away.
import { useQuery } from '@tanstack/react-query'
import { AddIcon, CalendarIcon, EmptyState, SkeletonBar } from '@kow/shared'
import { calendarSuggestionsQuery, useSetInCalendar } from '../queries/calendar'
import { nextWhen, type Day } from './model'
import { Art } from './parts'

const MOST = 12

export function EmptyCalendar({ today, onAddShows }: { today: Day; onAddShows: () => void }) {
  const { data, isPending } = useQuery(calendarSuggestionsQuery(today))
  const { mutate } = useSetInCalendar()
  return (
    <div className="cal-empty">
      <EmptyState fill={false} title="Your calendar is empty" icon={<CalendarIcon />}
        action={<button type="button" className="btn primary" onClick={onAddShows}><AddIcon />Add Shows</button>}>
        Add the series you follow to see when their next episodes air.
      </EmptyState>
      {(isPending || !!data?.items.length) && (
        <section className="cal-soon" aria-labelledby="cal-soon" aria-busy={isPending || undefined}>
          <h2 className="cal-day-head" id="cal-soon">Airing Soon <span className="cal-day-note">in your library</span></h2>
          <ul className="cal-soon-grid">
            {isPending && [0, 1, 2, 3, 4, 5].map((i) => <li key={i} className="cal-soon-card"><span className="sk cal-art" /><SkeletonBar width="80%" /><SkeletonBar width="50%" /></li>)}
            {data?.items.slice(0, MOST).map((series) => (
              <li key={series.id}>
                <button type="button" className="cal-soon-card" aria-label={`Add ${series.title} to calendar`} onClick={() => mutate({ series, on: true })}>
                  <span className="cal-soon-art"><Art url={series.poster_url} width={180} /><span className="cal-soon-add" data-material="menu" aria-hidden="true"><AddIcon /></span></span>
                  <span className="cal-card-title">{series.title}</span>
                  <span className="cal-card-what">{nextWhen(series, today)}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}
