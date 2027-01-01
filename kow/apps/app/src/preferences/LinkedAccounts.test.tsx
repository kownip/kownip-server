import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { ToastProvider } from '@kow/shared'
import { LinkedAccounts } from './LinkedAccounts'

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const err = (status: number, code: string, details?: unknown) => json(status, { error: { code, message: code, details } })
const link = { id: 'l1', provider_id: 'p1', provider_label: 'Pocket ID', email: 'ann@example.com', username: 'ann', created_at: '2026-11-01T00:00:00Z', last_used_at: '2026-12-01T00:00:00Z' }

let routes: Record<string, () => Response>
let calls: string[]
let assign: ReturnType<typeof vi.fn>

beforeEach(() => {
  calls = []
  routes = {
    'GET /api/v1/server': () => json(200, { signin: { methods: ['password'], providers: [{ id: 'p1', label: 'Pocket ID' }, { id: 'p2', label: 'Authelia' }] } }),
    'GET /api/v1/me/sign-in-links': () => json(200, { items: [link] }),
    'GET /api/v1/me/passkeys': () => json(200, { items: [], has_password: true }),
    'POST /api/v1/me/sign-in-links/p2/start': () => json(200, { redirect_to: 'https://auth.example/authorize?state=s' }),
    'DELETE /api/v1/me/sign-in-links/l1': () => json(204),
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const key = `${init?.method ?? 'GET'} ${url}`
    calls.push(key)
    return routes[key]?.() ?? err(404, 'not_found')
  }))
  assign = vi.fn()
  vi.stubGlobal('location', { href: 'http://kow.test/app/', origin: 'http://kow.test', pathname: '/app/', search: '', hash: '', assign })
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function Where() {
  const location = useLocation()
  return <output aria-label="address">{location.pathname + location.search}</output>
}

const view = (entry = '/preferences/security') => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <ToastProvider>
      <MemoryRouter initialEntries={[entry]}><LinkedAccounts /><Where /></MemoryRouter>
    </ToastProvider>
  </QueryClientProvider>,
)

test('a session that signed in long ago confirms it is you, then Link starts again', async () => {
  let fresh = false
  routes['POST /api/v1/me/sign-in-links/p2/start'] = () => (fresh ? json(200, { redirect_to: 'https://auth.example/authorize' }) : err(403, 'recent_sign_in_required'))
  routes['POST /api/v1/auth/reauthenticate'] = () => { fresh = true; return json(204) }
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Link Authelia Account' }))
  const dialog = await screen.findByRole('dialog', { name: "Confirm It's You" })
  fireEvent.change(within(dialog).getByLabelText('Password'), { target: { value: 'pw' } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Confirm' }))
  await waitFor(() => expect(assign).toHaveBeenCalledWith('https://auth.example/authorize'))
  expect(calls.filter((c) => c === 'POST /api/v1/me/sign-in-links/p2/start')).toHaveLength(2)
})

test('Unlink of the last way to sign in says so in plain words', async () => {
  routes['DELETE /api/v1/me/sign-in-links/l1'] = () => err(409, 'last_sign_in_method')
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Unlink Pocket ID account' }))
  const ask = (await screen.findByText('Unlink your Pocket ID account?')).closest('[role="dialog"], [role="alertdialog"]') as HTMLElement
  fireEvent.click(within(ask).getByRole('button', { name: 'Unlink' }))
  expect(await screen.findByText("You can't remove your last way to sign in. Add a passkey or link a different account first.")).toBeTruthy()
})

test('?linked= says the account is linked and leaves the address', async () => {
  view('/preferences/security?linked=p1')
  expect(await screen.findByText('Pocket ID account linked.')).toBeTruthy()
  await waitFor(() => expect(screen.getByRole('status', { name: 'address' })).toHaveTextContent(/^\/preferences\/security$/))
})

test('?link_error= shows its text', async () => {
  view('/preferences/security?link_error=link_taken')
  expect(await screen.findByText('That account is linked to a different kownip account.')).toBeTruthy()
  await waitFor(() => expect(screen.getByRole('status', { name: 'address' })).toHaveTextContent(/^\/preferences\/security$/))
})
