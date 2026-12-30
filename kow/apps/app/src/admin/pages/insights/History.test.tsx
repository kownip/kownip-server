import { PHONE_QUERY } from '@kow/shared'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import type { components } from '@kow/shared'
import { PagesMount } from '../../testMount'
import { adminPath } from '../../router'
import { episodeCode, episodeHref, historyHref, playedText, reachedText, sessionMs } from './historyModel'
import { parseTitleParam } from './InsightsDetail'

type S = components['schemas']

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

/** A fake moss: one handler per path. It keeps every insights address it was asked for. */
function stub(routes: Record<string, (url: URL) => Response>) {
  const asked: URL[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const u = new URL(String(url), 'http://moss')
      if (u.pathname.startsWith('/api/v1/admin/insights/')) asked.push(u)
      if (u.pathname === '/api/v1/libraries') return json({ items: [{ id: 'l1', name: 'Films', kind: 'movies', storage_type: 'local', root_path: '/m', scan_interval_s: 0, created_at: '2026-01-01T00:00:00Z' }] })
      if (u.pathname === '/api/v1/admin/users') return json({ items: [{ id: 'u1', username: 'ada', display_name: 'Ada', is_admin: false }], next_cursor: null })
      if (u.pathname === '/api/v1/admin/insights/devices') return json(devices())
      const handler = routes[u.pathname]
      return handler ? handler(u) : json({ error: { code: 'not_found', message: 'x' } }, 404)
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

const heat: S['InsightsTitleRef'] = { kind: 'movie', id: 'm1', title: 'Heat', year: 1995 }
const show: S['InsightsTitleRef'] = { kind: 'series', id: 's1', title: 'Severance', year: 0 }

const devices = (): S['InsightsDevices'] => ({
  range: range(),
  summary: { sessions: 3, direct: 2, direct_play: 2, direct_stream: 0, transcode: 1 },
  clients: [
    { name: 'Apple TV', sessions: 2, direct_play: 2, direct_stream: 0, transcode: 0, last_seen_at: '2026-12-13T20:00:00Z' },
    { name: 'Safari', sessions: 1, direct_play: 0, direct_stream: 0, transcode: 1, last_seen_at: '2026-12-12T20:00:00Z' },
  ],
  client_versions: [],
  reasons: [], resolutions: [], codecs: [],
} as S['InsightsDevices'])

const play = (id: string, over: Partial<S['InsightsHistory']['items'][number]> = {}): S['InsightsHistory']['items'][number] => ({
  session_id: id, user_id: 'u1', user_name: 'Ada', title: heat, episode: null, client_name: 'Apple TV', client_version: '1.4', mode: 'remux', play_method: 'direct_play', transcode_reason: '', end_reason: 'stopped',
  started_at: '2026-12-13T20:00:00Z', last_seen_at: '2026-12-13T21:00:00Z', ended_at: '2026-12-13T22:00:00Z', watch_ms: 5_400_000, completed: true, bytes: 1000, ...over,
})

const historyBody = (items: S['InsightsHistory']['items'], total = items.length): S['InsightsHistory'] => ({ range: range(), items, next_cursor: null, total })

const table = () => screen.findByRole('table', { name: 'Playback sessions, newest first' })

test('the history page lists one row per session with who, what, when, watched, method, client and completion', async () => {
  const asked = stub({
    '/api/v1/admin/insights/history': () => json(historyBody([
      play('a'),
      play('b', { user_id: 'u2', user_name: 'Bob', title: show, episode: { id: 'e1', season: 1, number: 2, title: 'Hello, Ms. Cobel' }, client_name: '', client_version: '', mode: 'transcode', play_method: 'transcode', transcode_reason: 'codec_unsupported', end_reason: 'idle', completed: false, ended_at: '2026-12-13T20:30:00Z', last_seen_at: '2026-12-13T20:30:00Z', watch_ms: 600_000 }),
      play('c', { ended_at: null, end_reason: '', completed: false }),
      play('e', { mode: 'remux', play_method: 'direct_stream' }),
      play('d', { title: null }),
    ])),
  })
  renderAt('/playback')
  const rows = within(await table()).getAllByRole('row').slice(1)
  expect(rows).toHaveLength(5)
  expect(within(await table()).getAllByRole('columnheader').map((h) => h.textContent)).toEqual(
    ['Person', 'Title', 'Started', 'Watched', 'Method', 'Client', 'Completion'],
  )
  const first = rows[0]!
  expect(first).toHaveTextContent('Ada')
  expect(within(first).getByRole('link', { name: 'Heat (1995)' })).toBeInTheDocument()
  expect(within(first).getByText('1 h 30 min')).toBeInTheDocument()
  expect(within(first).getByText('in a 2 h session')).toBeInTheDocument()
  expect(first).toHaveTextContent('Direct play')
  expect(first).toHaveTextContent('Apple TV')
  expect(first).toHaveTextContent('Version 1.4')
  expect(first).toHaveTextContent('The player stopped')
  expect(first).toHaveTextContent('Finished')
  expect(rows[1]).toHaveTextContent('S01E02 · Hello, Ms. Cobel')
  expect(rows[1]).toHaveTextContent('Transcode')
  expect(within(rows[1]!).getByText('Codec not supported')).toBeInTheDocument()
  expect(rows[1]).not.toHaveTextContent('codec_unsupported')
  expect(rows[1]).toHaveTextContent('Unknown client')
  expect(rows[1]).toHaveTextContent('No request for 5 minutes')
  expect(rows[1]).toHaveTextContent('Not finished')
  expect(rows[2]).toHaveTextContent('Watching now')
  expect(rows[2]).not.toHaveTextContent('Still open')
  expect(rows[3]).toHaveTextContent('Direct stream')
  expect(rows[4]).toHaveTextContent('Removed title')
  expect(asked.find((u) => u.pathname.endsWith('/history'))!.searchParams.get('limit')).toBe('50')
  expect(screen.getByRole('heading', { name: 'Playback' })).toBeInTheDocument()
})

test('an episode links to its show page in the app, and the client shows its brand mark or a generic screen', async () => {
  stub({
    '/api/v1/admin/insights/history': () => json(historyBody([
      play('a', { title: show, episode: { id: 'e 1', season: 1, number: 2, title: 'Hello, Ms. Cobel' }, client_name: 'kownip Web (Safari)', client_version: '0.0.0' }),
      play('b', { client_name: 'VLC' }),
      play('c', { title: null, episode: { id: 'e2', season: 1, number: 3, title: 'In Perpetuity' } }),
    ])),
  })
  renderAt('/playback')
  const rows = within(await table()).getAllByRole('row').slice(1)
  const episode = within(rows[0]!).getByRole('link', { name: 'S01E02 · Hello, Ms. Cobel' })
  expect(episode.getAttribute('href')).toBe('/title/s1?episode=e%201')
  expect(rows[0]!.querySelector('[data-brand="safari"]')).not.toBeNull()
  expect(within(rows[0]!).getByText('Safari')).toBeInTheDocument()
  expect(within(rows[0]!).getByText('kownip Web · 0.0.0')).toBeInTheDocument()
  expect(rows[1]!.querySelector('[data-brand="generic"]')).not.toBeNull()
  expect(rows[1]!.querySelector('[data-brand="safari"]')).toBeNull()
  // a removed show: the episode is plain text
  expect(rows[2]).toHaveTextContent('S01E03 · In Perpetuity')
  expect(within(rows[2]!).queryByRole('link', { name: /S01E03/ })).toBeNull()
})

test('a filter goes into the request and the pages go forward and back', async () => {
  const asked = stub({
    '/api/v1/admin/insights/history': (u) => json(u.searchParams.get('offset') === '50' ? historyBody([play('z', { user_name: 'Zed' })], 51) : historyBody([play('a')], 51)),
  })
  renderAt('/playback?method=transcode&result=failed&client=Safari&user=u1&library=l1')
  await table()
  const first = asked.filter((u) => u.pathname.endsWith('/history'))[0]!
  expect(first.searchParams.get('play_method')).toBe('transcode')
  expect(first.searchParams.has('mode')).toBe(false)
  expect(first.searchParams.get('failed_start')).toBe('true')
  expect(first.searchParams.get('client_name')).toBe('Safari')
  expect(first.searchParams.get('user_id')).toBe('u1')
  expect(first.searchParams.get('library_id')).toBe('l1')
  expect(first.searchParams.get('offset')).toBe('0')
  expect(screen.getByText('51 sessions')).toBeInTheDocument()
  expect(screen.getByText('Page 1 of 2')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: /Next/ }))
  expect(await screen.findByText('Zed')).toBeInTheDocument()
  expect(screen.getByText('Page 2 of 2')).toBeInTheDocument()
  expect(asked.filter((u) => u.pathname.endsWith('/history')).at(-1)!.searchParams.get('offset')).toBe('50')
  fireEvent.click(screen.getByRole('button', { name: /Previous/ }))
  await waitFor(() => expect(screen.getByText('Page 1 of 2')).toBeInTheDocument())
  expect(await screen.findAllByRole('link', { name: 'Ada' })).toHaveLength(2)
})

test('Reset clears the range and the history filters, and an empty answer says why', async () => {
  stub({ '/api/v1/admin/insights/history': () => json(historyBody([])) })
  renderAt('/playback?range=7d&method=remux')
  expect(await screen.findByText('No session in this range matches the filters.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Reset' }))
  expect(await screen.findByText('No playback session started in this range.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Reset' })).not.toBeInTheDocument()
})

/** Puts the page at phone width: usePhoneLayout asks for PHONE_QUERY. */
const phoneWidth = () => vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === PHONE_QUERY, media: query, addEventListener: () => {}, removeEventListener: () => {} }))

const header = () => screen.getByRole('heading', { level: 1 }).parentElement!
const headerButtons = () => within(header()).getAllByRole('button').map((b) => b.getAttribute('aria-label') ?? b.textContent)

test('the header has labelled buttons on a wide page, and no link to Insights', async () => {
  stub({ '/api/v1/admin/insights/history': () => json(historyBody([play('a')])) })
  renderAt('/playback?range=7d')
  await table()
  expect(headerButtons()).toEqual(['Reset', expect.stringMatching(/^Range: Last 7 days, /), 'Refresh', 'Settings'])
  expect(header()).toHaveTextContent('Last 7 days')
  expect(within(header()).queryByRole('link')).not.toBeInTheDocument()
})

test('on a phone the header has one icon button each for the range, the filters, Refresh and the settings', async () => {
  stub({ '/api/v1/admin/insights/history': () => json(historyBody([play('a')])) })
  phoneWidth()
  renderAt('/playback')
  await screen.findByText('1 session')
  expect(headerButtons()).toEqual([expect.stringMatching(/^Range: Last 30 days, days cut in the .+ time zone$/), 'Filters', 'Refresh', 'Playback settings'])
  expect(header()).toHaveTextContent(/^Playback30d$/)
  expect(within(header()).queryByRole('link')).not.toBeInTheDocument()
})

test('on a phone the Filters button says how many are set, and its sheet resets the view', async () => {
  stub({ '/api/v1/admin/insights/history': () => json(historyBody([play('a')])) })
  phoneWidth()
  renderAt('/playback?range=7d&method=transcode&user=u1')
  await screen.findByText('1 session')
  expect(header()).toHaveTextContent(/^Playback7d2$/)
  fireEvent.click(within(header()).getByRole('button', { name: 'Filters, 2 set' }))
  fireEvent.click(within(await screen.findByRole('dialog', { name: 'Filters' })).getByRole('button', { name: 'Reset range and filters' }))
  expect(await within(header()).findByRole('button', { name: 'Filters' })).toBeInTheDocument()
  expect(header()).toHaveTextContent(/^Playback30d$/)
})

test('on a phone Refresh says that it is busy', async () => {
  let hold = false
  let release = () => {}
  stub({ '/api/v1/admin/insights/history': () => json(historyBody([play('a')])) })
  const answer = fetch
  vi.stubGlobal('fetch', async (url: string) => {
    if (hold && String(url).includes('/insights/history')) await new Promise<void>((done) => { release = done })
    return answer(url)
  })
  phoneWidth()
  renderAt('/playback')
  await screen.findByText('1 session')
  hold = true
  const refresh = within(header()).getByRole('button', { name: 'Refresh' })
  await waitFor(() => expect(refresh).toBeEnabled())
  fireEvent.click(refresh)
  expect(refresh).toHaveAccessibleName('Refreshing…')
  expect(refresh).toHaveAttribute('aria-busy', 'true')
  expect(refresh).toBeDisabled()
  release()
  await waitFor(() => expect(refresh).toHaveAccessibleName('Refresh'))
  expect(refresh).not.toHaveAttribute('aria-busy')
})

test('a history error offers Retry', async () => {
  stub({ '/api/v1/admin/insights/history': () => json({ error: { code: 'internal', message: 'disk gone' } }, 500) })
  renderAt('/playback')
  const alert = await screen.findByRole('alert')
  expect(alert).toHaveTextContent('Could not load the play history')
  expect(within(alert).getByRole('button', { name: 'Retry' })).toBeInTheDocument()
})

const titleBody = (kind: 'movie' | 'series'): S['InsightsTitle'] => ({
  range: range(),
  title: kind === 'movie' ? heat : show,
  summary: { plays: 6, watch_ms: 7_200_000, viewers: 2, completed: 3, completed_pct: 50, direct_pct: 75 },
  series: [{ start: '2026-12-12T00:00:00Z', plays: 2, watch_ms: 1_000_000 }, { start: '2026-12-13T00:00:00Z', plays: 4, watch_ms: 2_000_000 }],
  viewers: [
    { user_id: 'u1', name: 'Ada', plays: 4, watch_ms: 5_400_000, last_seen_at: '2026-12-13T20:00:00Z', furthest_position_ms: 3_600_000, duration_ms: 7_200_000, last_episode: kind === 'series' ? { id: 'e2', season: 1, number: 3, title: 'In Perpetuity' } : null },
    { user_id: 'u2', name: 'Bob', plays: 2, watch_ms: 1_800_000, last_seen_at: '2026-12-10T20:00:00Z', furthest_position_ms: 600_000, duration_ms: 0, last_episode: null },
  ],
  episodes: kind === 'series' ? [{ episode: { id: 'e1', season: 1, number: 2, title: 'Hello, Ms. Cobel' }, plays: 3, watch_ms: 900_000, viewers: 2, completed: 1 }] : [],
})

const personBody = (): S['InsightsPerson'] => ({
  range: range(),
  user: { id: 'u1', name: 'Ada', live: true },
  summary: { plays: 8, watch_ms: 9_000_000, completed: 4, completed_pct: 50, direct_pct: 25, sessions: 9, titles: 3, last_seen_at: '2026-12-13T20:00:00Z' },
  series: [{ start: '2026-12-13T00:00:00Z', plays: 4, watch_ms: 2_000_000 }],
  top_titles: [{ title: heat, plays: 4, watch_ms: 5_400_000, viewers: 1, completed: 2 }],
  clients: [{ name: 'Apple TV', sessions: 6, direct_pct: 100 }, { name: '', sessions: 3, direct_pct: 0 }],
})

test('a title on the history page opens its sheet, and a viewer in it links to their user page', async () => {
  const asked = stub({
    '/api/v1/admin/insights/history': () => json(historyBody([play('a')])),
    '/api/v1/admin/insights/titles/movie/m1': () => json(titleBody('movie')),
  })
  renderAt('/playback?user=u1&range=7d')
  fireEvent.click(within(await table()).getByRole('link', { name: 'Heat (1995)' }))
  const sheet = await screen.findByRole('dialog', { name: 'Heat (1995)' })
  const text = () => sheet.textContent ?? ''
  await within(sheet).findByRole('group', { name: 'Plays' })
  expect(within(within(sheet).getByRole('group', { name: 'Plays' })).getByText('6')).toBeInTheDocument()
  expect(text()).toContain('75% not transcoded')
  expect(text()).toContain('3 of 6 plays')
  expect(text()).toContain('These figures count only the plays of the person chosen in the User filter.')
  expect(text()).toContain('Reached 1 h of 2 h (50%)')
  expect(text()).toContain('Reached 10 min')
  expect(within(sheet).getByRole('link', { name: 'Title page' })).toHaveAttribute('href', '/title/m1')
  const every = within(sheet).getByRole('link', { name: 'Play history' })
  expect(every.getAttribute('href')).toContain('/playback?range=7d&user=u1&title_kind=movie&title_id=m1')
  const call = asked.find((u) => u.pathname === '/api/v1/admin/insights/titles/movie/m1')!
  expect(call.searchParams.get('user_id')).toBe('u1')
  expect(call.searchParams.get('tz')).not.toBeNull()
  // a viewer's name goes to their user page, not to a sheet
  expect(within(sheet).getByRole('link', { name: 'Bob' }).getAttribute('href')).toContain('/users/u2')
})

test('a show sheet lists its episodes and the last episode each person watched', async () => {
  stub({
    '/api/v1/admin/insights/titles': () => json({ range: range(), sort: 'plays', movies: [], shows: [{ title: show, plays: 4, watch_ms: 3_600_000, viewers: 2, completed: 4 }], libraries: [], unfinished: [] }),
    '/api/v1/admin/insights/titles/series/s1': () => json(titleBody('series')),
  })
  renderAt('/insights?tab=titles')
  const shows = await screen.findByRole('list', { name: 'Shows by plays' })
  fireEvent.click(within(shows).getByRole('link', { name: 'Severance' }))
  const sheet = await screen.findByRole('dialog', { name: 'Severance' })
  const episodes = await within(sheet).findByRole('list', { name: 'Episodes of this show that were played' })
  expect(episodes).toHaveTextContent('S01E02 · Hello, Ms. Cobel')
  expect(episodes).toHaveTextContent('3 plays · 15 min · 2 viewers')
  expect(episodes).toHaveTextContent('1 finished')
  expect(sheet.textContent).toContain('Last watched S01E03 · In Perpetuity')
})

test('a person row on the People tab opens the person sheet with their figures, titles and clients', async () => {
  const asked = stub({
    '/api/v1/admin/insights/people': () => json({
      range: range(), summary: { active_users: 1, plays: 8, watch_ms: 9_000_000 }, total: 1,
      users: [{ id: 'u1', name: 'Ada', plays: 8, watch_ms: 9_000_000, direct_pct: 25, completed_pct: 50, last_seen_at: '2026-12-13T20:00:00Z', live: true, top_title: heat }],
    }),
    '/api/v1/admin/insights/people/u1': () => json(personBody()),
    '/api/v1/admin/insights/titles/movie/m1': () => json(titleBody('movie')),
  })
  renderAt('/insights?tab=people&user=u1&library=l1')
  fireEvent.click(within(await screen.findByRole('table', { name: 'People by plays and watch time' })).getByText('Ada'))
  const sheet = await screen.findByRole('dialog', { name: 'Ada' })
  await within(sheet).findByRole('group', { name: 'Watch time' })
  expect(within(within(sheet).getByRole('group', { name: 'Plays' })).getByText('8')).toBeInTheDocument()
  expect(sheet.textContent).toContain('9 sessions · 3 titles')
  expect(sheet.textContent).toContain('Watching now')
  const clients = within(sheet).getByRole('list', { name: 'Clients Ada used' })
  expect(clients).toHaveTextContent('Apple TV')
  expect(clients).toHaveTextContent('Unknown client')
  expect(within(sheet).getByRole('link', { name: 'Play history' }).getAttribute('href')).toContain('/playback?library=l1&user=u1')
  expect(within(sheet).getByRole('link', { name: 'Account' })).toHaveAttribute('href', '/admin/users/u1')
  // the page's User filter does not narrow a person, and the path names the user
  const call = asked.find((u) => u.pathname === '/api/v1/admin/insights/people/u1')!
  expect(call.searchParams.get('user_id')).toBeNull()
  expect(call.searchParams.get('library_id')).toBe('l1')
  // a title in the sheet opens the title sheet
  fireEvent.click(within(within(sheet).getByRole('list', { name: 'Titles Ada watched most' })).getByRole('link', { name: 'Heat (1995)' }))
  expect(await screen.findByRole('dialog', { name: 'Heat (1995)' })).toBeInTheDocument()
})

test('a sheet that cannot load says so and offers Retry', async () => {
  stub({
    '/api/v1/admin/insights/history': () => json(historyBody([play('a')])),
    '/api/v1/admin/insights/titles/movie/m1': () => json({ error: { code: 'not_found', message: 'gone' } }, 404),
  })
  renderAt('/playback?title=movie:m1')
  const sheet = await screen.findByRole('dialog')
  expect(await within(sheet).findByRole('alert')).toHaveTextContent("Could not load this title's figures")
})

test('the model words an episode, a session length, how far a person got, and the History address of a sheet', () => {
  expect(episodeHref({ title: show, episode: { id: 'e1', season: 1, number: 2, title: '' } })).toBe('/title/s1?episode=e1')
  expect(episodeHref({ title: heat, episode: null })).toBeNull()
  expect(episodeHref({ title: null, episode: { id: 'e1', season: 1, number: 2, title: '' } })).toBeNull()
  expect(episodeCode({ season: 1, number: 12 })).toBe('S01E12')
  expect(playedText({ title: heat, episode: null })).toEqual({ name: 'Heat', episode: null })
  expect(sessionMs({ started_at: '2026-12-13T20:00:00Z', last_seen_at: '2026-12-13T20:30:00Z', ended_at: null })).toBe(1_800_000)
  expect(sessionMs({ started_at: '2026-12-13T20:00:00Z', last_seen_at: '2026-12-13T19:00:00Z', ended_at: null })).toBe(0)
  expect(reachedText(3_600_000, 7_200_000)).toBe('Reached 1 h of 2 h (50%)')
  expect(reachedText(600_000, 0)).toBe('Reached 10 min')
  expect(historyHref(new URLSearchParams('tab=people&range=30d&sort=watch&title=movie:m1'), { userId: 'u9' })).toBe('/playback?range=30d&user=u9')
  expect(parseTitleParam('series:s1')).toEqual({ kind: 'series', id: 's1' })
  expect(parseTitleParam('show:s1')).toBeNull()
  expect(parseTitleParam('movie:')).toBeNull()
  expect(parseTitleParam(null)).toBeNull()
})

test('the Method filter offers direct play, direct stream and transcode, and sends the choice as the play method', async () => {
  const asked = stub({ '/api/v1/admin/insights/history': () => json(historyBody([play('a')])) })
  renderAt('/playback')
  await table()
  fireEvent.click(screen.getByRole('button', { name: 'Method: All methods' }))
  expect(await screen.findByRole('menuitemradio', { name: 'Direct play' })).toBeInTheDocument()
  expect(screen.getByRole('menuitemradio', { name: 'Transcode' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Direct stream' }))
  await waitFor(() => expect(asked.filter((u) => u.pathname.endsWith('/history')).at(-1)!.searchParams.get('play_method')).toBe('direct_stream'))
  expect(screen.getByRole('button', { name: 'Method: Direct stream' })).toBeInTheDocument()
})

test('an old History link lands on the Playback page', async () => {
  stub({})
  renderAt('/history?user=u1')
  expect(await screen.findByRole('heading', { name: 'Playback' })).toBeInTheDocument()
})
