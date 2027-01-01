// `#/calendar` while the calendar is off: a short notice and a button that turns it on. The page then shows in its place.
import type { ReactNode } from 'react'
import { useNavigate } from 'react-router'
import { CalendarIcon, EmptyState } from '@kow/shared'
import { CalendarFrame } from './CalendarFrame'
import { useCalendarEnabled } from './settings'

export function CalendarGate({ children }: { children: ReactNode }) {
  const [on, setOn] = useCalendarEnabled()
  const navigate = useNavigate()
  if (on) return <>{children}</>
  return (
    <CalendarFrame>
      <EmptyState className="cal-off" title="Calendar is off" icon={<CalendarIcon />} action={<>
        <button type="button" className="btn primary" onClick={() => setOn(true)}>Turn on Calendar</button>
        <button type="button" className="btn" onClick={() => void navigate('/')}>Back to Home</button>
      </>}>
        You turned off the calendar in Preferences. Turn it on to see when the next episodes of your series air.
      </EmptyState>
    </CalendarFrame>
  )
}
