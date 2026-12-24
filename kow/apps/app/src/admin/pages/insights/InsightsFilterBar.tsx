import { useMemo, useState, type ReactNode } from 'react'
import { CalendarIcon, ChevronIcon, Drawer, FilterIcon, Menu, RefreshIcon, ResetIcon, Select, TextInput, usePhoneLayout, type MenuEntry } from '@kow/shared'
import { useRefreshInsights } from '../../api/queries/insights'
import { useLibraries } from '../../api/queries/libraries'
import { useUsers } from '../../api/queries/users'
import { RANGES, RANGE_MENU_LABEL, parseDay, rangeShort, zoneChoices, zoneName, zonePlace } from './insightsModel'
import type { InsightsView } from './useInsightsView'
import { dateText, momentText, shortDay } from '../../dates'

/** One choice of a filter menu, ticked when it is the current one. */
export const choice = (label: string, checked: boolean, onSelect: () => void): MenuEntry => ({ label, checked, onSelect })

/** "Nov 1 – Nov 30, 2026" for the days of a Custom range; the first day has its year too when the years differ. */
function daysLabel(from: string, to: string) {
  const day = (d: string) => new Date(`${d}T12:00:00Z`)
  const short = (d: string) => shortDay(day(d), 'UTC')
  const full = (d: string) => dateText(day(d).toISOString(), 'UTC')
  if (from === to) return full(from)
  return `${from.slice(0, 4) === to.slice(0, 4) ? short(from) : full(from)} – ${full(to)}`
}

/** The range of the page, in the page header: one button that names the range ("Last 30 days"), and a menu with the
    presets, Custom range, and the time zone that cuts the days. The menu's foot says which moments the range covers.
    On a phone the button is the calendar and the short form ("30d"); its name still says the range in full.
    A Custom range and a time zone outside the menu's short list are set in `RangeDetails`, next to the header. */
function RangeMenu({ view }: { view: InsightsView }) {
  const { range, chooseRange, fromDay, toDay, tz, browser, set, filters, setZonePicker } = view
  const phone = usePhoneLayout()
  const label = range === 'custom' ? daysLabel(fromDay, toDay) : RANGE_MENU_LABEL[range]
  const short = range === '24h' ? (iso: string) => momentText(iso, tz) : (iso: string) => dateText(iso, tz)
  const covers = `${filters.from ? short(filters.from) : 'The start'} to ${filters.to ? short(filters.to) : 'now'}`
  const items: MenuEntry[] = [
    ...RANGES.filter((r) => r !== 'custom').map((r) => choice(RANGE_MENU_LABEL[r], r === range, () => chooseRange(r))),
    choice('Custom range…', range === 'custom', () => chooseRange('custom')),
    { group: 'Time zone' },
    choice(`This browser (${zonePlace(browser)})`, tz === browser, () => { set('tz', null); setZonePicker(false) }),
    ...(browser === 'UTC' ? [] : [choice('UTC', tz === 'UTC', () => { set('tz', 'UTC'); setZonePicker(false) })]),
    ...(tz !== browser && tz !== 'UTC' ? [choice(zoneName(tz), true, () => setZonePicker(true))] : []),
    choice('Other time zone…', false, () => setZonePicker(true)),
  ]
  return (
    <Menu
      label="Range and time zone"
      selection="single"
      items={items}
      triggerClassName={phone ? 'icon-btn ins-range-short' : 'btn ins-range'}
      triggerMaterial={phone ? 'control' : undefined}
      triggerLabel={`Range: ${label}, days cut in the ${zonePlace(tz)} time zone`}
      footer={`${covers}, ${zonePlace(tz)} time`}
    >
      <CalendarIcon />
      <span>{phone ? rangeShort(range, fromDay, toDay) : label}</span>
      {!phone && <ChevronIcon className="ins-range-chevron" />}
    </Menu>
  )
}

/** The parts of the range that need more than a menu row: the first and last day of a Custom range, and the full list of
    time zones once "Other time zone…" is chosen (or a zone outside the short list is set). Nothing shows otherwise. */
export function RangeDetails({ view }: { view: InsightsView }) {
  const { range, set, fromDay, toDay, today, tz, browser, zonePicker } = view
  const zones = useMemo(() => zoneChoices(browser), [browser])
  const custom = range === 'custom'
  const zone = zonePicker || (tz !== browser && tz !== 'UTC')
  if (!custom && !zone) return null
  return (
    <div className="ins-range-details" role="group" aria-label="Range details">
      {custom && (
        <div className="ins-days">
          <TextInput type="date" aria-label="First day" value={fromDay} max={toDay} onChange={(e) => { if (parseDay(e.target.value)) set('from', e.target.value) }} />
          <span aria-hidden="true">–</span>
          <TextInput type="date" aria-label="Last day" value={toDay} min={fromDay} max={today} onChange={(e) => { if (parseDay(e.target.value)) set('to', e.target.value) }} />
        </div>
      )}
      {zone && (
        <Select
          name="Time zone"
          value={zonePlace(tz)}
          items={[
            choice(`This browser (${zoneName(browser)})`, tz === browser, () => set('tz', null)),
            ...(browser === 'UTC' ? [] : [choice('UTC', tz === 'UTC', () => set('tz', 'UTC'))]),
            ...(tz !== browser && tz !== 'UTC' && !zones.common.includes(tz) && !zones.other.includes(tz) ? [choice(zoneName(tz), true, () => undefined)] : []),
            { group: 'Common time zones' },
            ...zones.common.map((z) => choice(zoneName(z), z === tz, () => set('tz', z))),
            ...(zones.other.length > 0 ? [{ group: 'All time zones' }, ...zones.other.map((z) => choice(zoneName(z), z === tz, () => set('tz', z)))] : []),
          ]}
        />
      )}
    </div>
  )
}

/** The filters that slice the data: Library and User, then the page's own (`children`). On a wide page they sit in a
    row (at the end of the Insights tab line, or under the Playback header). On a phone (`sheet`) they are one Filters
    icon button with the number of filters set (`active` counts the page's own), which opens a bottom sheet. The sheet
    ends with the reset of the whole view while `filtered`. */
export function ScopeFilters({ view, sheet = false, active = 0, filtered = false, children }: { view: InsightsView; sheet?: boolean; active?: number; filtered?: boolean; children?: ReactNode }) {
  const { set, libraryId, userId } = view
  const [open, setOpen] = useState(false)
  const libraries = useLibraries().data?.items ?? []
  const users = useUsers().data ?? []
  const library = libraries.find((l) => l.id === libraryId)
  const user = users.find((u) => u.id === userId)
  const userName = (u: (typeof users)[number]) => u.display_name || u.username
  const selects = (
    <>
      <Select
        name="Library"
        value={library?.name ?? (libraryId ? 'Unknown library' : 'All')}
        items={[
          choice('All libraries', !libraryId, () => set('library', null)),
          ...libraries.map((l) => choice(l.name, l.id === libraryId, () => set('library', l.id))),
        ]}
      />
      <Select
        name="User"
        value={user ? userName(user) : userId ? 'Unknown user' : 'Everyone'}
        items={[
          choice('Everyone', !userId, () => set('user', null)),
          ...users.map((u) => choice(userName(u), u.id === userId, () => set('user', u.id))),
        ]}
      />
      {children}
    </>
  )
  if (!sheet) return <div className="ins-scope" role="group" aria-label="Filters">{selects}</div>
  const count = (libraryId ? 1 : 0) + (userId ? 1 : 0) + active
  return (
    <>
      <button
        type="button"
        className="icon-btn ins-filters"
        data-material="control"
        aria-haspopup="dialog"
        aria-label={count > 0 ? `Filters, ${count} set` : 'Filters'}
        title="Filters"
        onClick={() => setOpen(true)}
      >
        <FilterIcon />
        {count > 0 && <span className="ins-filter-count" aria-hidden="true">{count}</span>}
      </button>
      {open && (
        <Drawer variant="bottom" title="Filters" onClose={() => setOpen(false)}>
          <div className="ins-scope-sheet" role="group" aria-label="Filters">{selects}</div>
          {filtered && (
            <button type="button" className="btn ins-sheet-reset" onClick={() => { view.reset(); setOpen(false) }}>
              <ResetIcon />Reset range and filters
            </button>
          )}
        </Drawer>
      )}
    </>
  )
}

/** Reads the page's figures again. "Refreshing…" answers the press; a page that loads by itself (a new range) only dims
    its figures. On a phone it is the arrow alone, which turns. */
function RefreshButton() {
  const phone = usePhoneLayout()
  const { refresh, fetching } = useRefreshInsights()
  const [refreshing, setRefreshing] = useState(false)
  const label = refreshing ? 'Refreshing…' : 'Refresh'
  return (
    <button
      type="button"
      className={phone ? 'icon-btn ins-refresh' : 'btn ins-refresh'}
      data-material={phone ? 'control' : undefined}
      aria-label={phone ? label : undefined}
      title={phone ? label : undefined}
      disabled={refreshing || fetching}
      aria-busy={refreshing || undefined}
      onClick={() => {
        setRefreshing(true)
        void refresh().finally(() => setRefreshing(false))
      }}
    >
      <RefreshIcon />{!phone && label}
    </button>
  )
}

interface ViewActionsProps {
  view: InsightsView
  /** True while the range or a filter differs from its default, so there is something to reset. */
  filtered: boolean
  /** False on Insights' Live tab: live data has no range and no filters. */
  ranged?: boolean
  /** The page's own filters, and how many of them are set. The page draws them itself on a wide screen. */
  filters?: ReactNode
  active?: number
  /** The page's own buttons, before the range and after Refresh. */
  start?: ReactNode
  end?: ReactNode
}

/** The controls in the header of Insights and Playback. On a wide page: labelled buttons. On a phone: one row of icon
    buttons at the right of the title, where Reset is in the Filters sheet, so the row keeps its width. */
export function ViewActions({ view, filtered, ranged = true, filters, active, start, end }: ViewActionsProps) {
  const phone = usePhoneLayout()
  return (
    <div className={phone ? 'ins-phone-actions' : 'kow-page-actions ins-actions'}>
      {ranged && filtered && !phone && (
        <button type="button" className="btn ghost" onClick={view.reset}>
          <ResetIcon />Reset
        </button>
      )}
      {start}
      {ranged && <RangeMenu view={view} />}
      {ranged && phone && <ScopeFilters view={view} sheet active={active} filtered={filtered}>{filters}</ScopeFilters>}
      <RefreshButton />
      {end}
    </div>
  )
}
