import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { ToastProvider } from '@kow/shared'
import { ConnectedApps } from './ConnectedApps'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })
const app = { client_id: 'g', name: 'Grafana', scope: 'openid email', granted_at: '2026-03-02T10:00:00Z', last_used_at: '2026-03-05T10:00:00Z' }
const view = () => render(<ToastProvider><ConnectedApps /></ToastProvider>)

test('Disconnect asks first, then deletes and removes the row', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => (init?.method === 'DELETE' ? json(204) : json(200, { apps: [app] })))
  vi.stubGlobal('fetch', fetchMock)
  view()
  fireEvent.click(await screen.findByRole('button', { name: 'Disconnect Grafana' }))
  const dialog = await screen.findByRole('alertdialog')
  expect(within(dialog).getByText('Grafana can no longer sign you in. To use it again, you must give permission again.')).toBeInTheDocument()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Disconnect' }))
  await waitFor(() => expect(screen.queryByText('Grafana')).toBeNull())
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/me/oidc/apps/g', expect.objectContaining({ method: 'DELETE' }))
  expect(await screen.findByText('Grafana is disconnected.')).toBeInTheDocument()
})

test('hides the panel when the server is not an OpenID provider', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json(404, { error: { code: 'not_found', message: 'no', details: { resource: 'oidc' } } })))
  view()
  await waitFor(() => expect(fetch).toHaveBeenCalled())
  await new Promise((r) => setTimeout(r))
  expect(screen.queryByText('Connected Apps')).toBeNull()
  expect(screen.queryByRole('alert')).toBeNull()
})
