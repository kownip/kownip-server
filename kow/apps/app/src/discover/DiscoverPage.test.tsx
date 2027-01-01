// Discover: the rows moss made, what a title of each kind opens, and what the page says while there are none.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider, readStored, writeStored, type DiscoverAnswer, type SearchHit } from '@kow/shared'
import { acquisitionClient } from '../testAcquisition'
import { BADGE_CHOICES } from '../badges/model'
import { waiting } from '../queries/discover'
import { DiscoverPage } from './DiscoverPage'
import { DISCOVER_CHOICES, parseTopic, topicName } from './topics'

const asked: string[] = []
beforeEach(() => { asked.length = 0; vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear() })

const hit = (id: string, title: string, extra: Partial<SearchHit> = {}): SearchHit =>
  ({ kind: 'series', id, title, subtitle: '2024 · Not in your libraries', year: 2024, tier: 'other', matched: 'title', discovery: true, ...extra })
const held = hit('t1', 'Foundation', { discovery: undefined, library_id: 'tv', library_name: 'TV' })

const PAGE: DiscoverAnswer = {
  status: 'ready', built_at: '2027-01-01T00:00:00Z', languages: [], eras: [],
  rows: [
    { id: 'mystery-series', kind: 'taste', title: 'Mystery series', because: ['Silo', 'Severance', 'Lost'], best: 'd1', items: [{ ...hit('d1', 'Dark Matter'), match: { percent: 87, because: ['Silo', 'Severance'] }, showcase: { genres: ['Drama'], rating: { source: 'tmdb', value: 8.24, votes: 900 } } }, held] },
    { id: 'netflix', kind: 'service', title: 'Popular on Netflix', because: [], items: [hit('d2', 'Night Train', { kind: 'movie' })] },
  ],
}

const TOPIC: DiscoverAnswer = {
  ...PAGE, languages: [{ code: 'fr', name: 'French' }, { code: 'ko', name: 'Korean' }], eras: [{ id: 'before-1980', name: 'Before 1980' }],
  rows: ['Crime', 'Noir'].map((genre, i) => ({ id: genre, kind: 'genre' as const, title: genre, because: [], items: [hit(`g${i}`, `${genre} Film`, { kind: 'movie' })] })),
}

function mount(answer: DiscoverAnswer, at = '/discover') {
  writeStored(BADGE_CHOICES, {})
  writeStored(DISCOVER_CHOICES, {})
  vi.stubGlobal('fetch', vi.fn((input: RequestInfo | URL) => {
    const url = input instanceof Request ? input.url : String(input)
    if (url.includes('/api/v1/discover')) { asked.push(new URL(url, 'http://x').search); return Promise.resolve(Response.json(url.includes('type=') ? TOPIC : answer)) }
    if (url.includes('/api/v1/auth/me')) return Promise.resolve(Response.json({ id: 'u1', username: 'ann', display_name: 'Ann', is_admin: false }))
    if (url.includes('/api/v1/requests?') || url.endsWith('/api/v1/requests')) return Promise.resolve(Response.json({ items: [], others: [{ metadata_id: 'd2' }], next_cursor: null }))
    return Promise.resolve(Response.json({ error: { code: 'not_found', message: '' } }, { status: 404 }))
  }))
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } })
  render(
    <QueryClientProvider client={client}><AuthProvider><ToastProvider>
      <MemoryRouter initialEntries={[at]}><DiscoverPage /></MemoryRouter>
    </ToastProvider></AuthProvider></QueryClientProvider>,
  )
}

test('each row has its name, what led to it, and its titles', async () => {
  mount(PAGE)
  const row = await screen.findByRole('region', { name: 'Mystery series' })
  expect(within(row).getByText('Because you watched Silo, Severance, and Lost')).toBeInTheDocument()
  expect(within(row).getByRole('button', { name: /Dark Matter/ })).not.toHaveTextContent('Not in')
  expect(within(row).getByRole('button', { name: /Foundation, 2024, In Library/ })).toBeInTheDocument()
  // The best rated title says so, and each score shows.
  expect(within(row).getByRole('button', { name: /Dark Matter.*best rated of Mystery series.*8\.2 on TMDB/ })).toBeInTheDocument()
  const service = screen.getByRole('region', { name: 'Popular on Netflix' })
  expect(within(service).queryByText(/Because/)).toBeNull()
  // Somebody asked for it already.
  expect(await within(service).findByText('Requested')).toBeInTheDocument()
  expect(screen.getByText(/JustWatch/)).toBeInTheDocument()
})

test('a title opens its details over the page', async () => {
  mount(PAGE)
  fireEvent.click(await screen.findByRole('button', { name: /Dark Matter/ }))
  expect(await screen.findByRole('dialog')).toHaveTextContent('Dark Matter')
  cleanup()
  mount(PAGE)
  fireEvent.click(await screen.findByRole('button', { name: /Foundation/ }))
  expect(await screen.findByRole('dialog')).toHaveTextContent('Foundation')
})

test('a topic asks for its type, language and years, and shows the chosen genre first', async () => {
  mount(PAGE, '/discover?type=films&language=fr&era=before-1980&genre=Noir')
  await screen.findByRole('region', { name: 'Noir' })
  expect(asked).toEqual(['?type=films&language=fr&era=before-1980'])
  expect(screen.getAllByRole('region').map((row) => within(row).getByRole('heading').textContent)).toEqual(['Noir', 'Crime'])
  expect(screen.getByRole('tab', { name: 'Films' })).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(screen.getByRole('button', { name: 'Language: French' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Korean' }))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=films&language=ko&era=before-1980'))
})

test('a pinned topic is a tab of its own', async () => {
  mount(PAGE, '/discover?type=films&era=before-1980')
  fireEvent.click(await screen.findByRole('button', { name: 'Pin' }))
  expect(screen.getByRole('tab', { name: 'Films Before 1980' })).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(screen.getByRole('tab', { name: 'For You' }))
  await screen.findByRole('region', { name: 'Mystery series' })
  expect(screen.queryByRole('button', { name: /Pin/ })).toBeNull()
  fireEvent.click(screen.getByRole('tab', { name: 'Films Before 1980' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Pinned' }))
  expect(screen.queryByRole('tab', { name: 'Films Before 1980' })).toBeNull()
})

test('a topic has a name', () => {
  expect(topicName({ type: 'series', language: 'fr', genre: 'Noir' })).toBe('French Noir Series')
  expect(topicName({ type: 'films', era: '1980s', language: 'zh' })).toBe('1980s Chinese Films')
  expect(parseTopic({ type: 'films', era: '1800s', language: 'French' })).toEqual({ type: 'films' })
  expect(parseTopic({ language: 'fr' })).toBeUndefined()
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
  mount({ ...PAGE, status: 'building', built_at: null, rows: [] })
  expect(await screen.findByRole('status')).toHaveTextContent('Looking for titles you may like…')
  cleanup()
  mount({ ...PAGE, rows: [] })
  expect(await screen.findByText(/Watch a few films or series/)).toBeInTheDocument()
  cleanup()
  mount({ ...PAGE, status: 'failed', built_at: null, rows: [] })
  expect(await screen.findByText(/could not make your suggestions/)).toBeInTheDocument()
  expect(screen.queryByText(/JustWatch/)).toBeNull()
})

test('it asks again only while there is nothing to show', () => {
  expect(waiting({ ...PAGE, status: 'building' })).toBe(false)
  expect(waiting({ ...PAGE, status: 'building', rows: [] })).toBe(true)
  expect(waiting({ ...PAGE, rows: [] })).toBe(false)
})

test('the view goes with the account: a wall mixes the rows, and shelves keep them', async () => {
  mount(PAGE)
  await screen.findByRole('region', { name: 'Mystery series' })
  const wall = { ...readStored(DISCOVER_CHOICES), view: 'wall' as const }
  fireEvent.click(screen.getByRole('radio', { name: 'Wall' }))
  const list = await screen.findByRole('list', { name: 'Titles' })
  expect(within(list).getAllByRole('button')).toHaveLength(3)
  expect(screen.queryByRole('region')).toBeNull()
  expect(readStored(DISCOVER_CHOICES)).toEqual(wall)
  fireEvent.click(screen.getByRole('radio', { name: 'Shelves' }))
  expect(await screen.findByRole('region', { name: 'Mystery series' })).toBeInTheDocument()
})
