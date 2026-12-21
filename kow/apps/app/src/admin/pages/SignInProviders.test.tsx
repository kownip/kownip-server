import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { ToastProvider } from '@kow/shared'
import { RecentSignInProvider } from '../api/recentSignIn'
import { SignInProviders } from './SignInProviders'
import { confirmItsMe, withRecentSignInCheck } from '../testRecentSignIn'

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const refuse = (status: number, code: string, details?: unknown) => json(status, { error: { code, message: `${code} message`, details } })

type Provider = Record<string, unknown> & { id: string; label: string; issuer: string }

const stored = (id: string, extra: Partial<Provider> = {}): Provider => ({
  id, label: 'Pocket ID', enabled: false, issuer: 'https://id.home.example', client_id: 'kownip', client_secret_set: true,
  scopes: 'openid profile email', unknown_users: 'refuse', allow_http: false, ca_cert: null,
  redirect_uri: `https://media.example/auth/external/${id}/callback`, link_count: 0, pending_count: 0,
  status: { checked_at: null, error: null }, position: 0, created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-01T00:00:00Z', ...extra,
})

let providers: Provider[]
let sent: { method: string; path: string; query: string; body: unknown }[]
let answers: Record<string, () => Response>

function fakeMoss() {
  return vi.fn(async (url: string, init?: RequestInit) => {
    const [path, query = ''] = url.split('?') as [string, string?]
    const method = init?.method ?? 'GET'
    const body: unknown = init?.body ? JSON.parse(String(init.body)) : undefined
    sent.push({ method, path, query, body })
    const fixed = answers[`${method} ${path}${query ? `?${query}` : ''}`] ?? answers[`${method} ${path}`]
    if (fixed) return fixed()
    if (path === '/api/v1/server') return json(200, { signin: { methods: ['password'], providers: [] } })
    if (path === '/api/v1/admin/sign-in-providers' && method === 'GET') return json(200, { items: providers })
    if (path === '/api/v1/admin/sign-in-providers' && method === 'POST') {
      const made = stored('p-new', body as Partial<Provider>)
      providers = [...providers, made]
      return json(201, made)
    }
    const one = /^\/api\/v1\/admin\/sign-in-providers\/([^/]+)$/.exec(path)
    if (one && method === 'PUT') {
      const next = { ...providers.find((p) => p.id === one[1])!, ...(body as object) }
      providers = providers.map((p) => (p.id === one[1] ? next : p))
      return json(200, next)
    }
    if (one && method === 'DELETE') {
      providers = providers.filter((p) => p.id !== one[1])
      return json(204)
    }
    return refuse(404, 'not_found')
  })
}

beforeEach(() => {
  providers = [stored('p1')]
  sent = []
  answers = {}
  vi.stubGlobal('fetch', fakeMoss())
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const show = (publicUrlSet = true) => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <ToastProvider>
      <RecentSignInProvider>
        <MemoryRouter initialEntries={['/admin/settings?area=signin']}>
          <SignInProviders publicUrlSet={publicUrlSet} />
        </MemoryRouter>
      </RecentSignInProvider>
    </ToastProvider>
  </QueryClientProvider>,
)

const dialog = (name: RegExp | string) => screen.findByRole('dialog', { name })

test('a provider whose last check failed says why in plain words', async () => {
  providers = [stored('p1', { enabled: true, status: { checked_at: '2026-12-01T00:00:00Z', error: 'dns' } })]
  show()
  expect(await screen.findByText('kownip cannot find the host name of the issuer.')).toBeInTheDocument()
})

test.each([
  ['invalid_provider_field', 400, { field: 'scopes' }, 'Scopes', 'invalid_provider_field message'],
  ['provider_label_taken', 409, undefined, 'Label', 'A different provider has this label.'],
  ['issuer_taken', 409, undefined, 'Issuer URL', 'A different provider uses this issuer.'],
  ['issuer_has_links', 409, undefined, 'Issuer URL', 'People linked accounts from this issuer, so the issuer cannot change. To use a different issuer, add a new provider.'],
  ['secret_required', 400, { field: 'client_secret' }, 'Client secret', 'Type the client secret again. A saved secret goes only to the issuer address it was saved with.'],
])('%s shows under its field', async (code, status, details, field, text) => {
  answers['PUT /api/v1/admin/sign-in-providers/p1'] = () => refuse(status, code, details)
  show()
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Pocket ID' }))
  const form = await dialog('Edit Pocket ID')
  fireEvent.change(within(form).getByLabelText('Label'), { target: { value: 'Pocket' } })
  fireEvent.click(within(form).getByRole('button', { name: 'Save' }))
  expect(await within(form).findByText(text)).toBeInTheDocument()
  expect(within(form).getByLabelText(field)).toHaveAttribute('aria-invalid', 'true')
})

test('turning on with an unreachable provider says why', async () => {
  answers['PUT /api/v1/admin/sign-in-providers/p1'] = () => refuse(502, 'signin_provider_unreachable', { class: 'issuer_mismatch' })
  show()
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Pocket ID' }))
  const form = await dialog('Edit Pocket ID')
  fireEvent.click(within(form).getByRole('switch', { name: /^On/ }))
  fireEvent.click(within(form).getByRole('button', { name: 'Save' }))
  expect(await within(form).findByRole('alert')).toHaveTextContent('kownip cannot turn on Pocket ID. The provider gives a different issuer.')
})

test('Test connection shows what the provider publishes', async () => {
  answers['POST /api/v1/admin/sign-in-providers/p1/test'] = () => json(200, {
    issuer: 'https://id.home.example', authorization_endpoint: 'a', token_endpoint: 't', userinfo_endpoint: null, signing_keys: 2,
  })
  show()
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Pocket ID' }))
  const form = await dialog('Edit Pocket ID')
  fireEvent.click(within(form).getByRole('button', { name: 'Test connection' }))
  expect(await within(form).findByRole('status')).toHaveTextContent('Found https://id.home.example: sign-in page, token endpoint and 2 signing keys.')
})

test('delete with dependents offers to remove the links too', async () => {
  answers['DELETE /api/v1/admin/sign-in-providers/p1'] = () => refuse(409, 'provider_has_dependents', { count: 2 })
  answers['DELETE /api/v1/admin/sign-in-providers/p1?dependents=remove'] = () => { providers = []; return json(204) }
  show()
  fireEvent.click(await screen.findByRole('button', { name: 'Edit Pocket ID' }))
  const form = await dialog('Edit Pocket ID')
  fireEvent.click(within(form).getByRole('button', { name: 'Delete' }))
  const ask = (await screen.findByText('Delete Pocket ID?')).closest('[role="alertdialog"]') as HTMLElement
  fireEvent.click(within(ask).getByRole('button', { name: 'Delete' }))
  const second = await screen.findByText('2 people can sign in only with Pocket ID.')
  fireEvent.click(within(second.closest('[role="alertdialog"]') as HTMLElement).getByRole('button', { name: 'Remove links too' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Edit Pocket ID' })).toBeNull())
  expect(sent.some((s) => s.method === 'DELETE' && s.query === 'dependents=remove')).toBe(true)
})

/** moss wants a recent sign-in for every provider write. */
function oldSignIn() {
  const check = withRecentSignInCheck(fakeMoss(), (method, path) => method !== 'GET' && path.startsWith('/api/v1/admin/sign-in-providers') && !path.endsWith('/test'))
  vi.stubGlobal('fetch', check.fetch)
  return check.state
}

test('adding a provider that needs a recent sign-in asks "Confirm it\'s you", then saves', async () => {
  const state = oldSignIn()
  show()
  fireEvent.click(await screen.findByRole('button', { name: 'Add provider' }))
  const form = await dialog('Add sign-in provider')
  fireEvent.change(within(form).getByLabelText('Label'), { target: { value: 'Authelia' } })
  fireEvent.change(within(form).getByLabelText('Issuer URL'), { target: { value: 'https://auth.home.example' } })
  fireEvent.click(within(form).getByRole('button', { name: 'Save' }))
  await confirmItsMe()
  expect(await dialog('Edit Authelia')).toBeInTheDocument()
  expect(state.guardedCalls).toEqual(['POST /api/v1/admin/sign-in-providers', 'POST /api/v1/admin/sign-in-providers'])
})
