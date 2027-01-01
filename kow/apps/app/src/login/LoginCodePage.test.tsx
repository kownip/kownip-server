import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { StrictMode } from 'react'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { LoginCodePage } from './LoginCodePage'

const user = { id: 'u', username: 'ann', display_name: 'Ann', is_admin: false }
const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const err = (status: number, code: string) => json(status, { error: { code, message: code } })

let calls: { key: string; body: unknown }[]
let routes: Record<string, (body: unknown) => Response>

function mock(passkeys: boolean) {
  calls = []
  routes = {
    'GET /api/v1/auth/me': () => err(401, 'unauthenticated'),
    'GET /api/v1/server': () => json(200, { name: '', version: 'dev', spec_version: '1', signin: { methods: passkeys ? ['passkey', 'password'] : ['password'], artwork: 'forest' }, oidc_provider: false }),
    'POST /api/v1/auth/login-code': () => json(200, { token: 't', expires_at: '2030-01-01T00:00:00Z', user }),
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ key, body })
    return routes[key]?.(body) ?? err(404, 'not_found')
  }))
}

function Where() { const l = useLocation(); return <p data-testid="where">{l.pathname}</p> }
const view = () => render(
  <StrictMode>
    <QueryClientProvider client={new QueryClient()}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/login/code/secret-code']}>
          <Where />
          <Routes>
            <Route path="/login/code/:code?" element={<LoginCodePage />} />
            <Route path="/login" element={<p>login page</p>} />
            <Route path="/" element={<p>home page</p>} />
          </Routes>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>
  </StrictMode>,
)


beforeEach(() => {
  mock(true)
  vi.stubGlobal('PublicKeyCredential', function () {})
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('Add a passkey registers one and goes home', async () => {
  routes['POST /api/v1/auth/passkeys/register/start'] = () => json(200, { ceremony_id: 'c1', options: { publicKey: { challenge: 'AQI', user: { id: 'AQ' } } } })
  routes['POST /api/v1/auth/passkeys/register/finish'] = () => json(201, { id: 'p', name: 'x', created_at: '2026-01-01T00:00:00Z', last_used_at: null, backup_eligible: false, backup_state: false })
  vi.stubGlobal('navigator', { credentials: { create: vi.fn(async () => ({ toJSON: () => ({ id: 'cred' }) })) } })
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Add a Passkey' }))
  expect(await screen.findByText('home page')).toBeInTheDocument()
})
