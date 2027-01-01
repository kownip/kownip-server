import { useState } from 'react'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ToastProvider } from '@kow/shared'
import { Passkeys } from './Passkeys'

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const err = (status: number, code: string, message = code) => json(status, { error: { code, message } })
const key = (id: string, name: string, last: string | null = null) => ({ id, name, created_at: '2026-03-02T10:00:00Z', last_used_at: last, backup_eligible: true, backup_state: false })

let routes: Record<string, (body: unknown) => Response>
let calls: { key: string; body: unknown }[]
let hasPassword = true

function mock(passkeys = true) {
  calls = []
  routes = {
    'GET /api/v1/server': () => json(200, { name: '', version: 'dev', spec_version: '1', signin: { methods: passkeys ? ['passkey', 'password'] : ['password'], artwork: 'forest' }, oidc_provider: false }),
    'GET /api/v1/me/passkeys': () => json(200, { items: [key('p1', 'Work laptop', '2026-03-05T10:00:00Z'), key('p2', 'Phone')], has_password: hasPassword }),
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const k = `${init?.method ?? 'GET'} ${url}`
    const body = init?.body ? JSON.parse(String(init.body)) : undefined
    calls.push({ key: k, body })
    return routes[k]?.(body) ?? err(404, 'not_found')
  }))
}

function view() {
  const onGone = vi.fn()
  function Host() {
    const [has, setHas] = useState(true)
    return (
      <>
        <Passkeys hasPassword={has} onHasPassword={(v) => { setHas(v); if (!v) onGone() }} />
        {has && <button type="button">Change Password</button>}
      </>
    )
  }
  const out = render(
    <QueryClientProvider client={new QueryClient()}>
      <ToastProvider><Host /></ToastProvider>
    </QueryClientProvider>,
  )
  return { ...out, onGone }
}

const create = vi.fn()
const get = vi.fn()
beforeEach(() => {
  hasPassword = true
  mock()
  vi.stubGlobal('PublicKeyCredential', function () {})
  create.mockReset().mockResolvedValue({ toJSON: () => ({ id: 'new-cred' }) })
  get.mockReset().mockResolvedValue({ toJSON: () => ({ id: 'p1-cred' }) })
  vi.stubGlobal('navigator', { credentials: { create, get } })
  routes['POST /api/v1/auth/passkeys/register/start'] = () => json(200, { ceremony_id: 'c1', options: { publicKey: { challenge: 'AQI', user: { id: 'AQ' } } } })
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('renames inline, and shows the server message for a bad name', async () => {
  routes['PATCH /api/v1/me/passkeys/p2'] = (body) => {
    const name = (body as { name: string }).name
    return name.length > 5 ? err(400, 'invalid_passkey_name', 'The passkey name must be 1 to 64 characters.') : json(200, key('p2', name))
  }
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Rename Phone' }))
  const field = screen.getByLabelText('Passkey Name')
  fireEvent.change(field, { target: { value: 'Too long name' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('The passkey name must be 1 to 64 characters.')
  fireEvent.change(screen.getByLabelText('Passkey Name'), { target: { value: 'Cell' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('Cell')).toBeInTheDocument()
  expect(screen.queryByLabelText('Passkey Name')).toBeNull()
})

test('the last way to sign in cannot be removed: the row stays and the reason shows', async () => {
  routes['DELETE /api/v1/me/passkeys/p2'] = () => err(409, 'last_sign_in_method')
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Remove Phone' }))
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove' }))
  expect(await screen.findByRole('alert')).toHaveTextContent("You can't remove your last way to sign in. Add another passkey, or sign in once with the one you keep, then try again.")
  expect(screen.getByText('Phone')).toBeInTheDocument()
})

test('Stop using a password warns, then removes it', async () => {
  routes['DELETE /api/v1/auth/password'] = () => json(204)
  const { onGone } = view()
  fireEvent.click(await screen.findByRole('button', { name: 'Stop Using a Password' }))
  const dialog = await screen.findByRole('alertdialog')
  expect(dialog).toHaveTextContent('You will sign in only with passkeys.')
  fireEvent.click(within(dialog).getByRole('button', { name: 'Remove Password' }))
  await waitFor(() => expect(onGone).toHaveBeenCalled())
})

test('a password that is the only way in that works stays, and it says to use the passkey once', async () => {
  routes['DELETE /api/v1/auth/password'] = () => err(409, 'last_sign_in_method')
  const { onGone } = view()
  fireEvent.click(await screen.findByRole('button', { name: 'Stop Using a Password' }))
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove Password' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Sign in with your passkey once first, so kownip knows that it works.')
  expect(onGone).not.toHaveBeenCalled()
})

describe('a session whose sign-in is too old', () => {
  const START = 'POST /api/v1/auth/passkeys/register/start'
  const REAUTH = 'POST /api/v1/auth/reauthenticate'
  let starts = 0
  beforeEach(() => {
    starts = 0
    // The first start is refused; once confirmed, moss lets the registration through.
    routes[START] = () => (++starts === 1
      ? err(403, 'recent_sign_in_required')
      : json(200, { ceremony_id: 'c2', options: { publicKey: { challenge: 'AQI', user: { id: 'AQ' } } } }))
    routes['POST /api/v1/auth/passkeys/register/finish'] = (body) => json(201, key('p3', (body as { name: string }).name))
    routes['POST /api/v1/auth/passkey/start'] = () => json(200, { ceremony_id: 's1', options: { publicKey: { challenge: 'AQI' } } })
  })

  const askToAdd = async (name = 'Tablet') => {
    fireEvent.change(await screen.findByLabelText('Name (optional)'), { target: { value: name } })
    fireEvent.click(screen.getByRole('button', { name: 'Add a Passkey' }))
    return screen.findByRole('dialog', { name: "Confirm It's You" })
  }

  const confirmed = async (dialog: HTMLElement) => {
    const add = await within(dialog).findByRole('button', { name: 'Add Passkey' })
    expect(within(dialog).getByRole('status')).toHaveTextContent('Confirmed. Add the passkey now.')
    return add
  }

  test('a correct password confirms, then the Add passkey tap adds it with the typed name', async () => {
    routes[REAUTH] = () => json(204)
    view()
    const dialog = await askToAdd()
    fireEvent.change(within(dialog).getByLabelText('Password'), { target: { value: 'secret' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Confirm' }))
    const add = await confirmed(dialog)
    // Nothing starts by itself: the registration waits for the tap, which Safari needs to open its prompt.
    expect(starts).toBe(1)
    expect(create).not.toHaveBeenCalled()
    fireEvent.click(add)
    expect(await screen.findByText('Tablet')).toBeInTheDocument()
    expect(screen.queryByRole('dialog', { name: "Confirm It's You" })).toBeNull()
    expect(calls.find((c) => c.key === REAUTH)?.body).toEqual({ password: 'secret' })
    expect(calls.map((c) => c.key).filter((k) => k.startsWith('POST'))).toEqual([
      START, REAUTH, START, 'POST /api/v1/auth/passkeys/register/finish',
    ])
    expect(await screen.findByText('Passkey added')).toBeInTheDocument()
  })

  test('Cancel after confirming closes the dialog and changes nothing', async () => {
    routes[REAUTH] = () => json(204)
    view()
    const dialog = await askToAdd()
    fireEvent.change(within(dialog).getByLabelText('Password'), { target: { value: 'secret' } })
    fireEvent.click(within(dialog).getByRole('button', { name: 'Confirm' }))
    await confirmed(dialog)
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(screen.queryByRole('dialog', { name: "Confirm It's You" })).toBeNull())
    expect(screen.queryByRole('alert')).toBeNull()
    expect(screen.getByLabelText('Name (optional)')).toHaveValue('Tablet')
    expect(screen.queryByText('Passkey added')).toBeNull()
    expect(starts).toBe(1)
    expect(create).not.toHaveBeenCalled()
  })
})
