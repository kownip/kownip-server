import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { AuthorizePage } from './AuthorizePage'
import { AuthorizeErrorPage } from './AuthorizeErrorPage'
import { LogoutPage } from './LogoutPage'
import { SignedOutPage } from './SignedOutPage'
import * as handoff from './handoff'

const user = { id: 'u', username: 'ann', display_name: 'Ann', is_admin: false }
const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const apiError = (status: number, code: string) => json(status, { error: { code, message: code } })

type Handler = (body: unknown) => Response
let calls: { key: string; body: unknown }[]
function mockApi(routes: Record<string, Handler | Response>, signedIn = true) {
  calls = []
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ key, body })
    if (key === 'GET /api/v1/auth/me') return signedIn ? json(200, user) : apiError(401, 'unauthenticated')
    const route = routes[key]
    if (!route) return apiError(404, 'not_found')
    return route instanceof Response ? route.clone() : route(body)
  }))
}

function Where() { const l = useLocation(); return <p data-testid="where">{l.pathname + l.search}</p> }
const renderAt = (path: string) => render(
  <QueryClientProvider client={new QueryClient()}>
    <AuthProvider>
      <MemoryRouter initialEntries={[path]}>
        <Where />
        <Routes>
          <Route path="/authorize/:id" element={<AuthorizePage />} />
          <Route path="/authorize-error" element={<AuthorizeErrorPage />} />
          <Route path="/logout/:id" element={<LogoutPage />} />
          <Route path="/signed-out" element={<SignedOutPage />} />
          <Route path="/login" element={<p>login page</p>} />
        </Routes>
      </MemoryRouter>
    </AuthProvider>
  </QueryClientProvider>,
)

const GET = 'GET /api/v1/oidc/interactions/i1'
const COMPLETE = 'POST /api/v1/oidc/interactions/i1/complete'
const consent = { client_id: 'g', client_name: 'Grafana', scopes: ['openid', 'email', 'weird'], force_login: false, consent_required: true }
const result = { redirect_to: 'https://g.test/cb?code=1', response_mode: 'query', params: [] }

let leave: ReturnType<typeof vi.spyOn>
beforeEach(() => { leave = vi.spyOn(handoff, 'leaveForApp').mockReturnValue(true) })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

test('authorize: an unknown request shows the expired card', async () => {
  mockApi({ [GET]: apiError(404, 'not_found') })
  renderAt('/authorize/i1')
  expect(await screen.findByText(/expired or was already used/)).toBeInTheDocument()
  expect(screen.queryByRole('button')).toBeNull()
})

test('authorize: a fresh sign-in is asked for, then the same call is retried', async () => {
  let n = 0
  mockApi({
    [GET]: json(200, { ...consent, force_login: true }),
    [COMPLETE]: () => (++n === 1 ? apiError(409, 'reauthentication_required') : json(200, result)),
    'POST /api/v1/auth/login': (body) => ((body as { password: string }).password === 'good' ? json(200, { token: 't', user }) : apiError(401, 'invalid_credentials')),
  })
  renderAt('/authorize/i1')
  fireEvent.click(await screen.findByRole('button', { name: 'Allow' }))
  expect(await screen.findByRole('heading', { name: "Confirm It's You" })).toBeInTheDocument()
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'bad' } })
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Wrong username or password.')
  expect(n).toBe(1)
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'good' } })
  fireEvent.click(screen.getByRole('button', { name: 'Continue' }))
  await waitFor(() => expect(leave).toHaveBeenCalledWith(result))
  expect(calls.filter((c) => c.key === COMPLETE).map((c) => c.body)).toEqual([{ approve: true }, { approve: true }])
  expect(calls.findLast((c) => c.key === 'POST /api/v1/auth/login')?.body).toEqual({ username: 'ann', password: 'good' })
})

test('authorize: an unsafe address is refused with a message', async () => {
  leave.mockReturnValue(false)
  mockApi({ [GET]: json(200, consent), [COMPLETE]: json(200, { ...result, redirect_to: 'javascript:alert(1)' }) })
  renderAt('/authorize/i1')
  fireEvent.click(await screen.findByRole('button', { name: 'Allow' }))
  expect(await screen.findByText(/not safe/)).toBeInTheDocument()
})

test('authorize-error names a sign-out request as one', () => {
  renderAt('/authorize-error?error=invalid_request&error_description=x&during=logout')
  expect(screen.getByRole('heading', { name: "This sign-out request can't be used" })).toBeInTheDocument()
})

const LGET = 'GET /api/v1/oidc/logouts/l1'
const LDONE = 'POST /api/v1/oidc/logouts/l1/complete'

test('logout: Stay signed in sends confirm false and keeps auth', async () => {
  const assign = vi.fn()
  vi.stubGlobal('location', { href: 'http://kow.test/app/', origin: 'http://kow.test', pathname: '/app/', hash: '', assign })
  mockApi({ [LGET]: json(200, { client_name: null }), [LDONE]: json(200, { redirect_to: 'https://g.test/back' }) })
  renderAt('/logout/l1')
  expect(await screen.findByRole('heading', { name: 'An app Wants to Sign You Out of kownip' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Stay Signed in' }))
  await waitFor(() => expect(assign).toHaveBeenCalledWith('https://g.test/back'))
  expect(calls.find((c) => c.key === LDONE)?.body).toEqual({ confirm: false })
  expect(screen.getByTestId('where')).toHaveTextContent('/logout/l1')
})

test('logout: an unknown request shows the expired card', async () => {
  mockApi({ [LGET]: apiError(404, 'not_found') })
  renderAt('/logout/l1')
  expect(await screen.findByText(/expired or was already used/)).toBeInTheDocument()
})
