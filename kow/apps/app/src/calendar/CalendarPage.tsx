// `#/calendar`: when the series that a person follows air. A month, a week or a list on a wide window; on a phone one layout, a
// small month with the releases under it (PhoneCalendar.tsx). What a view covers and how it moves is in `VIEWS` (model.ts).
import { useEffect, useEffectEvent, useState } from 'react'
import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from 'react-router'
import { AddIcon, CalendarIcon, ChevronIcon, DotsIcon, EmptyState, ErrorPanel, GearIcon, Menu, Segmented, librariesQuery, titleCase, useAuth, usePhoneLayout } from '@kow/shared'
import { HomeEmpty } from '../home/HomeEmpty'
import { noLibraryText } from '../search/requests'
import { calendarRangeQuery, calendarSeriesQuery } from '../queries/calendar'
import { SetItemAnswers } from '../watch-party/roomPlay'
import { AddShowsDialog } from './AddShowsDialog'
import { Agenda, AgendaSkeleton } from './Agenda'
import { CalendarFrame } from './CalendarFrame'
import { EmptyCalendar } from './EmptyCalendar'
import { anchorFor, byDay, longDay, nextDay, phoneRange, releasesOf, upcoming, VIEW_KEYS, VIEWS, type CalendarView, type Day } from './model'
import { MonthGrid } from './MonthGrid'
import { dayToOpen, PhoneCalendar } from './PhoneCalendar'
import { useCalendarSpecials, useCalendarView, useFirstWeekday } from './settings'
import { UpNext } from './UpNext'
import { useToday } from './useToday'
import { WeekColumns } from './WeekColumns'

const VIEW_LABELS = Object.fromEntries(VIEW_KEYS.map((key) => [key, VIEWS[key].label]))

/** What has the keys while it is open. */
const OVERLAY = 'dialog[open], [role="dialog"], [role="menu"], .pl[data-mode="full"]'
const CONTROL = 'a, button, input, select, textarea, [tabindex], [contenteditable]:not([contenteditable="false"])'
const TEXT_FIELD = 'input, select, textarea, [contenteditable]:not([contenteditable="false"])'

/** Left and Right step through the periods while no control has the focus, and `t` goes to today. The listener captures: App.tsx
    moves the focus into the page with an arrow key that nobody took. */
function useCalendarKeys(step: (by: number) => void, goToday: () => void) {
  const onKey = useEffectEvent((event: KeyboardEvent) => {
    if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || document.querySelector(OVERLAY)) return
    const at = event.target instanceof Element ? event.target : null
    const by = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
    if (by && !at?.closest(CONTROL)) {
      event.preventDefault()
      step(by)
    } else if (event.key.toLowerCase() === 't' && !event.repeat && !at?.closest(TEXT_FIELD)) {
      event.preventDefault()
      goToday()
    }
  })
  useEffect(() => {
    const listen = (event: KeyboardEvent) => onKey(event)
    document.addEventListener('keydown', listen, true)
    return () => document.removeEventListener('keydown', listen, true)
  }, [])
}

export function CalendarPage() {
  const navigate = useNavigate()
  const client = useQueryClient()
  const phone = usePhoneLayout()
  const today = useToday()
  const first = useFirstWeekday()
  const [specials] = useCalendarSpecials()
  const [view, setView] = useCalendarView()
  const [anchor, setAnchor] = useState(today)
  const [adding, setAdding] = useState(false)

  const rangeOf = (day: Day) => (phone ? phoneRange(day, first) : VIEWS[view].range(day, first))
  const step = (by: number) => setAnchor(phone ? dayToOpen(VIEWS.month.step(anchor, by), today) : VIEWS[view].step(anchor, by))
  useCalendarKeys(step, () => setAnchor(today))

  const series = useQuery(calendarSeriesQuery(today))
  // With no series library for this account there is nothing to add, so the page says why and offers no Add shows.
  const libraries = useQuery({ ...librariesQuery(), staleTime: 60_000 })
  const { state } = useAuth()
  const noShows = !!libraries.data && !libraries.data.items.some((lib) => lib.kind === 'shows')
  const episodes = useQuery({ ...calendarRangeQuery(rangeOf(anchor)), placeholderData: keepPreviousData })

  // The header names the period at once. The body stays on the last one that has its episodes until the new ones are here.
  const [shown, setShown] = useState({ view, anchor })
  if (!episodes.isPlaceholderData && (shown.view !== view || shown.anchor !== anchor)) setShown({ view, anchor })

  // The periods beside this one are a press away, so they are read before it.
  const prefetch = useEffectEvent(() => {
    const by = phone ? VIEWS.month.step : VIEWS[view].step
    for (const n of [1, -1]) void client.prefetchQuery(calendarRangeQuery(rangeOf(by(anchor, n))))
  })
  useEffect(() => { if (episodes.isSuccess && !episodes.isPlaceholderData) prefetch() }, [episodes.isSuccess, episodes.isPlaceholderData, anchor, view, phone, first])

  const days = byDay(releasesOf(episodes.data?.items ?? [], { specials }))
  const loading = episodes.isPending
  const coming = series.data && upcoming(series.data.items, { specials })
  const failed = series.isLoadingError ? series : episodes.isLoadingError ? episodes : undefined

  const addShows = () => setAdding(true)
  const menu = (
    <Menu label="Calendar Menu" triggerLabel="More Options" triggerClassName="icon-btn" items={[{ label: 'Calendar Settings', icon: <GearIcon />, onSelect: () => void navigate('/preferences/calendar') }]}>
      <DotsIcon />
    </Menu>
  )

  const next = coming?.[0]
  const nextLine = (
    <>
      {next ? <span>Next: {next.title}, {longDay(nextDay(next))}.</span> : coming && <span>No dates are known yet.</span>}
      {next && <button type="button" className="btn" onClick={() => setAnchor(nextDay(next))}>Show That Day</button>}
    </>
  )

  const rule = VIEWS[view]
  const body = { anchor: shown.anchor, first, today, days, loading }
  // One frame for every state, so the Add shows dialog stays as it is when the first series goes in.
  return (
    <CalendarFrame>
      {failed ? <ErrorPanel error={failed.error} title="Couldn't load your calendar" onRetry={() => void failed.refetch()} />
        // No library at all: Home's words. Only movie libraries: what the page of a title says.
        : noShows ? (
          <div className="cal-empty">
            {libraries.data!.items.length === 0 ? <HomeEmpty /> : (
              <EmptyState fill={false} title="Your calendar is empty" icon={<CalendarIcon />}>
                {noLibraryText('series', state.status === 'signedIn' && state.user.is_admin)}
              </EmptyState>
            )}
          </div>
        )
        : series.data?.items.length === 0 ? libraries.isPending ? null : <EmptyCalendar today={today} onAddShows={addShows} />
          : phone ? (
            <PhoneCalendar anchor={anchor} first={first} today={today} days={days} loading={loading || episodes.isPlaceholderData} onPick={setAnchor}
              actions={<><button type="button" className="icon-btn" aria-label="Add Shows" onClick={addShows}><AddIcon /></button>{menu}</>}
              nothing={<div className="cal-nothing">{nextLine}</div>} />
          ) : (
            <>
              <header className="cal-head">
                <div className="cal-step">
                  <button type="button" className="icon-btn" aria-label={titleCase(`Previous ${rule.unit}`)} onClick={() => step(-1)}><ChevronIcon className="cal-back" /></button>
                  <button type="button" className="btn" onClick={() => setAnchor(today)}>Today</button>
                  <button type="button" className="icon-btn" aria-label={titleCase(`Next ${rule.unit}`)} onClick={() => step(1)}><ChevronIcon /></button>
                </div>
                <h1 aria-live="polite">{rule.title(anchor, first)}</h1>
                <div className="cal-tools">
                  <Segmented label="Calendar View" options={VIEW_KEYS} labels={VIEW_LABELS} value={view}
                    onChange={(to) => { setAnchor(anchorFor(view, anchor, first, today)); setView(to as CalendarView) }} />
                  <button type="button" className="btn" onClick={addShows}><AddIcon />Add Shows</button>
                  {menu}
                </div>
              </header>
              {!loading && days.size === 0 && coming && (
                <div className="cal-nothing" role="status"><span>Nothing airs {VIEWS[shown.view].within(shown.anchor, first)}.</span>{nextLine}</div>
              )}
              <div className="cal-body" data-view={shown.view} aria-busy={episodes.isPlaceholderData || undefined}>
                <div className="cal-split">
                  <div className="cal-period" key={VIEWS[shown.view].title(shown.anchor, first)}>
                    {shown.view === 'month' ? <MonthGrid {...body} /> : shown.view === 'week' ? <WeekColumns {...body} /> : (
                      <div className="cal-list">{loading ? <AgendaSkeleton /> : <Agenda days={days} today={today} />}</div>
                    )}
                  </div>
                  {shown.view !== 'list' && <UpNext series={coming} today={today} />}
                </div>
              </div>
            </>
          )}
      {adding && <AddShowsDialog onClose={() => setAdding(false)} />}
      <SetItemAnswers />
    </CalendarFrame>
  )
}
