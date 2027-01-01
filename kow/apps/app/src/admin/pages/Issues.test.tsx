import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider } from '@kow/shared'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

const issue = (id: string, status: 'open' | 'resolved', title: string) => ({
  id, status, title, code: 'internal', note: id === 'i1' ? 'It broke when I pressed play' : '',
  created_at: '2026-11-20T10:00:00Z', updated_at: '2026-11-20T10:00:00Z',
  reporter_id: 'u1', reporter_name: 'Ann', request_id: `req-${id}`, job_id: id === 'i1' ? 'job-7' : null,
  resolved_at: status === 'resolved' ? '2026-11-20T11:00:00Z' : null, resolved_by: null,
})

function fakeServer() {
  let issues = [issue('i1', 'open', 'internal on GET /api/v1/items/42'), issue('i2', 'open', 'internal on GET /api/v1/movies'), issue('i3', 'resolved', 'old one')]
  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
  return vi.fn(async (url: string, init?: RequestInit) => {
    const [path, query = ''] = url.split('?')
    const method = init?.method ?? 'GET'
    if (path === '/api/v1/auth/me') return json(200, { id: 'u-admin', username: 'root', display_name: 'Root', is_admin: true })
    if (path === '/api/v1/admin/issues/summary') return json(200, { open: issues.filter((i) => i.status === 'open').length, total: issues.length })
    if (path === '/api/v1/admin/issues') {
      const status = new URLSearchParams(query).get('status')
      return json(200, { items: issues.filter((i) => status === 'all' || i.status === status), next_cursor: null })
    }
    const one = path?.match(/^\/api\/v1\/admin\/issues\/(.+)$/)
    if (one) {
      const found = issues.find((i) => i.id === one[1])
      if (!found) return json(404, { error: { code: 'not_found', message: 'issue not found' } })
      if (method === 'PATCH') {
        found.status = JSON.parse(String(init?.body)).status
        return json(200, found)
      }
      if (method === 'DELETE') {
        issues = issues.filter((i) => i.id !== found.id)
        return new Response(null, { status: 204 })
      }
      return json(200, { ...found, report: '# kownip troubleshooting report\n\n## Sent By\n\n```text\nuser: Ann\n```\n\n## System\n\n```text\nos: mac\n```\n' })
    }
    return json(404, { error: { code: 'not_found', message: 'x' } })
  })
}

beforeEach(() => {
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

test('an issue opens with its note, report and links, and can be resolved', async () => {
  renderAt('/requests/issues')
  fireEvent.click(await screen.findByText('internal on GET /api/v1/items/42'))
  const modal = await screen.findByRole('dialog', { name: 'internal on GET /api/v1/items/42' })
  expect(await within(modal).findByText('It broke when I pressed play')).toBeInTheDocument()
  expect(within(modal).getByRole('tabpanel', { name: 'Sent By' })).toHaveTextContent('user: Ann')
  fireEvent.click(within(modal).getByRole('tab', { name: 'System' }))
  expect(within(modal).getByRole('tabpanel', { name: 'System' })).toHaveTextContent('os: mac')
  expect(within(modal).getByRole('link', { name: 'View in Logs' })).toHaveAttribute('href', '/admin/logs?request_id=req-i1')
  expect(within(modal).getByRole('link', { name: 'Open Job' })).toHaveAttribute('href', '/admin/jobs/job-7')
  fireEvent.click(within(modal).getByRole('button', { name: 'Resolve' }))
  expect(await within(modal).findByRole('button', { name: 'Reopen' })).toBeInTheDocument()
})
