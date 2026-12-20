// The month on a wide window: whole weeks, as many releases in each day as its height has room for, and the rest behind "+2 more".
import { useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { Link } from 'react-router'
import { Glass, SkeletonBar } from '@kow/shared'
import { Popover } from '../home/Popover'
import { chipsShown } from './chips'
import { dayOfMonth, longDay, monthName, monthOf, releaseCode, releaseName, releasePath, shortDay, VIEWS, weekdayName, weeksOf, type Day, type Release, type Weekday } from './model'
import { Art, OPEN_EPISODE, StateMark } from './parts'
import { ReleaseRows } from './ReleaseRow'

function Chip({ release }: { release: Release }) {
  return (
    <Link className="cal-chip" to={releasePath(release)} state={OPEN_EPISODE} aria-label={releaseName(release)} title={release.seriesTitle}>
      <Art url={release.poster} width={20} />
      <span className="cal-chip-text">
        <span className="cal-chip-title">{release.seriesTitle}</span>
        <span className="cal-chip-code"><span className="cal-code">{releaseCode(release)}</span><StateMark release={release} /></span>
      </span>
    </Link>
  )
}

/** "+2 more", and the whole day in a panel beside it. */
function MoreOfDay({ day, today, releases, hidden }: { day: Day; today: Day; releases: readonly Release[]; hidden: number }) {
  return (
    <Popover anchor="float" label={longDay(day)} trigger={({ toggle, open }) => (
      <button type="button" className="cal-more" aria-label={`${hidden} more on ${longDay(day)}`} aria-haspopup="dialog" aria-expanded={open} onClick={toggle}>+{hidden} more</button>
    )}>
      {() => (
        <Glass className="cal-day-panel kow-pop">
          <h2 className="cal-day-panel-head">{longDay(day)}</h2>
          <ReleaseRows releases={releases} past={day < today} />
        </Glass>
      )}
    </Popover>
  )
}

/** The height that a day has for its chips, and the heights of a chip and of "+n more". They come from the tokens, so the style
    sheet stays the one place that says them. Undefined until it is measured. */
function useDayRoom(grid: RefObject<HTMLElement | null>) {
  const [room, setRoom] = useState<{ height: number; chip: number; more: number }>()
  useLayoutEffect(() => {
    const el = grid.current
    if (!el || typeof ResizeObserver === 'undefined') return
    const measure = () => {
      const chips = el.querySelector<HTMLElement>('.cal-chips')
      const style = getComputedStyle(el)
      const px = (name: string) => parseFloat(style.getPropertyValue(name))
      if (chips) setRoom((was) => (was?.height === chips.clientHeight ? was : { height: chips.clientHeight, chip: px('--cal-chip-h'), more: px('--cal-more-h') }))
    }
    measure()
    const watch = new ResizeObserver(measure)
    watch.observe(el)
    return () => watch.disconnect()
  }, [grid])
  return room
}

export function MonthGrid({ anchor, first, today, days, loading }: { anchor: Day; first: Weekday; today: Day; days: ReadonlyMap<Day, Release[]>; loading?: boolean }) {
  const grid = useRef<HTMLDivElement>(null)
  const room = useDayRoom(grid)
  const weeks = weeksOf(VIEWS.month.range(anchor, first))
  return (
    <div ref={grid} className="cal-month" data-material="panel" role="table" aria-label={monthName(anchor)} aria-busy={loading || undefined}>
      <div className="cal-week cal-weekdays" role="row">
        {weeks[0]!.map((day) => <div key={day} role="columnheader" aria-label={weekdayName(day, 'long')}>{weekdayName(day, 'short')}</div>)}
      </div>
      {weeks.map((week, row) => (
        <div className="cal-week" role="row" key={week[0]}>
          {week.map((day, column) => {
            const releases = days.get(day) ?? []
            const shown = chipsShown(releases.length, room)
            return (
              <div key={day} className="cal-day" role="cell" aria-label={longDay(day)} aria-current={day === today ? 'date' : undefined}
                data-today={day === today || undefined} data-quiet={day < today || monthOf(day) !== monthOf(anchor) || undefined}>
                <span className="cal-day-n">{dayOfMonth(day) === 1 ? shortDay(day) : dayOfMonth(day)}</span>
                <div className="cal-chips">
                  {loading && (row * 3 + column * 5) % 7 < 2 && <SkeletonBar width="100%" className="cal-chip-sk" />}
                  {releases.slice(0, shown).map((release) => <Chip key={release.key} release={release} />)}
                  {releases.length > shown && <MoreOfDay day={day} today={today} releases={releases} hidden={releases.length - shown} />}
                </div>
              </div>
            )
          })}
        </div>
      ))}
    </div>
  )
}
