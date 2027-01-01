import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const error = (status: number, code = 'internal') => json({ error: { code, message: 'private server detail' } }, status)
type Handler = () => Response | Promise<Response>
function serve(routes: Record<string, Handler>) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url)
    const handler = routes[`${init?.method ?? 'GET'} ${path}`]
    if (handler) return await handler()
    if (path.startsWith('/api/v1/admin/queue/logs/stream')) return error(403, 'forbidden')
    return error(404, 'not_found')
  })
  vi.stubGlobal('fetch', fetchMock)
  return fetchMock
}
function renderPage(path: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(<QueryClientProvider client={client}><MemoryRouter initialEntries={[adminPath(path)]}><PagesMount /></MemoryRouter></QueryClientProvider>)
}
const task = { id: 't1', job_id: 'j1', label: 'Probe film', kind: 'probe', key: 'film', state: 'failed', priority: 'requested', aged: true, attempts: 2, max_attempts: 3, created_at: '2026-01-01T00:00:00Z', last_error: 'probe failed' }
beforeEach(() => localStorage.clear())
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('retry disables while posting and refreshes the task after success', async () => {
  let current = task
  let finish!: (response: Response) => void
  const fetchMock = serve({
    'GET /api/v1/tasks/t1': () => json(current),
    'POST /api/v1/tasks/t1/retry': () => new Promise<Response>(resolve => { finish = resolve }),
  })
  renderPage('/tasks/t1')
  const button = await screen.findByRole('button', { name: 'Retry Task' })
  fireEvent.click(button)
  await waitFor(() => expect(button).toBeDisabled())
  await waitFor(() => expect(finish).toBeTypeOf('function'))
  current = { ...task, state: 'pending', attempts: 0 }
  finish(json(current))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Retry Task' })).toBeNull())
  expect(await screen.findByText('Waiting')).toBeInTheDocument()
  expect(fetchMock.mock.calls.filter(([, init]) => init?.method === 'POST').map(([url]) => url)).toEqual(['/api/v1/tasks/t1/retry'])
})

test('a task that works on a file has the file name as its title, and says its kind and its job in words', async () => {
  serve({
    'GET /api/v1/tasks/t1': () => json({ ...task, label: '/m/Film (2020)/film.mkv' }),
    'GET /api/v1/jobs/j1': () => json({ id: 'j1', kind: 'scan', key: 'l1', subject: null, state: 'running', priority: 'normal', created_at: '2026-01-01T00:00:00Z', tasks: { total: 1, done: 0, failed: 1 } }),
    'GET /api/v1/libraries': () => json({ items: [{ id: 'l1', name: 'Films', root_path: '/m' }] }),
  })
  renderPage('/tasks/t1')
  expect(await screen.findByRole('heading', { level: 1, name: 'film.mkv' })).toBeInTheDocument()
  expect(screen.getByText('/m/Film (2020)/film.mkv')).toBeInTheDocument()
  const details = within(screen.getByRole('region', { name: 'Details' }))
  expect(details.getByText('Read a file')).toBeInTheDocument()
  expect(await details.findByRole('link', { name: 'Scan · Films' })).toBeInTheDocument()
})

test('a failed task shows its error as lines and no live log', async () => {
  const raw = 'segments: extract /m/a.mkv: [vost#4:0/rawvideo @ 0x78facb0c00] Could not open encoder; [vost#4:0/rawvideo @ 0x78facb0c00] Task finished'
  serve({ 'GET /api/v1/tasks/t1': () => json({ ...task, last_error: raw }) })
  renderPage('/tasks/t1')
  const error = await screen.findByRole('region', { name: 'Last Error' })
  expect(within(error).getByText('/m/a.mkv')).toBeInTheDocument()
  expect(within(error).getAllByRole('listitem').map((li) => li.textContent)).toEqual([
    '[vost#4:0/rawvideo] Could not open encoder', '[vost#4:0/rawvideo] Task finished',
  ])
  expect(screen.getByRole('heading', { level: 1, name: 'Probe film' })).toBeInTheDocument()
  expect(screen.queryByRole('region', { name: 'Live Task Log' })).toBeNull()
})
