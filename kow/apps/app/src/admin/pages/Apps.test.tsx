import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'
import { AuthProvider } from '@kow/shared'

interface Client {
  id: string; name: string; redirect_uris: string[]; post_logout_redirect_uris: string[]; is_public: boolean; require_pkce: boolean
  skip_consent: boolean; allow_http_redirects: boolean; access_token_ttl_s: number; refresh_token_ttl_s: number
  created_at: string; updated_at: string
}

const made = (id: string, name: string, extra: Partial<Client> = {}): Client => ({
  id, name, redirect_uris: ['https://wiki.example.com/cb'], post_logout_redirect_uris: [], is_public: false, require_pkce: false,
  skip_consent: false, allow_http_redirects: false, access_token_ttl_s: 3600, refresh_token_ttl_s: 2592000,
  created_at: '2026-03-18T18:02:00Z', updated_at: '2026-03-18T18:02:00Z', ...extra,
})

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const refuse = (status: number, code: string, details?: unknown, message = code) => json(status, { error: { code, message, details } })

let calls: { key: string; body: unknown }[]
let clients: Client[]
let secrets: { id: string; prefix: string; created_at: string; last_used_at: string | null }[]
let providerOn: boolean
let createRefusal: Response | undefined

beforeEach(() => {
  localStorage.clear()
  providerOn = true
  createRefusal = undefined
  calls = []
  clients = [
    made('c-wiki', 'Wiki'),
    made('c-phone', 'Phone app', { is_public: true, require_pkce: true }),
  ]
  secrets = [{ id: 's1', prefix: 'abcd', created_at: '2026-03-18T18:02:00Z', last_used_at: null }]
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ key: `${method} ${path}`, body })
    if (path === '/api/v1/auth/me') return json(200, { id: 'u-ada', username: 'ada', display_name: 'Ada', is_admin: true, disabled: false, created_at: '', updated_at: '' })
    if (path === '/api/v1/server') return json(200, { name: '', version: 'dev', spec_version: '1', signin: { methods: ['passkey', 'password'], artwork: 'forest' }, oidc_provider: providerOn })
    if (path === '/api/v1/admin/users') return json(200, { items: [{ id: 'u-linus', username: 'linus', display_name: 'Linus', is_admin: false, disabled: false, created_at: '', updated_at: '' }], next_cursor: null })
    if (path === '/.well-known/openid-configuration') return json(200, { issuer: 'https://kownip.example.com' })
    if (path === '/api/v1/admin/oidc/keys/rotate') return json(200, { kid: 'k2' })
    if (path === '/api/v1/admin/oidc/clients' && method === 'GET') return json(200, { items: clients })
    if (path === '/api/v1/admin/oidc/clients' && method === 'POST') {
      if (createRefusal) return createRefusal
      const c = made('c-new', body.name, body)
      clients = [...clients, c]
      return json(201, { client: c, secret: body.is_public ? null : 'sekret-value-1' })
    }
    const preview = path.match(/^\/api\/v1\/admin\/oidc\/clients\/([^/]+)\/preview\/([^/]+)$/)
    if (preview) return json(200, { allowed: true, id_token: { sub: 'u-linus', name: 'Linus' }, userinfo: { email: 'linus@example.com' }, access_token: { aud: preview[1] } })
    const secretOne = path.match(/^\/api\/v1\/admin\/oidc\/clients\/([^/]+)\/secrets\/([^/]+)$/)
    if (secretOne && method === 'DELETE') { secrets = secrets.filter((s) => s.id !== secretOne[2]); return json(204) }
    if (path.endsWith('/secrets') && method === 'GET') return json(200, { items: secrets })
    if (path.endsWith('/secrets') && method === 'POST') {
      const s = { id: 's2', prefix: 'wxyz', created_at: '2026-03-19T00:00:00Z', last_used_at: null }
      secrets = [...secrets, s]
      return json(201, { ...s, secret: 'second-secret-2' })
    }
    const one = path.match(/^\/api\/v1\/admin\/oidc\/clients\/([^/]+)$/)
    if (one) {
      const c = clients.find((x) => x.id === one[1])
      if (!c) return refuse(404, 'not_found')
      if (method === 'PUT') { const next = { ...c, ...body }; clients = clients.map((x) => (x.id === c.id ? next : x)); return json(200, next) }
      if (method === 'DELETE') { clients = clients.filter((x) => x.id !== c.id); return json(204) }
      return json(200, c)
    }
    return json(404, {})
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function renderApps() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath('/security/apps')]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const toolbar = () => screen.getByRole('toolbar', { name: 'App actions' })
const table = () => screen.getByRole('table', { name: 'Apps' })
/** The submit button is in the drawer's footer, outside the form it sends. */
const submitOf = (form: HTMLElement) => document.querySelector<HTMLElement>(`button[type="submit"][form="${form.id}"]`)!
const rowOf = (name: string) => within(table()).getByText(name).closest('tr')!
const sent = (key: string) => calls.filter((c) => c.key === key)

async function openAdd() {
  renderApps()
  await screen.findByText('Wiki')
  fireEvent.click(within(toolbar()).getByRole('button', { name: 'Add app' }))
  return screen.findByRole('form', { name: 'Add app' })
}

test('shows the refusal of a field beside the field it names', async () => {
  createRefusal = refuse(400, 'invalid_client_field', { field: 'redirect_uris' }, 'redirect_uris: http needs allow_http_redirects')
  const form = await openAdd()
  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Bad' } })
  fireEvent.change(within(form).getByLabelText('Redirect addresses'), { target: { value: 'http://x.example.com/cb' } })
  fireEvent.click(submitOf(form))
  const text = await within(form).findByText('redirect_uris: http needs allow_http_redirects')
  expect(text.closest('.field')!.querySelector('textarea')).toBe(within(form).getByLabelText('Redirect addresses'))
  expect(within(form).getByLabelText('Redirect addresses').getAttribute('aria-invalid')).toBe('true')
})

async function openEdit(name = 'Wiki') {
  renderApps()
  await screen.findByText(name)
  fireEvent.click(within(rowOf(name)).getByText(name))
  return screen.findByRole('form', { name: `Edit ${name}` })
}

test('edits an app and sends every field in a PUT', async () => {
  const form = await openEdit()
  fireEvent.change(within(form).getByLabelText('Name'), { target: { value: 'Wiki 2' } })
  fireEvent.click(within(form).getByRole('switch', { name: 'Skip the consent screen' }))
  fireEvent.click(submitOf(form))
  await waitFor(() => expect(sent('PUT /api/v1/admin/oidc/clients/c-wiki')).toHaveLength(1))
  expect(sent('PUT /api/v1/admin/oidc/clients/c-wiki')[0]!.body).toEqual({
    name: 'Wiki 2', redirect_uris: ['https://wiki.example.com/cb'], post_logout_redirect_uris: [], is_public: false, require_pkce: false,
    skip_consent: true, allow_http_redirects: false, access_token_ttl_s: 3600, refresh_token_ttl_s: 2592000,
  })
})

test('deletes an app after a confirm', async () => {
  await openEdit()
  fireEvent.click(screen.getByRole('button', { name: 'Delete Wiki' }))
  const dialog = await screen.findByRole('alertdialog')
  expect(dialog.textContent).toContain('signs everyone out')
  expect(sent('DELETE /api/v1/admin/oidc/clients/c-wiki')).toHaveLength(0)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(sent('DELETE /api/v1/admin/oidc/clients/c-wiki')).toHaveLength(1))
})

test('says plainly when an app has too many secrets', async () => {
  await openEdit()
  const original = globalThis.fetch
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) =>
    String(url).endsWith('/secrets') && init?.method === 'POST' ? refuse(409, 'too_many_secrets') : original(url, init)))
  const section = await screen.findByRole('region', { name: 'Secrets' })
  fireEvent.click(await within(section).findByRole('button', { name: 'Add a secret' }))
  expect((await within(section).findByRole('alert')).textContent).toContain('most secrets it can have')
})

test('previews the claims of a person and shows the setup values', async () => {
  await openEdit()
  const section = await screen.findByRole('region', { name: 'Claims preview' })
  const picker = await within(section).findByLabelText('Person')
  await within(section).findByRole('option', { name: /Linus/ })
  fireEvent.change(picker, { target: { value: 'u-linus' } })
  expect(await within(section).findByText('Allowed to sign in')).toBeTruthy()
  expect(within(section).getByText('linus@example.com')).toBeTruthy()

  const setup = screen.getByRole('region', { name: 'Setup help' })
  expect(await within(setup).findByText('https://kownip.example.com/.well-known/openid-configuration')).toBeTruthy()
  expect(within(setup).getByText('c-wiki')).toBeTruthy()
  expect(within(setup).getByRole('button', { name: 'Copy discovery url' })).toBeTruthy()
})

/* Changes that need a recent sign-in: adding or replacing an app, adding a secret. */


