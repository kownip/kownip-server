// The calendar on a phone: a small month to pick a day from, and under it the releases from that day on. `anchor` is the picked
// day, and the month is always the one it is in.
import { useRef, type PointerEvent, type ReactNode } from 'react'
import { ChevronIcon, swallowNextClick } from '@kow/shared'
import { swipeAxis, swipeStep } from '../home/heroSwipe'
import { Agenda, AgendaSkeleton } from './Agenda'
import { ReleaseRows } from './ReleaseRow'
import { addMonths, dayHeading, dayNote, dayOfMonth, longDay, monthName, monthOf, VIEWS, weekdayName, weeksOf, type Day, type Release, type Weekday } from './model'

const MOST_DOTS = 3

interface Props {
  anchor: Day
  first: Weekday
  today: Day
  days: ReadonlyMap<Day, Release[]>
  loading: boolean
  onPick: (day: Day) => void
  /** The Add shows button and the menu, at the right of the header. */
  actions: ReactNode
  /** What shows when nothing airs from the picked day on. */
  nothing: ReactNode
}

/** The day a month opens at: today in its own month, else the first. */
export const dayToOpen = (month: Day, today: Day): Day => (monthOf(month) === monthOf(today) ? today : month)

/** Swiping the month turns it. The page still scrolls under a finger that moves up or down. */
function useMonthSwipe(step: (by: number) => void) {
  const start = useRef<{ id: number; x: number; y: number; t: number }>(undefined)
  return {
    onPointerDown: (e: PointerEvent) => { if (e.isPrimary && e.pointerType === 'touch') start.current = { id: e.pointerId, x: e.clientX, y: e.clientY, t: e.timeStamp } },
    onPointerCancel: () => { start.current = undefined },
    onPointerUp: (e: PointerEvent<HTMLElement>) => {
      const from = start.current
      start.current = undefined
      if (from?.id !== e.pointerId) return
      const [dx, dy] = [e.clientX - from.x, e.clientY - from.y]
      if (swipeAxis(dx, dy) !== 'x') return
      swallowNextClick(e.currentTarget)
      const by = swipeStep({ dx, width: e.currentTarget.offsetWidth, velocity: dx / Math.max(1, e.timeStamp - from.t), hasPrevious: true, hasNext: true })
      if (by) step(by)
    },
  }
}

export function PhoneCalendar({ anchor, first, today, days, loading, onPick, actions, nothing }: Props) {
  const step = (by: number) => onPick(dayToOpen(addMonths(anchor, by), today))
  const swipe = useMonthSwipe(step)
  const weeks = weeksOf(VIEWS.month.range(anchor, first))
  const picked = days.get(anchor)
  const later = new Map([...days].filter(([day]) => day > anchor))
  const backToToday = anchor !== today && <button type="button" className="btn cal-today" onClick={() => onPick(today)}>Today</button>
  return (
    <>
      <header className="cal-ph-head">
        <h1 aria-live="polite">{monthName(anchor)}</h1>
        <button type="button" className="icon-btn" aria-label="Previous Month" onClick={() => step(-1)}><ChevronIcon className="cal-back" /></button>
        <button type="button" className="icon-btn" aria-label="Next Month" onClick={() => step(1)}><ChevronIcon /></button>
        {actions}
      </header>
      <div className="cal-mini" role="table" aria-label={monthName(anchor)} {...swipe}>
        <div className="cal-week" role="row">
          {weeks[0]!.map((day) => <div key={day} className="cal-mini-head" role="columnheader" aria-label={weekdayName(day, 'long')}>{weekdayName(day, 'narrow')}</div>)}
        </div>
        {weeks.map((week) => (
          <div className="cal-week" role="row" key={week[0]}>
            {week.map((day) => {
              const count = days.get(day)?.length ?? 0
              return (
                <div key={day} role="cell">
                  <button type="button" className="cal-mini-day" aria-label={`${longDay(day)}${count ? `, ${count} ${count === 1 ? 'release' : 'releases'}` : ''}`} aria-pressed={day === anchor}
                    aria-current={day === today ? 'date' : undefined} data-outside={monthOf(day) !== monthOf(anchor) || undefined} data-past={day < today || undefined} onClick={() => onPick(day)}>
                    <span className="cal-mini-n">{dayOfMonth(day)}</span>
                    <span className="cal-dots" aria-hidden="true">{Array.from({ length: Math.min(count, MOST_DOTS) }, (_, i) => <i key={i} />)}</span>
                  </button>
                </div>
              )
            })}
          </div>
        ))}
      </div>
      {loading && !picked ? <AgendaSkeleton /> : (
        <div className="cal-agenda">
          <section className="cal-section">
            <div className="cal-agenda-top">
              <h2 className="cal-day-head" data-today={(anchor === today && !!picked) || undefined}>
                {picked ? <>{dayHeading(anchor, today)} <span className="cal-day-note">{dayNote(anchor, today)}</span></>
                  : anchor === today ? 'Nothing airs today' : `Nothing airs on ${longDay(anchor)}`}
              </h2>
              {backToToday}
            </div>
            {picked && <ReleaseRows releases={picked} past={anchor < today} />}
          </section>
          {later.size ? <Agenda days={later} today={today} /> : !picked && nothing}
        </div>
      )}
    </>
  )
}
