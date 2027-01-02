import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import type { components } from '@kow/shared'
import type { User } from '../../api/queries/users'
import { DownloadsTab } from './DownloadsTab'

type S = components['schemas']

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

const user = { id: 'u1', username: 'ada', display_name: 'Ada', is_admin: false } as User

function stub(routes: Record<string, (url: URL) => Response>) {
  const asked: URL[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const u = new URL(String(url), 'http://moss')
    asked.push(u)
    const handler = routes[u.pathname]
    return handler ? handler(u) : json({ error: { code: 'not_found', message: 'x' } }, 404)
  }))
  return { asked, requests: () => asked.filter((u) => u.pathname === '/api/v1/requests') }
}

function renderTab() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>
        <DownloadsTab user={user} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const server = (acquisition: boolean) => () => json({ name: '', version: 'dev', spec_version: '1', signin: { methods: ['password'], providers: [] }, oidc_provider: false, acquisition, attributions: [] })

const request = (id: string, over: Partial<S['TitleRequest']> = {}): S['TitleRequest'] => ({
  id, user_id: 'u1', requested_by: 'Ada', metadata_id: `meta-${id}`, title: 'Heat', year: 1995, kind: 'movie', library_id: 'films', title_id: null, profile_id: 'p1',
  season: null, episodes: [], state: 'available', reason: null, grab_id: null, approved_by: null, searched_at: null,
  created_at: '2026-12-01T10:00:00Z', updated_at: '2026-12-02T10:00:00Z', options: {} as S['TitleRequestOptions'], searching: false, job_id: null,
  episodes_total: null, episodes_covered: null, next_search_at: null, ...over,
})

const items = [
  request('a', { title_id: 'm1' }),
  request('b', { title: 'Severance', year: 2022, kind: 'episode', season: 2, state: 'grabbed', grab_id: 'g1', updated_at: '2026-12-03T10:00:00Z' }),
  request('c', { title: 'Ashfall', year: 2019, state: 'wanted', reason: 'No release found yet.', updated_at: '2026-12-04T10:00:00Z' }),
  request('d', { title: 'Dune', year: 2021, state: 'pending', updated_at: '2026-12-05T10:00:00Z' }),
  request('e', { title: 'Cats', year: 2019, state: 'declined', reason: 'Not on this server.', updated_at: '2026-12-06T10:00:00Z' }),
]

const ok = {
  '/api/v1/server': server(true),
  '/api/v1/requests': () => json({ items, total: items.length }),
}

test('the figures count the requests of this user by stage, and the read names the user', async () => {
  const moss = stub(ok)
  renderTab()
  const figures = await screen.findByRole('region', { name: 'Overview' })
  expect(within(figures).getByRole('group', { name: 'Requests' })).toHaveTextContent('5')
  expect(within(figures).getByRole('group', { name: 'Requests' })).toHaveTextContent('1 declined')
  expect(within(figures).getByRole('group', { name: 'Waiting for Approval' })).toHaveTextContent('1')
  expect(within(figures).getByRole('group', { name: 'In Progress' })).toHaveTextContent('2')
  expect(within(figures).getByRole('group', { name: 'In Progress' })).toHaveTextContent('1 downloading')
  expect(within(figures).getByRole('group', { name: 'Added' })).toHaveTextContent('1')
  const query = moss.requests()[0]!.searchParams
  expect(query.get('all')).toBe('true')
  expect(query.get('user_id')).toBe('u1')
})

test('the table lists each request, the newest change first, with what was asked and its stage', async () => {
  stub(ok)
  renderTab()
  const table = await screen.findByRole('table', { name: 'Requests of Ada' })
  const rows = within(table).getAllByRole('row').slice(1)
  expect(rows.map((r) => within(r).getAllByRole('cell')[0]!.textContent)).toEqual([
    'Cats (2019)', 'Dune (2021)', 'Ashfall (2019)', 'Severance (2022)', 'Heat (1995)',
  ])
  expect(rows[0]).toHaveTextContent('Declined')
  expect(rows[0]).toHaveTextContent('Not on this server.')
  expect(rows[1]).toHaveTextContent('Waiting for Approval')
  expect(rows[2]).toHaveTextContent('Not Found Yet')
  expect(rows[3]).toHaveTextContent('Season 2')
  expect(rows[3]).toHaveTextContent('Downloading')
  expect(within(rows[3]!).getByRole('link', { name: 'View Downloads for Severance (2022) · season 2' })).toHaveAttribute('href', '/admin/download?request=b')
  // Each value has its name in the card layout, and the state and the links have a line of their own.
  expect(within(rows[3]!).getAllByRole('cell').map((c) => c.dataset.label)).toEqual([undefined, 'Asked for', 'State', 'Asked', 'Last Change', undefined])
  expect(rows[3]!.querySelectorAll('.usr-request-wide')).toHaveLength(2)
  expect(rows[4]).toHaveTextContent('Movie')
  expect(rows[4]).toHaveTextContent('Added')
  expect(screen.getByRole('button', { name: '25 per Page' })).toBeInTheDocument()
})

test('a title that a library holds links to its page, one that no library holds to the page of its metadata, and no other read is made', async () => {
  const moss = stub(ok)
  renderTab()
  const table = await screen.findByRole('table', { name: 'Requests of Ada' })
  expect(within(table).getByRole('link', { name: 'Heat (1995)' })).toHaveAttribute('href', '/title/m1')
  expect(within(table).getByRole('link', { name: 'Dune (2021)' })).toHaveAttribute('href', expect.stringMatching(/^\/discover\/./))
  expect(moss.asked.map((u) => u.pathname).filter((p) => p.startsWith('/api/v1/metadata/'))).toEqual([])
})

test('a user with no request gets one line, and no figures', async () => {
  stub({ ...ok, '/api/v1/requests': () => json({ items: [], total: 0 }) })
  renderTab()
  expect(await screen.findByText('Ada has not asked for a title yet.')).toBeInTheDocument()
  expect(screen.queryByRole('region', { name: 'Overview' })).toBeNull()
})

test('with acquisition off the tab says requests are off and asks moss for no request', async () => {
  const moss = stub({ ...ok, '/api/v1/server': server(false) })
  renderTab()
  expect(await screen.findByText(/Requests are off on this server/)).toBeInTheDocument()
  expect(moss.requests()).toHaveLength(0)
})

test('a failed read shows the error with Retry', async () => {
  stub({ ...ok, '/api/v1/requests': () => json({ error: { code: 'internal', message: 'boom' } }, 500) })
  renderTab()
  expect(await screen.findByText('Could not load the requests')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: /retry/i })).toBeInTheDocument()
})
