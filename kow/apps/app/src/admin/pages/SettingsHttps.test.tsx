import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { ToastProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

const setting = (over: Record<string, unknown>) => ({
  type: 'string', source: 'default', writable: true, restart_required: true, description: 'A setting.', ...over,
})
const httpsRows = (tls = 'false') => [
  setting({ key: 'KOWNIP_SERVER_NAME', value: 'kownip', restart_required: false }),
  setting({ key: 'KOWNIP_SERVER_TLS', type: 'enum', options: ['false', 'true'], value: tls, default: 'false', description: 'Serve HTTPS and HTTP/2 on a port of its own.' }),
  setting({ key: 'KOWNIP_SERVER_TLS_PORT', type: 'integer', value: 8443, default: 8443, minimum: 1, description: 'The HTTPS port.' }),
  setting({ key: 'KOWNIP_SERVER_TLS_CERT', type: 'path', value: '', description: 'The certificate file.' }),
  setting({ key: 'KOWNIP_SERVER_TLS_KEY', type: 'path', value: '', description: 'The key file.' }),
  setting({ key: 'KOWNIP_SERVER_TLS_REDIRECT', type: 'enum', options: ['false', 'true'], value: 'false', default: 'false' }),
]
const OFF = { enabled: false, port: null, certificate: null, load_error: null }

let items: Record<string, unknown>[]
let status: unknown
let patched: unknown[]
let refuse: Response | undefined

beforeEach(() => {
  localStorage.clear()
  localStorage.setItem('kow.settings.advanced', '1')
  items = httpsRows()
  status = OFF
  patched = []
  refuse = undefined
})

function mount() {
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]
    if (path === '/api/v1/admin/server/tls') return json(status)
    if (path === '/api/v1/admin/config' && init?.method === 'PATCH') {
      patched.push(JSON.parse(String(init.body)))
      return refuse ?? json({ items })
    }
    if (path === '/api/v1/admin/config') return json({ items })
    return json({ error: { code: 'not_found', message: 'x' } }, 404)
  }))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ToastProvider>
        <MemoryRouter initialEntries={[adminPath('/networking')]}><PagesMount /></MemoryRouter>
      </ToastProvider>
    </QueryClientProvider>,
  )
}

const section = async () => (await screen.findByRole('heading', { name: 'HTTPS' })).closest('section')!

test('turning HTTPS on warns first, and saves only after it is confirmed', async () => {
  mount()
  const https = await section()
  fireEvent.click(within(within(https).getByRole('radiogroup', { name: 'HTTPS' })).getByRole('radio', { name: 'On' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Turn on HTTPS?' })
  expect(dialog).toHaveTextContent(/browser does not trust the certificate/)
  expect(dialog).toHaveTextContent(/passkeys do not work/)
  expect(patched).toEqual([])
  fireEvent.click(within(dialog).getByRole('button', { name: 'Turn on HTTPS' }))
  await waitFor(() => expect(patched).toEqual([{ KOWNIP_SERVER_TLS: 'true' }]))
})

test('the same page turns the answers for searching apps off', async () => {
  items = [...httpsRows(),
    setting({ key: 'KOWNIP_LOCAL_DISCOVERY', type: 'enum', options: ['true', 'false'], value: 'true', default: 'true', restart_required: false }),
    setting({ key: 'KOWNIP_LOCAL_DISCOVERY_PORT', type: 'integer', value: 0, default: 0, minimum: 0, restart_required: false }),
  ]
  mount()
  const local = (await screen.findByRole('heading', { name: 'Local network' })).closest('section')!
  expect(within(local).getByText('Search Port')).toBeInTheDocument()
  const answers = within(local).getByRole('radiogroup', { name: 'Let Apps Find This Server on the Local Network' })
  fireEvent.click(within(answers).getByRole('radio', { name: 'Off' }))
  await waitFor(() => expect(patched).toEqual([{ KOWNIP_LOCAL_DISCOVERY: 'false' }]))
})
