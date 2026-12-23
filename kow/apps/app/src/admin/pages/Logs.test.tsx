import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

const calls: string[] = []

function fakeServer() {
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  return vi.fn(async (url: string) => {
    calls.push(url)
    const path = url.split('?')[0]
    if (path === '/api/v1/auth/me') return json(200, { id: 'u', username: 'root', display_name: 'Root', is_admin: true })
    if (path === '/api/v1/admin/logs/status')
      return json(200, {
        stored: true, file: true, used_bytes: 2048, max_bytes: 268435456,
        max_age_seconds: { low: 172800, normal: 1209600, high: 7776000 }, dropped: 0, purged: 0, last_purge: null,
        debug_until: '2099-01-01T00:00:00Z',
      })
    if (path === '/api/v1/admin/logs')
      return json(200, {
        items: [{ id: 2, time: '2026-11-20T10:00:00Z', level: 'error', priority: 'high', target: 'moss::server', message: 'api: internal error', fields: { error: 'boom' }, request_id: 'req-1' }],
        next_cursor: null,
        total: 60,
      })
    if (path === '/api/v1/admin/logs/files') return json(200, { items: [{ name: 'moss.log', size: 4096, modified: '2026-11-20T10:00:00Z' }] })
    if (path === '/api/v1/admin/logs/files/moss.log') return new Response('line one\nline two\n', { status: 200 })
    return json(404, { error: { code: 'not_found', message: 'x' } })
  })
}

beforeEach(() => {
  calls.length = 0
  localStorage.clear()
  vi.stubGlobal('fetch', fakeServer())
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

function renderAt(path: string) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[adminPath(path)]}>
          <PagesMount />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

test('the Files tab lists the files and shows the end of one', async () => {
  renderAt('/logs?tab=files')
  expect(await screen.findByText('moss.log')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'View' }))
  expect(await screen.findByText(/line two/)).toBeInTheDocument()
  // The side rail has a Download page too; the file's link is the one with a file address.
  expect(screen.getAllByRole('link', { name: 'Download' }).map((l) => l.getAttribute('href'))).toContain('/api/v1/admin/logs/files/moss.log?download=1')
})

test('the log has pages: their count, a page by its number, and the size of a page', async () => {
  renderAt('/logs')
  expect(await screen.findByText('60 rows')).toBeInTheDocument()
  const pager = within(screen.getByRole('navigation', { name: 'Log pages' }))
  const asked = () => new URL(calls.filter((c) => c.startsWith('/api/v1/admin/logs?')).at(-1)!, 'http://moss').searchParams
  expect([asked().get('limit'), asked().get('offset')]).toEqual(['25', '0'])
  fireEvent.click(pager.getByRole('button', { name: 'Page 1 of 3' }))
  const field = pager.getByRole('spinbutton', { name: 'Page, 1 to 3' })
  fireEvent.change(field, { target: { value: '3' } })
  fireEvent.keyDown(field, { key: 'Enter' })
  await waitFor(() => expect(asked().get('offset')).toBe('50'))
  // Another size starts again at the newest page.
  fireEvent.click(screen.getByRole('button', { name: /per page/ }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: '50 per page' }))
  await waitFor(() => expect([asked().get('limit'), asked().get('offset')]).toEqual(['50', '0']))
  expect(await pager.findByRole('button', { name: 'Page 1 of 2' })).toBeInTheDocument()
})

test('the page of the log is in the address, and another filter starts at the newest page', async () => {
  renderAt('/logs?page=3')
  const pager = within(await screen.findByRole('navigation', { name: 'Log pages' }))
  expect(await pager.findByRole('button', { name: 'Page 3 of 3' })).toBeInTheDocument()
  const asked = () => new URL(calls.filter((c) => c.startsWith('/api/v1/admin/logs?')).at(-1)!, 'http://moss').searchParams
  expect(asked().get('offset')).toBe('50')
  fireEvent.change(screen.getByRole('textbox', { name: 'Text' }), { target: { value: 'boom' } })
  fireEvent.click(screen.getByRole('button', { name: 'Find' }))
  await waitFor(() => expect([asked().get('q'), asked().get('offset')]).toEqual(['boom', '0']))
  cleanup()
  // After the end: the last page there is.
  renderAt('/logs?page=9')
  await waitFor(() => expect(asked().get('offset')).toBe('50'))
})

test('a search in the log takes no more than moss does, and a refused id is said in words with no Retry', async () => {
  renderAt(`/logs?q=${'x'.repeat(300)}`)
  await screen.findByText('60 rows · filtered')
  expect(new URL(calls.filter((c) => c.startsWith('/api/v1/admin/logs?')).at(-1)!, 'http://moss').searchParams.get('q')).toHaveLength(200)
  expect(screen.getByRole('textbox', { name: 'Text' })).toHaveAttribute('maxlength', '200')
  cleanup()
  const answer = fakeServer()
  vi.stubGlobal('fetch', vi.fn(async (url: string) => url.startsWith('/api/v1/admin/logs?')
    ? new Response(JSON.stringify({ error: { code: 'invalid_id', message: 'request_id is not a valid id' } }), { status: 400 })
    : answer(url)))
  renderAt('/logs?request_id=a%20b')
  expect(await screen.findByText(/^kownip cannot search the log for this/)).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Retry' })).not.toBeInTheDocument()
})
