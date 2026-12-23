import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { AuthProvider } from '@kow/shared'
import { confirmItsMe, withRecentSignInCheck } from '../testRecentSignIn'

interface FakeUser {
  id: string
  username: string
  display_name: string
  is_admin: boolean
  disabled: boolean
  library_ids: string[]
  permissions: string[]
  email: string | null
  email_verified: boolean
  has_password: boolean
  last_seen_at: string | null
  created_at: string
  updated_at: string
}

const person = (id: string, username: string, display_name: string, extra: Partial<FakeUser> = {}): FakeUser => ({
  id,
  username,
  display_name,
  is_admin: false,
  disabled: false,
  library_ids: [],
  permissions: [],
  email: null,
  email_verified: false,
  has_password: true,
  last_seen_at: null,
  created_at: '2026-03-18T18:02:00Z',
  updated_at: '2026-03-18T18:02:00Z',
  ...extra,
})

/** Accounts that an outside sign-in made, waiting for approval. Tests change it before the page loads. */
let approvals: { user_id: string; username: string; display_name: string; email: string | null; provider_id: string; provider_label: string; requested_at: string }[] = []

/** The server's admin routes, in memory, with the refusals the real ones make. */
function fakeServer() {
  const libraries = [
    { id: 'movies', name: 'Movies', kind: 'movies', root_path: '/media/movies' },
    { id: 'shows', name: 'Series', kind: 'shows', root_path: '/media/shows' },
  ]
  let users = [
    person('u-ada', 'ada', 'Ada Lovelace', { is_admin: true }),
    person('u-grace', 'grace', 'Grace Hopper', { is_admin: true }),
    person('u-linus', 'linus', 'Linus', { library_ids: ['movies', 'shows'] }),
    person('u-margaret', 'margaret.h', 'Margaret Hamilton', { library_ids: ['movies'] }),
    person('u-guest', 'guest', 'Guest'),
    person('u-old', 'tim', 'Tim', { disabled: true, library_ids: ['movies'] }),
  ]
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  const refuse = (status: number, code: string, field?: string) =>
    json(status, { error: { code, message: code, ...(field ? { details: { field } } : {}) } })
  const enabledAdmins = () => users.filter((u) => u.is_admin && !u.disabled).length

  return vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : {}
    if (path === '/api/v1/auth/me') return json(200, users[0])
    if (path === '/api/v1/admin/sign-in-approvals') return json(200, { items: approvals })
    const approval = path.match(/^\/api\/v1\/admin\/sign-in-approvals\/([^/]+?)(\/approve)?$/)
    if (approval) {
      approvals = approvals.filter((a) => a.user_id !== approval[1])
      return new Response(null, { status: 204 })
    }
    if (path === '/api/v1/admin/users' && method === 'GET') return json(200, { items: users, next_cursor: null })
    if (path === '/api/v1/libraries' && method === 'GET') return json(200, { items: libraries })
    if (path === '/api/v1/admin/users' && method === 'POST') {
      if (!/^[a-z0-9._-]{3,32}$/.test(body.username)) return refuse(400, 'invalid_user', 'username')
      if (users.some((u) => u.username === body.username)) return refuse(409, 'username_taken')
      const user = person(`u-${body.username}`, body.username, body.display_name, { is_admin: !!body.is_admin })
      users = [...users, user]
      return json(201, user)
    }
    const librariesRoute = path.match(/^\/api\/v1\/admin\/users\/([^/]+)\/libraries$/)
    if (librariesRoute) {
      const user = users.find((u) => u.id === librariesRoute[1])
      if (!user) return refuse(404, 'not_found')
      if (method === 'PUT') {
        const library_ids: string[] = Array.isArray(body.library_ids) ? body.library_ids : []
        users = users.map((u) => (u.id === user.id ? { ...u, library_ids } : u))
        return json(200, { library_ids })
      }
      return json(200, { library_ids: user.library_ids })
    }
    if (path.match(/^\/api\/v1\/admin\/users\/[^/]+\/sign-in-links$/)) return json(200, { items: [] })
    const userRoute = path.match(/^\/api\/v1\/admin\/users\/([^/]+)$/)
    if (userRoute) {
      const user = users.find((u) => u.id === userRoute[1])
      if (!user) return refuse(404, 'not_found')
      if (method === 'PATCH') {
        const next = { ...user, ...body }
        const leavesNone = user.is_admin && !user.disabled && !(next.is_admin && !next.disabled) && enabledAdmins() === 1
        if (leavesNone) return refuse(409, 'last_admin')
        users = users.map((u) => (u.id === user.id ? next : u))
        return json(200, next)
      }
      return json(200, user)
    }
    return json(404, {})
  })
}

beforeEach(() => {
  localStorage.clear()
  approvals = []
  vi.stubGlobal('fetch', fakeServer())
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function renderUsers() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath('/users')]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const table = () => screen.getByRole('table', { name: 'Users' })
const rowOf = (name: string) => within(table()).getByText(name).closest('tr')!
const toolbar = () => screen.getByRole('toolbar', { name: 'User actions' })
const openRowMenu = (name: string) => {
  fireEvent.click(within(rowOf(name)).getByRole('button', { name: `Actions for ${name}` }))
}

test('adding a user checks the username before asking the server, then shows it refusing a taken one', async () => {
  renderUsers()
  await screen.findByText('Linus')

  fireEvent.click(within(toolbar()).getByRole('button', { name: 'Add user' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add user' })
  const form = within(dialog).getByRole('form', { name: 'Add user' })
  fireEvent.change(within(form).getByLabelText('Username'), { target: { value: 'Bad Name' } })
  fireEvent.change(within(form).getByLabelText('Display name'), { target: { value: 'Someone' } })
  fireEvent.change(within(form).getByLabelText('Password'), { target: { value: 'correct horse battery' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add user' }))
  expect((await within(form).findByRole('alert')).textContent).toBe('This username has a character that is not allowed.')
  expect(within(form).getAllByText(/3 to 32 characters/)).toHaveLength(1) // the hint, not the message too

  fireEvent.change(within(form).getByLabelText('Username'), { target: { value: 'linus' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add user' }))
  const taken = await within(form).findByText('That username is taken.')
  expect(within(form).getByLabelText('Username').getAttribute('aria-describedby')).toContain(taken.id)
})

test('an empty Add user form names every field that is missing at once', async () => {
  renderUsers()
  await screen.findByText('Linus')
  fireEvent.click(within(toolbar()).getByRole('button', { name: 'Add user' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add user' })
  const alerts = () => within(dialog).queryAllByRole('alert').map((a) => a.textContent)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add user' }))
  expect(alerts()).toEqual(['Type a username.', 'Type a display name.', 'Type a password.'])
  // A changed field loses its own message only.
  fireEvent.change(within(dialog).getByLabelText('Username'), { target: { value: 'newbie' } })
  expect(alerts()).toEqual(['Type a display name.', 'Type a password.'])
})

test('a click on a row opens that user\'s page', async () => {
  renderUsers()
  await screen.findByText('Guest')
  fireEvent.click(within(rowOf('Guest')).getByText('Guest'))
  expect(await screen.findByRole('heading', { level: 1, name: 'Guest' })).toBeInTheDocument()
  expect(screen.queryByRole('table', { name: 'Users' })).toBeNull()
})

test('Open in the row menu opens the page, and there is no Edit', async () => {
  renderUsers()
  await screen.findByText('Guest')
  openRowMenu('Guest')
  expect(screen.queryByRole('menuitem', { name: 'Edit' })).toBeNull()
  fireEvent.click(screen.getByRole('menuitem', { name: 'Open' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Guest' })).toBeInTheDocument()
})

test('Reset password in the row menu opens a small dialog in place and sends only the password', async () => {
  renderUsers()
  await screen.findByText('Guest')
  openRowMenu('Guest')
  fireEvent.click(screen.getByRole('menuitem', { name: 'Reset password' }))
  const dialog = await screen.findByRole('dialog', { name: 'Reset password for Guest' })
  fireEvent.change(within(dialog).getByLabelText('New password'), { target: { value: 'correct horse battery' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Reset password' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Reset password for Guest' })).toBeNull())
  expect(fetch).toHaveBeenCalledWith(
    '/api/v1/admin/users/u-guest',
    expect.objectContaining({ method: 'PATCH', body: JSON.stringify({ password: 'correct horse battery' }) }),
  )
  expect(await screen.findByText('Reset the password of Guest.')).toBeInTheDocument()
  expect(table()).toBeInTheDocument()
})

test('adding a user lets the admin choose libraries from the Library access tab, then opens the new user\'s page', async () => {
  renderUsers()
  await screen.findByText('Linus')

  fireEvent.click(within(toolbar()).getByRole('button', { name: 'Add user' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add user' })
  const form = within(dialog).getByRole('form', { name: 'Add user' })
  const nav = within(dialog).getByRole('tablist', { name: 'User settings' })
  expect(within(nav).queryByRole('tab', { name: 'Sign-in' })).toBeNull()

  fireEvent.change(within(form).getByLabelText('Username'), { target: { value: 'family' } })
  fireEvent.change(within(form).getByLabelText('Display name'), { target: { value: 'Family' } })
  fireEvent.change(within(form).getByLabelText('Password'), { target: { value: 'correct horse battery' } })

  fireEvent.click(within(nav).getByRole('tab', { name: 'Library access' }))
  const panel = within(dialog).getByRole('tabpanel', { name: 'Library access' })
  fireEvent.click(await within(panel).findByRole('button', { name: 'Allow all' }))
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add user' }))

  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add user' })).toBeNull())
  expect(fetch).toHaveBeenCalledWith(
    '/api/v1/admin/users/u-family/libraries',
    expect.objectContaining({ method: 'PUT', body: JSON.stringify({ library_ids: ['movies', 'shows'] }) }),
  )
  expect(await screen.findByText('Added Family.')).toBeInTheDocument()
  expect(await screen.findByRole('heading', { level: 1, name: 'Family' })).toBeInTheDocument()
})

test('removing your own admin access asks first and names the consequence', async () => {
  renderUsers()
  await screen.findByText('Linus')

  openRowMenu('Ada Lovelace')
  fireEvent.click(screen.getByRole('menuitem', { name: 'Remove admin' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Remove your own admin access?' })
  expect(dialog.textContent).toMatch(/until another admin restores access/)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Remove admin' }))

  await waitFor(() => expect(within(rowOf('Ada Lovelace')).queryByText('Admin')).toBeNull())
})

const waiting = (user_id: string, display_name: string) => ({
  user_id, username: user_id.replace('u-', ''), display_name, email: `${user_id}@example.com`, provider_id: 'p1', provider_label: 'Pocket ID', requested_at: '2026-12-01T10:00:00Z',
})

test('Refuse asks first, then deletes the account', async () => {
  approvals = [waiting('u-kim', 'Kim')]
  renderUsers()
  const panel = await screen.findByRole('region', { name: 'Accounts waiting for approval' })
  fireEvent.click(within(panel).getByRole('button', { name: 'Refuse Kim' }))
  const ask = (await screen.findByText('Refuse Kim?')).closest('[role="alertdialog"]') as HTMLElement
  expect(fetch).not.toHaveBeenCalledWith('/api/v1/admin/sign-in-approvals/u-kim', expect.anything())
  fireEvent.click(within(ask).getByRole('button', { name: 'Refuse' }))
  expect(await screen.findByText('Refused Kim. The account is deleted.')).toBeTruthy()
  expect(fetch).toHaveBeenCalledWith('/api/v1/admin/sign-in-approvals/u-kim', expect.objectContaining({ method: 'DELETE' }))
})

test('Refuse that needs a recent sign-in asks "Confirm it\'s you", then deletes the account', async () => {
  approvals = [waiting('u-kim', 'Kim')]
  const check = withRecentSignInCheck(fakeServer(), (_method, path) => path.startsWith('/api/v1/admin/sign-in-approvals/'))
  vi.stubGlobal('fetch', check.fetch)
  renderUsers()
  const panel = await screen.findByRole('region', { name: 'Accounts waiting for approval' })
  fireEvent.click(within(panel).getByRole('button', { name: 'Refuse Kim' }))
  const ask = (await screen.findByText('Refuse Kim?')).closest('[role="alertdialog"]') as HTMLElement
  fireEvent.click(within(ask).getByRole('button', { name: 'Refuse' }))
  await confirmItsMe()
  expect(await screen.findByText('Refused Kim. The account is deleted.')).toBeTruthy()
  expect(check.state.guardedCalls).toEqual(['DELETE /api/v1/admin/sign-in-approvals/u-kim', 'DELETE /api/v1/admin/sign-in-approvals/u-kim'])
})
