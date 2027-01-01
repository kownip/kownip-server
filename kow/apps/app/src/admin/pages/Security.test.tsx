import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { ToastProvider } from '@kow/shared'
import { AdminPages } from '../AdminRoutes'
import { adminPath } from '../router'
import { emptyAnswer } from '../testEmptyAnswer'

/* The Security page: Sign-in, Apps and Access keys, one route per tab; and the Networking page. */

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const setting = (over: Record<string, unknown>) => ({
  type: 'string', source: 'default', writable: true, restart_required: false, description: 'A setting.', advanced: false, ...over,
})

let items: Record<string, unknown>[]
let patches: unknown[]
let config: () => Response
let signIn: string[]
/** The refusal of the next changes: a 409 `sign_in_lockout` with these details. */
let lockout: { key: string; fix: string } | undefined

beforeEach(() => {
  localStorage.clear()
  Element.prototype.scrollIntoView = vi.fn()
  patches = []
  signIn = ['password', 'passkey']
  lockout = undefined
  items = [
    setting({ key: 'KOWNIP_SERVER_PUBLIC_URL', value: '' }),
    setting({ key: 'KOWNIP_ACCOUNTS_SIGNIN_METHODS', type: 'enum', value: 'both', options: ['both', 'password', 'passkey'] }),
    setting({ key: 'KOWNIP_SIGNIN_ARTWORK', type: 'enum', value: 'forest', options: ['forest', 'posters'] }),
    setting({ key: 'KOWNIP_SERVER_NAME', value: 'Den' }),
  ]
  config = () => json({ items })
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    const path = url.split('?')[0]!
    if (path === '/api/v1/admin/config') {
      if (init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body)) as Record<string, unknown>
        patches.push(body)
        if (lockout) return json({ error: { code: 'sign_in_lockout', message: 'not for people', details: lockout } }, 409)
        items = items.map((s) => (String(s.key) in body ? { ...s, value: body[String(s.key)], source: 'stored' } : s))
      }
      return config()
    }
    if (path === '/api/v1/server') return json({ name: 'Den', version: 'dev', spec_version: '1', signin: { methods: signIn }, oidc_provider: true, acquisition: true })
    return json(emptyAnswer(url))
  }))
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

/** Renders the portal at `path`; `at.where` follows the address. */
function mount(path: string) {
  const at = { where: '' }
  function Where() {
    const l = useLocation()
    at.where = `${l.pathname}${l.search}`
    return null
  }
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ToastProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}>
          <Routes>
            <Route path="admin/*" element={<><AdminPages /><Where /></>} />
          </Routes>
        </MemoryRouter>
      </ToastProvider>
    </QueryClientProvider>,
  )
  return at
}

const tabs = () => screen.getByRole('tablist', { name: 'Security areas' })

test('Security has the Sign-in, Apps and Access keys tabs, and Sign-in holds the sign-in rows and the status', async () => {
  mount('/security/signin')
  expect(screen.getByRole('heading', { level: 1, name: 'Security' })).toBeInTheDocument()
  await screen.findByRole('radiogroup', { name: 'Sign-in Artwork' })
  expect(within(tabs()).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Sign-in', 'Apps', 'Access Keys'])
  expect(within(tabs()).getByRole('tab', { name: 'Sign-in' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('list', { name: 'Sign-in Methods' })).toBeInTheDocument()
  expect(screen.getByRole('heading', { name: 'Sign-in Providers' })).toBeInTheDocument()
  // The status's link to the apps opens the Apps tab.
  expect(within(screen.getByRole('list', { name: 'Sign-in Methods' })).getByRole('link', { name: 'Apps' })).toHaveAttribute('href', adminPath('/security/apps'))
  // A server setting of another page is not here.
  expect(screen.queryByText('Server Name')).toBeNull()
  expect(screen.queryByRole('textbox', { name: 'Public URL' })).toBeNull()
})

const toggle = (name: string) => screen.findByRole('switch', { name })

test('Passkeys and Passwords are switches that write the one setting, and the last one on cannot be turned off', async () => {
  mount('/security/signin')
  await waitFor(async () => expect(await toggle('Passwords')).toBeEnabled())
  expect(await toggle('Passkeys')).toHaveAttribute('aria-checked', 'true')
  expect(await toggle('Passkeys')).toHaveTextContent('On')
  fireEvent.click(await toggle('Passkeys'))
  await waitFor(() => expect(patches).toEqual([{ KOWNIP_ACCOUNTS_SIGNIN_METHODS: 'password' }]))
  await waitFor(async () => expect(await toggle('Passkeys')).toBeEnabled())
  expect(await toggle('Passkeys')).toHaveAttribute('aria-checked', 'false')
  expect(await toggle('Passwords')).toBeDisabled()
  fireEvent.click(await toggle('Passkeys'))
  await waitFor(() => expect(patches).toHaveLength(2))
  expect(patches[1]).toEqual({ KOWNIP_ACCOUNTS_SIGNIN_METHODS: 'both' })
  await waitFor(async () => expect(await toggle('Passwords')).toBeEnabled())
  fireEvent.click(await toggle('Passwords'))
  await waitFor(() => expect(patches[2]).toEqual({ KOWNIP_ACCOUNTS_SIGNIN_METHODS: 'passkey' }))
  await waitFor(async () => expect(await toggle('Passwords')).toBeEnabled())
  expect(await toggle('Passkeys')).toBeDisabled()
})

test('passkeys that cannot work yet say so, and passwords then stay on', async () => {
  signIn = ['password']
  mount('/security/signin')
  expect(await screen.findByText('Needs a Public URL')).toBeInTheDocument()
  expect(await toggle('Passkeys')).toHaveAttribute('aria-checked', 'true')
  expect(await toggle('Passwords')).toBeDisabled()
  const row = (await toggle('Passkeys')).closest('li')!
  expect(within(row).getByRole('link', { name: 'public URL' })).toHaveAttribute('href', adminPath('/networking?setting=admin.settings.server.public_url'))
})

test.each([
  ['Passkeys', 'set_password', 'First set a password for yourself in Users. Without passkeys you could not sign in.'],
  ['Passwords', 'add_passkey', 'Add a passkey first. Without passwords you could not sign in.'],
  ['Passwords', 'use_passkey', 'Sign out and sign in with your passkey first, so kownip knows that it works.'],
  ['Passkeys', 'give_admin_a_way_in', 'No admin could sign in after this change. First set a password for another admin in Users.'],
])('turning %s off when that locks the admin out (%s) says what to do, and the switch stays on', async (name, fix, text) => {
  lockout = { key: 'KOWNIP_ACCOUNTS_SIGNIN_METHODS', fix }
  mount('/security/signin')
  await waitFor(async () => expect(await toggle(name)).toBeEnabled())
  fireEvent.click(await toggle(name))
  expect(await screen.findByText(text)).toBeInTheDocument()
  expect((await toggle(name)).closest('li')).toHaveTextContent(text)
  expect(await toggle(name)).toHaveAttribute('aria-checked', 'true')
})

test.each([
  ['set_password', 'First set a password for yourself in Users. Your passkeys do not work with this public URL, so you could not sign in.'],
  ['turn_on_passwords', 'Turn passwords on first. Your passkeys do not work with this public URL, so you could not sign in.'],
])('a public URL that strands the passkeys (%s) says what to do', async (fix, text) => {
  lockout = { key: 'KOWNIP_SERVER_PUBLIC_URL', fix }
  mount('/networking')
  const field = await screen.findByRole('textbox', { name: 'Public URL' })
  fireEvent.change(field, { target: { value: 'https://other.example.com' } })
  fireEvent.blur(field)
  expect(await screen.findByText(text)).toBeInTheDocument()
})

test('the Networking page holds the public URL, HTTPS and the proxies, and Settings no longer does', async () => {
  items.push(
    setting({ key: 'KOWNIP_SERVER_TLS', type: 'enum', options: ['false', 'true'], value: 'false' }),
    setting({ key: 'KOWNIP_SERVER_TRUSTED_PROXIES', value: '127.0.0.0/8' }),
  )
  mount('/networking')
  const field = await screen.findByRole('textbox', { name: 'Public URL' })
  expect(screen.getByRole('heading', { level: 1, name: 'Networking' })).toBeInTheDocument()
  expect(screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent)).toEqual(['Public Address', 'HTTPS', 'Proxy'])
  fireEvent.change(field, { target: { value: 'https://media.example.com' } })
  fireEvent.blur(field)
  await waitFor(() => expect(patches).toEqual([{ KOWNIP_SERVER_PUBLIC_URL: 'https://media.example.com' }]))
  cleanup()
  mount('/settings')
  expect(await screen.findByText('Server Name')).toBeInTheDocument()
  expect(screen.queryByRole('heading', { name: 'HTTPS' })).toBeNull()
  expect(screen.queryByRole('heading', { name: 'Proxy' })).toBeNull()
})

test('choosing a tab opens its route', async () => {
  const at = mount('/security/signin')
  await screen.findByRole('switch', { name: 'Passkeys' })
  fireEvent.click(within(tabs()).getByRole('tab', { name: 'Access Keys' }))
  await waitFor(() => expect(at.where).toBe(adminPath('/security/keys')))
  expect(await screen.findByRole('toolbar', { name: 'Access Key Actions' })).toBeInTheDocument()
  fireEvent.click(within(tabs()).getByRole('tab', { name: 'Apps' }))
  await waitFor(() => expect(at.where).toBe(adminPath('/security/apps')))
  expect(await screen.findByRole('toolbar', { name: 'App Actions' })).toBeInTheDocument()
})

test('the Apps and Access keys tabs do not wait for the settings list', async () => {
  config = () => json({ error: { code: 'internal', message: 'down' } }, 500)
  mount('/security/apps')
  expect(await screen.findByRole('toolbar', { name: 'App Actions' })).toBeInTheDocument()
  expect(within(tabs()).getByRole('tab', { name: 'Apps' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.queryByText("Couldn't load the settings")).toBeNull()
})

test('Settings has no Sign-in tab', async () => {
  mount('/settings')
  const strip = await screen.findByRole('tablist', { name: 'Settings areas' })
  expect(within(strip).getByRole('tab', { name: 'General' })).toBeInTheDocument()
  expect(within(strip).queryByRole('tab', { name: 'Sign-in' })).toBeNull()
  expect(screen.queryByRole('textbox', { name: 'Public URL' })).toBeNull()
})

test('a link from search to the public URL opens the Networking page and points at the row', async () => {
  const at = mount('/settings?setting=admin.settings.server.public_url')
  expect(await screen.findByRole('dialog', { name: 'Setting: Public URL' })).toBeInTheDocument()
  expect(at.where).toBe(adminPath('/networking?setting=admin.settings.server.public_url'))
  expect(document.querySelector('[data-setting="KOWNIP_SERVER_PUBLIC_URL"][data-spot-target]')).toBeTruthy()
})
