import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider } from '../api/auth'
import { Login } from './Login'

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const err = (status: number, code: string, details?: unknown) => json(status, { error: { code, message: code, details } })

let routes: Record<string, (init?: RequestInit) => Response>
let fetchMock: ReturnType<typeof vi.fn>
let assign: ReturnType<typeof vi.fn>

const POCKET = { id: 'p1', label: 'Pocket ID' }

function mock(providers: { id: string; label: string }[] = [POCKET], methods = ['password']) {
  routes = {
    'GET /api/v1/auth/me': () => err(401, 'unauthenticated'),
    'GET /api/v1/auth/setup': () => json(200, { needs_setup: false }),
    'GET /api/v1/server': () => json(200, { name: 'Home', version: 'dev', spec_version: '1', signin: { methods, providers, artwork: 'forest' }, oidc_provider: false }),
    'POST /api/v1/auth/external/p1/start': () => json(200, { redirect_to: 'https://id.example/authorize?state=s' }),
  }
  fetchMock = vi.fn(async (url: string, init?: RequestInit) => routes[`${init?.method ?? 'GET'} ${url}`]?.(init) ?? err(404, 'not_found'))
  vi.stubGlobal('fetch', fetchMock)
  assign = vi.fn()
  vi.stubGlobal('location', { href: 'http://kow.test/app/', origin: 'http://kow.test', pathname: '/app/', search: '', hash: '', assign })
}

function Where() {
  const location = useLocation()
  return <output aria-label="address">{location.pathname + location.search}</output>
}

const view = (entry = '/login?next=%2Ftitle%2F7') => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <AuthProvider>
      <MemoryRouter initialEntries={[entry]}>
        <Routes>
          <Route path="/login" element={<><Login /><Where /></>} />
          <Route path="/" element={<p>home</p>} />
          <Route path="/title/:id" element={<p>title page</p>} />
        </Routes>
      </MemoryRouter>
    </AuthProvider>
  </QueryClientProvider>,
)

beforeEach(() => mock())
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('a refused start shows its text and does not leave the page', async () => {
  routes['POST /api/v1/auth/external/p1/start'] = () => err(403, 'public_url_mismatch', { public_url: 'https://media.example' })
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Sign in With Pocket ID' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Open kownip at https://media.example to sign in with Pocket ID.')
  expect(screen.getByLabelText('Username')).not.toHaveAttribute('aria-invalid')
  expect(assign).not.toHaveBeenCalled()
})

test('an address that is not http or https is not opened', async () => {
  routes['POST /api/v1/auth/external/p1/start'] = () => json(200, { redirect_to: 'javascript:alert(1)' })
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Sign in With Pocket ID' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not start the sign-in with Pocket ID.')
  expect(assign).not.toHaveBeenCalled()
})

test('the returned text goes away when the person signs in a different way', async () => {
  routes['POST /api/v1/auth/login'] = () => err(401, 'invalid_credentials')
  view('/login?signin_error=signin_cancelled')
  expect(await screen.findByRole('alert')).toHaveTextContent('The sign-in was cancelled.')
  fireEvent.change(screen.getByLabelText('Username'), { target: { value: 'ann' } })
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'pw' } })
  fireEvent.click(screen.getByRole('button', { name: 'Sign in' }))
  expect(await screen.findByText('Wrong username or password.')).toBeInTheDocument()
  expect(screen.queryByText('The sign-in was cancelled.')).toBeNull()
})

test('a browser without passkeys on a passkey-only server still shows the provider buttons', async () => {
  mock([POCKET], ['passkey'])
  view()
  expect(await screen.findByRole('button', { name: 'Sign in With Pocket ID' })).toBeInTheDocument()
  expect(screen.getByText('This browser cannot use passkeys. Sign in with a different account.')).toBeInTheDocument()
})

test('the returned code is read once and leaves the address, keeping next', async () => {
  view('/login?next=%2Ftitle%2F7&signin_error=signin_expired&provider=p1')
  expect(await screen.findByRole('alert')).toHaveTextContent('The sign-in took too long')
  await waitFor(() => expect(screen.getByRole('status', { name: 'address' })).toHaveTextContent(/^\/login\?next=%2Ftitle%2F7$/))
  expect(screen.getByRole('alert')).toHaveTextContent('The sign-in took too long')
})
