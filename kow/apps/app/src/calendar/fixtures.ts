// What moss answers for the calendar, for tests.
import type { CalendarEpisode, CalendarSeries } from './model'

let serial = 0

export function episode(over: Partial<CalendarEpisode> = {}): CalendarEpisode {
  const series_id = over.series_id ?? 's1'
  return {
    id: `episode-${++serial}`, series_id, series_title: `Series ${series_id}`, season_number: 1, number: 2, title: 'The One', air_date: '2026-12-25', available: false, watched: false, ...over,
  }
}

export const series = (over: Partial<CalendarSeries> = {}): CalendarSeries => ({ id: 's1', title: 'Series S1', library_id: 'lib', next_episode: null, ...over })
