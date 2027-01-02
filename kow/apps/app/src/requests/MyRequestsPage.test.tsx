// The My Requests page in the app's routes: its two lists, what a row opens, Cancel, asking again, the page's own states,
// the server without acquisition, and the ways in (the account menu, More).
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { AppRoutes } from '../App'
import { StreamRefresher } from '../events/refresh'

type Answer = [number, unknown]
let phone = false

beforeEach(() => {
  localStorage.clear()
  phone = false
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: phone && query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  vi.stubGlobal('scrollTo', vi.fn())
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const request = (id: string, extra: object = {}) => ({
  id, user_id: 'u2', requested_by: 'Bo', metadata_id: `meta-${id}`, title: `Film ${id}`, year: 2020, kind: 'movie', library_id: 'films', title_id: null,
  profile_id: 'p1', season: null, episodes: [], state: 'pending', reason: null, grab_id: null, approved_by: null, searched_at: null,
  created_at: '2026-12-20T10:00:00Z', updated_at: '2026-12-20T10:00:00Z', options: {}, searching: false, job_id: null, episodes_total: null, episodes_covered: null, next_search_at: null, ...extra,
})

/** The title's facts, for its page. */
const META = {
  id: 'meta-b', kind: 'movie', provider: 'tmdb', provider_id: '1', title: 'Film b', year: 2020, genres: [], keywords: [], production_companies: [], networks: [],
  detailed: true, fetched_at: '2026-11-01T00:00:00Z', aliases: [], library_items: [], cast: [], crew: [], external_ids: {},
}
const OPTIONS = {
  metadata_id: 'meta-c', kind: 'movie', advanced: false, needs_approval: false, libraries: [{ id: 'films', name: 'Films', profile_id: 'p1', default: true, seasons: [] }], profiles: [], clients: [], tags: [], seasons: [],
  defaults: { library_id: 'films', profile_id: 'p1', client_id: null, tags: [], folder: null, search: true, monitor: null, monitor_new_seasons: null, series_type: null, minimum_availability: 'released', seasons: [] },
}

/** moss with these requests of the caller. `items` can be changed later. */
function moss({ items = [], admin = false, acquisition = true, answers = {} }: { items?: object[]; admin?: boolean; acquisition?: boolean; answers?: Record<string, () => Answer | Promise<Answer>> }) {
  const state = { items, calls: [] as string[] }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const call = `${init?.method ?? 'GET'} ${String(url)}`
    state.calls.push(call)
    const own = answers[call]
    const [status, body]: Answer = own ? await own()
      : call === 'GET /api/v1/auth/me' ? [200, { id: 'u2', username: 'bo', display_name: 'Bo', is_admin: admin }]
      : call === 'GET /api/v1/server' ? [200, { name: 'Den', acquisition, signin: { methods: ['password'] } }]
      : call === 'GET /api/v1/requests' ? [200, { items: state.items, total: state.items.length, others: [] }]
      : call.startsWith('GET /api/v1/metadata/') ? [200, META]
      : call.startsWith('GET /api/v1/requests/options') ? [200, OPTIONS]
      : [200, { items: [] }]
    return new Response(JSON.stringify(body), { status })
  }))
  return state
}

function Where() {
  return <output data-testid="where">{useLocation().pathname}</output>
}
const where = () => screen.getByTestId('where').textContent

function mount(at = '/requests') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <AuthProvider><MemoryRouter initialEntries={[at]}><AppRoutes /><Where /></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  return client
}
/** The open account menu's items, in the groups between its separators (the first separator is below the person's name). */
const menuGroups = () => [...screen.getByRole('menu', { name: 'Account' }).querySelectorAll('[role="menuitem"], [role="separator"]')].reduce<string[][]>((groups, el) => {
  if (el.getAttribute('role') === 'separator') return [...groups, []]
  el.querySelector('.menu-shortcut')?.remove()
  groups.at(-1)!.push(el.textContent)
  return groups
}, [])
/** The side rail's items in order, with '-' for a divider. */
const rail = () => [...document.querySelectorAll('.side-rail-list > li')].map((li) => li.querySelector(':scope > a')?.getAttribute('aria-label') ?? '-')
const list = (name: string) => screen.findByRole('region', { name })
const titles = (region: HTMLElement) => within(region).getAllByRole('heading', { level: 3 }).map((h) => h.textContent)

test('the open requests come before the finished ones, and a row opens the title\'s page when a library has it', async () => {
  moss({ items: [request('a', { state: 'available', title_id: 't1' }), request('b'), request('c', { state: 'declined', reason: 'no room' })] })
  mount()
  expect(titles(await list('In Progress'))).toEqual(['Film b (2020)'])
  const finished = await list('Finished')
  expect(titles(finished)).toEqual(['Film a (2020)', 'Film c (2020)'])
  expect(within(finished).getByText('no room')).toBeInTheDocument()
  expect(within(finished).getByRole('link', { name: 'Film a (2020)' })).toHaveAttribute('href', '/title/t1')
})

test('a row whose title no library has opens the page of its metadata', async () => {
  moss({ items: [request('b')] })
  mount()
  fireEvent.click(await screen.findByRole('link', { name: 'Film b (2020)' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Film b' })).toBeInTheDocument()
  expect(where()).toBe('/discover/meta-b')
})

test('Cancel asks first; then it cancels every season of the row, and the row moves to Finished', async () => {
  const season = (n: number, state = 'pending') => request(`s${n}`, { metadata_id: 'show', title: 'Ashfall', kind: 'episode', season: n, state })
  const server = moss({ items: [season(1), season(2)] })
  mount()
  const cancel = await screen.findByRole('button', { name: 'Cancel Request for Ashfall, Seasons 1 and 2' })
  fireEvent.click(cancel)
  fireEvent.click(await screen.findByRole('button', { name: 'Keep Request' }))
  expect(server.calls.some((c) => c.startsWith('DELETE'))).toBe(false)
  cancel.focus()
  fireEvent.click(cancel)
  server.items = [season(1, 'cancelled'), season(2, 'cancelled')]
  fireEvent.click(await screen.findByRole('button', { name: 'Cancel Request' }))
  expect(titles(await list('Finished'))).toEqual(['Ashfall (2020)'])
  expect(server.calls.filter((c) => c.startsWith('DELETE'))).toEqual(['DELETE /api/v1/requests/s1', 'DELETE /api/v1/requests/s2'])
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
  expect(screen.queryByRole('region', { name: 'In Progress' })).toBeNull()
  expect(await screen.findByText('Request cancelled.')).toBeInTheDocument()
  // The button that opened the dialog is gone.
  expect(screen.getByRole('heading', { name: 'My Requests' })).toHaveFocus()
})

test('a cancel that moss refuses says so, and the list is read again', async () => {
  const server = moss({ items: [request('b')], answers: { 'DELETE /api/v1/requests/b': () => [409, { error: { code: 'request_state', message: 'The request is closed.' } }] } })
  mount()
  fireEvent.click(await screen.findByRole('button', { name: 'Cancel Request for Film b' }))
  const before = server.calls.filter((c) => c === 'GET /api/v1/requests').length
  fireEvent.click(await screen.findByRole('button', { name: 'Cancel Request' }))
  expect(await screen.findByText(/Couldn't cancel the request/)).toBeInTheDocument()
  expect(server.calls.filter((c) => c === 'GET /api/v1/requests').length).toBeGreaterThan(before)
})

test('Request again opens the request dialog for the title', async () => {
  moss({ items: [request('c', { state: 'cancelled' })] })
  mount()
  fireEvent.click(await screen.findByRole('button', { name: 'Request Film c again' }))
  const dialog = await screen.findByRole('dialog')
  expect(within(dialog).getByText('Film c')).toBeInTheDocument()
  expect(vi.mocked(fetch)).toHaveBeenCalledWith('/api/v1/requests/options?metadata_id=meta-c', expect.anything())
})

test('a change that moss announces updates the page', async () => {
  const server = moss({ items: [request('b')] })
  const client = mount()
  const refresher = new StreamRefresher(client, ['request', 'library'])
  expect(await screen.findByText('Requested. Waiting for approval.')).toBeInTheDocument()
  server.items = [request('b', { state: 'grabbed' })]
  refresher.change('request', ['b'])
  expect(await screen.findByText('Found a release; downloading.')).toBeInTheDocument()
  server.items = [request('b', { state: 'grabbed', title_id: 't1' })]
  refresher.change('library', ['films'])
  expect(await screen.findByRole('link', { name: 'Film b (2020)' })).toBeInTheDocument()
  refresher.stop()
})

test('what other people asked for is not on the page', async () => {
  moss({ answers: { 'GET /api/v1/requests': () => [200, { items: [], total: 0, others: [{ metadata_id: 'meta-x', library_id: 'films', season: null, episodes: [], state: 'pending' }] }] } })
  mount()
  expect(await screen.findByText('The movies and series that you request show here.')).toBeInTheDocument()
  expect(screen.queryByRole('region', { name: 'In Progress' })).toBeNull()
})

test('with no request the page says so and leads to Search', async () => {
  moss({})
  mount()
  expect(await screen.findByText('The movies and series that you request show here.')).toBeInTheDocument()
  expect(within(screen.getByRole('main')).getByRole('link', { name: 'Search' })).toHaveAttribute('href', '/search')
})

test('an error has Retry, which loads the list', async () => {
  let fail = true
  moss({ answers: { 'GET /api/v1/requests': () => (fail ? [500, { error: { code: 'internal', message: 'broken' } }] : [200, { items: [request('b')], total: 1, others: [] }]) } })
  mount()
  expect(await screen.findByText("Couldn't load your requests")).toBeInTheDocument()
  fail = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(titles(await list('In Progress'))).toEqual(['Film b (2020)'])
})

test('without acquisition the page opens Home, and neither the account menu nor More has it', async () => {
  const server = moss({ acquisition: false })
  mount()
  await waitFor(() => expect(where()).toBe('/'))
  cleanup()
  mount('/library')
  fireEvent.click(await screen.findByRole('button', { name: 'Account Menu' }))
  expect(await screen.findByRole('menuitem', { name: /Preferences/ })).toBeInTheDocument()
  expect(menuGroups()).toEqual([['Search', 'Browse'], ['Preferences'], ['Sign Out']])
  expect(rail()).toEqual(['Back to Home', '-', 'Search', 'Discover', 'Library', '-', 'Preferences'])
  cleanup()
  phone = true
  mount('/more')
  expect(await screen.findByRole('button', { name: 'Preferences' })).toBeInTheDocument()
  await waitFor(() => expect(server.calls.filter((c) => c === 'GET /api/v1/server').length).toBe(3))
  expect(screen.queryByRole('button', { name: 'My Requests' })).toBeNull()
})

test.each([['a member', false, '/library'], ['an administrator', true, '/library'], ['an administrator in the admin portal', true, '/admin/logs']])('the account menu of %s opens the page', async (_who, admin, at) => {
  const server = moss({ admin, items: [request('b')] })
  mount(at)
  fireEvent.click(await screen.findByRole('button', { name: 'Account Menu' }, { timeout: 10_000 }))
  await screen.findByRole('menuitem', { name: 'My Requests' })
  expect(menuGroups()).toEqual([['Search', 'Browse', 'My Requests'], ['Preferences'], ...(admin ? [['Server Settings']] : []), ['Sign Out']])
  // The portal's own badge asks for everybody's: only what the page asks counts.
  server.calls.length = 0
  fireEvent.click(screen.getByRole('menuitem', { name: 'My Requests' }))
  await waitFor(() => expect(where()).toBe('/requests'))
  expect(titles(await list('In Progress'))).toEqual(['Film b (2020)'])
  // Never everybody's, for an administrator too.
  expect(server.calls.filter((c) => c.startsWith('GET /api/v1/requests'))).toEqual(['GET /api/v1/requests'])
}, 15_000)

test.each([['a member', false], ['an administrator', true]])('the side rail of %s lists My Requests under Library, and it is the current item on its page', async (_who, admin) => {
  moss({ admin })
  mount('/library')
  await waitFor(() => expect(rail()).toEqual(['Back to Home', '-', 'Search', 'Discover', 'Library', 'My Requests', '-', 'Preferences', ...(admin ? ['Server Settings'] : [])]))
  const nav = within(document.getElementById('main-nav')!)
  expect(nav.getByRole('link', { name: 'My Requests' })).not.toHaveAttribute('aria-current')
  fireEvent.click(nav.getByRole('link', { name: 'My Requests' }))
  await waitFor(() => expect(where()).toBe('/requests'))
  expect(nav.getByRole('link', { name: 'My Requests' })).toHaveAttribute('aria-current', 'page')
  expect(nav.getByRole('link', { name: 'Library' })).not.toHaveAttribute('aria-current')
})

test('after a reload the side rail has My Requests before moss answers, when the server had acquisition the last time', async () => {
  moss({})
  mount('/library')
  await waitFor(() => expect(rail()).toContain('My Requests'))
  cleanup()
  moss({ answers: { 'GET /api/v1/server': () => new Promise(() => {}) } })
  mount('/library')
  await waitFor(() => expect(rail()).toContain('Library'))
  expect(rail()).toContain('My Requests')
  cleanup()
  // Acquisition is off since then: the item goes, and stays away.
  moss({ acquisition: false })
  mount('/library')
  await waitFor(() => expect(rail()).toContain('Library'))
  await waitFor(() => expect(rail()).not.toContain('My Requests'))
  cleanup()
  moss({ answers: { 'GET /api/v1/server': () => new Promise(() => {}) } })
  mount('/library')
  await waitFor(() => expect(rail()).toContain('Library'))
  expect(rail()).not.toContain('My Requests')
})

test('on a phone More has the row, and Back on the page goes back to More', async () => {
  phone = true
  moss({ items: [request('b')] })
  mount('/more')
  fireEvent.click(await screen.findByRole('button', { name: 'My Requests' }))
  await waitFor(() => expect(where()).toBe('/requests'))
  expect(titles(await list('In Progress'))).toEqual(['Film b (2020)'])
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(where()).toBe('/more'))
})
