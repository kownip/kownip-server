// Discover: the rows moss made, what a title of each kind opens, and what the page says while there are none.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider, type DiscoverAnswer, type SearchHit } from '@kow/shared'
import { acquisitionClient } from '../testAcquisition'
import { waiting } from '../queries/discover'
import { DiscoverPage } from './DiscoverPage'

beforeEach(() => { vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const hit = (id: string, title: string, extra: Partial<SearchHit> = {}): SearchHit =>
  ({ kind: 'series', id, title, subtitle: '2024 · Not in your libraries', year: 2024, tier: 'other', matched: 'title', discovery: true, ...extra })
const held = hit('t1', 'Foundation', { discovery: undefined, library_id: 'tv', library_name: 'TV' })

const PAGE: DiscoverAnswer = {
  status: 'ready', built_at: '2027-01-01T00:00:00Z',
  rows: [
    { id: 'mystery-series', kind: 'taste', title: 'Mystery series', because: ['Silo', 'Severance', 'Lost'], items: [{ ...hit('d1', 'Dark Matter'), match: { percent: 87, because: ['Silo', 'Severance'] } }, held] },
    { id: 'netflix', kind: 'service', title: 'Popular on Netflix', because: [], items: [hit('d2', 'Night Train', { kind: 'movie' })] },
  ],
}

function mount(answer: DiscoverAnswer) {
  vi.stubGlobal('fetch', vi.fn((input: RequestInfo | URL) => {
    const url = input instanceof Request ? input.url : String(input)
    if (url.includes('/api/v1/discover')) return Promise.resolve(Response.json(answer))
    if (url.includes('/api/v1/auth/me')) return Promise.resolve(Response.json({ id: 'u1', username: 'ann', display_name: 'Ann', is_admin: false }))
    if (url.includes('/api/v1/requests?') || url.endsWith('/api/v1/requests')) return Promise.resolve(Response.json({ items: [], others: [{ metadata_id: 'd2' }], next_cursor: null }))
    return Promise.resolve(Response.json({ error: { code: 'not_found', message: '' } }, { status: 404 }))
  }))
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } })
  render(
    <QueryClientProvider client={client}><AuthProvider><ToastProvider>
      <MemoryRouter initialEntries={['/discover']}><DiscoverPage /></MemoryRouter>
    </ToastProvider></AuthProvider></QueryClientProvider>,
  )
}

test('each row has its name, what led to it, and its titles', async () => {
  mount(PAGE)
  const row = await screen.findByRole('region', { name: 'Mystery series' })
  expect(within(row).getByText('Because you watched Silo, Severance, and Lost')).toBeInTheDocument()
  expect(within(row).getByRole('button', { name: /Dark Matter/ })).not.toHaveTextContent('Not in')
  // A title of a library opens its page.
  expect(within(row).getByRole('link', { name: /Foundation/ })).toHaveAttribute('href', '/title/t1')
  const service = screen.getByRole('region', { name: 'Popular on Netflix' })
  expect(within(service).queryByText(/Because/)).toBeNull()
  // Somebody asked for it already.
  expect(await within(service).findByText('2024 · Requested')).toBeInTheDocument()
  expect(screen.getByText(/JustWatch/)).toBeInTheDocument()
})

test('a title that no library holds opens its request card', async () => {
  mount(PAGE)
  fireEvent.click(await screen.findByRole('button', { name: /Dark Matter/ }))
  expect(await screen.findByRole('dialog')).toHaveTextContent('Dark Matter')
})

test('the card says how close the title is to what the person watches, and the posters do not', async () => {
  mount(PAGE)
  const poster = await screen.findByRole('button', { name: /Dark Matter/ })
  expect(poster).not.toHaveTextContent('match')
  fireEvent.click(poster)
  const card = await screen.findByRole('dialog')
  expect(within(card).getByText('87% match')).toBeInTheDocument()
  expect(within(card).getByText('Because you watched Silo and Severance')).toBeInTheDocument()
  cleanup()
  // A title that is close to nothing they watch has no number.
  mount(PAGE)
  fireEvent.click(await screen.findByRole('button', { name: /Night Train/ }))
  expect(await screen.findByRole('dialog')).not.toHaveTextContent(/match|Because/)
})

test('without rows the page says why', async () => {
  mount({ status: 'building', built_at: null, rows: [] })
  expect(await screen.findByRole('status')).toHaveTextContent('Looking for titles you may like…')
  cleanup()
  mount({ status: 'ready', built_at: '2027-01-01T00:00:00Z', rows: [] })
  expect(await screen.findByText(/Watch a few films or series/)).toBeInTheDocument()
  cleanup()
  mount({ status: 'failed', built_at: null, rows: [] })
  expect(await screen.findByText(/could not make your suggestions/)).toBeInTheDocument()
  expect(screen.queryByText(/JustWatch/)).toBeNull()
})

test('it asks again only while there is nothing to show', () => {
  expect(waiting({ ...PAGE, status: 'building' })).toBe(false)
  expect(waiting({ ...PAGE, status: 'building', rows: [] })).toBe(true)
  expect(waiting({ ...PAGE, rows: [] })).toBe(false)
})
