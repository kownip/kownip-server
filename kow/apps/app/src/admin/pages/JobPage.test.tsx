import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const ago = (minutes: number) => new Date(Date.now() - minutes * 6e4).toISOString()

const lib = (id: string, name: string) => ({
  id, name, kind: 'movies', storage_type: 'local', root_path: `/media/${id}`,
  scan_interval_s: 21600, created_at: '2026-01-01T00:00:00Z',
})

const scanResult = {
  found: 8, added: 5, updated: 2, unchanged: 1, restored: 0, removed: 1, purged: 0,
  failed: [{ path: '/media/a/broken.mkv', message: 'probe failed: unsupported codec' }],
}
const metadataResult = { matched: 6, unmatched: 1, skipped: 0, failed: 1, errors: ['Series (001): provider error'] }

const runningJob = {
  id: 'j-run', kind: 'scan', key: 'a', state: 'running', started_at: ago(2),
  tasks: { total: 10, done: 4, failed: 0 },
  progress: { phase: 'probing', found: 10, to_probe: 10, probed: 4 },
}
const scanJob = {
  id: 'j-scan', kind: 'scan', key: 'a', state: 'succeeded', started_at: ago(30), finished_at: ago(29), result: scanResult,
  tasks: { total: 8, done: 8, failed: 0 },
}
const metadataJob = {
  id: 'j-meta', kind: 'metadata', key: 'b', state: 'failed', started_at: ago(60), finished_at: ago(59),
  tasks: { total: 8, done: 7, failed: 1 },
  result: metadataResult, error: 'provider unreachable',
}

const libraries = () => json({ items: [lib('a', 'Films'), lib('b', 'Series')] })

function stub(routes: Record<string, () => Response>) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0] ?? ''
    const handler = routes[`${init?.method ?? 'GET'} ${path}`]
    return handler?.() ?? json({ error: { code: 'not_found', message: 'x' } }, 404)
  })
  vi.stubGlobal('fetch', fetchMock)
  return fetchMock
}

/** Stub the libraries, one job and its log, with room for extra routes (e.g. cancel). */
function serve(jobId: string, job: unknown, logs: unknown = { items: [], next: 0, dropped: 0 }, extra: Record<string, () => Response> = {}) {
  return stub({
    'GET /api/v1/libraries': libraries,
    [`GET /api/v1/jobs/${jobId}`]: () => json(job),
    [`GET /api/v1/jobs/${jobId}/logs`]: () => json(logs),
    [`GET /api/v1/jobs/${jobId}/tasks`]: () => json({ items: [] }),
    ...extra,
  })
}

function renderJob(path: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath(path)]}>
        <PagesMount />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

beforeEach(() => { localStorage.clear() })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('shows the job details with the library link and job id', async () => {
  serve('j-run', runningJob)
  renderJob('/jobs/j-run')

  expect(await screen.findByRole('heading', { name: 'Scan · Films', level: 1 })).toBeInTheDocument()
  const details = screen.getByRole('heading', { name: 'Job Details', level: 2 }).closest('section')!
  expect(screen.getByText('Running')).toBeInTheDocument()
  expect(within(details).getByText('Scan')).toBeInTheDocument()
  expect(within(details).getByRole('link', { name: 'Films' })).toHaveAttribute('href', '/library/a')
  expect(within(details).getByText('/media/a')).toBeInTheDocument()
  expect(within(details).getByText('j-run')).toBeVisible()
})

test('an active job shows a failed attempt waiting for backoff separately from failed tasks', async () => {
  const next = new Date(Date.now() + 5 * 60_000).toISOString()
  const fetchMock = serve('j-run', runningJob, undefined, {
    'GET /api/v1/jobs/j-run/tasks': () => json({ items: [{
      id: 't-retrying', job_id: 'j-run', kind: 'probe', key: 'film-retrying', label: '/media/retrying.mkv',
      state: 'pending', priority: 'normal', aged: false, attempts: 1, max_attempts: 3,
      run_after: next, last_error: 'temporary disk error', created_at: ago(3),
    }] }),
  })
  renderJob('/jobs/j-run')

  const retrying = await screen.findByRole('region', { name: 'Retrying Tasks' })
  expect(within(retrying).getByText('/media/retrying.mkv')).toBeInTheDocument()
  expect(within(retrying).getByText('Last Error: temporary disk error')).toBeInTheDocument()
  expect(within(retrying).getByText(/next attempt/)).toBeInTheDocument()
  expect(screen.queryByRole('region', { name: 'Failed Tasks' })).toBeNull()
  await waitFor(() => expect(fetchMock.mock.calls.some(([url]) => String(url).includes('/tasks?state=pending&limit=100'))).toBe(true))
})

test('a running job lists only its own running tasks and points the live log at one', async () => {
  const task = { kind: 'probe', work: 'files', priority: 'normal', started_at: ago(1) }
  const queue = {
    work: [], lanes: [], pending: { idle: 0, background: 0, normal: 0, requested: 0 }, running: 2, next: [], finished: [],
    running_tasks: [
      { ...task, id: 't-mine', job_id: 'j-run', key: 'f-1@9', subject: 'Film A' },
      { ...task, id: 't-other', job_id: 'j-other', key: 'f-2@9', subject: 'Film B' },
    ],
  }
  const fetchMock = serve('j-run', runningJob, undefined, { 'GET /api/v1/admin/queue': () => json(queue) })
  renderJob('/jobs/j-run')

  const panel = await screen.findByRole('region', { name: 'Running Now' })
  expect(await within(panel).findByText('Reading Film A')).toBeInTheDocument()
  expect(within(panel).queryByText(/Film B/)).toBeNull()
  expect(panel).not.toHaveTextContent(/probe|f-1@9/)
  expect(within(panel).getByRole('link', { name: 'Details: Reading Film A' })).toHaveAttribute('href', '/admin/tasks/t-mine')
  await waitFor(() => expect(fetchMock.mock.calls.some(([url]) => String(url) === '/api/v1/admin/queue/logs/stream?job=j-run')).toBe(true))

  fireEvent.click(within(panel).getByRole('button', { name: 'Task Log: Reading Film A' }))
  await waitFor(() => expect(fetchMock.mock.calls.some(([url]) => String(url) === '/api/v1/admin/queue/logs/stream?task=t-mine')).toBe(true))
  const log = screen.getByRole('region', { name: 'Live Task Log' })
  expect(log).toHaveTextContent('Reading Film A')
  fireEvent.click(within(log).getByRole('button', { name: 'Show Job Task Logs' }))
  expect(screen.getByRole('region', { name: 'Live Task Log' })).toHaveTextContent('All Tasks in This Job')
})

test('a metadata refresh shows its figures, provider errors and the job error', async () => {
  serve('j-meta', metadataJob)
  renderJob('/jobs/j-meta')

  const result = await screen.findByRole('region', { name: 'Result' })
  expect(within(result).getByText('Matched')).toBeInTheDocument()
  expect(within(result).getByText('6')).toBeInTheDocument()
  const errors = screen.getByRole('region', { name: 'Errors' })
  expect(within(errors).getByText('Series (001): provider error')).toBeInTheDocument()
  expect(screen.getByText('provider unreachable')).toBeInTheDocument()
})

test('the log notes lines that dropped out of moss ring', async () => {
  serve('j-scan', scanJob, { items: [{ seq: 2, time: ago(1), level: 'info', message: 'scan: finished' }], next: 2, dropped: 3 })
  renderJob('/jobs/j-scan')

  expect(await screen.findByText(/3 older lines fell out of kownip's log/)).toBeInTheDocument()
})

test.each([true, false])('a search job lists each search; a grabbed one links to its download, with acquisition %s', async (acquisition) => {

  const searchJob = {
    id: 'j-srch', kind: 'request-search', key: 'r1', subject: 'Show · Season 1', state: 'succeeded',
    started_at: ago(5), finished_at: ago(4), tasks: { total: 1, done: 1, failed: 0 },
    result: {
      wanted: 3, searched: 3, grabbed: 2, nothing_found: 1, failed: 0,
      searches: [
        { kind: 'season', season: 1, outcome: 'grabbed', grab_id: 'g7', release_title: 'Show.S01.1080p' },
        { kind: 'episode', season: 1, episode: 3, outcome: 'no_results' },
      ],
    },
  }
  serve('j-srch', searchJob, undefined, { 'GET /api/v1/server': () => json({ name: '', acquisition }) })
  renderJob('/jobs/j-srch')

  expect(await screen.findByRole('heading', { name: 'Request Search · Show · Season 1', level: 1 })).toBeInTheDocument()
  const list = screen.getByRole('heading', { name: 'Searches', level: 2 }).closest('section')!
  const items = within(list).getAllByRole('listitem')
  expect(items.map((li) => li.textContent)).toEqual(['Season 1 packGrabbed: Show.S01.1080p', 'S01E03Not Found'])
  if (acquisition) expect(await within(items[0]!).findByRole('link')).toHaveAttribute('href', '/admin/download?grab=g7')
  else expect(within(items[0]!).queryByRole('link')).not.toBeInTheDocument()
  expect(within(items[1]!).queryByRole('link')).not.toBeInTheDocument()
})
