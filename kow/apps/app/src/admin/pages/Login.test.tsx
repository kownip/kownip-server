import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PortalMount } from '../testMount'
import { AuthProvider, loginError, ApiError, NetworkError } from '@kow/shared'
import { setupProblem } from './Setup'
import { emptyAnswer } from '../testEmptyAnswer'

const admin = { id: 'u1', username: 'ada', display_name: 'Ada Lovelace', is_admin: true }
const viewer = { id: 'u2', username: 'bo', display_name: 'Bo', is_admin: false }

const json = (status: number, body: unknown, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(body), { status, headers })
const unauthenticated = () => json(401, { error: { code: 'unauthenticated', message: 'no session' } })

/** moss as a table of `METHOD path` to responses; anything else answers empty. */
function moss(routes: Record<string, () => Response>) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const make = routes[`${init?.method ?? 'GET'} ${url}`]
    if (make) return make()
    return json(200, emptyAnswer(url))
  })
  vi.stubGlobal('fetch', fetchMock)
  return fetchMock
}

function renderAt(path: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[path]}>
          <PortalMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

test('loginError never says which part was wrong and reads Retry-After', () => {
  expect(loginError(new ApiError(401, 'invalid_credentials', 'x'))).toBe('Wrong username or password.')
  expect(loginError(new ApiError(429, 'too_many_attempts', 'x', undefined, 30))).toBe('Too many attempts. Try again in 30 seconds.')
  expect(loginError(new ApiError(429, 'too_many_attempts', 'x', undefined, 900))).toBe('Too many attempts. Try again in 15 minutes.')
  expect(loginError(new ApiError(429, 'too_many_attempts', 'x'))).toBe('Too many attempts. Try again shortly.')
  expect(loginError(new NetworkError('Failed to fetch'))).toContain("Can't reach the server")
})

test('a signed-out visit to a page lands on the login page', async () => {
  moss({ 'GET /api/v1/auth/me': unauthenticated })
  renderAt('/admin/jobs')
  expect(await screen.findByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument()
})

const schedulerRoutes = ['/admin/queue', '/admin/tasks/t1'] as const

function expectNoSchedulerRequests(fetchMock: ReturnType<typeof moss>) {
  const calls = fetchMock.mock.calls
  expect(calls.some(([url]) => String(url).startsWith('/api/v1/admin/queue'))).toBe(false)
  expect(calls.some(([url]) => String(url).startsWith('/api/v1/tasks/'))).toBe(false)
  expect(calls.some(([, init]) => init?.method === 'POST')).toBe(false)
}

test.each(schedulerRoutes)('signed-out visitors cannot load scheduler route %s', async path => {
  const fetchMock = moss({ 'GET /api/v1/auth/me': unauthenticated })
  renderAt(path)
  expect(await screen.findByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument()
  expectNoSchedulerRequests(fetchMock)
})

test('a signed-in viewer can leave the admins-only screen for Home', async () => {
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt('/admin/dashboard')
  expect(await screen.findByText('Only an administrator can open this page.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Home' }))
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Admins only' })).not.toBeInTheDocument())
})

test('a signed-in viewer gets the admins-only screen and can sign out', async () => {
  const fetchMock = moss({
    'GET /api/v1/auth/me': () => json(200, viewer),
    'POST /api/v1/auth/logout': () => new Response(null, { status: 204 }),
  })
  renderAt('/admin/dashboard')
  expect(await screen.findByRole('heading', { name: 'Admins only' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Sign out' }))
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Sign out' }))
  expect(await screen.findByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument()
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/auth/logout', expect.objectContaining({ method: 'POST' })))
})

test('a session that ends mid-use drops back to the login page', async () => {
  let me = 0
  moss({
    'GET /api/v1/auth/me': () => (me++ === 0 ? json(200, admin) : unauthenticated()),
    'GET /api/v1/jobs': unauthenticated,
  })
  renderAt('/admin/jobs')
  expect(await screen.findByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument()
})

const setupNeeded = () => json(200, { needs_setup: true })
const fillSetup = async (over: Partial<Record<string, string>> = {}) => {
  const v = { Username: 'ada', 'Display name': 'Ada Lovelace', Password: 'correct horse battery', 'Confirm password': 'correct horse battery', ...over }
  for (const [label, value] of Object.entries(v)) fireEvent.change(await screen.findByLabelText(label), { target: { value } })
}

test('setup is closed once an account exists', async () => {
  moss({ 'GET /api/v1/auth/me': unauthenticated, 'GET /api/v1/auth/setup': () => json(200, { needs_setup: false }) })
  renderAt('/admin/setup')
  expect(await screen.findByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument()
})

test('setupProblem names the first broken rule', () => {
  const ok = { username: 'ada', password: 'correct horse battery', confirm: 'correct horse battery' }
  expect(setupProblem(ok)).toBeNull()
  expect(setupProblem({ ...ok, username: 'Ada!' })).toContain('Username')
  expect(setupProblem({ ...ok, password: 'short', confirm: 'short' })).toContain('at least 12')
  expect(setupProblem({ ...ok, confirm: 'different' })).toContain('do not match')
})

test('setup checks the rules before sending anything', async () => {
  const fetchMock = moss({ 'GET /api/v1/auth/me': unauthenticated, 'GET /api/v1/auth/setup': setupNeeded })
  renderAt('/admin/setup')
  await fillSetup({ Password: 'short', 'Confirm password': 'short' })
  fireEvent.click(screen.getByRole('button', { name: 'Create administrator' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('at least 12')
  expect(fetchMock.mock.calls.some(([url, init]) => url === '/api/v1/auth/setup' && init?.method === 'POST')).toBe(false)
})

test('creating the first administrator signs them in', async () => {
  const fetchMock = moss({
    'GET /api/v1/auth/me': unauthenticated,
    'GET /api/v1/auth/setup': setupNeeded,
    'POST /api/v1/auth/setup': () => json(200, { token: 't', expires_at: '2030-01-01T00:00:00Z', user: admin }),
  })
  renderAt('/admin/setup')
  await fillSetup()
  fireEvent.click(screen.getByRole('button', { name: 'Create administrator' }))
  expect(await screen.findByRole('button', { name: 'Account menu' })).toHaveTextContent('AL')
  const post = fetchMock.mock.calls.find(([url, init]) => url === '/api/v1/auth/setup' && init?.method === 'POST')
  expect(JSON.parse(String(post?.[1]?.body))).toEqual({ username: 'ada', display_name: 'Ada Lovelace', password: 'correct horse battery' })
})
