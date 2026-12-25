import { afterEach, beforeEach, describe, expect, it, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import type { AdminSegment, SegmentFile } from '../../queries/segments'

const seg = (o: Partial<AdminSegment> & Pick<AdminSegment, 'kind' | 'start_ms' | 'end_ms'>): AdminSegment =>
  ({ final: false, source: 'fingerprint', confidence: 0.9, locked: false, ...o })

/** A 24-minute episode file: an intro found by the audio match, credits from chapter marks, and an IntroDB candidate. */
const FILE: SegmentFile = {
  file_id: 'f1',
  duration_ms: 1_440_000,
  content_key: 'k1',
  segments: [seg({ kind: 'intro', start_ms: 30_000, end_ms: 120_000 }), seg({ kind: 'credits', start_ms: 1_380_000, end_ms: null, final: true, source: 'chapter', confidence: 1 })],
  candidates: [
    { source: 'fingerprint', kind: 'intro', start_ms: 30_000, end_ms: 120_000, final: false, confidence: 0.9, stale: false },
    { source: 'introdb', kind: 'intro', start_ms: 31_000, end_ms: 119_000, final: false, confidence: 0.7, stale: false },
    { source: 'chapter', kind: 'credits', start_ms: 1_380_000, end_ms: null, final: true, confidence: 1, stale: false },
  ],
  locked_kinds: [],
}

/** moss's segment routes for one file, in memory. Resolve picks IntroDB's intro for kinds that are not locked. */
function fakeServer() {
  let file: SegmentFile = structuredClone(FILE)
  const calls: { method: string; path: string; body?: unknown }[] = []
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  const fetcher = vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    if (method !== 'GET') calls.push({ method, path, body })
    if (path === '/api/v1/admin/config') return json(200, { items: [{ key: 'KOWNIP_SEGMENTS_DETECT', name: 'admin.settings.segments.detect', label: 'Detect', page: 'segments', type: 'enum', options: ['true', 'false'], value: 'true', source: 'default', writable: true, advanced: false, restart_required: true, description: '' }] })
    if (path === '/api/v1/admin/segments/files/f1' && method === 'GET') return json(200, file)
    const kindRoute = path.endsWith('/resolve') ? null : path.match(/^\/api\/v1\/admin\/segments\/files\/f1\/([a-z_]+)(\/lock)?$/)
    if (kindRoute) {
      const kind = kindRoute[1] as AdminSegment['kind']
      const others = file.segments.filter((s) => s.kind !== kind)
      const mine = file.segments.filter((s) => s.kind === kind)
      if (kindRoute[2] && method === 'POST') {
        file = { ...file, segments: [...others, ...mine.map((s) => ({ ...s, locked: true }))], locked_kinds: [...file.locked_kinds, kind] }
      } else if (method === 'PUT') {
        const spans = (body as { spans: { start_ms: number; end_ms: number | null; final: boolean }[] }).spans
        file = { ...file, segments: [...others, ...spans.map((s) => seg({ kind, ...s, source: 'manual', confidence: 1, locked: true }))], locked_kinds: [...file.locked_kinds, kind] }
      } else if (method === 'DELETE') {
        file = { ...file, segments: [...others, ...FILE.segments.filter((s) => s.kind === kind)], locked_kinds: file.locked_kinds.filter((k) => k !== kind) }
      }
      return json(200, file)
    }
    if (path === '/api/v1/admin/segments/files/f1/resolve' && method === 'POST') {
      const intro = file.locked_kinds.includes('intro') ? file.segments.filter((s) => s.kind === 'intro') : [seg({ kind: 'intro', start_ms: 31_000, end_ms: 119_000, source: 'introdb', confidence: 0.7 })]
      file = { ...file, segments: [...intro, ...file.segments.filter((s) => s.kind !== 'intro')] }
      return json(200, file)
    }
    if (path === '/api/v1/admin/segments/scope') return json(200, { libraries: [], series: [] })
    return json(404, { error: { code: 'not_found', message: 'not found' } })
  })
  return { fetcher, calls, file: () => file }
}

let server: ReturnType<typeof fakeServer>
beforeEach(() => {
  localStorage.clear()
  server = fakeServer()
  vi.stubGlobal('fetch', server.fetcher)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function renderFile(path = '/library/settings/segments/files/f1') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(`${path}?series=s1&label=Show%3A%20Season%201%2C%20episode%202`)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const panel = (name: string) => screen.getByRole('region', { name })

test('an old file link opens the file under the Segments tab, with its name', async () => {
  renderFile('/segments/files/f1')
  expect(await screen.findByRole('heading', { name: 'Show: Season 1, episode 2' })).toBeInTheDocument()
  expect(await screen.findByRole('list', { name: 'Intro in use' })).toBeInTheDocument()
})

test('the edit dialog refuses times it can tell are wrong, and sends nothing', async () => {
  renderFile()
  await screen.findByRole('list', { name: 'Intro in use' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit Intro' }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit intro' })
  fireEvent.change(within(dialog).getByLabelText('End 1'), { target: { value: '0:20' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('The end must come after the start.')
  expect(within(dialog).getByLabelText('End 1')).toHaveAttribute('aria-invalid', 'true')
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add span' }))
  fireEvent.change(within(dialog).getByLabelText('End 1'), { target: { value: '2:00' } })
  fireEvent.change(within(dialog).getByLabelText('Start 2'), { target: { value: '1:30' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('Two spans overlap.')
  expect(server.calls).toEqual([])
})

test('an error stays on its row when a row above it is removed', async () => {
  renderFile()
  await screen.findByRole('list', { name: 'Intro in use' })
  fireEvent.click(screen.getByRole('button', { name: 'Edit Intro' }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit intro' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add span' }))
  fireEvent.change(within(dialog).getByLabelText('Start 2'), { target: { value: 'soon' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('Enter the start as m:ss or h:mm:ss.')
  expect(within(dialog).getByLabelText('Start 2')).toHaveAttribute('aria-invalid', 'true')
  fireEvent.click(within(dialog).getByRole('button', { name: 'Remove span 1' }))
  // The wrong row is now the first: the error went with it.
  expect(within(dialog).getByLabelText('Start 1')).toHaveValue('soon')
  expect(within(dialog).getByLabelText('Start 1')).toHaveAttribute('aria-invalid', 'true')
  expect(within(dialog).getByRole('alert')).toHaveTextContent('Enter the start')
  expect(server.calls).toEqual([])
})

test('Lock keeps the current times; Reset drops the lock and the sources decide again', async () => {
  renderFile()
  await screen.findByRole('list', { name: 'Credits in use' })
  const credits = panel('Credits')
  expect(within(credits).getByRole('button', { name: 'Reset Credits' })).toBeDisabled()
  fireEvent.click(within(credits).getByRole('button', { name: 'Lock Credits' }))
  expect(await within(credits).findByRole('img', { name: 'locked' })).toBeInTheDocument()
  expect(within(credits).getByRole('button', { name: 'Lock Credits' })).toBeDisabled()
  fireEvent.click(within(credits).getByRole('button', { name: 'Reset Credits' }))
  await waitFor(() => expect(within(credits).queryByRole('img', { name: 'locked' })).toBeNull())
  expect(server.calls.map((c) => `${c.method} ${c.path}`)).toEqual([
    'POST /api/v1/admin/segments/files/f1/credits/lock',
    'DELETE /api/v1/admin/segments/files/f1/credits',
  ])
})

test('while one change to the file runs, the others wait, and the file is read again when it settles', async () => {
  renderFile()
  await screen.findByRole('list', { name: 'Intro in use' })
  const real = server.fetcher.getMockImplementation()!
  let release!: () => void
  const held = new Promise<void>((r) => { release = r })
  let reads = 0
  server.fetcher.mockImplementation(async (url: string, init?: RequestInit) => {
    if (url.endsWith('/resolve')) await held
    if (url.split('?')[0] === '/api/v1/admin/segments/files/f1' && (init?.method ?? 'GET') === 'GET') reads++
    return real(url, init)
  })
  fireEvent.click(screen.getByRole('button', { name: 'Resolve again' }))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Lock Intro' })).toBeDisabled())
  expect(screen.getByRole('button', { name: 'Resolve again' })).toBeDisabled()
  expect(screen.getByRole('button', { name: 'Lock Credits' })).toBeDisabled()
  release()
  await waitFor(() => expect(screen.getByRole('button', { name: 'Lock Intro' })).toBeEnabled())
  await waitFor(() => expect(reads).toBe(1))
})

test('Detect now reads the file again once its job has ended', async () => {
  renderFile()
  await screen.findByRole('list', { name: 'Intro in use' })
  const real = server.fetcher.getMockImplementation()!
  let reads = 0
  server.fetcher.mockImplementation(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]
    if (path === '/api/v1/admin/segments/detect') return new Response(JSON.stringify({ job_id: 'j1', promoted: false }), { status: 200 })
    if (path === '/api/v1/jobs/j1') return new Response(JSON.stringify({ id: 'j1', state: 'completed', tasks: { total: 1, done: 1, failed: 0 } }), { status: 200 })
    if (path === '/api/v1/admin/segments/files/f1' && (init?.method ?? 'GET') === 'GET') reads++
    return real(url, init)
  })
  fireEvent.click(screen.getByRole('button', { name: 'Detect now' }))
  await waitFor(() => expect(reads).toBe(1))
})

test('a refused save keeps the dialog open with moss\'s reason', async () => {
  renderFile()
  await screen.findByRole('list', { name: 'Intro in use' })
  server.fetcher.mockImplementation(async (url: string, init?: RequestInit) => {
    if (init?.method === 'PUT') return new Response(JSON.stringify({ error: { code: 'not_probed', message: 'not probed' } }), { status: 409 })
    return new Response(JSON.stringify(url.includes('/config') ? { items: [] } : FILE), { status: 200 })
  })
  fireEvent.click(screen.getByRole('button', { name: 'Edit Intro' }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit intro' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await within(dialog).findByText(/does not know the length of this file yet/)).toBeInTheDocument()
})

describe('the Segments tab of the Library settings', () => {
  const row = (key: string, value: string, advanced = false) => ({ key, name: `admin.settings.segments.${key.slice(16).toLowerCase()}`, label: key, page: 'segments', type: 'enum', options: ['true', 'false'], value, source: 'default', writable: true, advanced, restart_required: true, description: '' })
  const LIB = { library_id: 'l1', kind: 'shows', mode: 'all', since: null, budget_bytes: null, read_today_bytes: 0 }
  function settingsServer(attributions: string[]) {
    const puts: { path: string; body: unknown }[] = []
    let lib = LIB
    let scopeReads = 0
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
      const path = url.split('?')[0]!
      const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
      if (path === '/api/v1/admin/config') return json({ items: [row('KOWNIP_SEGMENTS_DETECT', 'true'), row('KOWNIP_SEGMENTS_INTRODB', attributions.length ? 'true' : 'false')] })
      if (path === '/api/v1/admin/segments/scope') { scopeReads++; return json({ libraries: [lib], series: [] }) }
      if (path.startsWith('/api/v1/admin/segments/scope/libraries/') && init?.method === 'PUT') {
        const body = JSON.parse(String(init.body))
        puts.push({ path, body })
        lib = { ...lib, ...body }
        return json(lib)
      }
      if (path === '/api/v1/libraries') return json({ items: [{ id: 'l1', name: 'Shows' }] })
      if (path === '/api/v1/server') return json({ name: '', version: 'dev', spec_version: '0', signin: { methods: ['password'], artwork: 'forest' }, oidc_provider: false, attributions })
      return new Response('{}', { status: 404 })
    }))
    return { puts, scopeReads: () => scopeReads }
  }
  const renderSettings = (path = '/library/settings/segments') => render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}><PagesMount /></MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )

  it('has the detection switch, each library\'s mode and budget, and the community sources with their licence line', async () => {
    const { puts, scopeReads } = settingsServer(['Contains data from IntroDB (introdb.app), available under the ODbL.'])
    renderSettings()
    expect(await screen.findByText('Intro and Credits Detection')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Community sources' })).toBeInTheDocument()
    expect(screen.getByText('IntroDB')).toBeInTheDocument()
    expect(await screen.findByRole('list', { name: 'Data licences' })).toHaveTextContent('Contains data from IntroDB')
    fireEvent.click(await screen.findByRole('radio', { name: 'New files' }))
    await waitFor(() => expect(scopeReads()).toBe(2)) // read again after the change
    const budget = screen.getByLabelText('Shows: daily budget in GB')
    fireEvent.change(budget, { target: { value: '0' } })
    fireEvent.blur(budget)
    expect(await screen.findByText(/Enter a number of GB above 0/)).toBeInTheDocument()
    fireEvent.change(budget, { target: { value: '20' } })
    fireEvent.blur(budget)
    await waitFor(() => expect(puts).toHaveLength(2))
    expect(puts.map((p) => p.body)).toEqual([{ mode: 'new', budget_bytes: null }, { mode: 'new', budget_bytes: 20 * 1024 ** 3 }])
  })

  it.each(['/segments', '/segments/settings'])('an old %s link opens the tab, with the title search and the series rules', async (path) => {
    settingsServer([])
    renderSettings(path)
    expect(await screen.findByRole('tab', { name: 'Segments' })).toHaveAttribute('aria-selected', 'true')
    expect(screen.getByRole('heading', { name: 'Detection' })).toBeInTheDocument()
    expect(screen.getByRole('searchbox', { name: 'Series, movie or episode' })).toBeInTheDocument()
    expect(await screen.findByText(/No series has a rule of its own/)).toBeInTheDocument()
  })

  it('is in the tab strip, and under Library, Settings in the side rail', async () => {
    settingsServer([])
    renderSettings('/library/settings/defaults')
    expect((await screen.findAllByRole('tab')).map((t) => t.textContent)).toEqual(['General', 'Metadata', 'Segments', 'Naming', 'Sharing'])
    fireEvent.click(screen.getByRole('link', { name: 'Segments' }))
    await waitFor(() => expect(screen.getByRole('tab', { name: 'Segments' })).toHaveAttribute('aria-selected', 'true'))
    expect(screen.getByRole('link', { name: 'Segments' })).toHaveAttribute('aria-current', 'page')
  })

  it('shows no licence line while moss uses no outside data', async () => {
    settingsServer([])
    renderSettings()
    await screen.findByRole('heading', { name: 'Community sources' })
    expect(screen.queryByRole('list', { name: 'Data licences' })).toBeNull()
  })
})
