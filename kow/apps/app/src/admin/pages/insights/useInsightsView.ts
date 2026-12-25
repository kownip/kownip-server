import { useMemo, useState } from 'react'
import { useSearchParams } from 'react-router'
import { useNow } from '@kow/shared'
import type { InsightsFilters } from '../../api/queries/insights'
import {
  DEFAULT_RANGE, customDefaults, dayText, filtersOf, isRange, isZone, parseDay, type RangeId,
} from './insightsModel'
import { browserZone } from '../../dates'

/** The parameters Reset clears on every page that has the range controls: the range, its days, the time zone and the
    library and user filters. */
export const FILTER_KEYS = ['range', 'from', 'to', 'tz', 'library', 'user'] as const

/** What the Insights page and the History page share: the range, the time zone and the library and user filters, kept
    in the address (`?range=custom&from=2026-11-01&to=2026-11-30&tz=UTC&library=…&user=…`). A parameter at its default is
    left out; the time zone is left out while it is the browser's. `extraKeys` are the page's own filter parameters, which
    Reset clears too. */
export function useInsightsView(extraKeys: readonly string[] = []) {
  const [params, setParams] = useSearchParams()
  const rangeParam = params.get('range')
  const range: RangeId = isRange(rangeParam) ? rangeParam : DEFAULT_RANGE
  const libraryId = params.get('library')
  const userId = params.get('user')
  const browser = useMemo(() => browserZone(), [])
  const tzParam = params.get('tz')
  const tz = isZone(tzParam) ? tzParam : browser
  // Ranges start at midnight, so the query changes only when the day does; the clock is read once a minute.
  const now = useNow(60_000)
  const today = dayText(now, tz)
  const fallback = customDefaults(DEFAULT_RANGE, now, tz)
  const fromDay = parseDay(params.get('from')) ? params.get('from')! : fallback.from
  const toDay = parseDay(params.get('to')) ? params.get('to')! : fallback.to
  const filters: InsightsFilters = filtersOf({ range, from: fromDay, to: toDay }, now, libraryId, userId, tz)

  const update = (change: (next: URLSearchParams) => void) => setParams((p) => {
    const next = new URLSearchParams(p)
    change(next)
    return next
  }, { replace: true })
  const set = (key: string, value: string | null) => update((next) => {
    if (value === null) next.delete(key)
    else next.set(key, value)
  })
  const chooseRange = (next: RangeId) => update((p) => {
    if (next === DEFAULT_RANGE) p.delete('range')
    else p.set('range', next)
    if (next === 'custom') {
      // Custom opens on the days of the range chosen before it.
      const days = customDefaults(range, now, tz)
      if (!parseDay(p.get('from'))) p.set('from', days.from)
      if (!parseDay(p.get('to'))) p.set('to', days.to)
    } else {
      p.delete('from')
      p.delete('to')
    }
  })
  const filtered = range !== DEFAULT_RANGE || tz !== browser || !!libraryId || !!userId
  // "Other time zone…" in the range menu shows the full list of zones (RangeDetails) until a short-list zone is chosen
  // or the filters are reset.
  const [zonePicker, setZonePicker] = useState(false)
  const reset = () => {
    setZonePicker(false)
    update((p) => { for (const key of [...FILTER_KEYS, ...extraKeys]) p.delete(key) })
  }

  return {
    params, set, update, range, all: range === 'all', libraryId, userId, browser, tz, today, fromDay, toDay, filters, filtered,
    chooseRange, reset, zonePicker, setZonePicker,
  }
}

export type InsightsView = ReturnType<typeof useInsightsView>
