import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render as mount, screen } from '@testing-library/react'
import type { ReactElement } from 'react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { SignInLink } from './SignInLink'
import type { User } from '../api/queries/users'
import { RecentSignInProvider } from '../api/recentSignIn'
import { cancelConfirm, withRecentSignInCheck } from '../testRecentSignIn'

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const user = { id: 'u-linus', username: 'linus', display_name: 'Linus' } as User

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const render = (ui: ReactElement) =>
  mount(<QueryClientProvider client={new QueryClient()}><RecentSignInProvider>{ui}</RecentSignInProvider></QueryClientProvider>)

const made = () => json(201, { code: 'abc123', url: null, expires_at: '2030-05-01T12:00:00Z' })

test('an old sign-in, then Cancel: no link, no error, and the expiry stays', async () => {
  const { fetch, state } = withRecentSignInCheck(async (url) => (url.endsWith('/login-codes') ? made() : json(404, {})),
    (method, path) => method === 'POST' && path.endsWith('/login-codes'))
  vi.stubGlobal('fetch', fetch)
  render(<SignInLink user={user} />)
  fireEvent.click(screen.getByRole('radio', { name: '7 days' }))
  fireEvent.click(screen.getByRole('button', { name: 'Create Sign-in Link' }))
  await cancelConfirm()
  expect(screen.queryByLabelText('One-time Link')).toBeNull()
  expect(screen.queryByRole('alert')).toBeNull()
  expect(screen.getByRole('radio', { name: '7 days' })).toBeChecked()
  expect(screen.getByRole('button', { name: 'Create Sign-in Link' })).toBeEnabled()
  expect(state.guardedCalls).toHaveLength(1)
})
