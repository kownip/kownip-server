import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes } from 'react-router'
import { StrictMode } from 'react'
import { AuthProvider } from '../api/auth'
import { createQueryClient } from '../api/queryClient'
import { Login } from './Login'

const user = { id: 'u', username: 'ann', display_name: 'Ann', is_admin: false }
const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const err = (status: number, code: string) => json(status, { error: { code, message: code } })

let calls: string[]
let routes: Record<string, () => Response>
let credentials: { get: ReturnType<typeof vi.fn> }

type Method = 'passkey' | 'password'

function mock(methods: Method[] = ['passkey', 'password'], name = '') {
  calls = []
  routes = {
    'GET /api/v1/auth/me': () => err(401, 'unauthenticated'),
    'GET /api/v1/auth/setup': () => json(200, { needs_setup: false }),
    'GET /api/v1/server': () => json(200, { name, version: 'dev', spec_version: '1', signin: { methods, artwork: 'forest' }, oidc_provider: false }),
    'POST /api/v1/auth/passkey/start': () => json(200, { ceremony_id: 'c1', options: { challenge: 'AQI' } }),
    'POST /api/v1/auth/passkey/finish': () => json(200, { token: 't', expires_at: '2030-01-01T00:00:00Z', user }),
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`
    calls.push(key)
    return routes[key]?.() ?? err(404, 'not_found')
  }))
}

/** A browser with passkeys. `conditional` is whether the autofill ceremony exists. */
function browser(conditional: boolean) {
  vi.stubGlobal('PublicKeyCredential', Object.assign(function () {}, { isConditionalMediationAvailable: async () => conditional }))
  credentials = { get: vi.fn(async () => ({ toJSON: () => ({ id: 'cred' }) })) }
  vi.stubGlobal('navigator', { credentials })
}

const view = (strict = false, client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) => {
  const tree = (
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/login?next=%2Ftitle%2F7']}>
          <Routes>
            <Route path="/login" element={<Login />} />
            <Route path="/title/:id" element={<p>title page</p>} />
          </Routes>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>
  )
  return render(strict ? <StrictMode>{tree}</StrictMode> : tree)
}

beforeEach(() => mock())
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const button = () => screen.queryByRole('button', { name: 'Sign in With a Passkey' })
const usePassword = async () => fireEvent.click(await screen.findByRole('button', { name: 'Sign in With a Password' }))

test('closing the prompt shows nothing', async () => {
  browser(false)
  credentials.get.mockRejectedValue(new DOMException('closed', 'NotAllowedError'))
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Sign in With a Passkey' }))
  await waitFor(() => expect(credentials.get).toHaveBeenCalled())
  await new Promise((r) => setTimeout(r))
  expect(screen.queryByRole('alert')).toBeNull()
  expect(calls).not.toContain('POST /api/v1/auth/passkey/finish')
  expect(button()).toBeEnabled()
})

test('an autofill pick signs in like the button', async () => {
  browser(true)
  view()
  await usePassword()
  expect(await screen.findByText('title page')).toBeInTheDocument()
  expect(credentials.get.mock.calls[0]![0]).toMatchObject({ mediation: 'conditional' })
})

test('passkey only, a rejected passkey does not point at a password', async () => {
  browser(false)
  mock(['passkey'])
  routes['POST /api/v1/auth/passkey/finish'] = () => err(400, 'passkey_rejected')
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Sign in With a Passkey' }))
  expect(await screen.findByRole('alert')).toHaveTextContent(/^That passkey did not work. Try again.$/)
})

test('a signed-out load keeps the page: the late "who am I" 401 does not clear the login queries', async () => {
  // The 401 for `me` arrives after the form has drawn. It used to clear the whole query cache, so the page went blank,
  // asked for the server info and setup again, and drew the form a second time.
  mock(['password'])
  let answerMe: () => void = () => {}
  const me = new Promise<void>((resolve) => { answerMe = resolve })
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`
    calls.push(key)
    if (key === 'GET /api/v1/auth/me') await me
    return routes[key]?.() ?? err(404, 'not_found')
  })
  vi.stubGlobal('fetch', fetchMock)
  view()
  const field = await screen.findByLabelText('Username')
  answerMe()
  await waitFor(() => expect(calls).toContain('GET /api/v1/auth/me'))
  await new Promise((resolve) => setTimeout(resolve, 20))
  expect(screen.getByLabelText('Username')).toBe(field)
  expect(calls.filter((c) => c === 'GET /api/v1/server')).toHaveLength(1)
  expect(calls.filter((c) => c === 'GET /api/v1/auth/setup')).toHaveLength(1)
})

const serverAsks = () => calls.filter((c) => c === 'GET /api/v1/server').length

// K-T3: a failed question about the server was asked again without end. The failed query is asked again by every new
// reader, asking puts it back to pending, the page then showed no form and dropped the picture, and the picture
// came back when the answer failed again.
test('a server that answers 404 to its info is asked once, and the password form shows', async () => {
  routes['GET /api/v1/server'] = () => err(404, 'not_found')
  browser(false)
  view()
  await screen.findByRole('button', { name: 'Sign in' })
  await new Promise((r) => setTimeout(r, 300))
  expect(serverAsks()).toBe(1)
  expect(screen.getByLabelText('Username')).toBeInTheDocument()
})

test('a server that answers 500 to its info is asked three times (the retries of the app) in 30 seconds, not more', async () => {
  routes['GET /api/v1/server'] = () => err(500, 'internal')
  browser(false)
  vi.useFakeTimers()
  try {
    view(false, createQueryClient())
    for (let i = 0; i < 30; i++) await vi.advanceTimersByTimeAsync(1000)
    expect(serverAsks()).toBe(3)
    expect(screen.getByLabelText('Username')).toBeInTheDocument()
  } finally {
    vi.useRealTimers()
  }
})
