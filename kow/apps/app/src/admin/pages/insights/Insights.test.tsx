import { PHONE_QUERY } from '@kow/shared'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import type { components } from '@kow/shared'
import { PagesMount } from '../../testMount'
import { adminPath } from '../../router'
import { dayText, rangeStart } from './insightsModel'
import { browserZone } from '../../dates'

type S = components['schemas']

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

/** A fake moss: one handler per path. It keeps every insights address it was asked for. */
function stub(routes: Record<string, () => Response>) {
  const asked: URL[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const u = new URL(String(url), 'http://moss')
      if (u.pathname.startsWith('/api/v1/admin/insights/')) asked.push(u)
      if (u.pathname === '/api/v1/libraries') return json({ items: [{ id: 'l1', name: 'Films', kind: 'movies', storage_type: 'local', root_path: '/m', scan_interval_s: 0, created_at: '2026-01-01T00:00:00Z' }] })
      if (u.pathname === '/api/v1/admin/users') return json({ items: [{ id: 'u1', username: 'ada', display_name: 'Ada', is_admin: false }], next_cursor: null })
      const handler = routes[u.pathname]
      return handler ? handler() : json({ error: { code: 'not_found', message: 'x' } }, 404)
    }),
  )
  return asked
}

function renderAt(path: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath(path)]}>
        <PagesMount />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const range = (over: Partial<S['InsightsRange']> = {}): S['InsightsRange'] => ({
  from: '2026-11-15T00:00:00Z', to: '2026-12-14T12:00:00Z', tz: 'UTC', bucket: 'day', history_since: '2026-01-01T00:00:00Z', ...over,
})

const bucket = (start: string, over: Partial<S['InsightsPlayback']['series'][number]> = {}) => ({
  start, movie_plays: 0, episode_plays: 0, movie_watch_ms: 0, episode_watch_ms: 0, direct_plays: 0, direct_stream_plays: 0, transcode_plays: 0, direct_watch_ms: 0, direct_stream_watch_ms: 0, transcode_watch_ms: 0, people: 0, ...over,
})

const playback = (over: Partial<S['InsightsPlayback']> = {}): S['InsightsPlayback'] => ({
  range: range(),
  summary: { plays: 12, movie_plays: 5, episode_plays: 7, watch_ms: 12_000_000, completed: 9, peak_streams: 4, peak_at: '2026-12-01T20:00:00Z' },
  series: [
    bucket('2026-12-12T00:00:00Z', { movie_plays: 2, episode_plays: 3, people: 2 }),
    bucket('2026-12-13T00:00:00Z', { movie_plays: 3, episode_plays: 4, people: 3 }),
  ],
  hours: Array.from({ length: 168 }, (_, i) => (i === 20 ? 5 : 0)),
  by_hour: Array.from({ length: 24 }, (_, i) => (i === 20 ? 5 : 0)),
  by_weekday: [5, 0, 0, 0, 0, 0, 0],
  peaks: [{ day: '2026-12-01', peak_streams: 4, peak_transcodes: 1, peak_bytes_per_s: 1_000_000, bytes: 5_000_000_000 }],
  ...over,
})

const heat: S['InsightsTitleRef'] = { kind: 'movie', id: 'm1', title: 'Heat', year: 1995 }
const show: S['InsightsTitleRef'] = { kind: 'series', id: 's1', title: 'Severance', year: 0 }

const tile = (name: string) => screen.getByRole('group', { name })

/** The range menu's button, named by the range it shows ("Last 30 days"). */
const rangeButton = (label: string) => screen.getByRole('button', { name: new RegExp(`^Range: ${label.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')},`) })
/** Opens the range menu and picks one of its rows. */
const pickInRangeMenu = async (row: string) => {
  fireEvent.click(screen.getByRole('button', { name: /^Range: / }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: row }))
}

test('the playback tab shows its figures and charts, and asks for the range, time zone and filters in the address', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback&range=7d&library=l1&user=u1')
  await screen.findByRole('region', { name: 'Overview' })
  expect(within(tile('Plays')).getByText('12')).toBeInTheDocument()
  expect(within(tile('Plays')).getByText('5 movies · 7 episodes')).toBeInTheDocument()
  expect(within(tile('Watch Time')).getByText('3 h 20 min')).toBeInTheDocument()
  expect(within(tile('Completion Rate')).getByText('75%')).toBeInTheDocument()
  expect(within(tile('Peak Streams')).getByText('4')).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Plays per day, movies and episodes' })).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Plays By Hour of the Week' })).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'People who played something per day' })).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Most Streams and Transcodes Open at Once per Day, Whole Server' })).toBeInTheDocument()
  expect(screen.getByRole('region', { name: 'Peak Streams' })).toHaveTextContent('the library and user filters do not apply')

  const call = asked[0]!
  expect(call.pathname).toBe('/api/v1/admin/insights/playback')
  expect(call.searchParams.get('from')).toBe(rangeStart('7d', new Date()))
  expect(call.searchParams.get('tz')).toBe(browserZone())
  expect(call.searchParams.get('library_id')).toBe('l1')
  expect(call.searchParams.get('user_id')).toBe('u1')
  expect(call.searchParams.has('to')).toBe(false)
  // the filters show what the address chose, by name
  expect(await screen.findByRole('button', { name: 'Library: Films' })).toBeInTheDocument()
  expect(await screen.findByRole('button', { name: 'User: Ada' })).toBeInTheDocument()
  expect(rangeButton('Last 7 Days')).toBeInTheDocument()
  // a filter differs from its default, so the page offers Reset
  expect(screen.getByRole('button', { name: 'Reset' })).toBeInTheDocument()
})

test('the default range is the last 30 days with no filters', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  expect(asked[0]!.searchParams.get('from')).toBe(rangeStart('30d', new Date()))
  expect(asked[0]!.searchParams.has('library_id')).toBe(false)
  expect(asked[0]!.searchParams.has('user_id')).toBe(false)
  expect(asked[0]!.searchParams.has('to')).toBe(false)
  // The range button names the range and the zone that cuts its days; the full zone menu shows only on request.
  expect(rangeButton('Last 30 Days')).toHaveAccessibleName(`Range: Last 30 Days, days cut in the ${browserZone().replaceAll('_', ' ').split('/').pop()} time zone`)
  expect(screen.queryByRole('button', { name: /^Time Zone: / })).not.toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Reset' })).not.toBeInTheDocument()
  expect(screen.getByRole('heading', { level: 1, name: 'Insights' })).toBeInTheDocument()
  expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Playback')
})

test('choosing a range preset asks again for that range', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  await pickInRangeMenu('Last 90 Days')
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('from')).toBe(rangeStart('90d', new Date())))
  expect(rangeButton('Last 90 Days')).toBeInTheDocument()
})

/** Puts the page at phone width: usePhoneLayout asks for PHONE_QUERY. */
const phoneWidth = () => vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === PHONE_QUERY, media: query, addEventListener: () => {}, removeEventListener: () => {} }))

test('on a phone the header has icon buttons, with the short range and a link to the play history', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  phoneWidth()
  renderAt('/insights?tab=playback&range=custom&from=2026-11-01&to=2026-11-12')
  await screen.findByRole('region', { name: 'Overview' })
  const header = screen.getByRole('heading', { level: 1 }).parentElement!
  expect(header).toHaveTextContent(/^Insights12d$/)
  expect(rangeButton('Nov 1 – Nov 12, 2026')).toBeInTheDocument()
  expect(within(header).getByRole('button', { name: 'Filters' })).toBeInTheDocument()
  expect(within(header).getByRole('button', { name: 'Refresh' })).toBeInTheDocument()
  expect(within(header).getByRole('link', { name: 'Play History' }).getAttribute('href')).toContain('/playback')
  expect(within(header).queryByRole('button', { name: 'Reset' })).not.toBeInTheDocument()
})

test('a Custom range over two years names both years', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback&range=custom&from=2025-11-01&to=2026-11-30')
  await screen.findByRole('region', { name: 'Overview' })
  expect(rangeButton('Nov 1, 2025 – Nov 30, 2026')).toBeInTheDocument()
})

test('the last 24 hours start on the hour, 23 hours before the current one', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  await pickInRangeMenu('Last 24 Hours')
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('from')).toBe(rangeStart('24h', new Date())))
  const from = new Date(asked.at(-1)!.searchParams.get('from')!)
  expect(from.getUTCMinutes()).toBe(0)
  expect(Date.now() - from.getTime()).toBeGreaterThanOrEqual(23 * 3_600_000)
  expect(Date.now() - from.getTime()).toBeLessThan(24 * 3_600_000)
  expect(rangeButton('Last 24 Hours')).toBeInTheDocument()
})

test('a Custom range sends the start of its first day and the end of its last day, in the chosen time zone', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback&range=custom&from=2026-11-01&to=2026-11-30&tz=Asia/Tokyo')
  await screen.findByRole('region', { name: 'Overview' })
  const call = asked.at(-1)!
  expect(call.searchParams.get('from')).toBe('2026-10-31T15:00:00.000Z')
  expect(call.searchParams.get('to')).toBe('2026-11-30T15:00:00.000Z')
  expect(call.searchParams.get('tz')).toBe('Asia/Tokyo')
  expect(rangeButton('Nov 1 – Nov 30, 2026')).toBeInTheDocument()
  expect(screen.getByLabelText('First Day')).toHaveValue('2026-11-01')
  expect(screen.getByLabelText('Last Day')).toHaveValue('2026-11-30')

  fireEvent.change(screen.getByLabelText('First Day'), { target: { value: '2026-11-10' } })
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('from')).toBe('2026-11-09T15:00:00.000Z'))
})

test('choosing Custom shows the days of the range before it, and a last day of today leaves the end to moss', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback&range=7d')
  await screen.findByRole('region', { name: 'Overview' })
  await pickInRangeMenu('Custom Range…')
  expect(await screen.findByLabelText('First Day')).toHaveValue(dayText(new Date(rangeStart('7d', new Date())), browserZone()))
  expect(screen.getByLabelText('Last Day')).toHaveValue(dayText(new Date(), browserZone()))
  const call = asked.at(-1)!
  expect(call.searchParams.get('from')).toBe(rangeStart('7d', new Date()))
  expect(call.searchParams.has('to')).toBe(false)
})

test('choosing a time zone asks for the range cut in that zone', async () => {
  const asked = stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  await pickInRangeMenu('Other Time Zone…')
  fireEvent.click(await screen.findByRole('button', { name: /^Time Zone: / }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Pacific/Honolulu' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('tz')).toBe('Pacific/Honolulu'))
  expect(asked.at(-1)!.searchParams.get('from')).toBe(rangeStart('30d', new Date(), 'Pacific/Honolulu'))
  expect(screen.getByRole('button', { name: 'Time Zone: Honolulu' })).toBeInTheDocument()
})

test('Reset clears the range, the time zone and the filters, and keeps the tab', async () => {
  const asked = stub({ '/api/v1/admin/insights/titles': () => json({ range: range(), sort: 'plays', movies: [], shows: [], libraries: [], unfinished: [] }) })
  renderAt('/insights?tab=titles&range=custom&from=2026-11-01&to=2026-11-30&tz=Pacific/Honolulu&library=l1&user=u1')
  await screen.findByText('Nobody played a movie in this range.')
  expect(asked.at(-1)!.searchParams.get('user_id')).toBe('u1')
  fireEvent.click(screen.getByRole('button', { name: 'Reset' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('from')).toBe(rangeStart('30d', new Date())))
  const call = asked.at(-1)!
  expect(call.pathname).toBe('/api/v1/admin/insights/titles')
  expect(call.searchParams.get('tz')).toBe(browserZone())
  expect(call.searchParams.has('to')).toBe(false)
  expect(call.searchParams.has('library_id')).toBe(false)
  expect(call.searchParams.has('user_id')).toBe(false)
  expect(rangeButton('Last 30 Days')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Reset' })).not.toBeInTheDocument()
  expect(screen.getByRole('tab', { name: 'Titles' })).toHaveAttribute('aria-selected', 'true')
})

test('with no history yet the tab says that recording starts now', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback({ range: range({ history_since: null }) })) })
  renderAt('/insights?tab=playback')
  expect(await screen.findByRole('note')).toHaveTextContent('Nothing recorded yet. kownip records each playback session from now on.')
})

test('a range that starts before the history says when the history starts', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback({ range: range({ history_since: '2026-12-10T08:00:00Z' }) })) })
  renderAt('/insights?tab=playback')
  expect(await screen.findByRole('note')).toHaveTextContent('Recorded since Dec 10, 2026. The days before it show no playback.')
})

test('a range inside the history has no note', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  expect(screen.queryByRole('note')).not.toBeInTheDocument()
})

test('an empty range says so in place of each chart', async () => {
  const empty = playback({
    summary: { plays: 0, movie_plays: 0, episode_plays: 0, watch_ms: 0, completed: 0, peak_streams: 0, peak_at: null },
    series: [bucket('2026-12-12T00:00:00Z'), bucket('2026-12-13T00:00:00Z')],
    hours: Array.from({ length: 168 }, () => 0),
    by_hour: Array.from({ length: 24 }, () => 0),
    by_weekday: Array.from({ length: 7 }, () => 0),
    peaks: [],
  })
  stub({ '/api/v1/admin/insights/playback': () => json(empty) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  expect(within(tile('Completion Rate')).getByText('—')).toBeInTheDocument()
  expect(within(tile('Peak Streams')).getByText('No peak recorded in this range')).toBeInTheDocument()
  expect(screen.getAllByText('Nobody played anything in this range.')).toHaveLength(2)
  expect(screen.getAllByText('No plays started in this range.')).toHaveLength(3)
  expect(screen.getByText('The server recorded no streams in this range.')).toBeInTheDocument()
})

test('a failed answer is the tab\'s own error, with Retry', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json({ error: { code: 'internal', message: 'disk gone' } }, 500) })
  renderAt('/insights?tab=playback')
  const alert = await screen.findByRole('alert')
  expect(alert).toHaveTextContent('Could not load the playback figures')
  expect(within(alert).getByRole('button', { name: 'Retry' })).toBeInTheDocument()
})

test('the titles tab ranks movies, shows and libraries, and the sort goes into the request', async () => {
  const titles = (sort: S['InsightsTitles']['sort']): S['InsightsTitles'] => ({
    range: range(), sort,
    movies: [{ title: heat, plays: 6, watch_ms: 7_200_000, viewers: 3, completed: 3 }],
    shows: [{ title: show, plays: 4, watch_ms: 3_600_000, viewers: 2, completed: 4 }],
    libraries: [{ id: 'l1', name: 'Films', plays: 6, watch_ms: 7_200_000, viewers: 3 }],
    unfinished: [{ title: heat, plays: 4, watch_ms: 1_000_000, viewers: 2, completed: 1 }],
  })
  const asked = stub({ '/api/v1/admin/insights/titles': () => json(titles('plays')) })
  renderAt('/insights?tab=titles')
  const movies = await screen.findByRole('list', { name: 'Movies by plays' })
  expect(within(movies).getByRole('link', { name: 'Heat (1995)' })).toHaveAttribute('href', '/admin/insights?tab=titles&title=movie%3Am1')
  expect(within(movies).getByText('6 plays')).toBeInTheDocument()
  expect(within(movies).getByText('2 h · 3 viewers · 50% finished')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Shows by plays' })).getByRole('link', { name: 'Severance' })).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Libraries by plays' })).getByText('Films')).toBeInTheDocument()
  const unfinished = screen.getByRole('list', { name: 'Titles Often Left Unfinished' })
  expect(within(unfinished).getByText('75% unfinished')).toBeInTheDocument()
  expect(asked[0]!.searchParams.get('sort')).toBe('plays')

  fireEvent.click(screen.getByRole('radio', { name: 'Watch Time' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('sort')).toBe('watch'))
  expect(await screen.findByRole('list', { name: 'Movies by watch time' })).toBeInTheDocument()
})

test('the library tab shows growth, coverage, the newest unplayed titles and genres', async () => {
  const library: S['InsightsLibrary'] = {
    range: range(),
    summary: { titles_played: 8, added: 4, added_played: 1, median_first_play_ms: 5_400_000, never_started: 30 },
    added: [{ start: '2026-12-12T00:00:00Z', movies: 2, shows: 1, episodes: 10, bytes: 3 * 1024 ** 3 }],
    coverage: [{ id: 'l1', name: 'Films', titles: 20, played: 5 }],
    unplayed: [{ title: heat, added_at: '2026-12-10T10:00:00Z' }],
    genres: [{ name: 'Drama', count: 7 }],
    first_play: [{ name: 'day', count: 1 }, { name: 'week', count: 0 }, { name: 'month', count: 1 }, { name: 'longer', count: 0 }, { name: 'never', count: 2 }],
    ratings: [{ name: 'TV-MA', count: 5 }, { name: 'Not rated', count: 2 }],
    decades: [{ name: '1990s', count: 3 }, { name: '2020s', count: 6 }],
  }
  stub({ '/api/v1/admin/insights/library': () => json(library) })
  renderAt('/insights?tab=library')
  await screen.findByRole('region', { name: 'Overview' })
  expect(within(tile('Titles Added')).getByText('1 played since (25%)')).toBeInTheDocument()
  expect(within(tile('Time to First Play')).getByText('1 h 30 min')).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Movies and shows added per day' })).toBeInTheDocument()
  const coverage = screen.getByRole('list', { name: 'Share of Each Library Played' })
  expect(within(coverage).getByText('25%')).toBeInTheDocument()
  expect(within(coverage).getByText('5 of 20 titles played')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Newest Unplayed Titles' })).getByRole('link', { name: 'Heat (1995)' })).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Plays By Genre' })).getByText('7 plays')).toBeInTheDocument()
  // time to first play: the five names moss sends, in words, with their share of the titles added
  const first = screen.getByRole('list', { name: 'Titles Added By Time to First Play' })
  expect(within(first).getAllByRole('listitem').map((li) => li.textContent)).toEqual([
    'Within 1 Day1 title (25%)', 'Within 7 Days0 titles (0%)', 'Within 30 Days1 title (25%)', 'Later Than 30 Days0 titles (0%)', 'Not played in this range2 titles (50%)',
  ])
  expect(within(screen.getByRole('list', { name: 'Plays By Content Rating' })).getByText('5 plays')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Plays By Content Rating' })).getByText('Not rated')).toBeInTheDocument()
  const decades = screen.getByRole('list', { name: 'Plays By Release Decade' })
  expect(within(decades).getAllByRole('listitem').map((li) => li.textContent)).toEqual(['1990s3 plays', '2020s6 plays'])
})

test('a card with a pin button goes to the dashboard and comes off it, and the pin is kept in this browser', async () => {
  localStorage.removeItem('kow.admin.dashboard.pins')
  localStorage.removeItem('kow.admin.dashboard.layout')
  const saved = () => JSON.parse(localStorage.getItem('kow.admin.dashboard.layout') ?? '[]') as { id: string; size: string }[]
  stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  const pin = await screen.findByRole('button', { name: 'Pin Viewing Time to the dashboard' })
  expect(pin).toHaveAttribute('aria-pressed', 'false')
  // a card that has no twin on the dashboard has no pin
  expect(screen.queryByRole('button', { name: /Pin Active people/ })).not.toBeInTheDocument()
  fireEvent.click(pin)
  expect(pin).toHaveAttribute('aria-pressed', 'true')
  expect(saved()).toContainEqual({ id: 'viewing-time', size: 'large' })
  fireEvent.click(pin)
  expect(pin).toHaveAttribute('aria-pressed', 'false')
  expect(saved().map((w) => w.id)).not.toContain('viewing-time')
})

test('the devices tab splits sessions in three ways, by client and by version, with reasons, resolutions and codecs', async () => {
  const devices: S['InsightsDevices'] = {
    range: range(),
    summary: { sessions: 10, direct: 7, direct_play: 4, direct_stream: 3, transcode: 3 },
    clients: [
      { name: 'Safari', sessions: 6, direct_play: 1, direct_stream: 3, transcode: 2, last_seen_at: '2026-12-13T20:00:00Z' },
      { name: 'Apple TV', sessions: 4, direct_play: 3, direct_stream: 0, transcode: 1, last_seen_at: '2026-12-12T20:00:00Z' },
    ],
    client_versions: [
      { name: 'Safari', version: '18.2', sessions: 5, direct_play: 1, direct_stream: 2, transcode: 2, last_seen_at: '2026-12-13T20:00:00Z' },
      { name: 'Safari', version: '', sessions: 1, direct_play: 0, direct_stream: 1, transcode: 0, last_seen_at: '2026-12-10T20:00:00Z' },
    ],
    reasons: [{ name: 'Audio codec not supported', count: 3 }],
    resolutions: [{ name: '2160p', sessions: 4, direct_play: 1, direct_stream: 0, transcode: 3 }],
    codecs: [{ name: 'hevc', sessions: 4, direct_play: 1, direct_stream: 0, transcode: 3 }],
  }
  const asked = stub({ '/api/v1/admin/insights/devices': () => json(devices) })
  renderAt('/insights?tab=devices')
  await screen.findByRole('region', { name: 'Overview' })
  expect(within(tile('Direct Play')).getByText('40%')).toBeInTheDocument()
  expect(within(tile('Direct Stream')).getByText('30%')).toBeInTheDocument()
  expect(within(tile('Direct Stream')).getByText('3 sessions')).toBeInTheDocument()
  expect(within(tile('Transcode')).getByText('3 sessions')).toBeInTheDocument()
  // the matrix: one row per client, a column per method, and the share that did not transcode
  const matrix = screen.getByRole('table', { name: 'Sessions By Client and Play Method' })
  const safari = within(matrix).getByRole('row', { name: /^Safari/ })
  expect(within(safari).getAllByRole('cell').map((c) => c.textContent)).toEqual(['1', '3', '2', '67%'])
  expect(within(within(matrix).getByRole('row', { name: /^Apple TV/ })).getAllByRole('cell').map((c) => c.textContent)).toEqual(['3', '0', '1', '75%'])
  // clients and their versions
  expect(within(screen.getByRole('list', { name: 'Clients By Sessions' })).getByText(/1 direct play · 3 direct stream · 2 transcode/)).toBeInTheDocument()
  const versions = screen.getByRole('list', { name: 'Client Versions By Sessions' })
  expect(within(versions).getByText('Safari 18.2')).toBeInTheDocument()
  expect(within(versions).getByText('Safari')).toBeInTheDocument()
  expect(asked.at(-1)!.searchParams.has('min_sessions')).toBe(false)
  expect(within(screen.getByRole('list', { name: 'Transcode Reasons By Sessions' })).getByText('Audio codec not supported')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Sessions By Source Resolution' })).getByText('2160p')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Sessions By Source Video Codec' })).getByText('hevc')).toBeInTheDocument()
})

test('the bandwidth tab shows totals, a chart per day that switches to peak speed, and data per person', async () => {
  const bandwidth: S['InsightsBandwidth'] = {
    range: range(),
    summary: { bytes: 10 * 1024 ** 3, daily_avg_bytes: 5 * 1024 ** 3, peak_bytes_per_s: 2 * 1024 ** 2, peak_day: '2026-12-01' },
    days: [
      { day: '2026-12-01', peak_streams: 2, peak_transcodes: 0, peak_bytes_per_s: 2 * 1024 ** 2, bytes: 6 * 1024 ** 3 },
      { day: '2026-12-02', peak_streams: 1, peak_transcodes: 0, peak_bytes_per_s: 1024 ** 2, bytes: 4 * 1024 ** 3 },
    ],
    users: [{ id: 'u1', name: 'Ada', bytes: 8 * 1024 ** 3 }],
    transcodes: {
      sessions: 4,
      tone_mapped: 1,
      encoder_kinds: [{ name: 'hardware', count: 3 }, { name: 'software', count: 1 }],
      encoders: [{ name: 'h264_videotoolbox', count: 3 }, { name: 'libx264', count: 1 }],
      delivered: [{ name: '1080p', count: 3 }, { name: '720p', count: 1 }],
      subtitles: [{ name: 'none', count: 6 }, { name: 'burned', count: 2 }],
      burned_formats: [{ name: 'pgs', count: 2 }],
      audio: [{ name: 'copy', count: 5 }, { name: 'convert', count: 3 }],
    },
    networks: [{ name: 'remote', sessions: 2, bytes: 3 * 1024 ** 3 }, { name: 'local', sessions: 6, bytes: 7 * 1024 ** 3 }],
  }
  stub({ '/api/v1/admin/insights/bandwidth': () => json(bandwidth) })
  renderAt('/insights?tab=bandwidth')
  await screen.findByRole('region', { name: 'Overview' })
  expect(within(tile('Data Sent')).getByText('10.0 GB')).toBeInTheDocument()
  expect(within(tile('Daily Average')).getByText('Over 2 days with a record')).toBeInTheDocument()
  expect(within(tile('Peak Speed')).getByText('2.0 MB/s')).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Data Sent per Day, Whole Server' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('radio', { name: 'Peak Speed' }))
  expect(screen.getByRole('figure', { name: 'Peak Send Speed per Day, Whole Server' })).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Data Received per Person' })).getByText('8.0 GB')).toBeInTheDocument()
  // what the transcodes did
  const kinds = screen.getByRole('list', { name: 'Transcoded Sessions By Kind of Video Encoder' })
  expect(within(kinds).getByText('Hardware Encoder')).toBeInTheDocument()
  expect(within(kinds).getByText('Software (CPU) Encoder')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Transcoded Sessions By Video Encoder' })).getByText('h264_videotoolbox')).toBeInTheDocument()
  const tone = screen.getByRole('list', { name: 'Transcoded Sessions By Tone Mapping' })
  expect(within(tone).getByText('Tone Mapped From HDR to SDR')).toBeInTheDocument()
  expect(within(tone).getByText('25% of transcoded sessions')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Sessions By How Subtitles Were Delivered' })).getByText('Burned Into the Picture')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Sessions With a Burned-in Subtitle, By Subtitle Format' })).getByText('pgs')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Transcoded Sessions By Delivered Resolution' })).getByText('720p')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Sessions By Audio Handling' })).getByText('Audio Converted')).toBeInTheDocument()
  const network = screen.getByRole('list', { name: 'Data Received By Where the Player Was' })
  expect(within(network).getByText('Remote, Outside the Local Networks')).toBeInTheDocument()
  expect(within(network).getByText('3.0 GB')).toBeInTheDocument()
})

/** The rows of a chart's table, as "Mon, Dec 1, 2026: 5, 2". */
const rowsOf = (figure: HTMLElement) => within(within(figure).getByRole('table')).getAllByRole('row').slice(1)
  .map((row) => `${within(row).getByRole('rowheader').textContent}: ${within(row).getAllByRole('cell').map((c) => c.textContent).join(', ')}`)
/** The server did not run on Dec 21, and it ran on Dec 22 without a stream. */
const gappy: S['InsightsDay'][] = [
  { day: '2026-12-20', peak_streams: 5, peak_transcodes: 2, peak_bytes_per_s: 2 * 1024 ** 2, bytes: 6 * 1024 ** 3 },
  { day: '2026-12-22', peak_streams: 0, peak_transcodes: 0, peak_bytes_per_s: 0, bytes: 0 },
]

test('the bandwidth chart keeps a day with no record, and the average still counts the recorded days', async () => {
  stub({
    '/api/v1/admin/insights/bandwidth': () => json({
      range: range(), summary: { bytes: 6 * 1024 ** 3, daily_avg_bytes: 3 * 1024 ** 3, peak_bytes_per_s: 2 * 1024 ** 2, peak_day: '2026-12-20' }, days: gappy, users: [],
      transcodes: { sessions: 0, tone_mapped: 0, encoder_kinds: [], encoders: [], delivered: [], subtitles: [], burned_formats: [], audio: [] }, networks: [],
    } satisfies S['InsightsBandwidth']),
  })
  renderAt('/insights?tab=bandwidth')
  expect(rowsOf(await screen.findByRole('figure', { name: 'Data Sent per Day, Whole Server' }))).toEqual(['Sun, Dec 20, 2026: 6.0 GB', 'Mon, Dec 21, 2026: No record', 'Tue, Dec 22, 2026: 0 B'])
  expect(within(tile('Daily Average')).getByText('Over 2 days with a record')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('radio', { name: 'Peak Speed' }))
  expect(rowsOf(screen.getByRole('figure', { name: 'Peak Send Speed per Day, Whole Server' }))).toEqual(['Sun, Dec 20, 2026: 2.0 MB/s', 'Mon, Dec 21, 2026: No record', 'Tue, Dec 22, 2026: 0 B/s'])
})

test('peak streams keep a day with no record in every view', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback({ peaks: gappy })) })
  renderAt('/insights?tab=playback')
  const card = await screen.findByRole('region', { name: 'Peak Streams' })
  const rows = () => rowsOf(within(card).getByRole('figure'))
  expect(rows()).toEqual(['Sun, Dec 20, 2026: 5, 2', 'Mon, Dec 21, 2026: No record, No record', 'Tue, Dec 22, 2026: 0, 0'])
  fireEvent.click(screen.getByRole('radio', { name: 'Stacked' }))
  expect(rows()).toEqual(['Sun, Dec 20, 2026: 3, 2, 5', 'Mon, Dec 21, 2026: No record, No record, No record', 'Tue, Dec 22, 2026: 0, 0, 0'])
  fireEvent.click(screen.getByRole('radio', { name: 'Total' }))
  expect(rows()).toEqual(['Sun, Dec 20, 2026: 5', 'Mon, Dec 21, 2026: No record', 'Tue, Dec 22, 2026: 0'])
})

test('the problems tab shows issues and failed starts, and links the recent issues to the Issues page', async () => {
  const problems: S['InsightsProblems'] = {
    range: range(),
    summary: { reported: 3, open: 2, failed_starts: 4, sessions: 40, refused_starts: 5 },
    series: [{ start: '2026-12-12T00:00:00Z', reported: 1, failed_starts: 2 }, { start: '2026-12-13T00:00:00Z', reported: 2, failed_starts: 2 }],
    codes: [{ name: 'client_error', count: 3 }],
    recent: [{ id: 'i1', code: 'client_error', title: 'The video stopped', reporter: 'Ada', status: 'open', created_at: '2026-12-13T20:00:00Z' }],
    failed_starts: [{ user: 'Bob', title: 'Severance S1E2', client_name: 'Safari', mode: 'transcode', play_method: 'transcode', started_at: '2026-12-13T21:00:00Z' }],
    end_reasons: [{ name: 'idle', count: 9 }, { name: 'stopped', count: 4 }, { name: 'replaced', count: 1 }],
    transcode_reasons: [{ name: 'audio_codec', count: 3 }],
    refusals: {
      group_by: 'reason',
      groups: [{ name: 'cannot_play', count: 4, last_refused_at: '2026-12-13T19:00:00Z' }, { name: 'no_playable_file', count: 1, last_refused_at: '2026-12-12T19:00:00Z' }],
      recent: [{ user: 'Ada', title: 'Heat (1995)', client_name: '', reason: 'cannot_play', refused_at: '2026-12-13T19:00:00Z' }],
    },
    player_reports: {
      reports: 6, without_first_frame: 2, with_error: 2, stalls: 7, stalled_ms: 4_000, median_first_frame_ms: 1_500,
      errors: [{ name: 'player_failed', count: 2 }],
      recent: [{
        session_id: 'x1', user: 'Bob', client_name: 'Safari', reported_at: '2026-12-13T21:05:00Z', first_frame: false, first_frame_ms: null,
        error_code: 'player_failed', error_message: 'the decoder gave up', stall_count: 1, stall_ms: 800, played_ms: 5_000,
      }],
    },
  }
  const asked = stub({ '/api/v1/admin/insights/problems': () => json(problems) })
  renderAt('/insights?tab=problems')
  await screen.findByRole('region', { name: 'Overview' })
  expect(within(tile('Failed Starts')).getByText('10% of 40 sessions')).toBeInTheDocument()
  expect(within(tile('Refused Starts')).getByText('5')).toBeInTheDocument()
  expect(asked.at(-1)!.searchParams.get('group_by')).toBe('reason')
  // how sessions ended, in words
  const ended = screen.getByRole('list', { name: 'Sessions By the Reason They Ended' })
  expect(within(ended).getByText('No request for 5 minutes')).toBeInTheDocument()
  expect(within(ended).getByText('The title was opened again on the same client')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Transcoded Sessions By Reason' })).getByText('audio_codec')).toBeInTheDocument()
  // refused starts by reason, then by client
  const refused = screen.getByRole('table', { name: 'Refused starts by reason' })
  expect(within(refused).getByText('The client cannot play the file')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Recent Refused Starts' })).getByText('Heat (1995)')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('radio', { name: 'Client' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('group_by')).toBe('client'))
  // player reports
  expect(within(tile('Never showed a picture')).getByText('2')).toBeInTheDocument()
  expect(within(tile('Time to First Picture')).getByText('1,500 ms')).toBeInTheDocument()
  expect(within(tile('Stalls')).getByText('7')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Player Reports By Error Code' })).getByText('The player stopped with an error')).toBeInTheDocument()
  const reports = screen.getByRole('list', { name: 'Recent Player Reports' })
  expect(within(reports).getByText('Bob · Safari · the decoder gave up')).toBeInTheDocument()
  expect(within(reports).getByText('No Picture')).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Issues reported and failed starts per day' })).toBeInTheDocument()
  expect(within(reports).getByText('The player stopped with an error')).toBeInTheDocument()
  expect(within(screen.getByRole('list', { name: 'Reported Issues By Error Code' })).getByText('A problem in the app')).toBeInTheDocument()
  const recent = screen.getByRole('list', { name: 'Recent Issues' })
  expect(within(recent).getByText(/A problem in the app/)).toBeInTheDocument()
  expect(within(recent).getByRole('link', { name: 'The video stopped' })).toHaveAttribute('href', '/admin/requests/issues')
  expect(within(recent).getByText('Open')).toBeInTheDocument()
  const failed = screen.getByRole('list', { name: 'Recent Failed Starts' })
  expect(within(failed).getByText('Severance S1E2')).toBeInTheDocument()
  expect(within(failed).getByText('Bob · Safari')).toBeInTheDocument()
  expect(within(failed).getByText('Transcode')).toBeInTheDocument()
})

test('the open tab is kept in the address, and a click on another tab asks for its figures', async () => {
  const asked = stub({
    '/api/v1/admin/insights/playback': () => json(playback()),
    '/api/v1/admin/insights/devices': () => json({ range: range(), summary: { sessions: 0, direct: 0, direct_play: 0, direct_stream: 0, transcode: 0 }, clients: [], client_versions: [], reasons: [], resolutions: [], codecs: [] }),
  })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  fireEvent.click(screen.getByRole('tab', { name: 'Devices' }))
  expect(await screen.findByText('No client played anything in this range.')).toBeInTheDocument()
  expect(asked.map((u) => u.pathname)).toContain('/api/v1/admin/insights/devices')
  expect(screen.getByRole('tab', { name: 'Devices' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Devices')
})
const person = (i: number, over: Partial<S['InsightsPeople']['users'][number]> = {}): S['InsightsPeople']['users'][number] => ({
  id: `p${i}`, name: `Person ${String(i).padStart(2, '0')}`, plays: i, watch_ms: i * 600_000, direct_pct: 50, completed_pct: 50,
  last_seen_at: `2026-12-${String((i % 28) + 1).padStart(2, '0')}T20:00:00Z`, live: false, top_title: null, ...over,
})

const peopleBody = (users: S['InsightsPeople']['users']): S['InsightsPeople'] => ({
  range: range(),
  summary: { active_users: users.length, plays: 9, watch_ms: 9_000_000 },
  total: users.length,
  users,
})

/** The names in the People table, top to bottom. */
const personNames = () =>
  within(screen.getByRole('table', { name: 'People By Plays and Watch Time' })).getAllByRole('row').slice(1).map((row) => within(row).getAllByRole('cell')[0]!.textContent)

test('the people tab has a row per person with a Live pill for who is watching now', async () => {
  stub({
    '/api/v1/admin/insights/people': () => json(peopleBody([
      { id: 'u1', name: 'Ada Lovelace', plays: 6, watch_ms: 7_200_000, direct_pct: 50, completed_pct: 83.3, last_seen_at: '2026-12-13T20:00:00Z', live: true, top_title: heat },
      { id: 'u2', name: 'Bob', plays: 3, watch_ms: 1_800_000, direct_pct: 100, completed_pct: 0, last_seen_at: '2026-12-01T20:00:00Z', live: false, top_title: null },
    ])),
  })
  renderAt('/insights?tab=people')
  const table = await screen.findByRole('table', { name: 'People By Plays and Watch Time' })
  const rows = within(table).getAllByRole('row').slice(1)
  expect(rows).toHaveLength(2)
  expect(rows[0]).toHaveTextContent('Ada Lovelace')
  expect(rows[0]).toHaveTextContent('AL')
  expect(rows[0]).toHaveTextContent('Live')
  expect(within(rows[0]!).getAllByRole('cell').map((c) => c.textContent)).toEqual(expect.arrayContaining(['6', '2 h', '50%', '83%']))
  expect(within(rows[0]!).getByRole('link', { name: 'Heat (1995)' })).toBeInTheDocument()
  expect(rows[1]).not.toHaveTextContent('Live')
})

/** A fake moss for the People tab that searches, sorts and pages like the real one; it keeps the addresses it was asked for. */
function stubPeople(all: S['InsightsPeople']['users']) {
  type User = S['InsightsPeople']['users'][number]
  const asked: URL[] = []
  const order: Record<string, (u: User) => number | string> = {
    watch: (u) => -u.watch_ms,
    plays: (u) => -u.plays,
    last_seen: (u) => -new Date(u.last_seen_at).getTime(),
    name: (u) => u.name,
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const u = new URL(String(url), 'http://moss')
    if (u.pathname.endsWith('/people')) {
      asked.push(u)
      const q = u.searchParams
      const text = (q.get('q') ?? '').toLowerCase()
      const by = order[q.get('sort') ?? 'watch']!
      const sorted = all.filter((p) => p.name.toLowerCase().includes(text)).toSorted((a, b) => (by(a) < by(b) ? -1 : by(a) > by(b) ? 1 : 0))
      const offset = Number(q.get('offset') ?? 0)
      const limit = Number(q.get('limit') ?? 100)
      return json({ ...peopleBody(sorted.slice(offset, offset + limit)), total: sorted.length })
    }
    if (u.pathname === '/api/v1/libraries') return json({ items: [] })
    if (u.pathname === '/api/v1/admin/users') return json({ items: [], next_cursor: null })
    return json({ error: { code: 'not_found', message: 'x' } }, 404)
  }))
  return asked
}

test('the people tab asks moss to sort and page', async () => {
  const asked = stubPeople(Array.from({ length: 30 }, (_, i) => person(i + 1)))
  renderAt('/insights?tab=people')
  await screen.findByRole('table', { name: 'People By Plays and Watch Time' })
  // the first call: most watch time first, 25 to a page, from the start
  expect(asked[0]!.searchParams.get('sort')).toBe('watch')
  expect(asked[0]!.searchParams.get('limit')).toBe('25')
  expect(asked[0]!.searchParams.get('offset')).toBe('0')
  expect(asked[0]!.searchParams.has('q')).toBe(false)
  expect(personNames()).toHaveLength(25)
  expect(personNames()[0]).toContain('Person 30')
  expect(screen.getByRole('status')).toHaveTextContent('30 people')
  expect(screen.getByText('Page 1 of 2')).toBeInTheDocument()

  // Next asks for the second page
  fireEvent.click(screen.getByRole('button', { name: /Next/ }))
  await waitFor(() => expect(screen.getByText('Page 2 of 2')).toBeInTheDocument())
  expect(asked.at(-1)!.searchParams.get('offset')).toBe('25')
  await waitFor(() => expect(personNames()).toHaveLength(5))
  expect(personNames()[0]).toContain('Person 05')

  // a click on Person asks for names A to Z and goes back to the first page
  fireEvent.click(screen.getByRole('button', { name: 'Person' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('sort')).toBe('name'))
  expect(asked.at(-1)!.searchParams.get('offset')).toBe('0')
  await waitFor(() => expect(personNames()[0]).toContain('Person 01'))
  expect(screen.getByRole('columnheader', { name: /Person/ })).toHaveAttribute('aria-sort', 'ascending')
  // Not transcoded and Finished have no sort: moss has no such order
  expect(screen.queryByRole('button', { name: 'Not Transcoded' })).not.toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Finished' })).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Plays' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('sort')).toBe('plays'))
  fireEvent.click(screen.getByRole('button', { name: 'Last Seen' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('sort')).toBe('last_seen'))
})

test('the people tab searches by name on moss after a short pause', async () => {
  const asked = stubPeople(Array.from({ length: 30 }, (_, i) => person(i + 1)))
  renderAt('/insights?tab=people')
  await screen.findByRole('table', { name: 'People By Plays and Watch Time' })
  const box = screen.getByRole('searchbox', { name: 'Search People By Name' })
  fireEvent.change(box, { target: { value: 'person 2' } })
  // typing alone asks nothing: the call waits for a pause
  expect(asked).toHaveLength(1)
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('q')).toBe('person 2'))
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('10 people match "person 2"'))
  expect(personNames()).toHaveLength(10)
  fireEvent.change(box, { target: { value: 'nobody' } })
  expect(await screen.findByText('No person\'s name contains "nobody".')).toBeInTheDocument()
  expect(box).toHaveValue('nobody')
})

test('the people tab opens on the search, order and page in the address', async () => {
  const asked = stubPeople(Array.from({ length: 30 }, (_, i) => person(i + 1)))
  renderAt('/insights?tab=people&q=person&sort=plays&page=2')
  await screen.findByRole('table', { name: 'People By Plays and Watch Time' })
  const call = asked[0]!.searchParams
  expect([call.get('q'), call.get('sort'), call.get('offset')]).toEqual(['person', 'plays', '25'])
  expect(screen.getByRole('searchbox', { name: 'Search People By Name' })).toHaveValue('person')
  expect(screen.getByText('Page 2 of 2')).toBeInTheDocument()
  expect(screen.getByRole('columnheader', { name: /Plays/ })).toHaveAttribute('aria-sort', 'descending')
})

test('the playback tab draws viewing time from by_hour and by_weekday, as moss sends them', async () => {
  const by_hour = Array.from({ length: 24 }, () => 0)
  by_hour[20] = 9
  by_hour[3] = 1
  stub({ '/api/v1/admin/insights/playback': () => json(playback({ by_hour, by_weekday: [5, 0, 4, 0, 0, 0, 1] })) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Viewing Time' })
  expect(screen.getByRole('region', { name: 'Viewing Time' })).toHaveTextContent('in the UTC time zone')
  const byHour = screen.getByRole('region', { name: 'Plays By Hour of the Day, as a table' })
  expect(within(byHour).getAllByRole('row')).toHaveLength(25)
  expect(within(within(byHour).getByRole('row', { name: /^8:00 PM–9:00 PM/ })).getAllByRole('cell')[0]).toHaveTextContent('9')
  expect(within(within(byHour).getByRole('row', { name: /^3:00 AM–4:00 AM/ })).getAllByRole('cell')[0]).toHaveTextContent('1')
  const byDay = screen.getByRole('region', { name: 'Plays By Day of the Week, as a table' })
  expect(within(byDay).getAllByRole('row')).toHaveLength(8)
  expect(within(within(byDay).getByRole('row', { name: /^Monday/ })).getAllByRole('cell')[0]).toHaveTextContent('5')
  expect(within(within(byDay).getByRole('row', { name: /^Wednesday/ })).getAllByRole('cell')[0]).toHaveTextContent('4')
  expect(within(within(byDay).getByRole('row', { name: /^Sunday/ })).getAllByRole('cell')[0]).toHaveTextContent('1')
})

test('peak streams switch between lines, stacked columns and one total line', async () => {
  stub({
    '/api/v1/admin/insights/playback': () => json(playback({
      peaks: [{ day: '2026-12-01', peak_streams: 5, peak_transcodes: 2, peak_bytes_per_s: 1, bytes: 1 }],
    })),
  })
  renderAt('/insights?tab=playback')
  const card = await screen.findByRole('region', { name: 'Peak Streams' })
  // Lines: streams and transcodes
  expect(screen.getByRole('radio', { name: 'Lines' })).toBeChecked()
  let table = within(card).getByRole('region', { name: 'Most Streams and Transcodes Open at Once per Day, Whole Server, as a table' })
  expect(within(table).getAllByRole('columnheader').map((c) => c.textContent)).toEqual(['Day', 'Streams', 'Transcodes'])
  expect(within(table).getAllByRole('cell').map((c) => c.textContent)).toEqual(['5', '2'])
  // Stacked: not transcoded is streams minus transcodes
  fireEvent.click(screen.getByRole('radio', { name: 'Stacked' }))
  table = within(card).getByRole('region', { name: 'Most Streams Open at Once per Day, Not Transcoded and Transcoded, Whole Server, as a table' })
  expect(within(table).getAllByRole('columnheader').map((c) => c.textContent)).toEqual(['Day', 'Not Transcoded', 'Transcodes', 'Total'])
  expect(within(table).getAllByRole('cell').map((c) => c.textContent)).toEqual(['3', '2', '5'])
  // Total: one line
  fireEvent.click(screen.getByRole('radio', { name: 'Total' }))
  table = within(card).getByRole('region', { name: 'Most Streams Open at Once per Day, Whole Server, as a table' })
  expect(within(table).getAllByRole('columnheader').map((c) => c.textContent)).toEqual(['Day', 'Streams'])
  expect(within(table).getAllByRole('cell').map((c) => c.textContent)).toEqual(['5'])
})

const NOW = Date.now()
const ago = (s: number) => new Date(NOW - s * 1000).toISOString()

const session = (id: string, over: Partial<S['StreamSession']>): S['StreamSession'] => ({
  id, user: { id: 'u1', name: 'Ada' }, item: { id: 'm1', kind: 'movie', title: 'Heat', year: 1995 }, started_at: ago(3600), last_seen_at: ago(2),
  idle: false, mode: 'remux', play_method: 'direct_stream', client: { name: 'Living room TV' }, bitrate_bps: 8_000_000, ...over,
})

const streams = (): S['Streams'] => ({
  active: 3,
  transcodes: 1,
  items: [
    session('s1', {}),
    session('s2', {
      user: { id: 'u2', name: 'Bob' }, item: { id: 'e1', kind: 'episode', title: 'Hello, Ms. Cobel', series_title: 'Severance', season: 1, episode: 2 },
      mode: 'transcode', play_method: 'transcode', transcode_reason: 'codec_unsupported', client: { name: 'Safari' }, bitrate_bps: 4_000_000, started_at: ago(600),
      protocol: 'hls', packager: 'mpegts', duration_ms: 3_000_000, position_ms: 600_000,
      video: { codec: 'hevc', width: 3840, height: 2160 }, audio: { codec: 'eac3', channels: 6, language: 'eng' }, output: { video_codec: 'h264', max_height: 1080, bitrate_bps: 6_000_000 },
    }),
    session('s3', {
      item: { id: 'e2', kind: 'episode', title: 'Half Loop', series_title: 'Severance', season: 1, episode: 3 }, client: undefined, idle: true,
      bitrate_bps: undefined, started_at: ago(1800), last_seen_at: ago(120),
    }),
  ],
})

const metrics = (): S['MetricsHistory'] => ({
  window_s: 900,
  step_s: 300,
  samples: [
    { time: '2026-12-14T10:05:00Z', cpu: { process_pct: 10 }, net: { out_bytes_per_s: 1_048_576 }, streams: 2, transcodes: 1 },
    null,
    { time: '2026-12-14T10:15:00Z', cpu: { process_pct: 20 }, net: { out_bytes_per_s: 2_097_152 }, streams: 3, transcodes: 1 },
  ],
})

const liveStub = (body: S['Streams'] = streams()) =>
  stub({ '/api/v1/admin/streams': () => json(body), '/api/v1/admin/metrics': () => json(metrics()) })

/** The users in the Open sessions table, top to bottom. */
const sessionUsers = (name = 'Open Sessions') =>
  within(screen.getByRole('table', { name })).getAllByRole('row').slice(1).map((row) => row.querySelector('.ins-person-name')!.textContent)

test('Live is the first tab and the default, with no filter row, and an empty tab value opens it too', async () => {
  const asked = liveStub()
  renderAt('/insights')
  await screen.findByRole('table', { name: 'Open Sessions' })
  expect(screen.getAllByRole('tab').map((t) => t.textContent)[0]).toBe('Live')
  expect(screen.getByRole('tab', { name: 'Live' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Live')
  expect(screen.getByRole('heading', { level: 1, name: 'Insights' })).toBeInTheDocument()
  expect(screen.queryByRole('group', { name: 'Filters' })).not.toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Reset' })).not.toBeInTheDocument()
  // no range call: live data has none
  expect(asked).toHaveLength(0)
  cleanup()
  liveStub()
  renderAt('/insights?tab=')
  expect(await screen.findByRole('table', { name: 'Open Sessions' })).toBeInTheDocument()
  cleanup()
  stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  expect(screen.getByRole('group', { name: 'Filters' })).toBeInTheDocument()
})

test('the Live tab shows the summary and a row per open session', async () => {
  // The ages are read against the clock: hold it at NOW, so a slow run does not turn "just now" into "5 s ago".
  vi.useFakeTimers({ toFake: ['Date'], now: NOW })
  liveStub()
  renderAt('/insights')
  const table = await screen.findByRole('table', { name: 'Open Sessions' })
  expect(within(tile('Send Speed')).getByText('12 Mb/s')).toBeInTheDocument()
  expect(within(tile('Streams')).getByText('3')).toBeInTheDocument()
  expect(within(tile('Not Transcoding')).getByText('2')).toBeInTheDocument()
  expect(within(tile('Transcoding')).getByText('1')).toBeInTheDocument()
  expect(within(tile('Idle')).getByText('1')).toBeInTheDocument()
  expect(within(table).getAllByRole('columnheader').map((h) => h.textContent?.replace(/[↑↓]/g, ''))).toEqual(
    ['User', 'Title', 'Playback', 'Client', 'Bitrate', 'Started', 'Last Request'],
  )
  const rows = within(table).getAllByRole('row').slice(1)
  expect(rows).toHaveLength(3)
  // newest first: Bob (10 min ago), the idle session (30 min), then Ada (1 h)
  expect(rows[0]).toHaveTextContent('Bob')
  expect(within(rows[0]!).getByText('Severance')).toBeInTheDocument()
  expect(within(rows[0]!).getByText('S01E02 · Hello, Ms. Cobel')).toBeInTheDocument()
  expect(within(rows[0]!).getByText('Transcode')).toBeInTheDocument()
  expect(within(rows[0]!).getByText('Codec not supported')).toBeInTheDocument()
  expect(rows[0]).toHaveTextContent('Safari')
  expect(rows[0]).toHaveTextContent('4 Mb/s')
  expect(rows[0]).toHaveTextContent('just now')
  expect(within(rows[1]!).getByText('Idle')).toBeInTheDocument()
  expect(rows[1]).toHaveTextContent('Not named')
  expect(rows[1]).toHaveTextContent('2 min ago')
  expect(rows[2]).toHaveTextContent('Ada')
  expect(rows[2]).toHaveTextContent('Heat (1995)')
  expect(rows[2]).toHaveTextContent('Direct Stream')
  expect(rows[2]).toHaveTextContent('Living room TV')
  expect(rows[2]).toHaveTextContent('8 Mb/s')
  // the 24 hour history from the metrics
  expect(await screen.findByRole('figure', { name: 'Media Send Speed Over the Last 24 Hours' })).toBeInTheDocument()
  expect(screen.getByRole('figure', { name: 'Open Streams and Transcodes Over the Last 24 Hours' })).toBeInTheDocument()
})

test('a session with only its audio converted has the name the play history gives it', async () => {
  liveStub({ active: 1, transcodes: 0, items: [session('s1', { mode: 'transcode', play_method: 'direct_stream', transcode_reason: 'codec_unsupported' })] })
  renderAt('/insights')
  const table = await screen.findByRole('table', { name: 'Open Sessions' })
  expect(within(table).getByText('Direct Stream')).toBeInTheDocument()
  expect(within(table).getByText('Codec not supported')).toBeInTheDocument()
  expect(within(table).queryByText('Transcode')).not.toBeInTheDocument()
  fireEvent.click(within(table).getByText('Heat (1995)'))
  expect(await screen.findByText('The video is copied into a new container. The audio is converted.')).toBeInTheDocument()
  expect(screen.getByText('Why the Audio Is Converted')).toBeInTheDocument()
})

test('the Live tab searches by user, title or client', async () => {
  liveStub()
  renderAt('/insights')
  await screen.findByRole('table', { name: 'Open Sessions' })
  const search = screen.getByRole('searchbox', { name: 'Search Sessions By User, Title or Client' })
  fireEvent.change(search, { target: { value: 'safari' } })
  expect(sessionUsers()).toEqual(['Bob'])
  fireEvent.change(search, { target: { value: 'severance' } })
  expect(sessionUsers()).toHaveLength(2)
  fireEvent.change(search, { target: { value: 'ada' } })
  expect(sessionUsers()).toEqual(['Ada', 'Ada'])
  fireEvent.change(search, { target: { value: 'zzz' } })
  expect(screen.getByText('No open session has a user, title or client that contains "zzz".')).toBeInTheDocument()
})

test('the Live tab sorts by a column', async () => {
  liveStub()
  renderAt('/insights')
  await screen.findByRole('table', { name: 'Open Sessions' })
  fireEvent.click(screen.getByRole('button', { name: 'User' }))
  expect(sessionUsers()).toEqual(['Ada', 'Ada', 'Bob'])
  fireEvent.click(screen.getByRole('button', { name: /^User/ }))
  expect(sessionUsers()).toEqual(['Bob', 'Ada', 'Ada'])
  fireEvent.click(screen.getByRole('button', { name: 'Bitrate' }))
  // ascending: 4 Mb/s, 8 Mb/s, and the idle session with no rate last
  expect(sessionUsers()).toEqual(['Bob', 'Ada', 'Ada'])
  fireEvent.click(screen.getByRole('button', { name: /^Bitrate/ }))
  expect(sessionUsers()).toEqual(['Ada', 'Bob', 'Ada'])
})

test('the Live tab groups sessions by user or by title', async () => {
  liveStub()
  renderAt('/insights')
  await screen.findByRole('table', { name: 'Open Sessions' })
  fireEvent.click(screen.getByRole('radio', { name: 'By User' }))
  const ada = screen.getByRole('region', { name: 'Sessions of Ada' })
  expect(within(ada).getByRole('heading', { level: 3 })).toHaveTextContent('Ada · 2 sessions, 0 transcoding')
  expect(sessionUsers('Sessions of Ada')).toEqual(['Ada', 'Ada'])
  expect(sessionUsers('Sessions of Bob')).toEqual(['Bob'])
  fireEvent.click(screen.getByRole('radio', { name: 'By Title' }))
  // the two episodes gather under their show
  expect(sessionUsers('Sessions of Severance')).toEqual(['Bob', 'Ada'])
  expect(sessionUsers('Sessions of Heat (1995)')).toEqual(['Ada'])
  fireEvent.click(screen.getByRole('radio', { name: 'No Grouping' }))
  expect(screen.getByRole('table', { name: 'Open Sessions' })).toBeInTheDocument()
})

test('a click on a session opens everything the stream has in a drawer', async () => {
  liveStub()
  renderAt('/insights')
  const table = await screen.findByRole('table', { name: 'Open Sessions' })
  fireEvent.click(within(table).getByText('Safari'))
  const drawer = await screen.findByRole('dialog', { name: 'Bob Is Watching' })
  const text = drawer.textContent ?? ''
  expect(text).toContain('Severance S01E02 · Hello, Ms. Cobel')
  expect(text).toContain('HEVC, 3840×2160 (2160p)')
  expect(text).toContain('EAC3, 6 channels, eng')
  expect(text).toContain('Why It TranscodesCodec not supported')
  expect(text).toContain('H.264, up to 1080p, at most 6 Mb/s')
  expect(text).toContain('4 Mb/s over the last 10 seconds')
  expect(text).toContain('HLS, MPEG-TS packaging')
  expect(text).toContain('50 min')
  expect(text).toContain('10 min')
})

test('Refresh on the Live tab reads the sessions again', async () => {
  const body = streams()
  const fetched = liveStub(body)
  expect(fetched).toHaveLength(0)
  renderAt('/insights')
  await screen.findByRole('table', { name: 'Open Sessions' })
  const calls = () => (fetch as unknown as ReturnType<typeof vi.fn>).mock.calls.filter(([u]) => String(u).includes('/admin/streams')).length
  const before = calls()
  fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(calls()).toBeGreaterThan(before))
})

test('with nobody watching the Live tab says so', async () => {
  liveStub({ active: 0, transcodes: 0, items: [] })
  renderAt('/insights')
  expect(await screen.findByText('Nobody is watching right now')).toBeInTheDocument()
  // With nothing open there is nothing to search or group.
  expect(screen.queryByRole('searchbox', { name: 'Search Sessions By User, Title or Client' })).not.toBeInTheDocument()
  expect(within(tile('Streams')).getByText('0')).toBeInTheDocument()
})

test('the plays chart splits by method into direct play, direct stream and transcode', async () => {
  stub({
    '/api/v1/admin/insights/playback': () => json(playback({
      series: [bucket('2026-12-12T00:00:00Z', { movie_plays: 3, direct_plays: 1, direct_stream_plays: 1, transcode_plays: 1, direct_stream_watch_ms: 60_000 })],
    })),
  })
  renderAt('/insights?tab=playback')
  await screen.findByRole('region', { name: 'Overview' })
  fireEvent.click(screen.getByRole('radio', { name: 'By Method' }))
  const chart = screen.getByRole('figure', { name: 'Plays per day, direct play, direct stream and transcode' })
  for (const name of ['Direct Play', 'Direct Stream', 'Transcode']) expect(within(chart).getAllByText(name).length).toBeGreaterThan(0)
})

test('the minimum-sessions filter goes into the devices request, and Reset clears it', async () => {
  const empty = { range: range(), summary: { sessions: 0, direct: 0, direct_play: 0, direct_stream: 0, transcode: 0 }, clients: [], client_versions: [], reasons: [], resolutions: [], codecs: [] }
  const asked = stub({ '/api/v1/admin/insights/devices': () => json(empty) })
  renderAt('/insights?tab=devices')
  await screen.findByText('No client played anything in this range.')
  expect(asked.at(-1)!.searchParams.has('min_sessions')).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Minimum Sessions: Any' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'At least 5 sessions' }))
  await waitFor(() => expect(asked.at(-1)!.searchParams.get('min_sessions')).toBe('5'))
  expect(screen.getByRole('button', { name: 'Minimum Sessions: At least 5' })).toBeInTheDocument()
  expect(await screen.findByText('No client reached the minimum number of sessions.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Reset' }))
  expect(await screen.findByRole('button', { name: 'Minimum Sessions: Any' })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Reset' })).not.toBeInTheDocument()
})

test('the playback tab has no minimum-sessions filter', async () => {
  stub({ '/api/v1/admin/insights/playback': () => json(playback()) })
  renderAt('/insights?tab=playback&min=5')
  await screen.findByRole('region', { name: 'Overview' })
  expect(screen.queryByRole('button', { name: /^Minimum Sessions/ })).not.toBeInTheDocument()
})
