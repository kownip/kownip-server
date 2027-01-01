// Releases under day headings, for the list view and for the part of the phone's page under its month. Days without a release
// are left out.
import { SkeletonBar } from '@kow/shared'
import { dayHeading, dayNote, type Day, type Release } from './model'
import { ReleaseRows } from './ReleaseRow'

function DaySection({ day, today, releases }: { day: Day; today: Day; releases: readonly Release[] }) {
  return (
    <section className="cal-section">
      <h2 className="cal-day-head" data-today={day === today || undefined}>{dayHeading(day, today)} <span className="cal-day-note">{dayNote(day, today)}</span></h2>
      <ReleaseRows releases={releases} past={day < today} />
    </section>
  )
}

export function Agenda({ days, today }: { days: ReadonlyMap<Day, Release[]>; today: Day }) {
  return <>{[...days].map(([day, releases]) => <DaySection key={day} day={day} today={today} releases={releases} />)}</>
}

/** The shape of an agenda while it loads. */
export function AgendaSkeleton() {
  return (
    <div role="status" aria-label="Loading the Calendar">
      {[2, 1, 3].map((rows, section) => (
        <div className="cal-section" key={section}>
          <div className="cal-day-head"><SkeletonBar width={150} /></div>
          <div className="cal-rows">
            {Array.from({ length: rows }, (_, i) => (
              <div className="cal-row" key={i}><div className="cal-row-open"><span className="sk cal-art cal-art-sk" /><span className="cal-row-text"><SkeletonBar width="min(100%, 240px)" /><SkeletonBar width="min(70%, 160px)" /></span></div></div>
            ))}
          </div>
        </div>
      ))}
    </div>
  )
}
