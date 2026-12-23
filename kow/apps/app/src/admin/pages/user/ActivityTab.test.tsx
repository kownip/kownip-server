import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import type { components } from '@kow/shared'
import type { User } from '../../api/queries/users'
import { ActivityTab } from './ActivityTab'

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
  return { history: () => asked.filter((u) => u.pathname.endsWith('/insights/history')), asked }
}

function renderTab() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>
        <ActivityTab user={user} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const range = (): S['InsightsRange'] => ({ from: '2026-11-15T00:00:00Z', to: '2026-12-14T12:00:00Z', tz: 'UTC', bucket: 'day', history_since: '2026-01-01T00:00:00Z' })
const heat: S['InsightsTitleRef'] = { kind: 'movie', id: 'm1', title: 'Heat', year: 1995 }
const play = (id: string, over: Partial<S['InsightsHistory']['items'][number]> = {}): S['InsightsHistory']['items'][number] => ({
  session_id: id, user_id: 'u1', user_name: 'Ada', title: heat, episode: null, client_name: 'Apple TV', client_version: '1.4', mode: 'remux', play_method: 'direct_play', transcode_reason: '', end_reason: 'stopped',
  started_at: '2026-12-13T20:00:00Z', last_seen_at: '2026-12-13T21:00:00Z', ended_at: '2026-12-13T22:00:00Z', watch_ms: 5_400_000, completed: true, bytes: 1000, ...over,
})
const page = (items: S['InsightsHistory']['items'], total = items.length): S['InsightsHistory'] => ({ range: range(), items, next_cursor: null, total })
const person = (): S['InsightsPerson'] => ({
  range: range(),
  user: { id: 'u1', name: 'Ada', live: false },
  summary: { plays: 1, watch_ms: 1, completed: 1, completed_pct: 100, direct_pct: 100, sessions: 1, titles: 1, last_seen_at: '2026-12-13T20:00:00Z' },
  series: [], top_titles: [],
  clients: [{ name: 'Apple TV', sessions: 6, direct_pct: 100 }, { name: 'Safari', sessions: 1, direct_pct: 0 }],
})
const address = (over: Partial<S['UserAddress']> = {}): S['UserAddress'] => ({
  address: '203.0.113.7', remote: true, sessions: 4, first_seen_at: '2026-10-01T10:00:00Z', last_seen_at: '2026-12-13T20:00:00Z', client_name: 'Apple TV', ...over,
})

const ok = {
  '/api/v1/admin/insights/history': () => json(page([play('a')])),
  '/api/v1/admin/insights/people/u1': () => json(person()),
  '/api/v1/admin/users/u1/addresses': () => json({ items: [address(), address({ address: '192.168.1.5', remote: false, client_name: '', sessions: 1 })] }),
}

test('the history lists the sessions of this user and every read names the user', async () => {
  const moss = stub(ok)
  renderTab()
  const rows = within(await screen.findByRole('table', { name: 'Playback sessions, newest first' })).getAllByRole('row').slice(1)
  expect(rows).toHaveLength(1)
  expect(rows[0]).toHaveTextContent('Heat (1995)')
  expect(within(rows[0]!).getByText('1 h 30 min')).toBeInTheDocument()
  expect(within(rows[0]!).getByText('in a 2 h session')).toBeInTheDocument()
  expect(rows[0]).toHaveTextContent('Direct play')
  expect(rows[0]).toHaveTextContent('Finished')
  expect(moss.history()[0]!.searchParams.get('user_id')).toBe('u1')
  expect(moss.history()[0]!.searchParams.get('limit')).toBe('50')
  expect(screen.getByRole('link', { name: 'Open in Playback' })).toHaveAttribute('href', '/admin/playback?user=u1')
})

test('an episode in the watch history links to its show page, and the client shows its brand mark', async () => {
  const show: S['InsightsTitleRef'] = { kind: 'series', id: 's1', title: 'The Apothecary Diaries', year: 2023 }
  stub({ ...ok, '/api/v1/admin/insights/history': () => json(page([
    play('a', { title: show, episode: { id: 'e1', season: 1, number: 1, title: 'Maomao' }, client_name: 'kownip Web (Safari)', client_version: '0.0.0' }),
  ])) })
  renderTab()
  const row = within(await screen.findByRole('table', { name: 'Playback sessions, newest first' })).getAllByRole('row')[1]!
  expect(within(row).getByRole('link', { name: 'S01E01 · Maomao' })).toHaveAttribute('href', '/title/s1?episode=e1')
  expect(row.querySelector('[data-brand="safari"]')).not.toBeNull()
  expect(within(row).getByText('Safari')).toBeInTheDocument()
  expect(within(row).getByText('kownip Web · 0.0.0')).toBeInTheDocument()
})

test('the pages go forward and back, with the user on each read', async () => {
  const moss = stub({
    ...ok,
    '/api/v1/admin/insights/history': (u) => json(u.searchParams.get('offset') === '50' ? page([play('z', { title: { ...heat, id: 'm2', title: 'Ronin' } })], 51) : page([play('a')], 51)),
  })
  renderTab()
  await screen.findByText('Page 1 of 2')
  fireEvent.click(screen.getByRole('button', { name: /Next/ }))
  expect(await screen.findByText('Ronin (1995)')).toBeInTheDocument()
  expect(screen.getByText('Page 2 of 2')).toBeInTheDocument()
  expect(moss.history().at(-1)!.searchParams.get('offset')).toBe('50')
  fireEvent.click(screen.getByRole('button', { name: /Previous/ }))
  expect(await screen.findByText('Heat (1995)')).toBeInTheDocument()
  expect(moss.history().every((u) => u.searchParams.get('user_id') === 'u1')).toBe(true)
})

test('a new range goes back to page 1 and changes the start of the range', async () => {
  const moss = stub({ ...ok, '/api/v1/admin/insights/history': (u) => json(u.searchParams.get('offset') === '50' ? page([play('z')], 51) : page([play('a')], 51)) })
  renderTab()
  await screen.findByText('Page 1 of 2')
  fireEvent.click(screen.getByRole('button', { name: /Next/ }))
  await screen.findByText('Page 2 of 2')
  const from30 = moss.history()[0]!.searchParams.get('from')
  fireEvent.click(screen.getByRole('button', { name: 'Range: Last 30 days' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Last 90 days' }))
  await screen.findByText('Page 1 of 2')
  const last = moss.history().at(-1)!
  expect(last.searchParams.get('offset')).toBe('0')
  expect(last.searchParams.get('from')).not.toBe(from30)
  expect(last.searchParams.get('user_id')).toBe('u1')
  expect(moss.asked.some((u) => u.pathname.endsWith('/people/u1') && u.searchParams.get('from') === last.searchParams.get('from'))).toBe(true)
})

test('devices and addresses show their lists', async () => {
  stub(ok)
  renderTab()
  const devices = await screen.findByRole('list', { name: 'Devices' })
  expect(devices).toHaveTextContent('Apple TV')
  expect(devices).toHaveTextContent('6 sessions')
  expect(devices).toHaveTextContent('100% not transcoded')
  expect(devices).toHaveTextContent('0% not transcoded')
  const ips = await screen.findByRole('list', { name: 'IP addresses' })
  expect(within(ips).getByText('203.0.113.7')).toHaveClass('mono')
  expect(ips).toHaveTextContent('Remote')
  expect(ips).toHaveTextContent('Local')
  expect(ips).toHaveTextContent('Unknown client · 1 session')
})

test('empty lists say so', async () => {
  stub({
    '/api/v1/admin/insights/history': () => json(page([])),
    '/api/v1/admin/insights/people/u1': () => json({ ...person(), clients: [] }),
    '/api/v1/admin/users/u1/addresses': () => json({ items: [] }),
  })
  renderTab()
  expect(await screen.findByText('No playback session started in this range.')).toBeInTheDocument()
  expect(await screen.findByText('No client played anything in this range.')).toBeInTheDocument()
  expect(await screen.findByText('No playback session has been recorded for this user.')).toBeInTheDocument()
})

test('each card shows its own error with Retry', async () => {
  const err = () => json({ error: { code: 'internal', message: 'disk gone' } }, 500)
  stub({ '/api/v1/admin/insights/history': err, '/api/v1/admin/insights/people/u1': err, '/api/v1/admin/users/u1/addresses': err })
  renderTab()
  await waitFor(() => expect(screen.getAllByRole('alert')).toHaveLength(3))
  const titles = screen.getAllByRole('alert').map((a) => a.textContent ?? '')
  expect(titles.join(' ')).toContain('Could not load the watch history')
  expect(titles.join(' ')).toContain('Could not load the devices')
  expect(titles.join(' ')).toContain('Could not load the addresses')
  for (const alert of screen.getAllByRole('alert')) expect(within(alert).getByRole('button', { name: 'Retry' })).toBeInTheDocument()
})
