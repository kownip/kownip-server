import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ToastProvider } from '@kow/shared'
import { RestartPrompt } from './RestartPrompt'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

const row = (key: string, restart: boolean) => ({
  key, name: key.toLowerCase(), label: key, page: 'server', type: 'string', value: 'x', source: 'default', advanced: false,
  writable: true, restart_required: restart, description: 'A setting.',
})

interface Server { waiting: string[]; canRestart: boolean; started: string; posts: number; down: number }

/** A moss whose restart takes `down` failed checks, then starts again with a new `started_at`. */
function mount(server: Server) {
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]
    if (path === '/api/v1/admin/config') {
      return json({ items: ['KOWNIP_A', 'KOWNIP_B'].map((key) => row(key, server.waiting.includes(key))), can_restart: server.canRestart })
    }
    if (path === '/api/v1/admin/server/restart' && init?.method === 'POST') {
      server.posts += 1
      return json({}, 202)
    }
    if (path === '/api/v1/admin/dashboard') {
      if (server.posts > 0 && server.down > 0) { server.down -= 1; throw new TypeError('network error') }
      if (server.posts > 0) { server.started = 'after'; server.waiting = [] }
      return json({ server: { name: 'k', version: 'dev', spec_version: '1', uptime_s: 1, started_at: server.started } })
    }
    return json({ error: { code: 'not_found', message: 'x' } }, 404)
  }))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ToastProvider><RestartPrompt /></ToastProvider>
    </QueryClientProvider>,
  )
}

const server = (over: Partial<Server> = {}): Server => ({ waiting: ['KOWNIP_A'], canRestart: true, started: 'before', posts: 0, down: 1, ...over })

test('shows nothing while no setting needs a restart', async () => {
  const s = server({ waiting: [] })
  mount(s)
  await waitFor(() => expect(fetch).toHaveBeenCalled())
  expect(screen.queryByText(/restart to apply/)).toBeNull()
})

test('asks to restart, and Later hides it until another setting needs one', async () => {
  const s = server()
  mount(s)
  expect(await screen.findByText('1 setting needs a restart to apply.')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Later' }))
  expect(screen.queryByText(/restart to apply/)).toBeNull()
  expect(s.posts).toBe(0)
})

test('Restart now restarts, waits for the new process, then clears the prompt', async () => {
  const s = server()
  mount(s)
  fireEvent.click(await screen.findByRole('button', { name: 'Restart Now' }))
  expect(await screen.findByText('Restarting the server…')).toBeTruthy()
  expect(await screen.findByText('The server restarted', undefined, { timeout: 8000 })).toBeTruthy()
  expect(s.posts).toBe(1)
  await waitFor(() => expect(screen.queryByText(/restart to apply/)).toBeNull())
}, 12_000)

test('a server that cannot restart itself only says what to do', async () => {
  mount(server({ canRestart: false, waiting: ['KOWNIP_A', 'KOWNIP_B'] }))
  expect(await screen.findByText('2 settings need a restart to apply. Restart kownip yourself.')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Restart Now' })).toBeNull()
})
