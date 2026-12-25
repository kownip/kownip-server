import { queryOptions, useMutation, useQueryClient, type QueryKey } from '@tanstack/react-query'
import { api, useErrorToast } from '@kow/shared'
import type { CalendarEpisode, CalendarSeries, Day, DayRange } from '../calendar/model'
import { putBack, without, type Items } from './lists'

/* The user's calendar: the series in it, their episodes by air date, and what moss suggests for it. `today` is the viewer's
   date, which moss cannot know. */

export const calendarKeys = {
  all: ['calendar'] as const,
  ranges: ['calendar', 'range'] as const,
  range: ({ from, to }: DayRange) => ['calendar', 'range', from, to] as const,
  series: ['calendar', 'series'] as const,
  suggestions: ['calendar', 'suggestions'] as const,
}

/** The episodes that air in a range of days, both ends included. */
export const calendarRangeQuery = (range: DayRange) =>
  queryOptions({ queryKey: calendarKeys.range(range), queryFn: () => api.get('/api/v1/me/calendar', { query: range }) })

/** The series in the calendar, the nearest next episode first. */
export const calendarSeriesQuery = (today: Day) =>
  queryOptions({ queryKey: [...calendarKeys.series, today], queryFn: () => api.get('/api/v1/me/calendar/series', { query: { from: today } }) })

/** Series of the library that air soon and are not in the calendar. */
export const calendarSuggestionsQuery = (today: Day) =>
  queryOptions({ queryKey: [...calendarKeys.suggestions, today], queryFn: () => api.get('/api/v1/me/calendar/suggestions', { query: { from: today } }) })

/** What the client knows of a series when it is added or removed. The list shows it until moss answers with the rest. */
export type CalendarSubject = Pick<CalendarSeries, 'id' | 'title'> & Partial<CalendarSeries>
export interface CalendarChange { series: CalendarSubject; on: boolean }

/** Adds a series to the calendar or takes it out. Every list shows the change at once. When moss refuses it, this series goes
    back to how it was and a toast says so. */
export function useSetInCalendar() {
  const client = useQueryClient()
  const errorToast = useErrorToast()
  return useMutation({
    mutationKey: calendarKeys.all,
    mutationFn: ({ series, on }: CalendarChange) => (on ? api.put : api.delete)('/api/v1/me/calendar/series/{id}', { path: { id: series.id } }),
    onMutate: async ({ series, on }) => {
      // An answer that was on its way holds the list from before this change.
      await client.cancelQueries({ queryKey: calendarKeys.all })
      const snapshot = <T>(queryKey: QueryKey) => client.getQueriesData<Items<T>>({ queryKey })
      const before = { series: snapshot<CalendarSeries>(calendarKeys.series), suggestions: snapshot<CalendarSeries>(calendarKeys.suggestions), ranges: snapshot<CalendarEpisode>(calendarKeys.ranges) }
      const same = (s: CalendarSeries) => s.id === series.id
      if (on) {
        const known = before.suggestions.flatMap(([, list]) => list?.items ?? []).find(same)
        const { id, title, library_id = '', year, status, poster_url, next_episode = null } = { ...known, ...series }
        const added: CalendarSeries = { id, title, library_id, year, status, poster_url, next_episode }
        client.setQueriesData<Items<CalendarSeries>>({ queryKey: calendarKeys.series }, (list) => list && { ...list, items: [...list.items.filter((s) => !same(s)), added].sort(nearestFirst) })
        client.setQueriesData<Items<CalendarSeries>>({ queryKey: calendarKeys.suggestions }, (list) => without(list, same))
      } else {
        client.setQueriesData<Items<CalendarSeries>>({ queryKey: calendarKeys.series }, (list) => without(list, same))
        client.setQueriesData<Items<CalendarEpisode>>({ queryKey: calendarKeys.ranges }, (list) => without(list, (e) => e.series_id === series.id))
      }
      return before
    },
    onError: (error, { series, on }, before) => {
      const same = (s: CalendarSeries) => s.id === series.id
      before?.series.forEach(([key, list]) => client.setQueryData<Items<CalendarSeries>>(key, (now) => putBack(now, list, same)))
      before?.suggestions.forEach(([key, list]) => client.setQueryData<Items<CalendarSeries>>(key, (now) => putBack(now, list, same)))
      before?.ranges.forEach(([key, list]) => client.setQueryData<Items<CalendarEpisode>>(key, (now) => putBack(now, list, (e) => e.series_id === series.id)))
      errorToast(error, on ? `Couldn't add ${series.title} to your calendar` : `Couldn't remove ${series.title} from your calendar`)
    },
    // The last of several changes reads the lists again: an answer between two would undo the second one on screen.
    onSettled: () => { if (client.isMutating({ mutationKey: calendarKeys.all }) === 1) void client.invalidateQueries({ queryKey: calendarKeys.all }) },
  })
}

/** moss's order: the nearest next episode first, a series without one last. */
function nearestFirst(a: CalendarSeries, b: CalendarSeries): number {
  const date = (s: CalendarSeries) => s.next_episode?.air_date ?? '9999'
  return date(a).localeCompare(date(b)) || a.title.localeCompare(b.title)
}
