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
      <AuthProvider><ToastProvider><MemoryRouter><RequestsPanel states={['wanted']} label="In Progress" /></MemoryRouter></ToastProvider></AuthProvider>
    </QueryClientProvider>,
  )
  const table = await screen.findByRole('table', { name: 'In Progress' })
  expect(await within(table).findByRole('cell', { name: 'Season 3' })).toBeInTheDocument()
  expect(within(table).getByRole('columnheader', { name: /Asked for/ })).toBeInTheDocument()
  expect(within(table).queryByText(/season 3/)).not.toBeInTheDocument()
})

test('the episodes are short under their heading with the full text as a tip, and Last Result shows only when a request has one', async () => {
  const show = (items: object[]) => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => new Response(JSON.stringify(
      url.startsWith('/api/v1/requests') ? { items, next_cursor: null, total: items.length } : url.startsWith('/api/v1/libraries') ? { items: [] } : {}), { status: 200 })))
    return render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <AuthProvider><ToastProvider><MemoryRouter><RequestsPanel states={['wanted']} label="In Progress" /></MemoryRouter></ToastProvider></AuthProvider>
      </QueryClientProvider>,
    )
  }
  const { unmount } = show([{ ...request, episodes_covered: 10 }])
  expect(await screen.findByRole('cell', { name: '10 of 10' })).toHaveAttribute('title', '10 of 10 episodes')
  expect(screen.queryByRole('columnheader', { name: /Last Result/ })).toBeNull()
  unmount()
  show([{ ...request, episodes_covered: 4, reason: 'No release was found' }])
  expect(await screen.findByRole('cell', { name: 'No release was found' })).toBeInTheDocument()
})
