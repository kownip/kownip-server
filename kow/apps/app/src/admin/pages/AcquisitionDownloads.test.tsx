import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { acquisitionClient } from '../../testAcquisition'
import type { HeldRelease } from '../api/queries/downloads'
import { GB, MB } from '../../bytes'

const T = '2026-01-01T00:00:00Z'

const clientBase = {
  id: 'c1', name: 'SAB', kind: 'sabnzbd', protocol: 'usenet', host: 'sab.lan', port: 8080, use_tls: false, url_base: '', username: '',
  secret_set: true, secret_problem: null as string | null, category: 'kownip', priority: 1, enabled: true, remove_completed: true, remove_failed: true,
  watch_folder: '', completed_folder: '', on_demand: false, seed_ratio: null, seed_minutes: null, connections: null as number | null, created_at: T, updated_at: T,
  path_mappings: [{ remote_path: '/data', local_path: '/mnt/data' }] as { remote_path: string; local_path: string }[] | undefined,
}

/** moss's indexer, client, search, grab, blocklist and request routes, in memory. */
type Dependents = { files: number; episodes: number; movies: number; open_grabs: number }
const NO_DEPENDENTS: Dependents = { files: 0, episodes: 0, movies: 0, open_grabs: 0 }

/** `dependents`: what `GET .../dependents` answers. `conflict`: the counts of a 409 `client_has_dependents` that a
    DELETE or PUT without `?dependents=` gets. */
function fakeServer(extraClients: Record<string, unknown>[] = [], extraQueue: unknown[] = [], extraRequests: Record<string, unknown>[] = [], opts: { dependents?: Dependents; conflict?: Dependents; requestsOnly?: boolean; indexer?: Record<string, unknown>; indexerTest?: Record<string, unknown>; held?: HeldRelease[]; clientRefusal?: { code: string; message: string; details?: unknown } } = {}) {
  const calls: { method: string; path: string; url: string; body: Record<string, unknown> }[] = []
  let indexers = [{
    id: 'i1', name: 'Feed', kind: 'newznab', protocol: 'usenet', base_url: 'https://feed.example', api_path: '/api', api_key_set: true, secret_problem: null as string | null,
    categories: [2000], extra_query: '', priority: 25, enable_automatic_search: true, enable_interactive_search: true,
    minimum_seeders: 1, limit_period: 'day', search_pages: 3, cache_minutes: 60, query_limit: 100 as number | undefined, caps: null,
    status: {
      state: 'failing', paused_until: '2026-01-01T01:00:00Z' as string | null, grabs_paused_until: null, failures: 2, last_error: 'indexer: HTTP 503', last_error_code: 'http' as string | null,
      last_failure_at: T, queries_used: 40, queries_free_at: T, grabs_used: 0, grabs_free_at: null,
    },
    created_at: T, updated_at: T,
    ...opts.indexer,
  }]
  const clients = [clientBase, ...extraClients.map((extra) => ({ ...clientBase, ...extra }))]
  let requests = [{
    id: 'r1', user_id: 'u2', requested_by: 'Alice', metadata_id: 'm1', title: 'The Movie', year: 2021, kind: 'movie', library_id: 'l1', title_id: null as string | null, profile_id: 'p1', season: null, episodes: [],
    state: 'pending', reason: null, grab_id: null as string | null, approved_by: null, searched_at: null, created_at: T, updated_at: T,
    job_id: null as string | null, episodes_total: null as number | null, episodes_covered: null as number | null,
  }]
  // `requestsOnly`: the extra requests in place of r1, each on r1's fields.
  const extras = extraRequests.map((extra) => ({ ...requests[0]!, ...extra }))
  requests = opts.requestsOnly ? extras : [...requests, ...extras]
  let blocked = [
    { id: 'b1', release_title: 'Bad.Release', info_hash: null, protocol: 'usenet', indexer_id: 'i1', grab_id: 'g0', reason: 'CRC failed', info_url: 'https://feed.example/details/b1' as string | null, created_at: T },
    { id: 'b2', release_title: 'Other.Release', info_hash: null, protocol: 'usenet', indexer_id: 'i1', grab_id: 'g3', reason: 'Bad file', info_url: null, created_at: T },
  ]
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  const grab = (id: string, title: string, state: string, message: string | null) => ({
    id, client_id: 'c1', client_name: 'SAB', client_item_id: `nzo_${id}`, protocol: 'usenet', indexer_id: 'i1', release_title: title, guid: id,
    info_hash: null, info_url: null as string | null, size: 1 * GB, quality: 'webdl-1080p', quality_name: 'WEBDL-1080p', custom_formats: [], languages: [], target: null, state, message, created_at: T, updated_at: T,
  })
  let queue = [{
    ...grab('q1', 'Busy.Release', 'downloading', null),
    live: { status: 'downloading', total_bytes: 2 * GB, remaining_bytes: 500 * MB, eta_seconds: 3900, message: null, seeding: false },
    client_error: null,
  }]
  if (extraQueue.length) queue = [...queue, ...(extraQueue as typeof queue)]
  let held = opts.held ?? []
  let defaults: { library_id: string; profile_id: string }[] = []
  let serverDefaults: { profile_id: string | null; movies_library_id: string | null; shows_library_id: string | null } = { profile_id: 'p1', movies_library_id: null, shows_library_id: null }
  let config = [{
    key: 'KOWNIP_ACQUISITION_REQUIRE_APPROVAL', type: 'enum', value: 'true', source: 'default', default: 'true', writable: true,
    restart_required: false, options: ['true', 'false'], description: 'Requests Need Approval',
  }]
  const fetcher = vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : {}
    calls.push({ method, path, url, body })
    if (path === '/api/v1/admin/qualities') return json(200, { items: [] })
    if (path === '/api/v1/admin/quality-profiles') return json(200, { items: [{ id: 'p1', name: 'HD', items: [], cutoff: 0, upgrade_allowed: false, formats: { min: 0, cutoff: 0, min_upgrade: 1 }, scores: [], created_at: T, updated_at: T }] })
    if (path === '/api/v1/admin/custom-formats') return json(200, { items: [] })
    if (path === '/api/v1/admin/indexers' && method === 'GET') return json(200, { items: indexers })
    if (path === '/api/v1/admin/indexers' && method === 'POST') {
      const made = { ...indexers[0]!, ...body, id: 'i2', api_key_set: !!body.api_key, status: { ...indexers[0]!.status, state: 'ok', failures: 0 } }
      indexers = [...indexers, made]
      return json(201, made)
    }
    if (path === '/api/v1/admin/indexers/i1' && method === 'PUT') {
      // A key sent with the save makes the stored one readable again.
      indexers = indexers.map((i) => (i.id === 'i1' ? { ...i, ...body, secret_problem: body.api_key ? null : i.secret_problem } : i))
      return json(200, indexers[0])
    }
    if (path === '/api/v1/admin/indexers/i1/resume') {
      indexers = indexers.map((i) => (i.id === 'i1' ? { ...i, status: { ...i.status, state: 'ok', failures: 0, paused_until: null } } : i))
      return json(200, indexers[0])
    }
    if (path === '/api/v1/admin/indexer-tests') return json(200, opts.indexerTest ?? { ok: true, caps: { server_title: 'Example', limit_max: 100, limit_default: 50, search: { available: true, params: ['q'] }, tv_search: { available: false, params: [] }, movie_search: { available: false, params: [] }, categories: [] } })
    if (path === '/api/v1/admin/downloaders') return json(200, { items: [] })
    if (path === '/api/v1/admin/download-clients' && method === 'POST') return json(201, { ...clients[0]!, ...body, id: 'c2' })
    if (path === '/api/v1/admin/download-clients') return json(200, { items: clients })
    if (path.startsWith('/api/v1/admin/download-clients/') && path.endsWith('/dependents')) return json(200, opts.dependents ?? NO_DEPENDENTS)
    if (path.startsWith('/api/v1/admin/download-clients/') && method === 'PUT' && opts.clientRefusal) return json(400, { error: opts.clientRefusal })
    if (path.startsWith('/api/v1/admin/download-clients/') && (method === 'PUT' || method === 'DELETE') && opts.conflict && !url.includes('dependents=')) {
      return json(409, { error: { code: 'client_has_dependents', message: 'Library files stream from the download client.', details: opts.conflict } })
    }
    if (path.startsWith('/api/v1/admin/download-clients/') && method === 'DELETE') return new Response(null, { status: 204 })
    if (path.startsWith('/api/v1/admin/download-clients/') && method === 'PUT') {
      const saved = clients.find((c) => path.endsWith(`/${String(c.id)}`))
      // A password sent with the save makes the stored one readable again.
      if (saved && body.secret) saved.secret_problem = null
      return json(200, { ...saved, ...body })
    }
    if (path === '/api/v1/admin/download-clients/c1/items') return json(200, { items: [{ id: 'n1', title: 'Some.Download', category: 'kownip', status: 'downloading', total_bytes: 2 * GB, remaining_bytes: 1 * GB, eta_seconds: 60, output_path: null, local_path: null, message: null, seeding: false }] })
    if (path === '/api/v1/admin/download-client-tests') {
      return json(200, { ok: true, version: '4.3.0', output_dirs: [{ remote: '/downloads/complete', local: '/downloads/complete', readable: false }] })
    }
    if (path === '/api/v1/admin/grabs' && method === 'POST') return json(201, { id: 'g1', client_id: 'c1', client_name: 'SAB', client_item_id: 'n2', protocol: 'usenet', indexer_id: 'i1', release_title: body.title, guid: body.guid, info_hash: null, size: body.size, quality: body.quality, custom_formats: [], languages: [], target: null, state: 'grabbed', message: null, created_at: T, updated_at: T })
    if (path === '/api/v1/admin/grabs' && url.includes('request=r1')) {
      return json(200, { items: [{ ...grab('g4', 'First.Try', 'failed', 'CRC failed'), request_id: 'r1' }, { ...grab('q1', 'Busy.Release', 'downloading', null), request_id: 'r1', created_at: '2026-01-02T00:00:00Z' }], next_cursor: null })
    }
    if (path === '/api/v1/admin/grabs/g4' && method === 'GET') return json(200, { ...grab('g4', 'First.Try', 'failed', 'CRC failed'), request_id: 'r1' })
    if (path === '/api/v1/admin/grabs/g8' && method === 'GET') return json(200, { ...grab('g8', 'Lone.Release', 'imported', null), request_id: null })
    if (path === '/api/v1/admin/grabs') {
      const page = url.includes('cursor=c2')
        ? { items: [grab('g2', 'Older.Release', 'failed', 'CRC failed')], next_cursor: null }
        : { items: [{ ...grab('g1', 'Done.Release', 'imported', null), info_url: 'https://feed.example/details/g1' }], next_cursor: 'c2' }
      return json(200, page)
    }
    if (path === '/api/v1/admin/download-queue') return json(200, { items: queue, held })
    if (path === '/api/v1/admin/held-releases/h1/grab' && method === 'POST') {
      held = []
      return json(201, grab('g7', 'Waiting.Release', 'grabbed', null))
    }
    if (path === '/api/v1/admin/held-releases/h1' && method === 'DELETE') { held = []; return new Response(null, { status: 204 }) }
    if (path === '/api/v1/admin/grabs/q2/import' && method === 'POST') return new Response(null, { status: 202 })
    if (/^\/api\/v1\/admin\/grabs\/[^/]+\/(pause|resume)$/.test(path) && method === 'POST') return new Response(null, { status: 204 })
    if (path === '/api/v1/admin/grabs/q1' && method === 'DELETE') { queue = []; return new Response(null, { status: 204 }) }
    if (path === '/api/v1/libraries') return json(200, { items: [{ id: 'l1', name: 'Films', kind: 'movies' }] })
    if (path === '/api/v1/admin/acquisition-defaults' && method === 'GET') return json(200, serverDefaults)
    if (path === '/api/v1/admin/acquisition-defaults' && method === 'PUT') {
      serverDefaults = { ...serverDefaults, ...body }
      return json(200, serverDefaults)
    }
    if (path === '/api/v1/admin/library-profiles') return json(200, { items: defaults })
    if (path === '/api/v1/admin/libraries/l1/quality-profile' && method === 'PUT') {
      defaults = [{ library_id: 'l1', profile_id: String(body.profile_id) }]
      return json(200, { profile_id: body.profile_id })
    }
    if (path === '/api/v1/admin/config' && method === 'GET') return json(200, { items: config })
    if (path === '/api/v1/admin/config' && method === 'PATCH') {
      config = config.map((c) => (c.key in body ? { ...c, value: body[c.key] } : c))
      return json(200, { items: config })
    }
    if (path === '/api/v1/admin/blocklist') return json(200, { items: blocked })
    if (path === '/api/v1/admin/blocklist/b1') { blocked = blocked.filter((b) => b.id !== 'b1'); return new Response(null, { status: 204 }) }
    if (path === '/api/v1/admin/blocklist/delete' && method === 'POST') {
      const ids = body.ids as string[]
      const deleted = blocked.filter((b) => ids.includes(b.id)).map((b) => b.id)
      blocked = blocked.filter((b) => !ids.includes(b.id))
      return json(200, { deleted })
    }
    // moss filters by `state` (a comma list) and caps the page at `limit`; `total` counts the whole filter. Pending
    // alone is the oldest first, every other list the newest change first.
    if (path === '/api/v1/requests') {
      const query = new URL(url, 'http://moss').searchParams
      const states = query.get('state')?.split(',')
      const limit = Number(query.get('limit') ?? Infinity)
      const oldest = states?.length === 1 && states[0] === 'pending'
      const matching = requests
        .filter((r) => !states || states.includes(r.state))
        .sort((a, b) => (oldest ? a.created_at.localeCompare(b.created_at) : b.updated_at.localeCompare(a.updated_at)))
      return json(200, { items: matching.slice(0, limit), total: matching.length })
    }
    const one = path.match(/^\/api\/v1\/requests\/([^/]+)$/)
    if (one && method === 'GET') {
      const found = requests.find((r) => r.id === one[1])
      return found ? json(200, found) : json(404, { error: { code: 'not_found', message: 'no request' } })
    }
    const act = path.match(/^\/api\/v1\/admin\/requests\/([^/]+)\/(approve|decline|search)$/)
    if (act && method === 'POST') {
      const [, rid, action] = act
      const next = action === 'approve' ? { state: 'grabbed', grab_id: 'g9' } : action === 'decline' ? { state: 'declined', reason: body.reason ?? null } : {}
      requests = requests.map((r) => (r.id === rid ? { ...r, ...next } : r))
      return json(200, requests.find((r) => r.id === rid))
    }
    return json(404, { error: { code: 'not_found', message: `no route ${method} ${path}` } })
  })
  return { fetcher, calls }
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

function renderPage(path: string) {
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const sent = (method: string, path: string) => server.calls.filter((c) => c.method === method && c.path === path)

/** A film's release that waits for the delay. */
const waiting: HeldRelease = {
  id: 'h1', target: { kind: 'movie', library_id: 'l1', title: 'The Film', year: 2021, imdb_id: null, tmdb_id: null }, release_title: 'Waiting.Release', protocol: 'usenet', indexer_id: 'i1', indexer_name: 'Feed', size: 1 * GB,
  quality: 'webdl-1080p', quality_name: 'WEBDL-1080p', custom_formats: [], languages: [], info_url: null, releases: 2,
  due_at: new Date(Date.now() + 3 * 86_400_000).toISOString(), reason: 'delay', message: null, request_id: null, by_hand: false, created_at: T, updated_at: T,
}
const withWaiting = async () => {
  server = fakeServer([], [], [], { held: [waiting] })
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download')
  return within(await screen.findByRole('table', { name: 'Waiting Releases' }))
}

test('a release that waits is under the queue, with until when and why, and can be downloaded at once', async () => {
  const table = await withWaiting()
  expect(table.getByText(/^Waiting until /)).toBeInTheDocument()
  expect(table.getByTitle('For a better release · the best of 2 releases')).toBeInTheDocument()
  fireEvent.click(table.getByRole('button', { name: 'Download Waiting.Release now' }))
  await waitFor(() => expect(sent('POST', '/api/v1/admin/held-releases/h1/grab')).toHaveLength(1))
  // The queue is read again: nothing waits, so the table goes.
  await waitFor(() => expect(screen.queryByRole('table', { name: 'Waiting Releases' })).toBeNull())
})

test.each([false, true])('a waiting release is removed after a question, with the blocklist as a choice (%s)', async (block) => {
  const table = await withWaiting()
  fireEvent.click(table.getByRole('button', { name: 'Remove Waiting.Release' }))
  const dialog = within(await screen.findByRole('alertdialog', { name: 'Remove Waiting.Release?' }))
  expect(sent('DELETE', '/api/v1/admin/held-releases/h1')).toEqual([])
  if (block) fireEvent.click(dialog.getByRole('switch', { name: 'Add the Release to the Blocklist' }))
  fireEvent.click(dialog.getByRole('button', { name: 'Remove' }))
  await waitFor(() => expect(sent('DELETE', '/api/v1/admin/held-releases/h1').map((c) => c.url)).toEqual([`/api/v1/admin/held-releases/h1?blocklist=${block}`]))
  await waitFor(() => expect(screen.queryByRole('table', { name: 'Waiting Releases' })).toBeNull())
})

test('an indexer with an unreadable key shows a warning on its card and in its form', async () => {
  server = fakeServer([], [], [], { indexer: { secret_problem: 'secret_unreadable' } })
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download/indexers')
  const list = await screen.findByRole('list', { name: 'Indexers' })
  // One warning on the card, as its status line, with the warning dot.
  expect(within(list).getAllByText("The saved key can't be read. Enter it again.")).toHaveLength(1)
  expect(list.querySelector('.settings-card-dot')).toHaveAttribute('data-dot', 'warning')
  fireEvent.click(within(list).getByRole('button', { name: 'Edit Feed' }))
  const form = await screen.findByRole('form', { name: 'Edit Feed' })
  expect(within(form).getByText("The saved key can't be read. Enter it again.")).toBeTruthy()
  // Saving a new key clears it: moss answers `secret_problem: null` on the next read.
  fireEvent.change(within(form).getByLabelText('API Key'), { target: { value: 'fresh' } })
  fireEvent.click(within(screen.getByRole('dialog', { name: 'Edit Feed' })).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(screen.queryByRole('form', { name: 'Edit Feed' })).toBeNull())
  await waitFor(() => expect(screen.queryByText("The saved key can't be read. Enter it again.")).toBeNull())
})

test('a refused address shows a plain message in the indexer test', async () => {
  server = fakeServer([], [], [], {
    indexerTest: { ok: false, caps: null, error: { code: 'address_refused', message: 'refused 10.0.0.5' } },
  })
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download/indexers')
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Feed' }))
  const panel = within(await screen.findByRole('dialog', { name: 'Edit Feed' }))
  fireEvent.click(panel.getByRole('button', { name: 'Test' }))
  expect(await panel.findByText('The test failed. kownip refused this address because it is on your own network or a reserved range.')).toBeTruthy()
  expect(panel.queryByText(/10\.0\.0\.5/)).toBeNull()
})

test('shows a paused indexer, resumes it, and saves its limits', async () => {
  renderPage('/download/indexers')
  const list = await screen.findByRole('list', { name: 'Indexers' })
  expect(within(list).getByText(/Paused until .* after 2 failures/)).toBeTruthy()
  expect(within(list).getByText('The indexer answered with an error (HTTP 503). Try again later, or check its URL.')).toBeTruthy()
  expect(within(list).getByText('40 of 100 requests this day')).toBeTruthy()
  fireEvent.click(within(list).getByRole('button', { name: 'Resume Feed' }))
  await waitFor(() => expect(sent('POST', '/api/v1/admin/indexers/i1/resume')).toHaveLength(1))
  await waitFor(() => expect(within(list).queryByRole('button', { name: 'Resume Feed' })).toBeNull())

  fireEvent.click(within(list).getByRole('button', { name: /Add Indexer/ }))
  const form = await screen.findByRole('form', { name: 'Add Indexer' })
  const panel = within(screen.getByRole('dialog', { name: 'Add Indexer' }))
  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Slug' } })
  fireEvent.change(within(form).getByLabelText('URL'), { target: { value: 'https://slug.example' } })
  fireEvent.click(panel.getByRole('button', { name: 'Show Limits' }))
  fireEvent.change(within(form).getByLabelText('Requests'), { target: { value: '50' } })
  fireEvent.change(within(form).getByLabelText('Grabs'), { target: { value: '5' } })
  fireEvent.change(within(form).getByLabelText('Per'), { target: { value: 'hour' } })
  fireEvent.change(within(form).getByLabelText('Result Pages'), { target: { value: '1' } })
  fireEvent.change(within(form).getByLabelText('Keep Results for'), { target: { value: '120' } })
  await waitFor(() => expect(within(form).getByRole('option', { name: 'SAB' })).toBeTruthy())
  fireEvent.change(within(form).getByLabelText('Download Client'), { target: { value: 'c1' } })
  fireEvent.click(panel.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent('POST', '/api/v1/admin/indexers')).toHaveLength(1))
  expect(sent('POST', '/api/v1/admin/indexers')[0]!.body).toMatchObject({
    query_limit: 50, grab_limit: 5, limit_period: 'hour', search_pages: 1, cache_minutes: 120, download_client_id: 'c1',
  })
})

test('the languages of MULTi releases are picked from a list, and a save keeps what the form does not show', async () => {
  server = fakeServer([], [], [], { indexer: { tags: ['anime'], extra_query: 'attrs=poster', multi_languages: ['German'] } })
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download/indexers')
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Feed' }))
  const panel = within(await screen.findByRole('dialog', { name: 'Edit Feed' }))
  fireEvent.click(panel.getByRole('button', { name: 'Languages of MULTi Releases: German' }))
  fireEvent.click(await screen.findByRole('menuitemcheckbox', { name: 'Original' }))
  expect(screen.getByRole('menuitemcheckbox', { name: 'German' })).toBeChecked()
  // A click outside an open menu only closes it.
  fireEvent.keyDown(document, { key: 'Escape' })
  fireEvent.click(panel.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent('PUT', '/api/v1/admin/indexers/i1')).toHaveLength(1))
  expect(sent('PUT', '/api/v1/admin/indexers/i1')[0]!.body).toMatchObject({ multi_languages: ['Original', 'German'], tags: ['anime'], extra_query: 'attrs=poster' })
})

test('shows a client and its queue; path mappings are not a list of their own', async () => {
  renderPage('/download/clients')
  const list = await screen.findByRole('list', { name: 'Download Clients' })
  expect(within(list).getByText('sab.lan:8080')).toBeTruthy()
  expect(screen.queryByRole('heading', { name: /path mappings/i })).toBeNull()
  fireEvent.click(within(list).getByRole('button', { name: 'Queue of SAB' }))
  expect(await screen.findByText('Some.Download')).toBeTruthy()
  expect(screen.getByText(/downloading · 2.0 GB · 1.0 GB left/)).toBeTruthy()
})

describe("a client's path mappings", () => {
  /** Opens the dialog of SAB on its Path mappings section. */
  async function openPaths() {
    renderPage('/download/clients')
    const list = await screen.findByRole('list', { name: 'Download Clients' })
    fireEvent.click(within(list).getByRole('button', { name: 'Edit SAB' }))
    const panel = within(await screen.findByRole('dialog', { name: 'Edit SAB' }))
    const form = within(panel.getByRole('form', { name: 'Edit SAB' }))
    fireEvent.click(within(form.getByRole('tablist', { name: 'Sections' })).getByRole('tab', { name: /Path Mappings/ }))
    return { panel, shown: within(form.getByRole('tabpanel')) }
  }
  const add = (shown: ReturnType<typeof within>, remote: string, local: string) => {
    fireEvent.change(shown.getByLabelText('Remote Path'), { target: { value: remote } })
    fireEvent.change(shown.getByLabelText('Local Path'), { target: { value: local } })
    fireEvent.click(shown.getByRole('button', { name: 'Add Mapping' }))
  }

  test('adds and removes mappings, and Save sends the list with the client', async () => {
    const { panel, shown } = await openPaths()
    const mappings = within(shown.getByRole('list', { name: 'Path Mappings' }))
    expect(mappings.getByText('/data')).toBeTruthy()
    expect(mappings.getByText('/mnt/data')).toBeTruthy()
    expect((shown.getByRole('button', { name: 'Add Mapping' }) as HTMLButtonElement).disabled).toBe(true)
    add(shown, ' /downloads ', '/mnt/dl')
    expect(mappings.getByText('/downloads')).toBeTruthy()
    expect(shown.getByLabelText('Remote Path')).toHaveProperty('value', '')
    // Enter in a field adds the mapping; it does not save the client.
    fireEvent.change(shown.getByLabelText('Remote Path'), { target: { value: '/tv' } })
    fireEvent.change(shown.getByLabelText('Local Path'), { target: { value: '/mnt/tv' } })
    fireEvent.keyDown(shown.getByLabelText('Local Path'), { key: 'Enter' })
    expect(mappings.getByText('/mnt/tv')).toBeTruthy()
    expect(sent('PUT', '/api/v1/admin/download-clients/c1')).toHaveLength(0)
    fireEvent.click(shown.getByRole('button', { name: 'Remove the mapping of /data' }))
    expect(mappings.queryByText('/data')).toBeNull()
    fireEvent.click(panel.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(sent('PUT', '/api/v1/admin/download-clients/c1')).toHaveLength(1))
    expect(sent('PUT', '/api/v1/admin/download-clients/c1')[0]!.body.path_mappings).toEqual([
      { remote_path: '/downloads', local_path: '/mnt/dl' },
      { remote_path: '/tv', local_path: '/mnt/tv' },
    ])
  })

  test('Test sends the mappings that are not saved yet, and an unreadable folder points at them', async () => {
    const { panel, shown } = await openPaths()
    add(shown, '/downloads', '/mnt/dl')
    fireEvent.click(panel.getByRole('button', { name: 'Test' }))
    await waitFor(() => expect(sent('POST', '/api/v1/admin/download-client-tests')).toHaveLength(1))
    expect(sent('POST', '/api/v1/admin/download-client-tests')[0]!.body).toMatchObject({
      id: 'c1',
      path_mappings: [{ remote_path: '/data', local_path: '/mnt/data' }, { remote_path: '/downloads', local_path: '/mnt/dl' }],
    })
    expect(await panel.findByText(/kownip cannot read it; map the folder in Path Mappings/)).toBeTruthy()
  })

  test('a refused mapping opens the Path mappings section with the reason', async () => {
    server = fakeServer([], [], [], { clientRefusal: { code: 'invalid_path_mapping', message: 'path_mappings.0.local_path must be an absolute path', details: { field: 'path_mappings.0.local_path' } } })
    vi.stubGlobal('fetch', server.fetcher)
    renderPage('/download/clients')
    const list = await screen.findByRole('list', { name: 'Download Clients' })
    fireEvent.click(within(list).getByRole('button', { name: 'Edit SAB' }))
    const panel = within(await screen.findByRole('dialog', { name: 'Edit SAB' }))
    const form = within(panel.getByRole('form', { name: 'Edit SAB' }))
    expect(within(form.getByRole('tablist', { name: 'Sections' })).getByRole('tab', { name: 'Connection' })).toHaveProperty('ariaSelected', 'true')
    fireEvent.click(panel.getByRole('button', { name: 'Save' }))
    const tab = await within(form.getByRole('tablist', { name: 'Sections' })).findByRole('tab', { name: /Path Mappings/ })
    await waitFor(() => expect(tab).toHaveProperty('ariaSelected', 'true'))
    expect(within(form.getByRole('tabpanel')).getByRole('alert').textContent).toBe('path_mappings.0.local_path must be an absolute path')
  })

  test('a blackhole has no Path mappings section and sends none', async () => {
    renderPage('/download/clients')
    fireEvent.click(await screen.findByRole('button', { name: 'Add Client' }))
    const panel = within(await screen.findByRole('dialog', { name: 'Add Download Client' }))
    fireEvent.click(panel.getByRole('radio', { name: 'Torrent Blackhole' }))
    fireEvent.click(panel.getByRole('button', { name: 'Next' }))
    const tabs = within(panel.getByRole('tablist', { name: 'Sections' }))
    expect(tabs.getByRole('tab', { name: 'Folders' })).toBeTruthy()
    expect(tabs.queryByRole('tab', { name: /Path Mappings/ })).toBeNull()
    fireEvent.change(panel.getByLabelText('Watch Folder'), { target: { value: '/watch' } })
    fireEvent.change(panel.getByLabelText('Completed Folder'), { target: { value: '/done' } })
    fireEvent.click(panel.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(sent('POST', '/api/v1/admin/download-clients')).toHaveLength(1))
    expect(sent('POST', '/api/v1/admin/download-clients')[0]!.body).not.toHaveProperty('path_mappings')
  })
})

test('selects an engine, edits its settings, and keeps a custom name when changing engines', async () => {
  renderPage('/download/clients')
  fireEvent.click(await screen.findByRole('button', { name: 'Add Client' }))
  const form = within(await screen.findByRole('form', { name: 'Add Download Client' }))
  const panel = within(screen.getByRole('dialog', { name: 'Add Download Client' }))
  const button = (name: string) => panel.getByRole('button', { name })
  const tabs = () => within(form.getByRole('tablist', { name: 'Sections' }))
  const shown = () => within(form.getByRole('tabpanel'))
  const engine = (name: string) => within(form.getByRole('radiogroup', { name: 'Engine' })).getByRole('radio', { name })

  expect(form.getByRole('radio', { name: 'Torrent' })).toHaveProperty('checked', true)
  expect(within(form.getByRole('group', { name: 'Native' })).getByRole('radio', { name: 'Torrent on Demand' })).toBeTruthy()
  expect(within(form.getByRole('group', { name: 'External Torrent Engines' })).getByRole('radio', { name: 'qBittorrent' })).toBeTruthy()
  expect(engine('Torrent Download')).toHaveProperty('checked', true)
  const torrentEngineDetails = form.getByRole('region', { name: 'kownip Torrent Download' })
  expect(within(torrentEngineDetails).getByText(/^The kownip server downloads the full torrent from peers/)).toBeTruthy()
  const torrentEngineTitle = within(torrentEngineDetails).getByRole('heading', { name: 'kownip Torrent Download' })
  expect(torrentEngineTitle.querySelector('svg.acq-pick-wordmark')).toHaveAttribute('aria-hidden', 'true')
  expect(torrentEngineDetails.querySelector('[data-native="engine"] .acq-native-mark')).toBeTruthy()
  expect(form.queryByRole('tablist')).toBeNull()
  expect(form.getByRole('link', { name: 'librqbit' })).toHaveProperty('href', 'https://github.com/ikatson/rqbit')
  expect(form.queryByRole('heading', { name: 'What Stays on Disk' })).toBeNull()
  fireEvent.click(engine('Torrent on Demand'))
  const torrentDavDetails = form.getByRole('region', { name: 'kownip Torrent on Demand' })
  expect(within(torrentDavDetails).getByText(/^The kownip server adds a stream link/)).toBeTruthy()
  expect(torrentDavDetails.querySelector('[data-native="dav"] .acq-native-mark')).toBeTruthy()
  expect(form.getByRole('link', { name: 'librqbit' })).toHaveProperty('href', 'https://github.com/ikatson/rqbit')
  expect(form.getByRole('heading', { name: 'What Stays on Disk' })).toBeTruthy()
  expect(form.getByText(/saves the \.torrent metadata/)).toBeTruthy()
  fireEvent.click(engine('Torrent Download'))
  // kownip's own downloaders have no form here: Next opens a form of their own.
  expect(panel.queryByRole('button', { name: 'Save' })).toBeNull()
  expect(button('Next')).toBeTruthy()

  fireEvent.click(engine('qBittorrent'))
  const details = form.getByRole('region', { name: 'qBittorrent' })
  expect(details).toHaveProperty('tabIndex', 0)
  expect(within(details).getByRole('heading', { name: 'Search and RSS' })).toBeTruthy()
  expect(within(details).getByText('Torrent · External Installation')).toBeTruthy()
  expect(within(details).getByText('Install and run qBittorrent yourself.')).toBeTruthy()
  expect(within(details).getByText('Enable the Web UI in qBittorrent.')).toBeTruthy()
  const homepage = within(details).getByRole('link', { name: 'Open the qBittorrent website' })
  expect(homepage).toHaveProperty('href', 'https://www.qbittorrent.org/')
  expect(within(homepage).getByRole('heading', { name: 'qBittorrent' })).toBeTruthy()
  expect(homepage.querySelector('img')).toBeTruthy()
  fireEvent.click(button('Next'))
  expect(document.activeElement).toBe(form.getByRole('heading', { name: 'Engine' }))
  expect(form.getByLabelText('Name')).toHaveProperty('value', 'qBittorrent')
  expect(shown().getByLabelText('Host')).toBeTruthy()
  // Nothing of kownip's own engines is in an external client's form.
  for (const label of ['Connections', 'Connections Kept Open', 'Stop Seeding at Ratio']) expect(shown().queryByLabelText(label)).toBeNull()
  fireEvent.click(tabs().getByRole('tab', { name: 'Cleanup' }))
  expect(shown().getByRole('switch', { name: 'Remove Failed Downloads' })).toBeTruthy()
  expect(shown().queryByLabelText('Host')).toBeNull()
  fireEvent.change(form.getByLabelText('Name'), { target: { value: 'Stream' } })

  fireEvent.click(button('Change Engine'))
  fireEvent.click(form.getByRole('radio', { name: 'Usenet' }))
  expect(engine('Usenet Download')).toHaveProperty('checked', true)
  expect(form.getByText(/^The kownip server reads the \.nzb and downloads the full release/)).toBeTruthy()
  expect(form.getByRole('link', { name: 'InfiniDysk' })).toHaveProperty('href', 'https://github.com/infinidysk/infinidysk')
  expect(form.queryByRole('heading', { name: 'What Stays on Disk' })).toBeNull()
  fireEvent.click(engine('Usenet Blackhole'))
  expect(form.getByText('Install and run a separate download client that supports a watch folder.')).toBeTruthy()
  fireEvent.click(engine('Usenet on Demand'))
  expect(form.getByRole('heading', { name: 'kownip Usenet on Demand' })).toBeTruthy()
  expect(form.getByText(/^The kownip server reads the \.nzb and checks the file layout/)).toBeTruthy()
  expect(form.getByRole('heading', { name: 'What Stays on Disk' })).toBeTruthy()
  expect(form.getByText(/saves the \.nzb/)).toBeTruthy()
  fireEvent.click(within(form.getByRole('group', { name: 'External Usenet Engines' })).getByRole('radio', { name: 'SABnzbd' }))
  expect(form.getByRole('heading', { name: '16 languages' })).toBeTruthy()
  expect(form.getByText('Install and run SABnzbd yourself.')).toBeTruthy()
  expect(form.getByText('Copy the API key from Config → General.')).toBeTruthy()
  fireEvent.click(button('Next'))
  expect(form.getByLabelText('Name')).toHaveProperty('value', 'Stream')
  expect(form.getByLabelText('Name')).toHaveProperty('placeholder', 'SABnzbd')
  expect(tabs().getByRole('tab', { name: 'Connection' })).toHaveProperty('ariaSelected', 'true')
  fireEvent.change(shown().getByLabelText('Host'), { target: { value: 'sab.example' } })
  fireEvent.click(button('Save'))
  await waitFor(() => expect(sent('POST', '/api/v1/admin/download-clients')).toHaveLength(1))
  const body = sent('POST', '/api/v1/admin/download-clients')[0]!.body
  expect(body).toMatchObject({ name: 'Stream', kind: 'sabnzbd', host: 'sab.example' })
  for (const key of ['on_demand', 'connections', 'idle_connections', 'seed_ratio']) expect(body).not.toHaveProperty(key)
})

test('saves a new external client under the name of its engine', async () => {
  renderPage('/download/clients')
  fireEvent.click(await screen.findByRole('button', { name: 'Add Client' }))
  const panel = within(await screen.findByRole('dialog', { name: 'Add Download Client' }))
  fireEvent.click(panel.getByRole('radio', { name: 'qBittorrent' }))
  fireEvent.click(panel.getByRole('button', { name: 'Next' }))
  fireEvent.change(panel.getByLabelText('Host'), { target: { value: 'qbit.lan' } })
  fireEvent.click(panel.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent('POST', '/api/v1/admin/download-clients')).toHaveLength(1))
  expect(sent('POST', '/api/v1/admin/download-clients')[0]!.body).toMatchObject({ name: 'qBittorrent', kind: 'qbittorrent', host: 'qbit.lan' })
})

test('an external client keeps its tags when it is saved again', async () => {
  server = fakeServer([{ id: 'c3', name: 'Qbit', kind: 'qbittorrent', host: 'qbit.lan', tags: ['anime'] }], [], [])
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download/clients')
  const list = await screen.findByRole('list', { name: 'Download Clients' })
  fireEvent.click(within(list).getByRole('button', { name: 'Edit Qbit' }))
  fireEvent.click(within(await screen.findByRole('dialog', { name: 'Edit Qbit' })).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent('PUT', '/api/v1/admin/download-clients/c3')).toHaveLength(1))
  expect(sent('PUT', '/api/v1/admin/download-clients/c3')[0]!.body).toMatchObject({ tags: ['anime'] })
})

test('the Downloads page is the queue, with no tabs or page buttons; its other pages share one tab strip', async () => {
  renderPage('/download')
  expect(await screen.findByRole('table', { name: 'Queue' })).toBeTruthy()
  expect(screen.queryByRole('tab')).toBeNull()
  expect(screen.queryByRole('button', { name: 'History' })).toBeNull()
  cleanup()
  renderPage('/download/history')
  expect((await screen.findAllByText('Done.Release')).length).toBeGreaterThan(0)
  expect(screen.getAllByRole('tab').map((t) => t.textContent)).toEqual(['History', 'Blocklist', 'Indexers', 'Clients'])
  fireEvent.click(screen.getByRole('tab', { name: 'Blocklist' }))
  expect(await screen.findByRole('button', { name: 'Remove Bad.Release from the blocklist' })).toBeTruthy()
})

test('a release with an indexer page links to it in History, its details and the Blocklist; one without is plain text', async () => {
  renderPage('/download/history')
  const history = await screen.findByRole('table', { name: 'History' })
  const link = await within(history).findByRole('link', { name: 'Open Done.Release on Feed' })
  expect(link).toHaveAttribute('href', 'https://feed.example/details/g1')
  expect(link).toHaveAttribute('target', '_blank')
  expect(link).toHaveAttribute('rel', 'noopener noreferrer')
  fireEvent.click(within(history).getByRole('button', { name: 'Details of Done.Release' }))
  const details = await screen.findByRole('dialog', { name: 'Download Details' })
  expect(within(details).getByRole('link', { name: 'Open Done.Release on Feed' })).toHaveTextContent('feed.example')
  cleanup()
  renderPage('/download/blocklist')
  const blocklist = await screen.findByRole('table', { name: 'Blocklist' })
  expect(await within(blocklist).findByRole('link', { name: 'Open Bad.Release on Feed' })).toHaveAttribute('href', 'https://feed.example/details/b1')
  expect(within(blocklist).getByText('Other.Release').tagName).toBe('SPAN')
  expect(within(blocklist).getAllByRole('link')).toHaveLength(1)
})

describe('on a phone', () => {
  beforeEach(() => vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: () => {}, removeEventListener: () => {} })))

  test('History is a table of short rows that sorts, and a tap on a row opens its details in a bottom sheet', async () => {
    renderPage('/download/history')
    const table = await screen.findByRole('table', { name: 'History' })
    const row = (await within(table).findByText('Done.Release')).closest('tr')!
    expect(within(table).getAllByRole('columnheader').map((h) => h.textContent)).toEqual(['Title', 'Date'])
    expect(row).toHaveTextContent('Imported · WEBDL-1080p')
    expect(within(row).queryByRole('link')).toBeNull()
    expect(within(row).queryByRole('button')).toBeNull()
    fireEvent.click(row)
    const details = await screen.findByRole('dialog', { name: 'Download Details' })
    expect(details.querySelector('.drawer-bottom')).toBeTruthy()
    expect(within(details).getByRole('link', { name: 'Open Done.Release on Feed' })).toBeTruthy()
    fireEvent.click(within(details).getByRole('button', { name: 'Close' }))
    expect(screen.queryByRole('dialog')).toBeNull()
  })

  test('a tap on a Blocklist row opens the entry, which can be removed there; in select mode a tap selects', async () => {
    renderPage('/download/blocklist')
    const table = await screen.findByRole('table', { name: 'Blocklist' })
    const row = (await within(table).findByText('Bad.Release')).closest('tr')!
    expect(row).toHaveTextContent('CRC failed')
    fireEvent.click(screen.getByRole('button', { name: 'Select Mode' }))
    fireEvent.click(row)
    expect(row).toHaveAttribute('data-selected')
    expect(screen.queryByRole('dialog')).toBeNull()
    fireEvent.keyDown(document.body, { key: 'Escape' })
    await waitFor(() => expect(row).not.toHaveAttribute('data-selected'))
    fireEvent.click(row)
    const details = await screen.findByRole('dialog', { name: 'Blocked Release' })
    fireEvent.click(within(details).getByRole('button', { name: 'Remove From Blocklist' }))
    const question = await screen.findByRole('alertdialog', { name: 'Remove 1 entry from the blocklist?' })
    expect(sent('POST', '/api/v1/admin/blocklist/delete')).toHaveLength(0)
    fireEvent.click(within(question).getByRole('button', { name: 'Remove' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
    expect(sent('POST', '/api/v1/admin/blocklist/delete')[0]!.body).toEqual({ ids: ['b1'] })
    await waitFor(() => expect(within(table).queryByText('Bad.Release')).toBeNull())
  })
})

test('the button of a Blocklist row asks before it removes the entry', async () => {
  renderPage('/download/blocklist')
  const table = await screen.findByRole('table', { name: 'Blocklist' })
  await within(table).findByText('Bad.Release')
  const button = screen.getByRole('button', { name: 'Remove Bad.Release from the blocklist' })
  fireEvent.click(button)
  const first = await screen.findByRole('alertdialog', { name: 'Remove 1 entry from the blocklist?' })
  expect(first).toHaveTextContent('Bad.Release')
  fireEvent.click(within(first).getByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
  expect(sent('POST', '/api/v1/admin/blocklist/delete')).toHaveLength(0)
  fireEvent.click(button)
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove' }))
  await waitFor(() => expect(within(table).queryByText('Bad.Release')).toBeNull())
  expect(sent('POST', '/api/v1/admin/blocklist/delete')[0]!.body).toEqual({ ids: ['b1'] })
})

test('the Blocklist removes the selected entries in one call, after a confirm', async () => {
  renderPage('/download/blocklist')
  const table = await screen.findByRole('table', { name: 'Blocklist' })
  await within(table).findByText('Other.Release')
  fireEvent.click(screen.getByRole('button', { name: 'Select Mode' }))
  fireEvent.click(within(table).getByText('Other.Release').closest('tr')!)
  fireEvent.click(within(table).getByRole('link', { name: 'Open Bad.Release on Feed' }).closest('td')!)
  fireEvent.click(screen.getByRole('button', { name: 'Remove 2 Entries From the Blocklist' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Remove 2 entries from the blocklist?' })
  expect(sent('POST', '/api/v1/admin/blocklist/delete')).toHaveLength(0)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Remove' }))
  expect(await screen.findByText('No release is blocked.')).toBeTruthy()
  expect(sent('POST', '/api/v1/admin/blocklist/delete')).toHaveLength(1)
  expect([...(sent('POST', '/api/v1/admin/blocklist/delete')[0]!.body.ids as string[])].sort()).toEqual(['b1', 'b2'])
})

test('the queue shows live progress, and a download can be removed and blocked', async () => {
  renderPage('/download')
  const table = await screen.findByRole('table', { name: 'Queue' })
  expect(await within(table).findByText('Busy.Release')).toBeTruthy()
  expect(within(table).getByText('Downloading')).toHaveClass('tone-positive')
  expect(within(table).getByText('75%')).toBeTruthy()
  // The sizes and the time left are parts of the line under the bar, which wraps between them.
  const detail = within(table).getByText('1.5 of 2.0 GB').closest('.dl-detail')!
  expect([...detail.querySelectorAll('.dl-detail-part')].map((p) => p.textContent)).toEqual(['1.5 of 2.0 GB', '1 h 5 min left'])
  expect(within(table).getByText('WEBDL-1080p').closest('.pill')).toHaveClass('pill', 'neutral')
  expect(screen.getByText('in the queue', { exact: false }).closest('.dl-summary')).toHaveTextContent(/^1 in the queue1 downloading500 MB left$/)
  fireEvent.click(within(table).getByRole('button', { name: 'Remove Busy.Release' }))
  const dialog = await screen.findByRole('alertdialog')
  expect(within(dialog).getByRole('switch', { name: 'Add the Release to the Blocklist' })).toHaveAttribute('aria-checked', 'true')
  fireEvent.click(within(dialog).getByRole('button', { name: 'Remove' }))
  expect(await screen.findByText('Nothing is downloading.')).toBeTruthy()
  expect(server.calls.some((c) => c.method === 'DELETE' && c.path === '/api/v1/admin/grabs/q1')).toBe(true)
  expect(server.fetcher.mock.calls.some(([u]) => String(u).includes('/grabs/q1?blocklist=search'))).toBe(true)
})

test('the queue shows the quality key when moss sends no name for it', async () => {
  server = fakeServer([], [{ ...{ id: 'q9', client_id: 'c1', client_name: 'SAB', client_item_id: 'nzo_q9', protocol: 'usenet', indexer_id: 'i1', release_title: 'Odd.Release', guid: 'q9', info_hash: null, size: 1, quality: 'odd-key', quality_name: null, custom_formats: [], languages: [], target: null, state: 'downloading', message: null, created_at: T, updated_at: T }, live: { status: 'downloading', total_bytes: 100, remaining_bytes: 50, eta_seconds: 10, message: null, seeding: false }, client_error: null, can_pause: true }])
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download')
  const table = await screen.findByRole('table', { name: 'Queue' })
  expect(await within(table).findByText('odd-key')).toBeTruthy()
  // The client's time left of under a minute.
  const row = within(table).getByText('odd-key').closest('tr')!
  expect(within(row).getByText('under a minute left')).toBeTruthy()
})

describe('the Requests page', () => {
  const at = (minutes: number) => new Date(Date.parse(T) + minutes * 60_000).toISOString()
  /** A fresh server with `extra` requests; `only` drops the server's own waiting request r1. */
  const useServer = (extra: Record<string, unknown>[], only = false) => {
    cleanup()
    server = fakeServer([], [], extra, { requestsOnly: only })
    vi.stubGlobal('fetch', server.fetcher)
  }
  const section = (name: string) => screen.findByRole('region', { name })

  test('Decline asks first and sends the reason; with no reason it sends none', async () => {
    useServer([{ id: 'r2', title: 'Second' }])
    renderPage('/requests')
    const waiting = await section('Waiting for Approval')
    fireEvent.click(within(waiting).getByRole('button', { name: 'Decline The Movie (2021)' }))
    const dialog = await screen.findByRole('alertdialog', { name: 'Decline the request?' })
    expect(sent('POST', '/api/v1/admin/requests/r1/decline')).toHaveLength(0)
    fireEvent.change(within(dialog).getByLabelText('Reason'), { target: { value: 'Not on this server' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Decline' }))
    await waitFor(() => expect(sent('POST', '/api/v1/admin/requests/r1/decline')).toHaveLength(1))
    expect(sent('POST', '/api/v1/admin/requests/r1/decline')[0]!.body).toEqual({ reason: 'Not on this server' })
    expect(await screen.findByText('Declined the request.')).toBeTruthy()
    await waitFor(() => expect(screen.queryByRole('alertdialog', { name: 'Decline the request?' })).toBeNull())

    fireEvent.click(within(await section('Waiting for Approval')).getByRole('button', { name: 'Decline Second (2021)' }))
    const again = await screen.findByRole('alertdialog', { name: 'Decline the request?' })
    expect(within(again).getByLabelText('Reason')).toHaveValue('')
    fireEvent.click(within(again).getByRole('button', { name: 'Decline' }))
    await waitFor(() => expect(sent('POST', '/api/v1/admin/requests/r2/decline')).toHaveLength(1))
    expect(sent('POST', '/api/v1/admin/requests/r2/decline')[0]!.body).toEqual({})
  })

  test('the request pictures are asked of moss at the width of the place that draws them', async () => {
    vi.stubGlobal('devicePixelRatio', 3)
    useServer([
      { id: 'r2', title: 'Ashfall', poster_url: '/images/requests/r2/poster', backdrop_url: '/images/requests/r2/backdrop', logo_url: '/images/requests/r2/logo' },
      { id: 'r4', title: 'Harbor', state: 'available', poster_url: '/images/requests/r4/poster', updated_at: at(1) },
      { id: 'r6', title: 'Quay', state: 'wanted', poster_url: '/images/requests/r6/poster' },
    ])
    renderPage('/requests')
    const waiting = await section('Waiting for Approval')
    const rich = within(waiting).getAllByRole('listitem')[1]!
    expect(rich.querySelector('img.rq-card-backdrop')!.getAttribute('src')).toMatch(/backdrop\?w=1280$/) // 400px at 3 times
    expect(within(rich).getByRole('img', { name: 'Ashfall' }).getAttribute('src')).toMatch(/logo\?w=960$/) // 220px
    const progress = await section('In Progress')
    expect(progress.querySelector('.rq-thumb img')!.getAttribute('src')).toMatch(/poster\?w=320$/) // 36px
    const added = await section('Recently Added')
    expect(added.querySelector('img')!.getAttribute('src')).toMatch(/\/images\/requests\/r4\/poster\?w=640$/) // 110px
  })

  test('the request table links a title that a library holds to its page; one that no library holds opens its card', async () => {
    useServer([
      { id: 'r2', title: 'Ashfall', state: 'wanted', title_id: 'm2' },
      { id: 'r3', title: 'Quay', state: 'wanted' },
    ], true)
    renderPage('/requests?state=wanted,grabbed')
    const table = await screen.findByRole('table', { name: 'In Progress' })
    expect(await within(table).findByRole('link', { name: 'Ashfall (2021)' })).toHaveAttribute('href', '/title/m2')
    expect(within(table).queryByRole('link', { name: 'Quay (2021)' })).toBeNull()
    const title = within(table).getByRole('button', { name: 'Quay (2021)' })
    expect(server.calls.filter((c) => c.path.startsWith('/api/v1/metadata/'))).toEqual([])
    fireEvent.click(title)
    expect(await screen.findByRole('dialog', { name: 'Quay' })).toBeInTheDocument()
  })

  test('every section opens a title: its page when a library holds it, else its card', async () => {
    useServer([
      { id: 'r2', title: 'Ashfall', state: 'wanted', title_id: 'm2' },
      { id: 'r3', title: 'Quay', state: 'pending' },
      { id: 'r4', title: 'Harbor', state: 'available', title_id: 'm4', updated_at: at(1) },
      { id: 'r5', title: 'Pier', state: 'available', updated_at: at(2) },
      { id: 'r6', title: 'Paths', state: 'cancelled', reason: 'the film was deleted' },
    ], true)
    renderPage('/requests')
    expect(within(await section('In Progress')).getByRole('link', { name: 'Ashfall' })).toHaveAttribute('href', '/title/m2')
    const added = within(await section('Recently Added'))
    expect(added.getByRole('link', { name: /Harbor/ })).toHaveAttribute('href', '/title/m4')
    const cards = [within(await section('Waiting for Approval')).getByRole('button', { name: 'Quay' }), added.getByRole('button', { name: /Pier/ })]
    fireEvent.click(screen.getByRole('button', { name: 'Show Closed Requests' }))
    cards.push(screen.getByRole('button', { name: 'Paths (2021)' }))
    for (const [i, name] of ['Quay', 'Pier', 'Paths'].entries()) {
      fireEvent.click(cards[i]!)
      const card = await screen.findByRole('dialog', { name })
      fireEvent.click(within(card).getByRole('button', { name: 'Close' }))
      await waitFor(() => expect(screen.queryByRole('dialog', { name })).toBeNull())
    }
  })

  test('nothing waiting while a request is in progress: Waiting is one quiet line', async () => {
    useServer([{ id: 'r2', title: 'Ashfall', state: 'wanted' }], true)
    renderPage('/requests')
    expect(await section('In Progress')).toBeTruthy()
    expect(screen.queryByRole('region', { name: 'Waiting for Approval' })).toBeNull()
    expect(screen.getByText('No request waits for approval.').closest('.rq-quiet')).toHaveTextContent(/^Waiting for Approval/)
    expect(screen.queryByText('All Caught Up')).toBeNull()
  })

  test('the request settings are their own page, without tabs', async () => {
    renderPage('/requests/settings')
    expect(await settingRow('Requests Need Approval')).toBeTruthy()
    expect(screen.queryByRole('tab')).toBeNull()
    expect(screen.queryByRole('region', { name: 'Waiting for Approval' })).toBeNull()
  })
})

/** The row of the General tab's setting named `name`. */
const settingRow = async (name: string) => (await screen.findByText(name, { selector: '.kow-set-name' })).closest('li') as HTMLElement

/** Opens the menu of a row's control and picks `choice`. */
const choose = async (row: HTMLElement, choice: string) => {
  fireEvent.click(within(row).getByRole('button'))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: choice }))
}

test('the request settings change approval, the defaults and a library default profile, each row with its stamp', async () => {
  renderPage('/requests/settings')
  const approval = within(await settingRow('Requests Need Approval')).getByRole('switch')
  expect(approval).toHaveAttribute('aria-checked', 'true')
  fireEvent.click(approval)
  await waitFor(() => expect(sent('PATCH', '/api/v1/admin/config')).toHaveLength(1))
  expect(sent('PATCH', '/api/v1/admin/config')[0]!.body).toEqual({ KOWNIP_ACQUISITION_REQUIRE_APPROVAL: 'false' })
  await waitFor(() => expect(within(approval.closest('li')!).getByRole('switch')).toHaveAttribute('aria-checked', 'false'))
  expect(await within(approval.closest('li')!).findByText('Saved')).toBeTruthy()

  const films = await settingRow('Default Library for Movies')
  await waitFor(() => expect(within(films).getByRole('button', { name: 'Default Library for Movies: None' })).not.toBeDisabled())
  await choose(films, 'Films')
  await waitFor(() => expect(sent('PUT', '/api/v1/admin/acquisition-defaults')).toHaveLength(1))
  expect(sent('PUT', '/api/v1/admin/acquisition-defaults')[0]!.body).toEqual({ movies_library_id: 'l1' })
  expect(await within(films).findByText('Saved')).toBeTruthy()

  const library = await settingRow('Films')
  await waitFor(() => expect(within(library).getByRole('button', { name: 'Profile for Films: The default (HD)' })).not.toBeDisabled())
  await choose(library, 'HD')
  await waitFor(() => expect(sent('PUT', '/api/v1/admin/libraries/l1/quality-profile')).toHaveLength(1))
  expect(sent('PUT', '/api/v1/admin/libraries/l1/quality-profile')[0]!.body).toEqual({ profile_id: 'p1' })
  await waitFor(() => expect(within(library).getByRole('button', { name: 'Profile for Films: HD' })).toBeTruthy())
})

test('queueStatus: the stage names of the title page, moss\'s import state first', async () => {
  const { queueStatus, progress } = await import('./acquisition/queueModel')
  type Entry = Parameters<typeof queueStatus>[0]
  const live = { status: 'downloading', total_bytes: 2 * GB, remaining_bytes: 500 * MB, eta_seconds: 60, message: null, seeding: false }
  const e = (over: Record<string, unknown>) => ({ state: 'downloading', client_name: 'SAB', client_error: null, live, ...over }) as unknown as Entry
  expect(queueStatus(e({}))).toBe('Downloading')
  expect(queueStatus(e({ live: { ...live, status: 'queued' } }))).toBe('Sent to SAB')
  const checking = e({ live: { ...live, status: 'checking', step: 'Reading PAR2', step_percent: 40 } })
  expect(queueStatus(checking)).toBe('Verifying · Reading PAR2 · 40%')
  expect(progress(checking)).toBe('')
  expect(queueStatus(e({ live: { ...live, status: 'checking', step: null, step_percent: null } }))).toBe('Verifying')
  expect(queueStatus(e({ live: { ...live, status: 'paused' } }))).toBe('Paused')
  expect(queueStatus(e({ live: { ...live, status: 'warning' } }))).toBe('Stalled')
  expect(queueStatus(e({ live: { ...live, status: 'failed' } }))).toBe('Download Failed')
  expect(queueStatus(e({ live: { ...live, status: 'completed' } }))).toBe('Importing')
  expect(queueStatus(e({ state: 'completed', live: null }))).toBe('Importing')
  expect(queueStatus(e({ state: 'importing', live: { ...live, status: 'completed' } }))).toBe('Importing')
  expect(queueStatus(e({ state: 'imported', live: { ...live, status: 'completed', seeding: true } }))).toBe('Adding to Library')
  expect(queueStatus(e({ state: 'import_failed' }))).toBe('Import Failed')
  expect(queueStatus(e({ live: { ...live, seeding: true } }))).toBe('Seeding')
  expect(queueStatus(e({ live: null, client_error: 'refused' }))).toBe('Client Not Reached')
})

describe('download row helpers', () => {
  const live = { status: 'downloading', total_bytes: 2.2 * GB, remaining_bytes: 0.8 * GB, eta_seconds: 240, message: null, seeding: false, step: null, step_percent: null }
  const entry = async () => {
    const mod = await import('./acquisition/queueModel')
    type Entry = Parameters<typeof mod.statusTone>[0]
    const e = (over: Record<string, unknown>) => ({ state: 'downloading', release_title: 'Rel', target: null, client_name: 'SAB', client_error: null, message: null, live, ...over }) as unknown as Entry
    return { ...mod, e }
  }

  const ids = { imdb_id: null, tmdb_id: null }

  test('episodeLabel: one episode, an absolute number, a range, a season pack, a film, no target', async () => {
    const { episodeLabel } = await import('./acquisition/queueModel')
    const ep = (season: number | undefined, episodes: { number: number; title: string; absolute?: number }[]) => ({ kind: 'episode' as const, library_id: 'l', title: 'S', year: null, ...ids, season, episodes })
    expect(episodeLabel(ep(3, [{ number: 12, title: 'The Long Night' }]))).toEqual({ main: '3x12', sub: 'The Long Night' })
    expect(episodeLabel(ep(3, [{ number: 12, absolute: 60, title: '' }]))).toEqual({ main: '3x12', absolute: 60 })
    expect(episodeLabel(ep(2, Array.from({ length: 10 }, (_, i) => ({ number: 10 - i, title: `E${10 - i}` }))))).toEqual({ main: '2x01–10', sub: '10 episodes' })
    expect(episodeLabel(ep(2, []))).toEqual({ main: 'Season 2' })
    expect(episodeLabel({ kind: 'movie', library_id: 'l', title: 'Dune', year: null, ...ids })).toEqual({ main: 'Movie' })
    expect(episodeLabel(null)).toBeNull()
  })

  test('titleHref and episodeHref: the row the grab names, its first episode; nothing without the ids', async () => {
    const { titleHref, episodeHref } = await import('./acquisition/queueModel')
    const show = { kind: 'episode' as const, library_id: 'l', title: 'S', year: null, ...ids, title_id: 'se1', season: 2, episodes: [{ number: 5, title: 'Five', id: 'ep5' }, { number: 3, title: 'Three', id: 'ep3' }] }
    expect(titleHref(show)).toBe('/title/se1')
    expect(episodeHref(show)).toBe('/title/se1?episode=ep3')
    expect(episodeHref({ ...show, episodes: [] })).toBeNull()
    expect(episodeHref({ ...show, episodes: [{ number: 3, title: 'Three' }] })).toBeNull()
    const film = { kind: 'movie' as const, library_id: 'l', title: 'Dune', year: null, ...ids, title_id: 'm1' }
    expect(titleHref(film)).toBe('/title/m1')
    expect(episodeHref(film)).toBeNull()
    expect(titleHref({ kind: 'movie', library_id: 'l', title: 'Dune', year: null, ...ids })).toBeNull()
    expect(titleHref(null)).toBeNull()
  })

  test('statusTone: green while it moves, amber when it waits, red when it needs you', async () => {
    const { statusTone, e } = await entry()
    expect(statusTone(e({}))).toBe('positive')
    expect(statusTone(e({ state: 'importing' }))).toBe('positive')
    expect(statusTone(e({ live: { ...live, status: 'paused' } }))).toBe('warning')
    expect(statusTone(e({ live: { ...live, status: 'warning' } }))).toBe('warning')
    expect(statusTone(e({ live: { ...live, status: 'checking', step: 'Waiting for the Usenet provider' } }))).toBe('warning')
    expect(statusTone(e({ live: { ...live, status: 'failed' } }))).toBe('negative')
    expect(statusTone(e({ state: 'import_failed' }))).toBe('negative')
    expect(statusTone(e({ live: null, client_error: 'refused' }))).toBe('negative')
    expect(statusTone(e({ live: { ...live, status: 'queued' } }))).toBe('muted')
    expect(statusTone(e({ live: { ...live, status: 'checking', step: 'Checking articles' } }))).toBe('muted')
    expect(statusTone(e({ live: null }))).toBe('muted')
  })

  test('statusWord: the status of queueStatus without the check\'s step or the client\'s name', async () => {
    const { statusWord, e } = await entry()
    expect(statusWord(e({ live: { ...live, status: 'checking', step: 'Reading PAR2', step_percent: 40 } }))).toBe('Verifying')
    expect(statusWord(e({ live: { ...live, status: 'checking', step: 'Waiting to verify', step_percent: 0 } }))).toBe('Waiting to verify')
    expect(statusWord(e({ live: { ...live, status: 'queued', step: 'Waiting to download' } }))).toBe('Waiting to download')
    expect(statusWord(e({ live: { ...live, status: 'checking', step: 'Extracting', step_percent: 10 } }))).toBe('Extracting')
    expect(statusWord(e({ live: { ...live, status: 'queued' } }))).toBe('Sent to Client')
    expect(statusWord(e({ state: 'import_failed' }))).toBe('Import Failed')
    expect(statusWord(e({}))).toBe('Downloading')
  })

  test('progressPercent: the download\'s percent, the check\'s while it checks, none when unknown or failed', async () => {
    const { progressPercent, e } = await entry()
    expect(progressPercent(e({}))).toBe(63)
    expect(progressPercent(e({ live: { ...live, status: 'checking', step: 'Reading PAR2', step_percent: 40.7 } }))).toBe(40)
    expect(progressPercent(e({ live: { ...live, status: 'checking', step: 'Waiting for the Usenet provider', step_percent: 0 } }))).toBeNull()
    expect(progressPercent(e({ live: { ...live, status: 'checking', step: 'Waiting to verify', step_percent: 0 } }))).toBeNull()
    expect(progressPercent(e({ live: { ...live, status: 'queued', step: 'Waiting to download' } }))).toBeNull()
    expect(progressPercent(e({ live: { ...live, total_bytes: null } }))).toBeNull()
    expect(progressPercent(e({ state: 'import_failed' }))).toBeNull()
    expect(progressPercent(e({ live: null }))).toBeNull()
  })

  test('timeLeft: minutes and hours left, under a minute, nothing when unknown', async () => {
    const { timeLeft } = await entry()
    expect(timeLeft(180)).toBe('3 min left')
    expect(timeLeft(3900)).toBe('1 h 5 min left')
    expect(timeLeft(59)).toBe('under a minute left')
    expect(timeLeft(null)).toBe('')
  })

  test('statusDetail: sizes and time left, the step, the client, or the error', async () => {
    const { statusDetail, e } = await entry()
    expect(statusDetail(e({}))).toEqual({ text: '1.4 of 2.2 GB · 4 min left', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'paused', eta_seconds: null } }))).toEqual({ text: '1.4 of 2.2 GB', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'checking', step: 'Reading PAR2', step_percent: 40 } }))).toEqual({ text: 'Reading PAR2', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'checking', step: 'Waiting for the Usenet provider', eta_seconds: 120 } }))).toEqual({ text: 'Waiting for the Usenet provider · retrying in 2 min', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'checking', step: 'Waiting to verify', step_percent: 0 } }))).toEqual({ text: 'Other releases are checked first', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'queued', step: 'Waiting to download' } }))).toEqual({ text: 'Other releases are downloaded first', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'checking', step: 'Repairing', step_percent: 10 } }))).toEqual({ text: 'Rebuilding the missing parts', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'queued' } }))).toEqual({ text: 'SAB · 2.2 GB', error: false })
    expect(statusDetail(e({ live: { ...live, status: 'warning', message: 'No seeds' } }))).toEqual({ text: '1.4 of 2.2 GB · No seeds', error: false })
    expect(statusDetail(e({ state: 'import_failed', message: 'No episode matches' }))).toEqual({ text: 'No episode matches', error: true })
    expect(statusDetail(e({ live: null, client_error: 'connection refused' }))).toEqual({ text: 'connection refused', error: true })
    expect(statusDetail(e({ live: { ...live, status: 'failed', message: 'CRC failed' } }))).toEqual({ text: 'CRC failed', error: true })
  })

  test('actionsWidth: the buttons of the row that has the most, plus the padding', async () => {
    const { actionsWidth } = await import('./acquisition/DownloadCells')
    const downloading = { state: 'downloading', can_pause: true, client_id: 'sab', other_title: false } as const
    const engine = { state: 'downloading', can_pause: false, client_id: 'sab', other_title: false } as const
    const failed = { state: 'import_failed', can_pause: false, client_id: 'sab', other_title: false } as const
    const none = new Set<string>()
    // No entry (finished grabs): the padding only. Remove: one icon. Pause and Remove: two icons and the gap.
    expect(actionsWidth([], none)).toBe(28)
    expect(actionsWidth([engine], none)).toBe(64)
    expect(actionsWidth([engine, downloading], none)).toBe(102)
    // Retry import and Remove.
    expect(actionsWidth([downloading, failed], none)).toBe(182)
    expect(actionsWidth([{ state: 'import_failed', can_pause: true, client_id: 'sab', other_title: false }], none)).toBe(220)
    // Import Anyway is wider.
    expect(actionsWidth([{ ...failed, other_title: true }], none)).toBe(192)
    // A download of a built-in client has the Downloader link too: one more icon and gap.
    expect(actionsWidth([engine], new Set(['sab']))).toBe(102)
    expect(actionsWidth([engine, { ...downloading, client_id: 'usenet' }], new Set(['usenet']))).toBe(140)
  })
})

test('queueStatus: a wait for the Usenet provider says when the engine tries again, with no percent and no time left', async () => {
  const { progress, queueEta, queueStatus } = await import('./acquisition/queueModel')
  type Entry = Parameters<typeof queueStatus>[0]
  const e = {
    state: 'downloading', client_name: 'kownip', client_error: null,
    live: { status: 'checking', total_bytes: 1 * GB, remaining_bytes: 0, eta_seconds: 120, message: null, seeding: false, step: 'Waiting for the Usenet provider', step_percent: 0 },
  } as unknown as Entry
  expect(queueStatus(e)).toBe('Verifying · Waiting for the Usenet provider · retrying in 2 min')
  expect(progress(e)).toBe('')
  expect(queueEta(e)).toBe('')
})

test('queueStatus: a release that waits for its turn says so, with no percent and no time', async () => {
  const { progress, queueEta, queueStatus } = await import('./acquisition/queueModel')
  type Entry = Parameters<typeof queueStatus>[0]
  const at = (status: string, step: string) => ({
    state: 'downloading', client_name: 'kownip', client_error: null,
    live: { status, total_bytes: 1 * GB, remaining_bytes: 600 * MB, eta_seconds: null, message: null, seeding: false, step, step_percent: null },
  } as unknown as Entry)
  for (const [status, step] of [['checking', 'Waiting to verify'], ['queued', 'Waiting to download']] as const) {
    const e = at(status, step)
    expect(queueStatus(e)).toBe(step)
    expect(progress(e)).toBe('')
    expect(queueEta(e)).toBe('')
  }
  expect(queueStatus(at('checking', 'Repairing'))).toBe('Repairing')
})

test('the queue shows the title over the release name, and the episode', async () => {
  cleanup()
  const base = { client_id: 'c1', client_name: 'SAB', client_item_id: 'x', protocol: 'usenet', indexer_id: 'i1', info_hash: null, size: 1, quality: null, custom_formats: [], languages: [], state: 'downloading', message: null, created_at: T, updated_at: T, live: null, client_error: null, can_pause: false }
  server = fakeServer([], [
    { ...base, id: 'q3', guid: 'q3', release_title: 'Ashfall.S03E12.1080p', target: { kind: 'episode', library_id: 'l1', title: 'Ashfall', year: null, imdb_id: null, tmdb_id: null, season: 3, episodes: [{ number: 12, title: 'The Long Night', absolute: 60 }] } },
    { ...base, id: 'q4', guid: 'q4', release_title: 'The.Movie.2021.1080p', target: { kind: 'movie', library_id: 'l1', title: 'The Movie', year: 2021 } },
  ])
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/download')
  const table = await screen.findByRole('table', { name: 'Queue' })
  const show = await within(table).findByText('Ashfall')
  const row = show.closest('tr')!
  expect(within(row).getByText('Ashfall.S03E12.1080p')).toHaveClass('dl-t2')
  expect(within(row).getByText('Ashfall.S03E12.1080p').closest('td')).toHaveAttribute('title', 'Ashfall.S03E12.1080p')
  expect(within(row).getByText('3x12', { exact: false })).toHaveTextContent('3x12 (60)')
  expect(within(row).getByText('(60)', { exact: false })).toHaveClass('dl-abs')
  expect(within(row).getByText('The Long Night')).toBeTruthy()
  expect(within(row).getByText('Not in the Client')).toHaveClass('tone-muted')
  const film = within(table).getByText('The Movie (2021)').closest('tr')!
  expect(within(film).getByText('Movie')).toBeTruthy()
  expect(film.querySelector('td.dl-quality')).toBeEmptyDOMElement()
  // A download with no target shows its release name alone.
  const plain = within(table).getByText('Busy.Release').closest('td')!
  expect(plain.querySelector('.dl-t2')).toBeNull()
})

test('?request= lists the downloads of one request, with a chip that clears the view', async () => {
  renderPage('/download?request=r1')
  const table = await screen.findByRole('table', { name: 'Downloads for The Movie (2021)' })
  await waitFor(() => expect(within(table).getByText('First.Try')).toBeTruthy())
  expect(within(table).getAllByRole('row').slice(1).map((r) => r.textContent)).toEqual([
    expect.stringContaining('Busy.Release'), expect.stringContaining('First.Try'),
  ])
  expect(within(table).getByRole('button', { name: 'Remove Busy.Release' })).toBeTruthy()
  expect(within(table).queryByRole('button', { name: 'Remove First.Try' })).toBeNull()
  expect(server.fetcher.mock.calls.some(([u]) => String(u).startsWith('/api/v1/admin/grabs?') && String(u).includes('request=r1'))).toBe(true)
  const clear = screen.getByRole('link', { name: 'Show the Whole Queue' })
  expect(clear).toHaveTextContent('×')
  fireEvent.click(clear)
  expect(await screen.findByRole('table', { name: 'Queue' })).toBeTruthy()
})

test('?grab= for a grab with no request shows that grab alone', async () => {
  renderPage('/download?grab=g8')
  const table = await screen.findByRole('table', { name: 'Download: Lone.Release' })
  expect(within(table).getByText('Lone.Release').closest('tr')).toHaveAttribute('data-selected')
})

test('the requests table links a request that has a grab to its downloads', async () => {
  cleanup()
  server = fakeServer([], [], [{ id: 'r2', title: 'Ashfall', year: 2019, kind: 'episode', season: 1, state: 'grabbed', grab_id: 'q1' }])
  vi.stubGlobal('fetch', server.fetcher)
  renderPage('/requests?state=wanted,grabbed')
  const table = await screen.findByRole('table', { name: 'In Progress' })
  const link = await within(table).findByRole('link', { name: 'View Downloads for Ashfall (2019) · season 1' })
  expect(link).toHaveAttribute('href', adminPath('/download?request=r2'))
  expect(within(table).getAllByRole('link', { name: /^View Downloads/ })).toHaveLength(1)
})

describe('a client that library files stream from', () => {
  const news = { id: 'c3', name: 'News', kind: 'sabnzbd', host: 'news.example', port: 8080, username: '', use_tls: false }
  const CLIENT = '/api/v1/admin/download-clients/c3'
  const serve = (opts: { dependents?: Dependents; conflict?: Dependents }) => {
    server = fakeServer([news], [], [], opts)
    vi.stubGlobal('fetch', server.fetcher)
  }
  const edit = async () => {
    renderPage('/download/clients')
    const list = await screen.findByRole('list', { name: 'Download Clients' })
    fireEvent.click(within(list).getByRole('button', { name: 'Edit News' }))
    return within(await screen.findByRole('dialog', { name: 'Edit News' }))
  }
  const ask = async (title: string) => within(await screen.findByRole('alertdialog', { name: title }))
  const urls = (method: string) => server.calls.filter((c) => c.method === method && c.path === CLIENT).map((c) => c.url.replace(CLIENT, ''))

  test('only open downloads: the delete confirm says so and sends keep', async () => {
    serve({ dependents: { ...NO_DEPENDENTS, open_grabs: 1 } })
    const panel = await edit()
    fireEvent.click(panel.getByRole('button', { name: 'Delete' }))
    const dialog = await ask('Delete News?')
    expect(dialog.getByText('1 download in this client is not finished. It stays in the queue with no client.')).toBeTruthy()
    fireEvent.click(dialog.getByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(urls('DELETE')).toEqual(['?dependents=keep']))
  })

  test('a save refused with 409 asks with its counts, then sends the choice', async () => {
    serve({ conflict: { files: 1, episodes: 1, movies: 0, open_grabs: 0 } })
    const panel = await edit()
    fireEvent.change(panel.getByLabelText('Host'), { target: { value: 'other.example' } })
    fireEvent.click(panel.getByRole('button', { name: 'Save' }))
    const dialog = await ask('Save News?')
    expect(await dialog.findByText('1 episode streams from Usenet.')).toBeTruthy()
    expect(dialog.getByText('After this change, kownip has no Usenet provider left.')).toBeTruthy()
    fireEvent.click(dialog.getByRole('button', { name: 'Keep' }))
    await waitFor(() => expect(urls('PUT')).toEqual(['', '?dependents=keep']))
  })

  test('the delete of one of several Usenet clients gives no warning; the last one names the files', async () => {
    serve({ dependents: NO_DEPENDENTS })
    const panel = await edit()
    fireEvent.click(panel.getByRole('button', { name: 'Delete' }))
    const plain = await ask('Delete News?')
    expect(plain.queryByText(/stream/)).toBeNull()
    expect(plain.queryByRole('button', { name: 'Re-download' })).toBeNull()
    fireEvent.click(plain.getByRole('button', { name: 'Delete' }))
    await waitFor(() => expect(urls('DELETE')).toEqual(['']))
    cleanup()

    serve({ dependents: { files: 3, episodes: 2, movies: 1, open_grabs: 0 } })
    const again = await edit()
    fireEvent.click(again.getByRole('button', { name: 'Delete' }))
    const last = await ask('Delete News?')
    expect(last.getByText('It is the last client with a Usenet provider.')).toBeTruthy()
    expect(last.getByText('2 episodes and 1 movie stream from Usenet.')).toBeTruthy()
    expect(last.getByText(/unavailable until a Usenet provider is back/)).toBeTruthy()
    fireEvent.click(last.getByRole('button', { name: 'Re-download' }))
    await waitFor(() => expect(urls('DELETE')).toEqual(['?dependents=redownload']))
  })
})
