import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../../testMount'
import { adminPath } from '../../router'

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const iso = (minutesAgo: number) => new Date(Date.now() - minutesAgo * 6e4).toISOString()

const account = (id: string, username: string, display_name: string, extra: Record<string, unknown> = {}) => ({
  id, username, display_name, is_admin: false, disabled: false, email: null, email_verified: false, has_password: true,
  library_ids: [], permissions: [], created_at: '2026-03-18T18:02:00Z', updated_at: '2026-03-19T09:00:00Z', last_seen_at: iso(5), ...extra,
})

const range = { from: '2026-11-15T00:00:00Z', to: '2026-12-15T12:00:00Z', tz: 'UTC', bucket: 'day', history_since: '2026-01-01T00:00:00Z' }
const played = (id: string, extra: Record<string, unknown> = {}) => ({
  session_id: id, user_id: 'u-ada', user_name: 'Ada', title: { kind: 'movie', id: 'm1', title: 'Heat', year: 1995 }, episode: null,
  client_name: 'Web', client_version: '', mode: 'remux', play_method: 'direct_stream', transcode_reason: '', end_reason: 'stopped',
  started_at: '2026-12-14T17:28:00Z', last_seen_at: '2026-12-14T18:00:00Z', ended_at: '2026-12-14T18:00:00Z', watch_ms: 60_000, completed: false, ...extra,
})
const stream = (id: string, userId: string, mode: string) => ({
  id, user: { id: userId, name: userId }, client: { name: 'Web' }, item: { id: `i-${id}`, kind: 'movie', title: `Film ${id}`, year: 2000 },
  started_at: iso(3), last_seen_at: iso(1), idle: false, mode, play_method: { direct: 'direct_play', remux: 'direct_stream' }[mode] ?? 'transcode',
})

let users: ReturnType<typeof account>[]
let acquisition: boolean
let streams: { active: number; transcodes: number; items: unknown[] }
let passkeys: unknown[]
let links: unknown[]
let history: unknown[]
let gone: boolean
let asked: URL[]
let patches: { path: string; body: Record<string, unknown> }[]

beforeEach(() => {
  localStorage.clear()
  users = [
    account('u-ada', 'ada', 'Ada Lovelace', { is_admin: true, email: 'ada@example.com', email_verified: true }),
    account('u-linus', 'linus', 'Linus', { library_ids: ['movies', 'shows'], permissions: ['request_advanced'], last_seen_at: null }),
    account('u-lib', 'lib', 'Libby', { library_ids: ['a', 'b', 'c', 'd', 'e'] }),
    account('u-nopw', 'nopw', 'No Password', { has_password: false }),
    account('u-off', 'off', 'Switched Off', { disabled: true }),
  ]
  acquisition = false
  streams = { active: 0, transcodes: 0, items: [] }
  passkeys = []
  links = []
  history = []
  gone = false
  asked = []
  patches = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const u = new URL(url, 'http://x')
    const method = init?.method ?? 'GET'
    asked.push(u)
    const path = u.pathname
    if (path === '/api/v1/auth/me') return json(200, users[0])
    if (path === '/api/v1/server') return json(200, { acquisition })
    if (path === '/api/v1/libraries') return json(200, { items: ['movies', 'shows', 'a', 'b', 'c', 'd', 'e'].map((id) => ({ id, name: `Lib ${id}`, kind: 'movies', root_path: `/m/${id}` })) })
    if (path === '/api/v1/admin/streams') return json(200, streams)
    if (path === '/api/v1/requests') return json(200, { items: [], total: u.searchParams.get('state') ? 2 : 7 })
    if (path === '/api/v1/admin/insights/history') return json(200, { range, items: history, next_cursor: null, total: history.length })
    if (path.startsWith('/api/v1/admin/insights/people/')) return json(200, { range, user: { id: 'u', name: 'u', live: false }, summary: { plays: 7, watch_ms: 180_000, completed: 1, completed_pct: 14, direct_pct: 50, sessions: 7, titles: 3, last_seen_at: null }, series: [], top_titles: [], clients: [] })
    const route = path.match(/^\/api\/v1\/admin\/users\/([^/]+)(\/[a-z-]+)?$/)
    if (route) {
      const user = users.find((x) => x.id === route[1])
      if (gone || !user) return json(404, { error: { code: 'not_found', message: 'no' } })
      if (route[2] === '/passkeys') return json(200, { items: passkeys })
      if (route[2] === '/sign-in-links') return json(200, { items: links })
      if (route[2]) return json(200, { items: [] })
      if (method === 'PATCH') {
        const body = JSON.parse(String(init!.body))
        patches.push({ path, body })
        const next = { ...user, ...body, has_password: body.password ? true : user.has_password }
        delete (next as Record<string, unknown>).password
        users = users.map((x) => (x.id === user.id ? next : x))
        return json(200, next)
      }
      return json(200, user)
    }
    return json(404, { error: { code: 'not_found', message: 'no' } })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function open(id: string, tab?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const view = render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(`/users/${id}${tab ? `?tab=${tab}` : ''}`)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  return { client, view }
}

const meta = () => screen.getByRole('list', { name: 'About this account' })

test('the header names the account, its status and what is known about it', async () => {
  passkeys = [{ id: 'k1' }]
  links = [{ id: 'l1', provider_label: 'Pocket ID', username: 'ada', created_at: '2026-04-01T00:00:00Z' }]
  open('u-ada')
  expect(await screen.findByRole('heading', { level: 1, name: 'Ada Lovelace' })).toBeInTheDocument()
  expect(screen.getAllByRole('link', { name: 'Users' }).find((a) => a.classList.contains('crumb'))).toHaveAttribute('href', '/admin/users')
  const head = screen.getByRole('heading', { level: 1 }).closest('header')!
  expect(within(head).getByText('Admin')).toBeInTheDocument()
  expect(within(head).getByText('Active')).toBeInTheDocument()
  expect(within(head).getByText('You')).toBeInTheDocument()
  const line = meta()
  expect(line).toHaveTextContent('@ada')
  expect(line).toHaveTextContent('ada@example.com')
  expect(line).toHaveTextContent('Joined Mar 18, 2026')
  expect(line).toHaveTextContent('Last active 5 min ago')
  await waitFor(() => expect(line).toHaveTextContent('Sign-in: Password, Passkey, Pocket ID'))
  expect(screen.getByRole('button', { name: 'Reset password' })).toBeInTheDocument()
})

test('an account that never signed in, has no email and no way to sign in says so', async () => {
  users.push(account('u-new', 'newbie', 'Newbie', { has_password: false, last_seen_at: null }))
  open('u-new')
  await screen.findByRole('heading', { level: 1, name: 'Newbie' })
  await waitFor(() => expect(meta()).toHaveTextContent('No way to sign in yet'))
  expect(meta()).toHaveTextContent('Never signed in')
  expect(meta()).not.toHaveTextContent('ada@example.com')
  expect(screen.getByRole('button', { name: 'Set password' })).toBeInTheDocument()
  expect(screen.queryByText('You')).toBeNull()
})

test('a disabled account shows the Disabled status and Enable user in the menu', async () => {
  open('u-off')
  await screen.findByRole('heading', { level: 1, name: 'Switched Off' })
  expect(screen.getByText('Disabled')).toBeInTheDocument()
  expect(screen.queryByText('Active')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'More actions for Switched Off' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Enable user' }))
  await waitFor(() => expect(patches).toEqual([{ path: '/api/v1/admin/users/u-off', body: { disabled: false } }]))
  expect(await screen.findByText('Enabled Switched Off.')).toBeInTheDocument()
})

test('Disable user asks first, and names the consequence for your own account', async () => {
  open('u-ada')
  await screen.findByRole('heading', { level: 1, name: 'Ada Lovelace' })
  fireEvent.click(screen.getByRole('button', { name: 'More actions for Ada Lovelace' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Disable user' }))
  const ask = await screen.findByRole('alertdialog', { name: 'Disable Ada Lovelace?' })
  expect(ask.textContent).toMatch(/This is you/)
  expect(patches).toEqual([])
  fireEvent.click(within(ask).getByRole('button', { name: 'Disable' }))
  await waitFor(() => expect(patches).toEqual([{ path: '/api/v1/admin/users/u-ada', body: { disabled: true } }]))
})

test('Disable user for somebody else says they are signed out everywhere', async () => {
  open('u-linus')
  await screen.findByRole('heading', { level: 1, name: 'Linus' })
  fireEvent.click(screen.getByRole('button', { name: 'More actions for Linus' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Disable user' }))
  const ask = await screen.findByRole('alertdialog', { name: 'Disable Linus?' })
  expect(ask.textContent).toMatch(/signed out everywhere/)
})

test('Create sign-in link opens the Sign-in tab', async () => {
  open('u-linus')
  await screen.findByRole('heading', { level: 1, name: 'Linus' })
  expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(screen.getByRole('button', { name: 'More actions for Linus' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Create sign-in link' }))
  await waitFor(() => expect(screen.getByRole('tab', { name: 'Sign-in' })).toHaveAttribute('aria-selected', 'true'))
})

test('Reset password checks the length first, then sends the new password and says so', async () => {
  open('u-linus')
  await screen.findByRole('heading', { level: 1, name: 'Linus' })
  fireEvent.click(screen.getByRole('button', { name: 'Reset password' }))
  const dialog = await screen.findByRole('dialog', { name: 'Reset password for Linus' })
  expect(dialog.textContent).toMatch(/signs this user out everywhere/)
  fireEvent.change(within(dialog).getByLabelText('New password'), { target: { value: 'short' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Reset password' }))
  expect((await within(dialog).findByRole('alert')).textContent).toBe('This password is too short.')
  expect(within(dialog).getAllByText(/At least 12 characters/)).toHaveLength(1)
  expect(patches).toEqual([])
  fireEvent.change(within(dialog).getByLabelText('New password'), { target: { value: 'correct horse battery' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Reset password' }))
  await waitFor(() => expect(patches).toEqual([{ path: '/api/v1/admin/users/u-linus', body: { password: 'correct horse battery' } }]))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Reset password for Linus' })).toBeNull())
  expect(await screen.findByText('Reset the password of Linus.')).toBeInTheDocument()
})

test('an account with no password gets Set password', async () => {
  open('u-nopw')
  await screen.findByRole('heading', { level: 1, name: 'No Password' })
  fireEvent.click(screen.getByRole('button', { name: 'Set password' }))
  expect(await screen.findByRole('dialog', { name: 'Set password for No Password' })).toBeInTheDocument()
})

test('an account that does not exist says so, with a way back', async () => {
  open('u-ghost')
  expect(await screen.findByText('No such user')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'All users' })).toHaveAttribute('href', '/admin/users')
})

test('a refetch that answers 404 replaces the page, old data or not', async () => {
  const { client } = open('u-linus')
  await screen.findByRole('heading', { level: 1, name: 'Linus' })
  gone = true
  void client.invalidateQueries({ queryKey: ['users', 'u-linus'], exact: true })
  expect(await screen.findByText('No such user')).toBeInTheDocument()
  expect(screen.queryByRole('heading', { level: 1, name: 'Linus' })).toBeNull()
})

test('the tab bar lists the seven tabs', async () => {
  open('u-linus')
  await screen.findByRole('heading', { level: 1, name: 'Linus' })
  const tabs = within(screen.getByRole('tablist', { name: 'User' })).getAllByRole('tab').map((t) => t.textContent)
  expect(tabs).toEqual(['Overview', 'Profiles', 'Access & limits', 'Sign-in', 'Activity', 'Downloads', 'Preferences'])
})

const figure = (name: string) => screen.getByRole('group', { name })

test('Overview counts only this user\'s streams, and a capped list says "at least"', async () => {
  streams = { active: 4, transcodes: 2, items: [stream('1', 'u-linus', 'transcode'), stream('2', 'u-ada', 'remux'), stream('3', 'u-linus', 'direct')] }
  open('u-linus')
  await waitFor(() => expect(figure('Streams now')).toHaveTextContent('2'))
  expect(figure('Transcodes now')).toHaveTextContent('1')
  expect(figure('Streams now')).toHaveTextContent('At least')
  const now = await screen.findByRole('region', { name: 'Watching now' })
  expect(within(now).getByText('Film 1 (2000)')).toBeInTheDocument()
  expect(within(now).queryByText('Film 2 (2000)')).toBeNull()
})

test('with every open session listed there is no "at least"; with no stream there is no Watching now card', async () => {
  streams = { active: 1, transcodes: 0, items: [stream('2', 'u-ada', 'remux')] }
  open('u-linus')
  await waitFor(() => expect(figure('Streams now')).toHaveTextContent('0'))
  expect(figure('Streams now')).not.toHaveTextContent('At least')
  expect(screen.queryByRole('region', { name: 'Watching now' })).toBeNull()
})

test('Overview figures: libraries, requests off, watch time', async () => {
  open('u-linus')
  await waitFor(() => expect(figure('Libraries')).toHaveTextContent('2 of 7'))
  expect(figure('Requests')).toHaveTextContent('Off')
  await waitFor(() => expect(figure('Watched, last 30 days')).toHaveTextContent('3 min'))
  expect(figure('Watched, last 30 days')).toHaveTextContent('7 plays')
  expect(asked.some((u) => u.pathname === '/api/v1/requests')).toBe(false)
})

test('an admin has all libraries; with requests on the figure counts the user\'s requests and the open ones', async () => {
  acquisition = true
  open('u-ada')
  await waitFor(() => expect(figure('Requests')).toHaveTextContent('7'))
  expect(figure('Requests')).toHaveTextContent('2 open')
  expect(figure('Libraries')).toHaveTextContent('All')
  const calls = asked.filter((u) => u.pathname === '/api/v1/requests' && u.searchParams.has('user_id'))
  expect(calls.every((u) => u.searchParams.get('user_id') === 'u-ada' && u.searchParams.get('limit') === '1')).toBe(true)
  expect(calls.map((u) => u.searchParams.get('state')).sort()).toEqual([null, 'pending,wanted,grabbed'])
})

test('Recently watched asks for the last five sessions of this user and links to the Activity tab', async () => {
  history = [
    played('s1'),
    played('s2', { title: { kind: 'series', id: 'x1', title: 'Lost', year: 2004 }, episode: { id: 'e1', season: 1, number: 2, title: 'Pilot' }, client_name: '', play_method: 'transcode' }),
  ]
  open('u-ada')
  const card = await screen.findByRole('region', { name: 'Recently watched' })
  const rows = await within(card).findAllByRole('listitem')
  expect(rows).toHaveLength(2)
  expect(rows[0]).toHaveTextContent('Heat (1995)')
  expect(rows[0]).toHaveTextContent('Direct stream · Web')
  expect(rows[1]).toHaveTextContent('S01E02 · Pilot')
  expect(rows[1]).toHaveTextContent('Transcode')
  expect(within(card).getByRole('link', { name: 'All activity' })).toHaveAttribute('href', '/admin/users/u-ada?tab=activity')
  const call = asked.find((u) => u.pathname === '/api/v1/admin/insights/history')!
  expect(call.searchParams.get('user_id')).toBe('u-ada')
  expect(call.searchParams.get('limit')).toBe('5')
  expect(call.searchParams.get('from')).not.toBeNull()
})

test('Recently watched says when nothing was watched', async () => {
  open('u-ada')
  const card = await screen.findByRole('region', { name: 'Recently watched' })
  expect(await within(card).findByText('Nothing watched in the last 30 days.')).toBeInTheDocument()
})

test('Access names up to three libraries, then how many more, and links to Access & limits', async () => {
  open('u-lib')
  const card = await screen.findByRole('region', { name: 'Access' })
  await waitFor(() => expect(card).toHaveTextContent('Lib a, Lib b, Lib c +2 more'))
  expect(card).toHaveTextContent('Requests are off')
  expect(card).toHaveTextContent('Not an admin')
  expect(within(card).getByRole('link', { name: 'Access & limits' })).toHaveAttribute('href', '/admin/users/u-lib?tab=access')
})

test('Access shows the request permission', async () => {
  acquisition = true
  open('u-linus')
  const card = await screen.findByRole('region', { name: 'Access' })
  await waitFor(() => expect(card).toHaveTextContent('Can also choose the quality profile and tags.'))
})

test('Details lists the username, the email with its check, and the dates', async () => {
  open('u-ada')
  const card = await screen.findByRole('region', { name: 'Details' })
  expect(card).toHaveTextContent('@ada')
  expect(card).toHaveTextContent('ada@example.com · Verified')
  expect(card).toHaveTextContent('Created')
  expect(card).toHaveTextContent('Last change')
})
