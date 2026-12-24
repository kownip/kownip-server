import { cleanup, render, screen, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { afterEach, expect, test, vi } from 'vitest'
import { RequestsPanel } from './RequestsPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const T = '2026-12-01T10:00:00Z'
const request = {
  id: 'r1', kind: 'episode', title: 'A Series With a Title That Is Much Too Long for Its Column', year: 2021, metadata_id: '1', season: 3, episodes: [],
  library_id: 'l1', state: 'wanted', requested_by: 'Ada', created_at: T, updated_at: T, reason: null, episodes_total: 10,
}

test('the season has its own column, so a long title cannot hide it', async () => {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => new Response(JSON.stringify(
    url.startsWith('/api/v1/requests') ? { items: [request], next_cursor: null, total: 1 } : url.startsWith('/api/v1/libraries') ? { items: [] } : {}), { status: 200 })))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider><ToastProvider><MemoryRouter><RequestsPanel states={['wanted']} label="In progress" /></MemoryRouter></ToastProvider></AuthProvider>
    </QueryClientProvider>,
  )
  const table = await screen.findByRole('table', { name: 'In progress' })
  expect(await within(table).findByRole('cell', { name: 'Season 3' })).toBeInTheDocument()
  expect(within(table).getByRole('columnheader', { name: /Asked for/ })).toBeInTheDocument()
  expect(within(table).queryByText(/season 3/)).not.toBeInTheDocument()
})
