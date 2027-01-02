import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

beforeEach(() => {
  localStorage.clear()
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const ago = (minutes: number) => new Date(Date.now() - minutes * 6e4).toISOString()

const lib = (id: string, name: string) => ({
  id, name, kind: 'movies', storage_type: 'local', root_path: `/media/${id}`,
  scan_interval_s: 21600, created_at: '2026-01-01T00:00:00Z',
})
const okResult = { found: 5, added: 3, updated: 1, unchanged: 1, restored: 0, removed: 0, purged: 0, failed: [] }

const JOBS = [
  {
    id: 'j-run', kind: 'scan', key: 'a', state: 'running', started_at: ago(2),
    tasks: { total: 10, done: 4, failed: 0 },
    progress: { phase: 'probing', found: 10, to_probe: 10, probed: 4 },
  },
  { id: 'j-ok', kind: 'scan', key: 'b', state: 'succeeded', started_at: ago(30), finished_at: ago(29), result: okResult, tasks: { total: 5, done: 5, failed: 0 } },
  { id: 'j-bad', kind: 'metadata', key: 'b', state: 'failed', started_at: ago(60), finished_at: ago(59), error: 'provider unreachable', tasks: { total: 1, done: 0, failed: 1 } },
]

function stub(routes: Record<string, () => Response>) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0] ?? ''
    const handler = routes[`${init?.method ?? 'GET'} ${path}`]
    return handler?.() ?? json({ error: { code: 'not_found', message: 'x' } }, 404)
  })
  vi.stubGlobal('fetch', fetchMock)
  return fetchMock
}

const standard = (extra: Record<string, () => Response> = {}) =>
  stub({
    'GET /api/v1/libraries': () => json({ items: [lib('a', 'Films'), lib('b', 'Series')] }),
    'GET /api/v1/jobs': () => json({ items: JOBS }),
    'GET /api/v1/admin/schedules': () => json({ items: [] }),
    'GET /api/v1/jobs/j-run': () => json(JOBS[0]),
    'GET /api/v1/jobs/j-run/logs': () => json({
      items: [{ seq: 1, time: ago(2), level: 'warn', message: 'slow disk' }], next: 1, dropped: 0,
    }),
    ...extra,
  })

function renderJobs(path = '/jobs') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath(path)]}>
        <PagesMount />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const table = () => screen.getByRole('table', { name: 'Jobs' })
const toolbar = () => screen.getByRole('toolbar', { name: 'Job Actions' })
const rowOf = (name: string) => within(table()).getByText(name).closest('tr')!
const bulkButton = (name: string | RegExp) => within(toolbar()).getByRole('button', { name })
const selectedIds = () =>
  within(table()).getAllByRole('row').slice(1)
    .filter((row) => row.hasAttribute('data-selected'))
    .map((row) => row.querySelector('.nm')?.textContent)
/** Enter select mode through the toolbar, without selecting anything. */
const enterSelectMode = () => fireEvent.click(bulkButton('Select Mode'))

test('at phone width the select-mode button behaves exactly as on desktop', async () => {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('max-width: 860px'),
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }))
  standard()
  renderJobs()
  await within(table()).findByText('Scan · Films')

  // No phone-only switch: one press enters with nothing selected, the next selects all.
  enterSelectMode()
  expect(bulkButton('Select All 3 jobs')).toHaveAttribute('aria-pressed', 'false')
  fireEvent.click(bulkButton('Select All 3 jobs'))
  expect(selectedIds()).toHaveLength(3)
  expect(bulkButton('Deselect All 3 jobs')).toHaveAttribute('aria-pressed', 'true')
})

test('a long press on a row enters select mode and selects that row', async () => {
  standard()
  renderJobs()
  await within(table()).findByText('Scan · Films')

  vi.useFakeTimers()
  try {
    const row = rowOf('Scan · Films')
    fireEvent.pointerDown(row, { pointerType: 'touch', clientX: 10, clientY: 10 })
    act(() => { vi.advanceTimersByTime(450) })
    expect(rowOf('Scan · Films')).toHaveAttribute('data-selected')
    expect(selectedIds()).toEqual(['Scan · Films'])
    expect(bulkButton('Select All 3 jobs')).toBeInTheDocument()
  } finally {
    vi.useRealTimers()
  }
})

test('the Activity card says what kownip does and what is on hold, and links to the Activity page', async () => {
  standard({
    'GET /api/v1/admin/queue': () => json({
      work: [
        { id: 'files', name: 'Library files', state: 'working', running: 3, limit: 4, waiting: 5, held: 0 },
        { id: 'intros', name: 'Intros and credits', state: 'on_hold', running: 0, limit: 2, waiting: 2, held: 2, hold: { reason: 'transcoding' } },
      ],
      lanes: [{ name: 'workers', used: 3, capacity: 8, waiting: 7 }], pending: { idle: 0, background: 6, normal: 1, requested: 0 }, running: 3, running_tasks: [],
      next: [], finished: [],
    }),
  })
  renderJobs()
  const card = await screen.findByRole('link', { name: 'Open Activity' })
  expect(card).toHaveAttribute('href', '/admin/jobs/activity')
  expect(await within(card).findByText('3 tasks running, 7 waiting. One kind of work is on hold.')).toBeInTheDocument()
  expect(within(card).getByRole('meter', { name: 'Tasks at Once' })).toHaveAttribute('aria-valuetext', '3 of 8 at once')
  expect(card).toHaveTextContent('Intros and credits: On hold while a stream is transcoded')
})

const RSS_SCHEDULE = { id: 'wanted.rss', label: 'RSS Sync', scope: 'server', schedule: '6h0m0s', cadence_s: 21600, last_run: null, next_run: null, runs_as_task: true }

test('the Scheduled page lists the timers under the Jobs title, and Run now starts a job and links to it', async () => {
  const fetchMock = standard({
    'GET /api/v1/admin/schedules': () => json({ items: [RSS_SCHEDULE] }),
    'POST /api/v1/admin/schedules/wanted.rss/run': () => json({ jobs: [{ job_id: 'j-run', promoted: true }] }, 202),
  })
  renderJobs('/jobs/scheduled')
  expect(screen.getByRole('heading', { level: 1, name: 'Jobs' })).toBeInTheDocument()
  expect(screen.queryByRole('tablist')).toBeNull()
  const section = await screen.findByRole('region', { name: 'Scheduled' })
  expect(await within(section).findByText('RSS Sync')).toBeInTheDocument()
  expect(screen.queryByRole('table', { name: 'Jobs' })).toBeNull()
  fireEvent.click(within(section).getByRole('button', { name: 'Run Now: RSS Sync' }))
  expect(await within(section).findByRole('link', { name: 'Open Job' })).toHaveAttribute('href', '/admin/jobs/j-run')
  expect(fetchMock.mock.calls.filter(([, init]) => init?.method === 'POST').map(([url]) => String(url))).toEqual(['/api/v1/admin/schedules/wanted.rss/run'])
})

test('the Jobs page shows the jobs and not the timers', async () => {
  const fetchMock = standard({ 'GET /api/v1/admin/schedules': () => json({ items: [RSS_SCHEDULE] }) })
  renderJobs()
  await within(table()).findByText('Scan · Films')
  expect(screen.queryByRole('region', { name: 'Scheduled' })).toBeNull()
  expect(screen.queryByText('RSS Sync')).toBeNull()
  expect(fetchMock.mock.calls.some(([url]) => String(url).includes('/admin/schedules'))).toBe(false)
})

test("a job's card line says when it started and how long it took, and a job that has not started is queued", async () => {
  standard({ 'GET /api/v1/jobs': () => json({ items: [JOBS[1], { id: 'j-wait', kind: 'metadata', key: 'a', state: 'queued', created_at: ago(5), tasks: { total: 0, done: 0, failed: 0 } }] }) })
  renderJobs()
  await screen.findByRole('table', { name: 'Jobs' })
  const lines = within(table()).getAllByRole('row').slice(1).map((row) => row.querySelector('.name')!.textContent ?? '')
  expect(lines.find((line) => line.includes('Started'))).toMatch(/Started .+ · 1 m 00 s/)
  const queued = lines.filter((line) => /Queued .+ · /.test(line))
  expect(queued).toHaveLength(1)
  expect(queued[0]).not.toContain('Started')
})

/** 25 finished jobs, newest first: "Films", and the last 12 of them failed. */
const manyJobs = Array.from({ length: 25 }, (_, i) => ({
  id: `j-${i}`, kind: 'scan', key: 'a', state: i < 13 ? 'succeeded' : 'failed', started_at: ago(10 + i), finished_at: ago(9 + i),
  ...(i < 13 ? { result: okResult } : { error: 'disk is away' }), tasks: { total: 1, done: 1, failed: 0 },
}))
const rowCount = () => within(table()).getAllByRole('row').length - 1

test('the page of jobs is in the address, with its size and the filter', async () => {
  standard({ 'GET /api/v1/jobs': () => json({ items: manyJobs }) })
  renderJobs('/jobs?page=3')
  await waitFor(() => expect(rowCount()).toBe(5))
  const lead = () => toolbar().querySelector('.lead-where')?.textContent
  expect(lead()).toBe('3 / 3')
  // Another filter starts at its first page.
  fireEvent.click(bulkButton('Filter Jobs'))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Failed or Partly Failed (12)' }))
  await waitFor(() => expect(lead()).toBe('1 / 2'))
  cleanup()
  renderJobs('/jobs?show=failed&page=2')
  await waitFor(() => expect(rowCount()).toBe(2))
  cleanup()
  renderJobs('/jobs?size=25')
  await waitFor(() => expect(rowCount()).toBe(25))
})

test('a page of jobs after the end shows the last one', async () => {
  standard({ 'GET /api/v1/jobs': () => json({ items: manyJobs }) })
  renderJobs('/jobs?page=99')
  await waitFor(() => expect(toolbar().querySelector('.lead-where')?.textContent).toBe('3 / 3'))
  // The page itself moved, not only the words: Previous goes to 2.
  fireEvent.click(within(toolbar()).getByRole('button', { name: 'Previous Page' }))
  await waitFor(() => expect(toolbar().querySelector('.lead-where')?.textContent).toBe('2 / 3'))
})

test('the jobs that run are not called none while they are unknown', async () => {
  let answer: (r: Response) => void = () => {}
  const waiting = new Promise<Response>((resolve) => { answer = resolve })
  const routes = { 'GET /api/v1/jobs': () => waiting as unknown as Response }
  standard(routes)
  renderJobs()
  const running = await screen.findByRole('region', { name: 'Running Jobs' })
  expect(running).not.toHaveTextContent('Nothing is running')
  answer(json({ error: { code: 'internal', message: 'x' } }, 500))
  await waitFor(() => expect(running).toHaveTextContent('kownip could not load the running jobs.'))
  expect(running).not.toHaveTextContent('Nothing is running')
})

test('the page says that nothing runs when moss says so', async () => {
  standard({ 'GET /api/v1/jobs': () => json({ items: [] }) })
  renderJobs()
  expect(await screen.findByText('Nothing is running.')).toBeInTheDocument()
})
