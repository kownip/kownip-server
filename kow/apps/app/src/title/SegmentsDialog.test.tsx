import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { AuthProvider, ToastProvider, type Job } from '@kow/shared'
import { SegmentsDialog, checkText, type SegmentsEpisode } from './SegmentsDialog'

const SERIES = { id: 's1', title: 'Ashfall' }
const PILOT: SegmentsEpisode = { id: 'e1', season: 1, name: 'S1 · E1 · Pilot', fileId: 'f1', fileCount: 1 }

const jobOf = (o: Partial<Job> = {}): Job => ({
  id: 'j1', kind: 'segments.now', key: 'file:f1', subject: 'Ashfall · S01E01', state: 'running', priority: 'requested',
  created_at: '2026-12-14T10:00:00Z', tasks: { total: 5, done: 2, failed: 0 }, ...o,
} as Job)

/** moss's segment and job routes. `jobs` are the stored jobs; `detect` is the answer to "detect now". */
function fakeServer({ jobs = [] as Job[], off = false } = {}) {
  const calls: { method: string; path: string; body?: unknown }[] = []
  let include: boolean | null = null
  const state = { jobs, segments: [] as unknown[], locked: [] as string[] }
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    if (method !== 'GET') calls.push({ method, path, body })
    if (path === '/api/v1/admin/segments/files/f1') return json(200, { file_id: 'f1', duration_ms: 1_440_000, content_key: 'k', segments: state.segments, candidates: [], locked_kinds: state.locked })
    if (path === '/api/v1/admin/segments/series/s1') return json(200, { series_id: 's1', episodes: [{ segments: [{ kind: 'intro' }] }, { segments: [] }] })
    if (path === '/api/v1/admin/segments/scope') return json(200, { libraries: [], series: include === null ? [] : [{ series_id: 's1', include }] })
    if (path === '/api/v1/admin/segments/scope/series/s1') { include = body.include; return json(200, { series_id: 's1', include }) }
    if (path === '/api/v1/admin/segments/detect') {
      if (off) return json(409, { error: { code: 'detection_off', message: 'detection is switched off' } })
      state.jobs = [jobOf({ key: `${body.kind}:${body.id}`, state: 'queued' })]
      return json(202, { job_id: 'j1', promoted: false })
    }
    if (path === '/api/v1/jobs') return json(200, { items: state.jobs.filter((j) => ['queued', 'running', 'paused'].includes(j.state)) })
    if (path === '/api/v1/jobs/j1') return json(200, state.jobs[0])
    return json(404, { error: { code: 'not_found', message: 'no' } })
  }))
  return { calls, state }
}

function Where() {
  const { pathname, search } = useLocation()
  return <output data-testid="where">{pathname + search}</output>
}

let client: QueryClient
const onClose = vi.fn()
const mount = (episode?: SegmentsEpisode) => render(
  <QueryClientProvider client={client}>
    <AuthProvider><MemoryRouter><ToastProvider>
      <SegmentsDialog series={SERIES} episode={episode} onClose={onClose} /><Where />
    </ToastProvider></MemoryRouter></AuthProvider>
  </QueryClientProvider>,
)
beforeEach(() => { client = new QueryClient({ defaultOptions: { queries: { retry: false } } }); onClose.mockClear() })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('Check queues a job for the episode, follows it, and shows the new times when it ends', async () => {
  const server = fakeServer()
  mount(PILOT)
  expect(await screen.findByText('kownip has not found an intro or credits in this episode yet.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Check This Episode' }))
  expect(await screen.findByText('Waiting for its turn…')).toBeInTheDocument()
  expect(server.calls).toEqual([{ method: 'POST', path: '/api/v1/admin/segments/detect', body: { kind: 'file', id: 'f1' } }])
  expect(screen.getByRole('button', { name: 'Check This Episode' })).toBeDisabled()
  expect(screen.getByRole('button', { name: 'Check the Entire Series' })).toBeEnabled()

  server.state.jobs = [jobOf({ state: 'completed', result: { files: 10, with_segments: 8, segments: 15 } })]
  server.state.segments = [{ kind: 'intro', start_ms: 29_848, end_ms: 120_000, final: false, source: 'fingerprint', confidence: 0.9, locked: false }]
  await client.invalidateQueries({ queryKey: ['job'] })
  expect(await screen.findByText('Done. 8 of 10 videos have times now.')).toBeInTheDocument()
  expect(await screen.findByText('0:30 to 2:00')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Check This Episode' })).toBeEnabled()
})

test('Check the entire series queues a series job', async () => {
  const server = fakeServer()
  mount(PILOT)
  fireEvent.click(screen.getByRole('button', { name: 'Check the Entire Series' }))
  await waitFor(() => expect(server.calls.map((c) => c.body)).toEqual([{ kind: 'series', id: 's1' }]))
})

test('a job that already runs for the episode shows when the dialog opens; one of another title does not', async () => {
  fakeServer({ jobs: [jobOf()] })
  mount(PILOT)
  expect(await screen.findByText('Checking… 2 of 5 steps done')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Open Job' }))
  expect(onClose).toHaveBeenCalled()
  cleanup()
  client.clear()
  fakeServer({ jobs: [jobOf({ key: 'file:other' })] })
  mount(PILOT)
  await screen.findByText('kownip has not found an intro or credits in this episode yet.')
  expect(screen.queryByRole('button', { name: 'Open Job' })).toBeNull()
})

test('a check that the scheduled job took over says so, and the times show when that job ends', async () => {
  const scheduled = jobOf({ id: 'j2', kind: 'segments', key: 'l1', subject: null })
  const server = fakeServer()
  mount(PILOT)
  fireEvent.click(await screen.findByRole('button', { name: 'Check This Episode' }))
  await screen.findByText('Waiting for its turn…')
  server.state.jobs = [jobOf({ state: 'completed', result: undefined }), scheduled]
  await client.invalidateQueries({ predicate: ({ queryKey }) => queryKey[0] === 'job' || queryKey[0] === 'jobs' })
  expect(await screen.findByText(/The scheduled check is reading these episodes now/)).toBeInTheDocument()
  server.state.jobs = [server.state.jobs[0]!]
  server.state.segments = [{ kind: 'intro', start_ms: 30_000, end_ms: 120_000, final: false, source: 'fingerprint', confidence: 0.9, locked: false }]
  await client.invalidateQueries({ queryKey: ['jobs'] })
  expect(await screen.findByText('0:30 to 2:00')).toBeInTheDocument()
  expect(screen.queryByText(/The scheduled check is reading/)).toBeNull()
})

test('the rule of the series saves at once', async () => {
  const server = fakeServer()
  mount(PILOT)
  const rule = within(screen.getByRole('radiogroup', { name: 'Check Ashfall automatically' }))
  await waitFor(() => expect(rule.getByRole('radio', { name: 'Same As Library' })).toBeEnabled())
  fireEvent.click(rule.getByRole('radio', { name: 'Never' }))
  await waitFor(() => expect(server.calls).toEqual([{ method: 'PUT', path: '/api/v1/admin/segments/scope/series/s1', body: { include: false } }]))
  await waitFor(() => expect(rule.getByRole('radio', { name: 'Never' })).toBeChecked())
})

test('a special has no check of its own, and a series shows how many videos have times', async () => {
  fakeServer()
  mount({ ...PILOT, season: 0 })
  expect(await screen.findByText(/cannot find these in a special/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Check This Episode' })).toBeNull()
  cleanup()
  mount()
  expect(screen.getByRole('button', { name: 'Check the Entire Series' })).toBeInTheDocument()
  expect(await screen.findByText('1 of 2 videos')).toBeInTheDocument()
  expect(screen.getByText('0 of 2 videos')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'See Every Episode' })).toBeInTheDocument()
})

test('a server with detection off says where to turn it on', async () => {
  fakeServer({ off: true })
  mount(PILOT)
  fireEvent.click(screen.getByRole('button', { name: 'Check This Episode' }))
  expect(await screen.findByText(/Detection is off on this server/)).toBeInTheDocument()
})

test('a hidden kind shows as hidden and locked', async () => {
  const server = fakeServer()
  server.state.locked = ['credits']
  mount(PILOT)
  expect(await screen.findByText('No skip button')).toBeInTheDocument()
  expect(screen.getByRole('img', { name: 'set by hand' })).toBeInTheDocument()
})

test('checkText names failed steps and a job that had nothing to check', () => {
  expect(checkText(jobOf({ state: 'completed', result: undefined }))).toBe('Done. The times are up to date.')
  expect(checkText(jobOf({ state: 'completed', tasks: { total: 2, done: 1, failed: 1 }, result: { files: 1, with_segments: 0, segments: 0 } } as Partial<Job>))).toBe('Done. 0 of 1 video has times now. Some of the check failed: open the job to see why.')
})
