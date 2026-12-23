// Add shows: a modal (a sheet on a phone) that puts series of the library in the calendar and takes them out. It stays open, so
// several can be added. Rows keep their place while it is open: a series that was just added shows a check where it was, and a
// second press takes it out again.
import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'
import { AddIcon, CheckIcon, EmptyState, ErrorPanel, SearchIcon, SEARCH_MAX, SkeletonBar, useAcquisition, useDebounced, usePhoneLayout } from '@kow/shared'
import { calendarSeriesQuery, calendarSuggestionsQuery, useSetInCalendar, type CalendarSubject } from '../queries/calendar'
import { seriesSearchQuery } from '../queries/search'
import { TitleDialog } from '../title/TitleDialog'
import { nextText, type CalendarSeries } from './model'
import { Art } from './parts'
import { useToday } from './useToday'

function ShowRow({ series, note, on }: { series: CalendarSubject; note: string; on: boolean }) {
  const { mutate } = useSetInCalendar()
  return (
    <li className="cal-show">
      <Art url={series.poster_url} width={40} />
      <span className="cal-row-text">
        <span className="cal-row-title">{series.title}</span>
        <span className="cal-row-what">{note}</span>
      </span>
      <button type="button" className="icon-btn cal-toggle" data-on={on || undefined} aria-label={on ? `Remove ${series.title} from calendar` : `Add ${series.title} to calendar`}
        onClick={() => mutate({ series, on: !on })}>
        {on ? <CheckIcon /> : <AddIcon />}
      </button>
    </li>
  )
}

const ShowsSkeleton = () => (
  <div className="cal-shows" role="status" aria-label="Loading series">
    {[0, 1, 2, 3, 4].map((i) => <div className="cal-show" key={i}><span className="sk cal-art cal-art-sk" /><span className="cal-row-text"><SkeletonBar width="60%" /><SkeletonBar width="35%" /></span></div>)}
  </div>
)

/** A list as it was when it first came, so a change in the dialog moves no row. */
function useFirst<T>(list: T[] | undefined): T[] | undefined {
  const [first, setFirst] = useState(list)
  if (!first && list) setFirst(list)
  return first
}

export function AddShowsDialog({ onClose }: { onClose: () => void }) {
  const phone = usePhoneLayout()
  const today = useToday()
  const acquisition = useAcquisition()
  const [text, setText] = useState('')
  const q = text.trim()
  const asked = useDebounced(q)
  const mine = useQuery(calendarSeriesQuery(today))
  const suggestions = useQuery(calendarSuggestionsQuery(today))
  const found = useQuery({ ...seriesSearchQuery(asked), enabled: asked !== '' })

  const inCalendar = new Map(mine.data?.items.map((s) => [s.id, s]))
  const firstSuggestions = useFirst(suggestions.data?.items)
  const firstMine = useFirst(mine.data?.items)
  // What is in the calendar now and stands in neither list (it came from a search) goes last.
  const listed = new Set([...(firstMine ?? []), ...(firstSuggestions ?? [])].map((s) => s.id))
  const added = (mine.data?.items ?? []).filter((s) => !listed.has(s.id))
  // moss says more of a series once it is in the calendar, so its live entry has the better date.
  const row = (s: CalendarSeries) => <ShowRow key={s.id} series={s} on={inCalendar.has(s.id)} note={nextText(inCalendar.get(s.id)?.next_episode ? inCalendar.get(s.id)! : s, today)} />
  const group = (title: string, list: CalendarSeries[]) => list.length > 0 && (
    <section className="cal-show-group">
      <h3 className="cal-show-head">{title}</h3>
      <ul className="cal-shows">{list.map(row)}</ul>
    </section>
  )

  const searching = q !== '' && (q !== asked || found.isPending)
  return (
    <TitleDialog title="Add shows" className="cal-add" onClose={onClose}>
      <label className="cal-find"><SearchIcon /><input type="search" data-autofocus={phone ? undefined : ''} aria-label="Find a series in your library" maxLength={SEARCH_MAX} placeholder="Find a series in your library" value={text} onChange={(e) => setText(e.target.value)} /></label>
      {q ? (
        searching ? <ShowsSkeleton />
          : found.isError ? <ErrorPanel error={found.error} title="Couldn't search your library" onRetry={() => void found.refetch()} />
            : found.data?.length ? (
              <ul className="cal-shows">
                {found.data.map((hit) => {
                  const known = inCalendar.get(hit.id)
                  return <ShowRow key={hit.id} series={{ id: hit.id, title: hit.title, poster_url: hit.poster_url, year: hit.year }} on={!!known} note={known?.next_episode ? nextText(known, today) : hit.year ? String(hit.year) : 'Series'} />
                })}
              </ul>
            ) : <EmptyState fill={false}>No series in your library matches “{q}”.</EmptyState>
      ) : firstSuggestions || firstMine ? (
        <>
          {group('Airing soon', firstSuggestions ?? [])}
          {group('In your calendar', [...(firstMine ?? []), ...added])}
          {!firstSuggestions?.length && !firstMine?.length && !added.length && <EmptyState fill={false}>No series in your library has a date yet. Find the ones you follow by name.</EmptyState>}
        </>
      ) : suggestions.isError ? <ErrorPanel error={suggestions.error} title="Couldn't load what airs soon" onRetry={() => void suggestions.refetch()} />
        : <ShowsSkeleton />}
      {acquisition && (
        <p className="cal-note">Not in your library? <Link className="cal-link" to={q ? `/search?${new URLSearchParams({ q })}` : '/search'} onClick={onClose}>Search for it</Link> and request it first.</p>
      )}
    </TitleDialog>
  )
}
