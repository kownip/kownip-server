// Adding a series to the calendar and taking it out, with the toast that says so, for the places that do not show the calendar
// itself (a title's page and its menus) and for the rows that go away when they are removed.
import { useQuery } from '@tanstack/react-query'
import { useNavigate } from 'react-router'
import { useToast } from '@kow/shared'
import { calendarSeriesQuery, useSetInCalendar, type CalendarSubject } from '../queries/calendar'
import { useCalendarEnabled } from './settings'
import { useToday } from './useToday'

export function useCalendarToggle() {
  const { mutateAsync } = useSetInCalendar()
  const toast = useToast()
  const navigate = useNavigate()
  // A refused change has its own toast (`useSetInCalendar`).
  const ignore = () => undefined
  const add = (series: CalendarSubject) =>
    void mutateAsync({ series, on: true }).then(() => toast(`${series.title} is in your calendar.`, { action: { label: 'View Calendar', onClick: () => void navigate('/calendar') } }), ignore)
  const remove = (series: CalendarSubject) =>
    void mutateAsync({ series, on: false }).then(() => toast(`${series.title} is not in your calendar now.`, { action: { label: 'Undo', onClick: () => void mutateAsync({ series, on: true }).catch(ignore) } }), ignore)
  return { add, remove }
}

/** A series' place in the calendar and the action that changes it. Undefined while the calendar is off, for a title that is
    not a series (`series` undefined), and until moss says which series the calendar has. */
export function useSeriesCalendar(series: CalendarSubject | undefined): { on: boolean; toggle: () => void } | undefined {
  const [enabled] = useCalendarEnabled()
  const { data } = useQuery({ ...calendarSeriesQuery(useToday()), enabled: enabled && !!series })
  const { add, remove } = useCalendarToggle()
  if (!enabled || !series || !data) return undefined
  const on = data.items.some((s) => s.id === series.id)
  return { on, toggle: () => (on ? remove(series) : add(series)) }
}
