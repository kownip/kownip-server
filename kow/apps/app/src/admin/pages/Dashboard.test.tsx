import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  localStorage.clear()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

/** The addresses asked for, in order, with their query strings. */
let asked: string[] = []

function stub(routes: Record<string, () => Response>) {
  asked = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      asked.push(String(url))
      const handler = routes[String(url).split('?')[0] ?? '']
      return handler ? handler() : json({ error: { code: 'not_found', message: 'x' } }, 404)
    }),
  )
}

function renderDashboard() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath('/dashboard')]}>
        <PagesMount />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const library = {
  id: 'l1', name: 'Films', kind: 'movies', storage_type: 'local',
  root_path: '/media/films', scan_interval_s: 0, created_at: '2026-01-01T00:00:00Z',
  last_scan_at: '2026-01-01T00:00:00Z',
}
const shows = { ...library, id: 'l2', name: 'Series', kind: 'shows', root_path: '/media/series' }

const counts = { library_id: 'l1', movies: 12, series: 0, seasons: 0, episodes: 0, files: 14, unprobed: 0, unmatched: 0, size_bytes: 0 }
const showCounts = { library_id: 'l2', movies: 0, series: 3, seasons: 5, episodes: 40, files: 41, unprobed: 0, unmatched: 0, size_bytes: 0 }

const job = {
  id: 'j1', kind: 'scan', key: 'l1', state: 'succeeded', started_at: '2026-01-01T00:00:00Z',
  tasks: { total: 3, done: 3, failed: 0 },
  // a finished job keeps its last progress; the result must win
  progress: { phase: 'cleaning', found: 3, to_probe: 3, probed: 3 },
  result: { found: 3, added: 3, updated: 0, unchanged: 0, restored: 0, removed: 0, purged: 0, failed: [] },
}

const body = (over: Record<string, unknown> = {}) => ({
  generated_at: '2026-01-01T00:00:00Z',
  unavailable: [],
  health: { status: 'ok' },
  server: { version: 'dev', spec_version: '0.6.0', uptime_s: 3700, started_at: '2026-01-01T00:00:00Z' },
  libraries: [library],
  library_counts: [counts],
  jobs: { running: 0, paused: 0, queued: 0, recent: [job] },
  activity: { dropped: 0, recent: [] },
  ...over,
})

const dashboard = (over: Record<string, unknown> = {}) => ({ '/api/v1/admin/dashboard': () => json(body(over)) })

/** A metrics history of `n` buckets, the last ones taken (oldest first) and the rest missed. */
const history = (stepS: number, n: number, taken: Record<string, unknown>[]) => ({
  window_s: stepS * n,
  step_s: stepS,
  samples: Array.from({ length: n }, (_, i) => {
    const s = taken[i - (n - taken.length)]
    return s ? { time: new Date(Date.UTC(2026, 0, 1, 12, 0) - (n - 1 - i) * stepS * 1000).toISOString(), cpu: { process_pct: 1 }, net: { out_bytes_per_s: 0 }, ...s } : null
  }),
})

const range = { from: '2026-01-01T00:00:00Z', to: '2026-01-08T00:00:00Z', tz: 'UTC', bucket: 'day', history_since: '2025-12-01T00:00:00Z' }
const day = (start: string, over: Record<string, unknown> = {}) => ({
  start, movie_plays: 0, episode_plays: 0, movie_watch_ms: 0, episode_watch_ms: 0, direct_plays: 0, direct_stream_plays: 0, transcode_plays: 0,
  direct_watch_ms: 0, direct_stream_watch_ms: 0, transcode_watch_ms: 0, people: 0, ...over,
})
const stat = (id: string, title: string, plays: number, kind = 'movie') => ({ title: { kind, id, title, year: 2000 }, plays, watch_ms: plays * 60_000, viewers: 1, completed: plays })

/** The widget of one figure. */
const tile = (name: string) => screen.getByRole('region', { name })
const region = (name: string | RegExp) => screen.getByRole('region', { name })
const list = (name: string) => screen.getByRole('list', { name })

test('a failed job and failed scan files are attention rows that link to the job', async () => {
  const failed = { ...job, id: 'j2', state: 'failed', error: 'disk gone', progress: undefined, result: undefined }
  const partial = { ...job, id: 'j3', result: { ...job.result, failed: [{ path: '/media/films/a.mkv', message: 'unreadable' }] } }
  stub(dashboard({ jobs: { running: 0, paused: 0, queued: 0, recent: [failed, partial] } }))
  renderDashboard()
  const attention = await screen.findByRole('region', { name: 'Needs attention' })
  expect(within(attention).getByRole('link', { name: /Scan · Films failed: disk gone/ })).toHaveAttribute('href', '/admin/jobs/j2')
  expect(within(attention).getByRole('link', { name: /1 files failed in Scan · Films/ })).toHaveAttribute('href', '/admin/jobs/j3')
  expect(within(tile('Problems')).getByText('1 error · 1 warning')).toBeInTheDocument()
})

test('with nothing wrong there is no Needs attention band and the Problems figure says none', async () => {
  stub(dashboard())
  renderDashboard()
  await screen.findByText('Films')
  expect(screen.queryByRole('region', { name: 'Needs attention' })).not.toBeInTheDocument()
  expect(within(tile('Problems')).getByText('Nothing needs you.')).toBeInTheDocument()
})

test('an unreadable root, an unconfigured provider and a missing section need attention', async () => {
  stub(dashboard({
    unavailable: ['streams'],
    resources: { library_roots: [{ library_id: 'l1', readable: false }] },
    // The chosen metadata server does not use tvdb, so its key is not missing.
    metadata_providers: [{ name: 'tmdb', configured: false, in_use: true }, { name: 'tvdb', configured: false, in_use: false }],
  }))
  renderDashboard()
  const attention = await screen.findByRole('region', { name: 'Needs attention' })
  expect(within(attention).getByRole('link', { name: /root folder of Films cannot be read/ })).toHaveAttribute('href', '/library/l1')
  expect(within(attention).getByRole('link', { name: /Metadata provider TMDB is not configured/ })).toHaveAttribute('href', '/admin/library/settings/metadata')
  expect(within(attention).queryByText(/TVDB/)).not.toBeInTheDocument()
  expect(within(attention).getByText('Active streams could not be read')).toBeInTheDocument()
})

test('the first figures show streams, send speed, people, movies, shows and storage', async () => {
  const sized = { ...counts, size_bytes: 2 * 1024 ** 3 }
  stub({
    ...dashboard({
      libraries: [library, shows],
      library_counts: [sized, showCounts],
      streams: { active: 2, transcodes: 1, items: [] },
    }),
    '/api/v1/admin/metrics': () => json(history(10, 6, [{ net: { out_bytes_per_s: 1_000_000 } }, { net: { out_bytes_per_s: 2_500_000 } }])),
    '/api/v1/admin/insights/people': () => json({ range, summary: { active_users: 4, plays: 9, watch_ms: 1 }, users: [] }),
  })
  renderDashboard()
  await screen.findByText('Films')
  expect(within(tile('Active streams')).getByText('2')).toBeInTheDocument()
  expect(within(tile('Active streams')).getByText('1 transcoding')).toBeInTheDocument()
  await waitFor(() => expect(within(tile('Egress now')).getByText('20 Mbps')).toBeInTheDocument())
  await waitFor(() => expect(within(tile('People')).getByText('4')).toBeInTheDocument())
  expect(within(tile('Total movies')).getByText('12')).toBeInTheDocument()
  expect(within(tile('Total movies')).getByText('14 files')).toBeInTheDocument()
  expect(within(tile('Total shows')).getByText('3')).toBeInTheDocument()
  expect(within(tile('Total shows')).getByText('41 episode files')).toBeInTheDocument()
  expect(within(tile('Storage')).getByText('2.0 GB')).toBeInTheDocument()
  expect(within(tile('Storage')).getByText('in 55 files')).toBeInTheDocument()
})

test('the figures of the server name the build, uptime, database, providers and disk, and one that cannot be read says so', async () => {
  stub(dashboard({
    resources: { data_dir: { free_bytes: 10 * 1024 ** 3, total_bytes: 100 * 1024 ** 3 }, library_roots: [{ library_id: 'l1', readable: true }] },
    metadata_providers: [{ name: 'tmdb', configured: true, in_use: true }],
  }))
  renderDashboard()
  await screen.findByText('Films')
  expect(within(tile('Version')).getByText('dev')).toBeInTheDocument()
  expect(within(tile('Uptime')).getByText('1h 1m')).toBeInTheDocument()
  expect(within(tile('Database')).getByText('OK')).toBeInTheDocument()
  expect(within(tile('Metadata providers')).getByText('1 of 1')).toBeInTheDocument()
  expect(within(tile('Data disk free')).getByText('10.0 GB')).toBeInTheDocument()
  expect(within(tile('Data disk free')).getByRole('meter', { name: 'Data disk in use' })).toHaveAttribute('aria-valuetext', '90.0 GB of 100 GB in use')
  // the send speed has no answer here: its own widget says it, with a way to try again
  expect(await within(tile('Egress now')).findByRole('alert')).toHaveTextContent('Could not load the send speed. Retry')
  cleanup()
  stub(dashboard({ health: { status: 'error' }, unavailable: ['resources', 'streams', 'metadata_providers'] }))
  renderDashboard()
  await screen.findByText('Films')
  expect(within(tile('Database')).getByText('Not answering')).toBeInTheDocument()
  for (const name of ['Data disk free', 'Active streams', 'Metadata providers']) expect(tile(name)).toHaveTextContent('—Could not be read.')
})

test('the figures link to the page with the rest, and share one read of each kind', async () => {
  stub({ ...dashboard(), '/api/v1/admin/metrics': () => json(history(10, 6, [{}])) })
  renderDashboard()
  await screen.findByText('Films')
  const to = { 'Active streams': '/admin/insights', 'Egress now': '/admin/insights?tab=bandwidth', People: '/admin/insights?tab=people', 'Total movies': '/admin/library', 'Metadata providers': '/admin/library/settings/metadata' }
  for (const [name, href] of Object.entries(to)) expect(within(tile(name)).getByRole('link', { name }), name).toHaveAttribute('href', href)
  await waitFor(() => expect(asked.filter((u) => u.startsWith('/api/v1/admin/insights/people'))).not.toHaveLength(0))
  for (const path of ['/api/v1/admin/dashboard', '/api/v1/admin/metrics?window=1m']) expect(asked.filter((u) => u.startsWith(path)), path).toHaveLength(1)
})

test('now playing lists each open stream, and says so when nothing plays', async () => {
  stub(dashboard({
    streams: {
      active: 3, transcodes: 1,
      items: [
        { id: 's1', user: { id: 'u1', name: 'Ada' }, client: { name: 'Web' }, item: { id: 'm1', kind: 'movie', title: 'Heat', year: 1995 }, started_at: '2026-01-01T00:00:00Z', last_seen_at: '2026-01-01T00:00:00Z', idle: false, mode: 'remux', play_method: 'direct_stream', position_ms: 600_000, duration_ms: 1_200_000 },
        { id: 's2', user: { id: 'u2', name: 'Bo' }, item: { id: 'e1', kind: 'episode', title: 'Pilot', series_title: 'Lost', season: 1, episode: 1 }, started_at: '2026-01-01T00:00:00Z', last_seen_at: '2026-01-01T00:00:00Z', idle: true, mode: 'transcode', play_method: 'transcode' },
        { id: 's3', user: { id: 'u3', name: 'Cy' }, item: { id: 'm2', kind: 'movie', title: 'Ran', year: 1985 }, started_at: '2026-01-01T00:00:00Z', last_seen_at: '2026-01-01T00:00:00Z', idle: false, mode: 'transcode', play_method: 'direct_stream' }, // only its audio is converted
      ],
    },
  }))
  renderDashboard()
  const now = await screen.findByRole('region', { name: 'Now playing' })
  expect(within(now).getByText('3 streams open · 1 transcoding')).toBeInTheDocument()
  const streams = within(now).getByRole('list', { name: 'Open streams' })
  expect(within(streams).getByText('Heat (1995)').closest('li')).toHaveTextContent('Ada · WebDirect stream')
  expect(within(streams).getByRole('progressbar', { name: 'Heat (1995) playback position' })).toHaveAttribute('aria-valuenow', '50')
  expect(within(streams).getByText('Ran (1985)').closest('li')).toHaveTextContent('Direct stream')
  expect(within(streams).getByText('Lost S1E1').closest('li')).toHaveTextContent('Idle')
})

test('now playing with no stream says nothing is playing', async () => {
  stub(dashboard({ streams: { active: 0, transcodes: 0, items: [] } }))
  renderDashboard()
  const now = await screen.findByRole('region', { name: 'Now playing' })
  expect(within(now).getByText('Nothing playing right now')).toBeInTheDocument()
  expect(within(now).getByText(/^Each open stream shows here/)).toBeInTheDocument() // in the section, under its title
  expect(within(now).getByRole('link', { name: /Insights/ })).toHaveAttribute('href', '/admin/insights')
})

test('playback activity over 24 hours reads the metrics history and names the peak; 7d reads the insights', async () => {
  stub({
    ...dashboard(),
    '/api/v1/admin/metrics': () => json(history(60, 1440, [{ streams: 1, transcodes: 0 }, { streams: 3, transcodes: 1 }, { streams: 2, transcodes: 0 }])),
    '/api/v1/admin/insights/playback': () => json({
      range, summary: { plays: 5, movie_plays: 3, episode_plays: 2, watch_ms: 1, completed: 1, peak_streams: 1, peak_at: null },
      series: [day('2026-01-01T00:00:00Z', { direct_plays: 3, direct_stream_plays: 1, transcode_plays: 2 })], hours: Array(168).fill(0), peaks: [],
    }),
  })
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Playback activity · last 24 h' })
  expect(await within(widget).findByText('Peak 3 streams open')).toBeInTheDocument()
  expect(within(widget).getByRole('link', { name: /Insights/ })).toHaveAttribute('href', '/admin/insights')
  expect(asked.some((u) => u.startsWith('/api/v1/admin/metrics?') && u.includes('window=24h') && u.includes('step=1m'))).toBe(true)
  fireEvent.click(within(widget).getByRole('button', { name: '7d' }))
  const week = await screen.findByRole('region', { name: 'Playback activity · last 7 d' })
  expect(await within(week).findByText('5 plays')).toBeInTheDocument()
  expect(asked.some((u) => u.startsWith('/api/v1/admin/insights/playback?'))).toBe(true)
  expect(within(week).getByRole('button', { name: '7d' })).toHaveAttribute('aria-pressed', 'true')
  // the plays are split in three: direct play, direct stream and transcode
  expect(within(week).getByRole('figure', { name: 'Plays per day, direct play, direct stream and transcode' })).toBeInTheDocument()
  expect(within(week).getAllByText('Direct stream').length).toBeGreaterThan(0)
})

test('egress over 24 hours shows the total sent and the peak, and 30d reads the daily bandwidth', async () => {
  stub({
    ...dashboard(),
    '/api/v1/admin/metrics': () => json(history(60, 1440, [{ net: { out_bytes_per_s: 1_000_000 } }, { net: { out_bytes_per_s: 2_000_000 } }])),
    '/api/v1/admin/insights/bandwidth': () => json({
      range, summary: { bytes: 5 * 1024 ** 3, daily_avg_bytes: 1, peak_bytes_per_s: 12_500_000, peak_day: '2026-01-02' },
      // the server did not run on Jan 3
      days: [
        { day: '2026-01-02', peak_streams: 1, peak_transcodes: 0, peak_bytes_per_s: 12_500_000, bytes: 5 * 1024 ** 3 },
        { day: '2026-01-04', peak_streams: 0, peak_transcodes: 0, peak_bytes_per_s: 0, bytes: 0 },
      ],
      users: [],
    }),
  })
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Egress · last 24 h' })
  // two buckets of a minute: 3 MB/s x 60 s = 172 MB; the fastest bucket is 2 MB/s = 16 Mbps
  expect(await within(widget).findByText(/Total 172 MB/)).toHaveTextContent('Peak 16 Mbps')
  fireEvent.click(within(widget).getByRole('button', { name: '30d' }))
  const month = await screen.findByRole('region', { name: 'Egress · last 30 d' })
  expect(await within(month).findByText(/Total 5\.0 GB/)).toHaveTextContent('Peak 100 Mbps')
  expect(within(month).getByRole('link', { name: /Insights/ })).toHaveAttribute('href', '/admin/insights?tab=bandwidth')
  expect(within(within(month).getByRole('table')).getAllByRole('row').slice(1).map((row) => row.textContent)).toEqual(['Fri, Jan 2, 2026100 Mbps', 'Sat, Jan 3, 2026No record', 'Sun, Jan 4, 20260 Mbps'])
})

test('top titles merges movies and shows by plays, and a new range asks the insights again', async () => {
  stub({
    ...dashboard(),
    '/api/v1/admin/insights/titles': () => json({
      range, sort: 'plays', libraries: [], unfinished: [],
      movies: [stat('m1', 'Heat', 2)], shows: [stat('s1', 'Lost', 5, 'series')],
    }),
  })
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Top titles · last 7 d' })
  const rows = await within(widget).findByRole('list', { name: 'Top titles by plays, last 7 d' })
  const items = within(rows).getAllByRole('listitem')
  expect(items[0]).toHaveTextContent('Lost (2000)')
  expect(items[0]).toHaveTextContent('5 plays')
  expect(items[1]).toHaveTextContent('Heat (2000)')
  const before = asked.filter((u) => u.startsWith('/api/v1/admin/insights/titles')).length
  fireEvent.click(within(widget).getByRole('button', { name: 'All' }))
  expect(await screen.findByRole('region', { name: 'Top titles · all time' })).toBeInTheDocument()
  await waitFor(() => expect(asked.filter((u) => u.startsWith('/api/v1/admin/insights/titles')).length).toBe(before + 1))
})

test('most active people ranks by watch time with plays and time', async () => {
  const user = (id: string, name: string, plays: number, watch: number) => ({
    id, name, plays, watch_ms: watch, direct_pct: 100, completed_pct: 0, last_seen_at: '2026-01-01T00:00:00Z', live: false, top_title: null,
  })
  stub({
    ...dashboard(),
    '/api/v1/admin/insights/people': () => json({ range, summary: { active_users: 2, plays: 4, watch_ms: 1 }, users: [user('u1', 'Ada', 3, 180_000), user('u2', 'Bo', 1, 60_000)] }),
  })
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Most active people · last 7 d' })
  const rows = await within(widget).findByRole('list', { name: 'People by watch time, last 7 d' })
  expect(within(rows).getAllByRole('listitem')[0]).toHaveTextContent('Ada')
  expect(within(rows).getAllByRole('listitem')[0]).toHaveTextContent('3 plays · 3 min')
})

test('a chart that cannot load shows its own error and the rest of the page stays', async () => {
  stub({ ...dashboard(), '/api/v1/admin/metrics': () => json({ error: { code: 'internal', message: 'boom' } }, 500) })
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Playback activity · last 24 h' })
  expect(await within(widget).findByRole('alert')).toHaveTextContent('Could not load the playback activity')
  expect(screen.getByRole('region', { name: 'Libraries' })).toBeInTheDocument()
})

test('libraries show counts, size and what is left to probe or match, with thousands separators', async () => {
  const big = { ...counts, movies: 12345, files: 123456, unprobed: 1200, unmatched: 3400, size_bytes: 3 * 1024 ** 3 }
  stub(dashboard({ library_counts: [big] }))
  renderDashboard()
  const libs = await screen.findByRole('region', { name: 'Libraries' })
  expect(within(libs).getByText('12,345 movies · 123,456 files')).toBeInTheDocument()
  expect(within(libs).getByText('1,200 not probed')).toBeInTheDocument()
  expect(within(libs).getByText('3.0 GB')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: /1,200 not probed in Films/ })).toBeInTheDocument()
})

test('libraries unavailable shows an error in the widget and in attention, and the jobs still render', async () => {
  const b = body({ unavailable: ['libraries', 'library_counts'] })
  delete (b as Record<string, unknown>).libraries
  delete (b as Record<string, unknown>).library_counts
  stub({ '/api/v1/admin/dashboard': () => json(b) })
  renderDashboard()
  const libs = await screen.findByRole('region', { name: 'Libraries' })
  expect(await within(libs).findByRole('alert')).toHaveTextContent('Libraries could not be loaded.')
  expect(within(region('Needs attention')).getByText('The library list could not be loaded')).toBeInTheDocument()
  // without the library list a job keeps its id rather than claiming its library was removed
  expect(within(list('Recent jobs')).getByRole('link', { name: 'Scan · l1' })).toBeInTheDocument()
})

test('users lists the accounts, the most recently seen first', async () => {
  const user = (id: string, name: string, seen: string | null, admin = false) => ({
    id, username: name, display_name: '', is_admin: admin, disabled: false, created_at: '', updated_at: '', email: null, email_verified: false,
    last_seen_at: seen, library_ids: [], permissions: [],
  })
  stub({
    ...dashboard(),
    '/api/v1/admin/users': () => json({ items: [user('u1', 'old', '2025-01-01T00:00:00Z'), user('u2', 'new', '2026-01-01T00:00:00Z', true), user('u3', 'never', null)] }),
  })
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Users' })
  const rows = await within(widget).findByRole('list', { name: 'Users, most recently seen first' })
  const items = within(rows).getAllByRole('listitem')
  expect(items[0]).toHaveTextContent('new')
  expect(items[0]).toHaveTextContent('Administrator')
  expect(within(items[0]!).getByRole('link', { name: 'new' })).toHaveAttribute('href', '/admin/users/u2')
  expect(items[2]).toHaveTextContent('Never signed in')
  expect(within(widget).getByText('3 accounts · 1 administrator')).toBeInTheDocument()
})

test('recent activity names who watched which title and how far, and shows a running job with its bar', async () => {
  const running = {
    ...job, id: 'j9', state: 'running', result: undefined,
    tasks: { total: 4, done: 2, failed: 0 },
    progress: { phase: 'probing', found: 10, to_probe: 4, probed: 2 },
  }
  stub(dashboard({
    jobs: { running: 1, paused: 0, queued: 0, recent: [running, job] },
    watching: {
      items: [
        { user: { id: 'u1', name: 'Ada' }, item: { id: 'e1', kind: 'episode', title: 'Pilot', series_title: 'Lost', season: 1, episode: 1 }, position_ms: 600_000, duration_ms: 2_400_000, watched: false, updated_at: '2026-01-01T00:00:00Z' },
        { user: { id: 'u2', name: 'Bo' }, item: { id: 'm1', kind: 'movie', title: 'Heat', year: 1995 }, position_ms: 0, watched: true, updated_at: '2026-01-01T00:00:00Z' },
      ],
    },
  }))
  renderDashboard()
  const widget = await screen.findByRole('region', { name: 'Recent activity' })
  const watched = within(widget).getByRole('list', { name: 'Recently watched' })
  expect(within(watched).getByText('Lost S1E1 · Pilot').closest('li')).toHaveTextContent('Watched to 10:00')
  expect(within(watched).getByText('Lost S1E1 · Pilot').closest('li')).toHaveTextContent('Ada')
  expect(within(watched).getByText('Heat (1995)').closest('li')).toHaveTextContent('Finished')
  const jobs = within(widget).getByRole('list', { name: 'Recent jobs' })
  expect(within(jobs).getAllByRole('link', { name: 'Scan · Films' })[0]).toHaveAttribute('href', '/admin/jobs/j9')
  expect(within(jobs).getByRole('progressbar', { name: 'Scan · Films progress' })).toHaveAttribute('aria-valuenow', '50')
})

test('an unreachable moss shows one error', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => { throw new TypeError('network') }))
  renderDashboard()
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not load the dashboard')
})

test('when the dashboard cannot load, Retry reads it again, and nothing can be edited until then', async () => {
  let fails = true
  stub({ '/api/v1/admin/dashboard': () => (fails ? json({ error: { message: 'boom' } }, 500) : json(body())) })
  renderDashboard()
  const alert = await screen.findByRole('alert')
  expect(alert).toHaveTextContent('Could not load the dashboard')
  expect(screen.getByRole('button', { name: 'Edit' })).toBeDisabled()
  fails = false
  fireEvent.click(within(alert).getByRole('button', { name: 'Retry' }))
  expect(await screen.findByText('Films')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Edit' })).toBeEnabled()
})

const libraryInsights = {
  range,
  summary: { titles_played: 1, added: 2, added_played: 1, median_first_play_ms: null, never_started: 0 },
  added: [], coverage: [{ id: 'l1', name: 'Films', titles: 4, played: 1 }], unplayed: [],
  first_play: [{ name: 'day', count: 1 }, { name: 'week', count: 0 }, { name: 'month', count: 0 }, { name: 'longer', count: 0 }, { name: 'never', count: 1 }],
  genres: [{ name: 'Drama', count: 7 }],
  ratings: [{ name: 'TV-MA', count: 5 }],
  decades: [{ name: '1990s', count: 3 }],
}

const LAYOUT_KEY = 'kow.admin.dashboard.layout'
const PINS_KEY = 'kow.admin.dashboard.pins'
interface Saved { id: string; size: string; option?: string }
const saveLayout = (widgets: Saved[]) => localStorage.setItem(LAYOUT_KEY, JSON.stringify(widgets))
const savedLayout = () => JSON.parse(localStorage.getItem(LAYOUT_KEY) ?? 'null') as Saved[] | null

const server = (acquisition: boolean, attributions: string[] = []) => ({ '/api/v1/server': () => json({ name: 'kownip', acquisition, attributions }) })
/** The widgets in edit mode, in order: the groups of their controls. */
const order = () => within(list('Widgets')).getAllByRole('button', { name: /^Move (?!earlier|later)/ }).map((b) => b.getAttribute('aria-label')!.replace('Move ', ''))
const button = (name: string | RegExp) => screen.getByRole('button', { name })
const startEdit = async () => {
  const edit = await screen.findByRole('button', { name: 'Edit' })
  await waitFor(() => expect(edit).toBeEnabled())
  fireEvent.click(edit)
}
const THREE: Saved[] = [{ id: 'users', size: 'large' }, { id: 'issues', size: 'small' }, { id: 'libraries', size: 'large' }]

test('with no saved layout the dashboard has its first widgets, and reads nothing for the others', async () => {
  stub({ ...dashboard(), ...server(false) })
  renderDashboard()
  await startEdit()
  expect(order()).toEqual([
    'Active streams', 'Egress now', 'People', 'Problems', 'Total movies', 'Total shows', 'Storage', 'Data disk free', 'Uptime', 'Database', 'Metadata providers', 'Version',
    'Now playing', 'Playback activity, last 24 h', 'Egress, last 24 h', 'Top titles, last 7 d', 'Most active people, last 7 d',
    'Libraries', 'Users', 'Recent activity',
  ])
  for (const path of ['/api/v1/admin/insights/library', '/api/v1/admin/queue', '/api/v1/admin/schedules', '/api/v1/admin/logs']) {
    expect(asked.some((u) => u.startsWith(path)), path).toBe(false)
  }
  expect(savedLayout()).toBeNull()
})

test('cards pinned from Insights before are widgets at the end, and the first save moves them over', async () => {
  localStorage.setItem(PINS_KEY, JSON.stringify(['ratings', 'viewing-time', 'not-a-card']))
  stub({
    ...dashboard(),
    '/api/v1/admin/insights/library': () => json(libraryInsights),
    '/api/v1/admin/insights/playback': () => json({
      range, summary: {}, series: [], hours: [], peaks: [],
      by_hour: Array.from({ length: 24 }, (_, i) => (i === 20 ? 4 : 0)), by_weekday: [4, 0, 0, 0, 0, 0, 0],
    }),
  })
  renderDashboard()
  const ratings = await screen.findByRole('region', { name: 'Plays by content rating · last 30 d' })
  expect(await within(ratings).findByRole('list', { name: 'Plays by content rating' })).toHaveTextContent('TV-MA5 plays')
  expect(await within(region('Viewing time · last 30 d')).findByRole('figure', { name: 'Plays by hour of the day' })).toBeInTheDocument()
  await startEdit()
  expect(order().slice(-3)).toEqual(['Recent activity', 'Plays by content rating', 'Viewing time'])
  fireEvent.click(button('Done'))
  expect(savedLayout()?.slice(-2)).toEqual([{ id: 'ratings', size: 'large' }, { id: 'viewing-time', size: 'large' }])
  expect(localStorage.getItem(PINS_KEY)).toBeNull()
  // removed after that, it does not come back
  await startEdit()
  fireEvent.click(button('Remove Plays by content rating'))
  fireEvent.click(button('Done'))
  expect(screen.queryByRole('region', { name: /^Plays by content rating/ })).not.toBeInTheDocument()
})

test('a widget that cannot load shows its own error and the rest of the page stays', async () => {
  saveLayout([{ id: 'genres', size: 'large' }, { id: 'issues', size: 'small' }, { id: 'libraries', size: 'large' }])
  stub({
    ...dashboard(),
    '/api/v1/admin/insights/library': () => json({ error: { code: 'internal', message: 'x' } }, 500),
  })
  renderDashboard()
  const genres = await screen.findByRole('region', { name: 'Plays by genre · last 30 d' })
  expect(await within(genres).findByRole('alert')).toHaveTextContent('Could not load the plays by genre card')
  const issues = region('Open issues')
  expect(await within(issues).findByRole('alert')).toHaveTextContent('Could not load the issues')
  expect(within(issues).getByRole('button', { name: 'Retry' })).toBeInTheDocument()
  expect(region(/^Libraries/)).toBeInTheDocument()
})

test('Remove takes a widget away, the focus goes to the next one, and Done saves', async () => {
  saveLayout(THREE)
  stub(dashboard())
  renderDashboard()
  await startEdit()
  expect(order()).toEqual(['Users', 'Open issues', 'Libraries'])
  fireEvent.click(button('Remove Open issues'))
  expect(order()).toEqual(['Users', 'Libraries'])
  expect(button('Remove Libraries')).toHaveFocus()
  expect(screen.getByText('Open issues removed.')).toBeInTheDocument()
  // nothing is saved before Done
  expect(savedLayout()).toEqual(THREE)
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([THREE[0], THREE[2]])
  expect(button('Edit')).toHaveFocus()
  expect(screen.queryByRole('region', { name: 'Open issues' })).not.toBeInTheDocument()
})

/** Opens a menu of a widget by the name of its button, and gives the names of its choices. */
const choices = (name: string | RegExp) => {
  fireEvent.click(button(name))
  return screen.getAllByRole('menuitemradio').map((i) => i.textContent)
}

test('the size button changes the widget at once, offers only the sizes it has and marks the one it is', async () => {
  saveLayout([...THREE, { id: 'uptime', size: 'small' }])
  stub(dashboard())
  renderDashboard()
  await startEdit()
  expect(choices('Size of Open issues: 1 × 1')).toEqual(['1 × 1', '2 × 1', '1 × 2', '2 × 2'])
  expect(screen.getByRole('menuitemradio', { name: '1 × 1' })).toBeChecked()
  fireEvent.click(screen.getByRole('menuitemradio', { name: '1 × 2' }))
  expect(screen.getByText('Open issues is now 1 × 2.')).toBeInTheDocument()
  expect(button('Size of Open issues: 1 × 2')).toBeInTheDocument()
  expect(choices('Size of Users: 2 × 2')).toEqual(['1 × 1', '2 × 2'])
  fireEvent.click(screen.getByRole('menuitemradio', { name: '1 × 1' }))
  // a widget with one size has no size button and no corner
  expect(screen.queryByRole('button', { name: /^Size of Uptime/ })).not.toBeInTheDocument()
  expect(document.querySelector('[data-key="uptime"] .dash-edit-corner')).toBeNull()
  expect(document.querySelector('[data-key="users"] .dash-edit-corner')).not.toBeNull()
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([{ id: 'users', size: 'small' }, { id: 'issues', size: 'tall' }, THREE[2], { id: 'uptime', size: 'small' }])
})

test('the range of a widget is in its menu in edit mode, and belongs to the layout that Done saves', async () => {
  saveLayout([{ id: 'egress', size: 'large' }])
  stub(dashboard())
  renderDashboard()
  await startEdit()
  expect(choices('More for Egress, last 24 h')).toEqual(['1h', '24h', '7d', '30d'])
  fireEvent.click(screen.getByRole('menuitemradio', { name: '7d' }))
  expect(screen.getByText('Egress shows the last 7 d.')).toBeInTheDocument()
  expect(savedLayout()).toEqual([{ id: 'egress', size: 'large' }])
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([{ id: 'egress', size: 'large', option: '7d' }])
})

test('the arrow keys on the grip and the menu move a widget, and the new place is said', async () => {
  saveLayout(THREE)
  stub(dashboard())
  renderDashboard()
  await startEdit()
  const grip = button('Move Libraries')
  grip.focus()
  fireEvent.keyDown(grip, { key: 'ArrowLeft' })
  expect(order()).toEqual(['Users', 'Libraries', 'Open issues'])
  expect(screen.getByText('Libraries is at place 2 of 3.')).toBeInTheDocument()
  expect(button('Move Libraries')).toHaveFocus()
  fireEvent.keyDown(button('Move Libraries'), { key: 'Home' })
  expect(order()).toEqual(['Libraries', 'Users', 'Open issues'])
  // at the start it stays, and says where it is
  fireEvent.keyDown(button('Move Libraries'), { key: 'ArrowUp' })
  expect(order()).toEqual(['Libraries', 'Users', 'Open issues'])
  expect(screen.getByText('Libraries is at place 1 of 3.')).toBeInTheDocument()
  fireEvent.click(button('More for Libraries'))
  expect(screen.getByRole('menuitem', { name: 'Move earlier' })).toBeDisabled()
  fireEvent.click(screen.getByRole('menuitem', { name: 'Move later' }))
  expect(order()).toEqual(['Users', 'Libraries', 'Open issues'])
  fireEvent.click(button('Done'))
  expect(savedLayout()?.map((w) => w.id)).toEqual(['users', 'libraries', 'issues'])
})

/** Chooses an entry of the "..." menu of the edit bar. */
const fromMenu = (name: string) => {
  fireEvent.click(button('More for the layout'))
  fireEvent.click(screen.getByRole('menuitem', { name }))
}

test('Cancel puts the dashboard back as it was', async () => {
  saveLayout(THREE)
  stub(dashboard())
  renderDashboard()
  await startEdit()
  fireEvent.click(button('Remove Users'))
  fireEvent.keyDown(button('Move Libraries'), { key: 'ArrowLeft' })
  fireEvent.click(button('Cancel'))
  expect(savedLayout()).toEqual(THREE)
  expect(region('Users')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Remove Users' })).not.toBeInTheDocument()
  await startEdit()
  expect(order()).toEqual(['Users', 'Open issues', 'Libraries'])
})

test('the widgets wiggle in edit mode only, and pause while a widget is held or a dialog is open', async () => {
  // Every cell is on the screen.
  vi.stubGlobal('IntersectionObserver', class {
    heard: IntersectionObserverCallback
    constructor(heard: IntersectionObserverCallback) { this.heard = heard }
    observe(target: Element) { this.heard([{ target, isIntersecting: true } as IntersectionObserverEntry], this as never) }
    disconnect() {}
  })
  saveLayout(THREE)
  stub(dashboard())
  renderDashboard()
  const moving = () => document.querySelectorAll('[data-wiggle]').length
  await startEdit()
  expect(moving()).toBe(3)
  const pointer = { pointerId: 1, isPrimary: true, button: 0, pointerType: 'mouse' }
  fireEvent.pointerDown(button('Move Users'), pointer)
  expect(moving()).toBe(0)
  fireEvent.pointerUp(window, pointer)
  await waitFor(() => expect(moving()).toBe(3))
  fromMenu('Share this layout')
  expect(moving()).toBe(0)
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Done' }))
  await waitFor(() => expect(moving()).toBe(3))
  fireEvent.click(button('Done'))
  expect(moving()).toBe(0)
})

test('Reset to default brings the first widgets back, and Done saves them', async () => {
  saveLayout(THREE)
  stub(dashboard())
  renderDashboard()
  await startEdit()
  fromMenu('Reset to default')
  expect(order()).toHaveLength(20)
  expect(savedLayout()).toEqual(THREE)
  fireEvent.click(button('Done'))
  expect(savedLayout()?.map((w) => w.id)).toEqual([
    'streams', 'egress-now', 'people', 'problems', 'movies', 'shows', 'storage', 'disk', 'uptime', 'database', 'providers', 'version', 'now-playing', 'playback', 'egress', 'top-titles', 'top-people', 'libraries', 'users', 'recent',
  ])
})

test('a shared layout opens in edit mode and is not saved: Cancel brings the own one back, Done keeps the new one', async () => {
  saveLayout(THREE)
  stub({ ...dashboard(), ...server(false) })
  renderDashboard()
  await startEdit()
  fromMenu('Share this layout')
  const share = screen.getByRole('dialog', { name: 'Share this layout' })
  expect(share).toHaveTextContent('nothing about you, your server or your libraries')
  expect(JSON.parse(within(share).getByRole<HTMLTextAreaElement>('textbox', { name: 'File as JSON' }).value)).toEqual({ kownip: 'dashboard-layout', version: 1, widgets: THREE })
  fireEvent.click(within(share).getByRole('button', { name: 'Done' }))

  const theirs = { kownip: 'dashboard-layout', version: 1, widgets: [{ id: 'uptime', size: 'small' }, { id: 'egress', size: 'wide', range: '7d' }, { id: 'downloads', size: 'medium' }, { id: 'moon', size: 'small' }] }
  const open = () => {
    fromMenu('Use a shared layout')
    const dialog = screen.getByRole('dialog', { name: 'Use a shared layout' })
    fireEvent.change(within(dialog).getByRole('textbox'), { target: { value: 'hello' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Continue' }))
    expect(within(dialog).getByRole('alert')).toHaveTextContent('This is not a Dashboard layout from kownip.')
    fireEvent.change(within(dialog).getByRole('textbox'), { target: { value: JSON.stringify(theirs) } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Continue' }))
  }
  open()
  // what it looks like, what was left out, and what stays out of sight on this server
  const look = screen.getByRole('dialog', { name: 'Use a shared layout' })
  expect(within(within(look).getByRole('list', { name: 'The layout' })).getAllByRole('listitem').map((li) => li.textContent)).toEqual(['Uptime, 1 × 1', 'Egress, last 7 d, Full row'])
  expect(within(look).getByRole('list', { name: 'What is different here' })).toHaveTextContent('1 widget is left out: this version of kownip does not know it.')
  expect(look).toHaveTextContent('1 widget for requests or downloads stays hidden')
  expect(order()).toEqual(['Users', 'Open issues', 'Libraries'])
  fireEvent.click(within(look).getByRole('button', { name: 'Use this layout' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
  expect(order()).toEqual(['Uptime', 'Egress, last 7 d'])
  expect(savedLayout()).toEqual(THREE)
  fireEvent.click(button('Cancel'))
  expect(savedLayout()).toEqual(THREE)
  expect(region('Users')).toBeInTheDocument()

  await startEdit()
  open()
  fireEvent.click(button('Use this layout'))
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([{ id: 'uptime', size: 'small' }, { id: 'egress', size: 'wide', option: '7d' }, { id: 'downloads', size: 'medium' }])
})

test('Add widget: choose a widget, choose its size, and it is at the end with the focus on it', async () => {
  saveLayout(THREE)
  stub({ ...dashboard(), ...server(false) })
  renderDashboard()
  await startEdit()
  fireEvent.click(button('Add widget'))
  let gallery = await screen.findByRole('dialog', { name: 'Add widget' })
  // one that is on the page and has no choice of its own
  const users = within(gallery).getByRole('button', { name: /^Users/ })
  expect(users).toHaveAttribute('aria-disabled', 'true')
  expect(users).toHaveTextContent('On the Dashboard')
  fireEvent.click(users)
  expect(screen.getByRole('dialog', { name: 'Add widget' })).toBeInTheDocument()
  // acquisition is off: its widgets are not offered
  expect(within(gallery).queryByRole('button', { name: /^Downloads/ })).not.toBeInTheDocument()

  const before = asked.length
  fireEvent.click(within(gallery).getByRole('button', { name: /^Scheduled/ }))
  gallery = screen.getByRole('dialog', { name: 'Scheduled' })
  const sizes = within(gallery).getByRole('region', { name: 'Sizes of Scheduled' })
  const pages = within(sizes).getAllByRole('listitem')
  expect(pages.map((p) => p.getAttribute('aria-label'))).toEqual(['Size 1 of 3, 1 × 1', 'Size 2 of 3, 2 × 1', 'Size 3 of 3, 2 × 2'])
  expect(within(sizes).getByRole('list', { name: 'Sizes' })).toHaveFocus()
  // it starts on the size it has by default; a preview reads nothing from the server
  expect(within(sizes).getByRole('button', { name: 'Size 2 of 3, 2 × 1' })).toHaveAttribute('aria-current', 'true')
  expect(asked.slice(before).some((u) => u.includes('schedules'))).toBe(false)
  fireEvent.click(within(sizes).getByRole('button', { name: 'Next size' }))
  expect(within(sizes).getByRole('button', { name: 'Size 3 of 3, 2 × 2' })).toHaveAttribute('aria-current', 'true')
  expect(within(sizes).getByRole('button', { name: 'Next size' })).toHaveAttribute('aria-disabled', 'true')
  fireEvent.click(within(gallery).getByRole('button', { name: 'Add widget' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
  expect(order()).toEqual(['Users', 'Open issues', 'Libraries', 'Scheduled'])
  expect(screen.getByText('Scheduled added, 2 × 2.')).toBeInTheDocument()
  await waitFor(() => expect(button('Move Scheduled')).toHaveFocus())
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([...THREE, { id: 'scheduled', size: 'large' }])
})

test('the gallery goes back one step, finds widgets by their words, and adds a second one only where there is a range', async () => {
  saveLayout([{ id: 'egress', size: 'medium' }])
  stub({ ...dashboard(), ...server(false) })
  renderDashboard()
  await startEdit()
  fireEvent.click(button('Add widget'))
  const gallery = await screen.findByRole('dialog', { name: 'Add widget' })
  fireEvent.click(within(gallery).getByRole('button', { name: /^Viewing time/ }))
  fireEvent.keyDown(within(screen.getByRole('dialog', { name: 'Viewing time' })).getByRole('list', { name: 'Sizes' }), { key: 'Escape' })
  // back on the card it came from
  const list = await screen.findByRole('dialog', { name: 'Add widget' })
  expect(within(list).getByRole('button', { name: /^Viewing time/ })).toHaveFocus()
  fireEvent.change(within(list).getByRole('searchbox', { name: 'Search widgets' }), { target: { value: 'content rating' } })
  expect(within(list).getAllByRole('listitem')).toHaveLength(1)
  expect(within(list).getByRole('status')).toHaveTextContent('1 widget')
  fireEvent.change(within(list).getByRole('searchbox', { name: 'Search widgets' }), { target: { value: 'zebra' } })
  expect(within(list).getByText('No widget matches “zebra”.')).toBeInTheDocument()
  fireEvent.change(within(list).getByRole('searchbox', { name: 'Search widgets' }), { target: { value: '' } })
  fireEvent.click(within(list).getByRole('button', { name: /^Egress(?! now)/ }))
  fireEvent.click(within(screen.getByRole('dialog', { name: 'Egress' })).getByRole('button', { name: 'Add widget' }))
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([{ id: 'egress', size: 'medium' }, { id: 'egress', size: 'large', option: '1h' }])
})

test('a widget with one size has nothing to slide', async () => {
  saveLayout([])
  stub(dashboard())
  renderDashboard()
  await startEdit()
  fireEvent.click(button('Add widget'))
  fireEvent.click(within(await screen.findByRole('dialog', { name: 'Add widget' })).getByRole('button', { name: /^Uptime/ }))
  const sizes = within(screen.getByRole('dialog', { name: 'Uptime' })).getByRole('region', { name: 'Sizes of Uptime' })
  expect(within(sizes).getAllByRole('listitem')).toHaveLength(1)
  expect(within(sizes).queryByRole('button', { name: /size/i })).not.toBeInTheDocument()
})

test('a range picked in a widget is saved with that widget at once', async () => {
  saveLayout([{ id: 'egress', size: 'large' }, { id: 'egress', size: 'large', option: '1h' }])
  stub({ ...dashboard(), '/api/v1/admin/metrics': () => json(history(60, 1440, [{ net: { out_bytes_per_s: 1 } }])) })
  renderDashboard()
  const second = await screen.findByRole('region', { name: 'Egress · last hour' })
  fireEvent.click(within(second).getByRole('button', { name: '30d' }))
  expect(await screen.findByRole('region', { name: 'Egress · last 30 d' })).toBeInTheDocument()
  expect(region('Egress · last 24 h')).toBeInTheDocument()
  expect(savedLayout()).toEqual([{ id: 'egress', size: 'large' }, { id: 'egress', size: 'large', option: '30d' }])
})

test('a widget this version does not know is not shown, and stays in the saved layout', async () => {
  const other = { id: 'from-the-future', size: 'huge' }
  saveLayout([THREE[0]!, other, THREE[2]!])
  stub(dashboard())
  renderDashboard()
  await startEdit()
  expect(order()).toEqual(['Users', 'Libraries'])
  fireEvent.keyDown(button('Move Libraries'), { key: 'ArrowLeft' })
  fireEvent.click(button('Done'))
  expect(savedLayout()).toEqual([THREE[2], other, THREE[0]])
})

test('widgets of requests and downloads show only while kownip finds new media', async () => {
  saveLayout([{ id: 'downloads', size: 'small' }, THREE[2]!])
  stub({ ...dashboard(), ...server(false) })
  renderDashboard()
  await screen.findByRole('region', { name: 'Libraries' })
  expect(screen.queryByRole('region', { name: 'Downloads' })).not.toBeInTheDocument()
  cleanup()
  stub({ ...dashboard(), ...server(true) })
  renderDashboard()
  expect(await screen.findByRole('region', { name: 'Downloads' })).toBeInTheDocument()
})

test('with every widget removed the problems and the licence lines stay, and the page says how to add one', async () => {
  saveLayout([])
  const failed = { ...job, id: 'j2', state: 'failed', error: 'disk gone', progress: undefined, result: undefined }
  stub({ ...dashboard({ jobs: { running: 0, paused: 0, queued: 0, recent: [failed] } }), ...server(false, ['Intro data from IntroDB.']) })
  renderDashboard()
  expect(await screen.findByRole('region', { name: 'Needs attention' })).toHaveTextContent('disk gone')
  expect(screen.getByText(/There are no widgets/)).toHaveTextContent('Select Edit')
  expect(await within(await screen.findByRole('list', { name: 'Data licences' })).findByText('Intro data from IntroDB.')).toBeInTheDocument()
  await startEdit()
  expect(button('Add widget')).toBeInTheDocument()
})

test('Scheduled shows the next runs, the soonest first, and Small only the first one', async () => {
  const at = (minutes: number) => new Date(Date.now() + minutes * 60_000).toISOString()
  const schedule = (id: string, label: string, next: string | null) => ({ id, label, scope: 'server', schedule: '6h0m0s', cadence_s: 21_600, last_run: null, next_run: next, runs_as_task: true })
  const schedules = () => json({ items: [schedule('a', 'Refresh the metadata', at(90)), schedule('b', 'Clean the logs', at(10)), schedule('c', 'By hand', null)] })
  saveLayout([{ id: 'scheduled', size: 'large' }])
  stub({ ...dashboard(), '/api/v1/admin/schedules': schedules })
  renderDashboard()
  const rows = await screen.findByRole('list', { name: 'Next runs, soonest first' })
  const names = within(rows).getAllByRole('listitem').map((li) => li.textContent)
  expect(names).toHaveLength(2)
  expect(names[0]).toContain('Clean the logs')
  expect(names[1]).toContain('Refresh the metadata')
  await startEdit()
  fireEvent.click(button('Size of Scheduled: 2 × 2'))
  fireEvent.click(screen.getByRole('menuitemradio', { name: '1 × 1' }))
  expect(region('Scheduled')).toHaveTextContent('Clean the logs')
  expect(region('Scheduled')).not.toHaveTextContent('Refresh the metadata')
})

test('the menu beside Refresh sets how often the lists refresh, and keeps it', async () => {
  stub(dashboard())
  renderDashboard()
  fireEvent.click(await screen.findByRole('button', { name: 'Refresh interval: 5 s' }))
  expect(screen.getByRole('menuitemradio', { name: '5 s' })).toBeChecked()
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Off' }))
  expect(await screen.findByRole('button', { name: 'Refresh interval: Off' })).toBeInTheDocument()
  expect(JSON.parse(localStorage.getItem('kow.prefs')!)).toEqual({ refreshSeconds: 0 })
})
