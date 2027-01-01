import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { ToastProvider } from '@kow/shared'
import type { User } from '../../api/queries/users'
import { RecentSignInProvider } from '../../api/recentSignIn'
import { SignInTab } from './SignInTab'

const user = (extra: Partial<User> = {}) => ({
  id: 'u1', username: 'linus', display_name: 'Linus', is_admin: false, disabled: false, email: null, email_verified: false,
  has_password: true, library_ids: [], permissions: [], ...extra,
}) as User

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const key = (id: string, extra = {}) => ({ id, name: `Key ${id}`, created_at: '2026-05-01T00:00:00Z', last_used_at: null, backup_eligible: false, backup_state: false, ...extra })

let passkeys: unknown[]
let links: unknown[]
let calls: string[]
let lastWayIn: boolean

beforeEach(() => {
  passkeys = []
  links = []
  calls = []
  lastWayIn = false
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    if (method !== 'GET') calls.push(`${method} ${url}`)
    if (url === '/api/v1/admin/users/u1/passkeys') return json(200, { items: passkeys })
    if (url.startsWith('/api/v1/admin/users/u1/passkeys/') && method === 'DELETE') {
      if (lastWayIn) return json(409, { error: { code: 'last_sign_in_method', message: 'not for people' } })
      passkeys = passkeys.filter((p) => (p as { id: string }).id !== url.split('/').pop())
      return json(204)
    }
    if (url === '/api/v1/admin/users/u1/sign-in-links') return json(200, { items: links })
    return json(404, { error: { code: 'not_found', message: 'no' } })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const show = (u: User) => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <RecentSignInProvider><ToastProvider><MemoryRouter><SignInTab user={u} /></MemoryRouter></ToastProvider></RecentSignInProvider>
  </QueryClientProvider>,
)

test('the Password card says whether a password is set and offers Reset or Set', () => {
  show(user())
  const card = screen.getByRole('region', { name: 'Password' })
  expect(within(card).getByText('This user has a password.')).toBeInTheDocument()
  fireEvent.click(within(card).getByRole('button', { name: 'Reset Password' }))
  expect(screen.getByRole('dialog')).toBeInTheDocument()
})

test('with no password the button says Set password', () => {
  show(user({ has_password: false }))
  const card = screen.getByRole('region', { name: 'Password' })
  expect(within(card).getByText(/has no password/)).toBeInTheDocument()
  expect(within(card).getByRole('button', { name: 'Set Password' })).toBeInTheDocument()
})

test('a disabled account gets a notice in place of the sign-in link', () => {
  show(user({ disabled: true }))
  const card = screen.getByRole('region', { name: 'Sign-in Link' })
  expect(within(card).getByText(/This account is disabled/)).toBeInTheDocument()
  expect(within(card).queryByRole('button', { name: 'Create Sign-in Link' })).toBeNull()
})

test('an enabled account can create a sign-in link', () => {
  show(user())
  const card = screen.getByRole('region', { name: 'Sign-in Link' })
  expect(within(card).getByRole('button', { name: 'Create Sign-in Link' })).toBeInTheDocument()
})

test('passkeys list their name, dates and Synced, and Remove asks first', async () => {
  passkeys = [key('a', { backup_state: true, last_used_at: '2026-06-02T00:00:00Z' }), key('b')]
  show(user())
  const card = screen.getByRole('region', { name: 'Passkeys' })
  const rowA = (await within(card).findByText('Key a')).closest('li')!
  expect(within(rowA).getByText('Synced')).toBeInTheDocument()
  expect(within(rowA).getByText(/Last used/)).toBeInTheDocument()
  const rowB = within(card).getByText('Key b').closest('li')!
  expect(within(rowB).getByText(/Never used/)).toBeInTheDocument()

  fireEvent.click(within(rowB).getByRole('button', { name: 'Remove passkey Key b' }))
  const ask = await screen.findByRole('alertdialog')
  expect(within(ask).getByText(/If it is their only way to sign in/)).toBeInTheDocument()
  expect(calls).toEqual([])
  fireEvent.click(within(ask).getByRole('button', { name: 'Remove' }))
  await waitFor(() => expect(calls).toEqual(['DELETE /api/v1/admin/users/u1/passkeys/b']))
  await waitFor(() => expect(within(card).queryByText('Key b')).toBeNull())
  expect(within(card).getByText('Key a')).toBeInTheDocument()
})

test('with no passkeys and no linked accounts each card says so', async () => {
  show(user())
  expect(await within(screen.getByRole('region', { name: 'Passkeys' })).findByText('This user has no passkeys.')).toBeInTheDocument()
  expect(await within(screen.getByRole('region', { name: 'Linked Accounts' })).findByText('No outside accounts are linked.')).toBeInTheDocument()
})

test('a passkey the admins need to sign in stays, and the reason shows', async () => {
  passkeys = [key('a')]
  lastWayIn = true
  show(user({ is_admin: true }))
  const card = screen.getByRole('region', { name: 'Passkeys' })
  fireEvent.click(await within(card).findByRole('button', { name: 'Remove passkey Key a' }))
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove' }))
  expect(await within(card).findByRole('alert')).toHaveTextContent('Set a password first. Without this, you or the last admin could not sign in.')
  expect(within(card).getByText('Key a')).toBeInTheDocument()
})
