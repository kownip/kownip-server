import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { useUser, userKeys, type User } from '../../api/queries/users'
import { RecentSignInProvider } from '../../api/recentSignIn'
import { AccessTab } from './AccessTab'

const base = (extra: Partial<User> = {}): User => ({
  id: 'u1', username: 'linus', display_name: 'Linus', is_admin: false, disabled: false,
  created_at: '2026-03-18T18:02:00Z', updated_at: '2026-03-18T18:02:00Z', last_seen_at: null,
  email: 'linus@example.com', email_verified: true, has_password: true, library_ids: ['movies'], permissions: [],
  ...extra,
})

const LIBRARIES = [
  { id: 'movies', name: 'Movies', kind: 'movies', root_path: '/m' },
  { id: 'shows', name: 'Series', kind: 'shows', root_path: '/s' },
]

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const refuse = (status: number, code: string) => json(status, { error: { code, message: code } })

let server: { user: User; me: string; acquisition: boolean; patchError?: Response; calls: { method: string; path: string; body: unknown }[] }
const sent = (method: string, path: string) => server.calls.filter((c) => c.method === method && c.path === path).map((c) => c.body)
const PATCH = '/api/v1/admin/users/u1'

beforeEach(() => {
  server = { user: base(), me: 'someone-else', acquisition: true, calls: [] }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    if (method !== 'GET') server.calls.push({ method, path, body })
    if (path === '/api/v1/auth/me') return json(200, { ...server.user, id: server.me })
    if (path === '/api/v1/server') return json(200, { name: '', acquisition: server.acquisition })
    if (path === '/api/v1/libraries') return json(200, { items: LIBRARIES })
    if (path === `${PATCH}/libraries` && method === 'PUT') {
      server.user = { ...server.user, library_ids: body.library_ids }
      return json(200, { library_ids: body.library_ids })
    }
    if (path === PATCH && method === 'PATCH') {
      if (server.patchError) return server.patchError
      server.user = { ...server.user, ...body }
      return json(200, server.user)
    }
    if (path === PATCH) return json(200, server.user)
    return json(404, {})
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function Harness() {
  const query = useUser('u1')
  return query.data ? <AccessTab user={query.data} /> : null
}

function show(user = base()) {
  server.user = user
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <RecentSignInProvider>
          <ToastProvider>
            <MemoryRouter><Harness /></MemoryRouter>
          </ToastProvider>
        </RecentSignInProvider>
      </AuthProvider>
    </QueryClientProvider>,
  )
  return client
}

const card = (name: string) => screen.findByRole('form', { name })
const save = (c: HTMLElement) => fireEvent.click(within(c).getByRole('button', { name: 'Save' }))
const type = (c: HTMLElement, label: string, value: string) => fireEvent.change(within(c).getByLabelText(label), { target: { value } })

test('Save and Discard show only while a card differs, and Discard puts the server values back', async () => {
  show()
  const profile = await card('Profile')
  expect(within(profile).queryByRole('button', { name: 'Save' })).toBeNull()
  type(profile, 'Display Name', 'Linus T')
  expect(within(profile).getByRole('button', { name: 'Save' })).toBeInTheDocument()
  fireEvent.click(within(profile).getByRole('button', { name: 'Discard' }))
  expect(within(profile).getByLabelText('Display Name')).toHaveValue('Linus')
  expect(within(profile).queryByRole('button', { name: 'Save' })).toBeNull()
  expect(within(profile).getByLabelText('Username')).toHaveAttribute('readonly')
})

test('the Profile card sends only the changed field, then shows a toast and the saved value', async () => {
  show()
  const profile = await card('Profile')
  type(profile, 'Display Name', '  Linus T ')
  save(profile)
  expect(await screen.findByText('Saved Linus T.')).toBeInTheDocument()
  expect(sent('PATCH', PATCH)).toEqual([{ display_name: 'Linus T' }])
  await waitFor(() => expect(within(profile).queryByRole('button', { name: 'Save' })).toBeNull())
  expect(within(profile).getByLabelText('Display Name')).toHaveValue('Linus T')
})

test('a changed email is sent, and it is unverified unless the same save marks it verified', async () => {
  show()
  const profile = await card('Profile')
  type(profile, 'Email', 'new@example.com')
  expect(within(profile).getByRole('switch', { name: /Email Verified/ })).not.toBeChecked()
  save(profile)
  await screen.findByText('Saved Linus.')
  expect(sent('PATCH', PATCH)).toEqual([{ email: 'new@example.com' }])

  type(profile, 'Email', 'other@example.com')
  fireEvent.click(within(profile).getByRole('switch', { name: /Email Verified/ }))
  save(profile)
  await waitFor(() => expect(sent('PATCH', PATCH)).toHaveLength(2))
  expect(sent('PATCH', PATCH)[1]).toEqual({ email: 'other@example.com', email_verified: true })
})

test('an empty email is sent as null, and Email verified is off and disabled without an email', async () => {
  show()
  const profile = await card('Profile')
  type(profile, 'Email', '')
  expect(within(profile).getByRole('switch', { name: /Email Verified/ })).toBeDisabled()
  expect(within(profile).getByRole('switch', { name: /Email Verified/ })).not.toBeChecked()
  save(profile)
  await screen.findByText('Saved Linus.')
  expect(sent('PATCH', PATCH)).toEqual([{ email: null }])
})

test('the email toggle alone sends only email_verified', async () => {
  show(base({ email_verified: false }))
  const profile = await card('Profile')
  fireEvent.click(within(profile).getByRole('switch', { name: /Email Verified/ }))
  save(profile)
  await screen.findByText('Saved Linus.')
  expect(sent('PATCH', PATCH)).toEqual([{ email_verified: true }])
})

test.each([
  ['invalid_email', 400, 'Enter a valid email address.'],
  ['email_taken', 409, 'Another user has that email.'],
])('%s is shown under the email field', async (code, status, text) => {
  show()
  const profile = await card('Profile')
  server.patchError = refuse(status, code)
  type(profile, 'Email', 'x@example.com')
  save(profile)
  const email = within(profile).getByLabelText('Email')
  await waitFor(() => expect(email).toHaveAccessibleDescription(expect.stringContaining(text)))
  expect(email).toHaveAttribute('aria-invalid', 'true')
  expect(within(profile).getByRole('button', { name: 'Save' })).toBeInTheDocument()
})

test('an empty display name is refused under its field without a request', async () => {
  show()
  const profile = await card('Profile')
  type(profile, 'Display Name', ' ')
  save(profile)
  expect(await within(profile).findByText('Type a display name.')).toBeInTheDocument()
  expect(server.calls).toEqual([])
})

test('the Libraries card sends the library ids, and an admin sees the notice instead', async () => {
  show()
  const libs = await card('Libraries')
  expect(await within(libs).findByText('1 of 2 allowed')).toBeInTheDocument()
  fireEvent.click(within(libs).getByRole('button', { name: 'Allow All' }))
  save(libs)
  await screen.findByText('Saved Linus.')
  expect(sent('PUT', `${PATCH}/libraries`)).toEqual([{ library_ids: ['movies', 'shows'] }])
  expect(sent('PATCH', PATCH)).toEqual([])
  fireEvent.click(within(libs).getByRole('button', { name: 'Clear' }))
  expect(within(libs).getByText(/sees nothing until you allow a library/)).toBeInTheDocument()
})

test('an admin has no library choices', async () => {
  show(base({ is_admin: true }))
  const libs = await card('Libraries')
  expect(within(libs).getByText(/Admins see all libraries/)).toBeInTheDocument()
  expect(within(libs).queryByRole('button', { name: 'Allow All' })).toBeNull()
})

test('a draft in one card survives a save in another', async () => {
  show()
  const profile = await card('Profile')
  const libs = await card('Libraries')
  type(profile, 'Display Name', 'Draft name')
  await within(libs).findByText('1 of 2 allowed')
  fireEvent.click(within(libs).getByRole('switch', { name: /Series/ }))
  save(libs)
  await screen.findByText('Saved Linus.')
  await waitFor(() => expect(within(libs).queryByRole('button', { name: 'Save' })).toBeNull())
  expect(within(profile).getByLabelText('Display Name')).toHaveValue('Draft name')
  expect(within(profile).getByRole('button', { name: 'Save' })).toBeInTheDocument()
})

test('a card with no draft shows what changed on the server', async () => {
  const client = show()
  const profile = await card('Profile')
  server.user = base({ display_name: 'Changed elsewhere' })
  await client.invalidateQueries({ queryKey: userKeys.one('u1') })
  await waitFor(() => expect(within(profile).getByLabelText('Display Name')).toHaveValue('Changed elsewhere'))
})

test('Permissions: Admin is sent alone, and the request option is sent as the permissions list', async () => {
  show()
  const perms = await card('Permissions')
  fireEvent.click(within(perms).getByRole('switch', { name: /Choose Request Options/ }))
  save(perms)
  await screen.findByText('Saved Linus.')
  expect(sent('PATCH', PATCH)).toEqual([{ permissions: ['request_advanced'] }])
  fireEvent.click(within(perms).getByRole('switch', { name: /Admin/ }))
  expect(within(perms).getByRole('switch', { name: /Choose Request Options/ })).toBeDisabled()
  expect(within(perms).getByRole('switch', { name: /Choose Request Options/ })).toBeChecked()
  save(perms)
  await waitFor(() => expect(sent('PATCH', PATCH)).toHaveLength(2))
  expect(sent('PATCH', PATCH)[1]).toEqual({ is_admin: true })
})

test('the request option is hidden when the server has no acquisition', async () => {
  server.acquisition = false
  show()
  const perms = await card('Permissions')
  expect(within(perms).getByRole('switch', { name: /Admin/ })).toBeInTheDocument()
  expect(within(perms).queryByRole('switch', { name: /Choose Request Options/ })).toBeNull()
})

test('the only enabled admin cannot be demoted: the refusal shows in the card', async () => {
  show(base({ is_admin: true }))
  server.patchError = refuse(409, 'last_admin')
  const perms = await card('Permissions')
  fireEvent.click(within(perms).getByRole('switch', { name: /Admin/ }))
  save(perms)
  expect(await within(perms).findByRole('alert')).toHaveTextContent('This is the only admin who can sign in.')
})

test('taking admin from yourself asks first', async () => {
  server.me = 'u1'
  show(base({ is_admin: true }))
  const perms = await card('Permissions')
  fireEvent.click(within(perms).getByRole('switch', { name: /Admin/ }))
  save(perms)
  const ask = await screen.findByRole('alertdialog')
  expect(within(ask).getByText('Remove your own admin access?')).toBeInTheDocument()
  expect(sent('PATCH', PATCH)).toEqual([])
  fireEvent.click(within(ask).getByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
  expect(sent('PATCH', PATCH)).toEqual([])

  save(perms)
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove Admin' }))
  await waitFor(() => expect(sent('PATCH', PATCH)).toEqual([{ is_admin: false }]))
})

test('the Limits card says there are none and links to the server-wide settings', async () => {
  show()
  const limits = await screen.findByRole('region', { name: 'Limits' })
  expect(within(limits).getByText(/no limits for one user/)).toBeInTheDocument()
  expect(within(limits).getByRole('link', { name: 'Playback Settings' })).toHaveAttribute('href', '/admin/playback/settings/transcoding')
})
