// The controls of the Calendar section of Preferences. The calendar page reads the same values (calendar/settings.ts).
import { Segmented, Switch } from '@kow/shared'
import { VIEW_KEYS, VIEWS, type CalendarView, type WeekStart } from '../calendar/model'
import { useCalendarEnabled, useCalendarSpecials, useCalendarView, useWeekStart } from '../calendar/settings'

export function CalendarSwitch() {
  const [on, setOn] = useCalendarEnabled()
  return <Switch label="Show Calendar" checked={on} onChange={setOn} />
}

const VIEW_LABELS = Object.fromEntries(VIEW_KEYS.map((key) => [key, VIEWS[key].label]))

export function CalendarViewSetting() {
  const [view, setView] = useCalendarView()
  return <Segmented label="Calendar View" options={VIEW_KEYS} labels={VIEW_LABELS} value={view} onChange={(to) => setView(to as CalendarView)} />
}

const WEEK_STARTS: Record<WeekStart, string> = { auto: 'Automatic', sunday: 'Sunday', monday: 'Monday' }

export function CalendarWeekStartSetting() {
  const [start, setStart] = useWeekStart()
  return <Segmented label="Week Starts on" options={Object.keys(WEEK_STARTS)} labels={WEEK_STARTS} value={start} onChange={(to) => setStart(to as WeekStart)} />
}

export function CalendarSpecialsSwitch() {
  const [on, setOn] = useCalendarSpecials()
  return <Switch label="Show Specials" checked={on} onChange={setOn} />
}
