// The title page as a route: what an episode link does while the page is open.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { Link, MemoryRouter, Route, Routes } from 'react-router'
import { ApiError, AuthProvider, ToastProvider } from '@kow/shared'
import { loadSeriesEpisodes, loadTitle } from '../queries/titleCalls'
import { TitlePage } from './TitlePages'
import { TitleSheet } from './TitleSheet'

const episode = (n: number) => ({ id: `e${n}`, series_id: 's1', season_id: 'se1', season_number: 1, number: n, title: `Part ${n}`, availability: 'available', playable: true, files: [] })

vi.mock('../queries/titleCalls', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../queries/titleCalls')>()),
  loadTitle: vi.fn(async () => ({ kind: 'series', series: { id: 's1', library_id: 'l1', title: 'Ashfall', year: 2024, genres: [], seasons: [{ id: 'se1', number: 1 }], ratings: [] } })),
  loadSeriesEpisodes: vi.fn(async () => ({ seasons: [{ number: 1, title: 'Season 1', episode_count: 3, available_count: 3 }], items: [1, 2, 3].map(episode) })),
  loadSeriesProgress: vi.fn(async () => ({ items: [], next_episode_id: 'e1' })),
  loadContinue: vi.fn(async () => ({ items: [] })),
  loadLibrary: vi.fn(async () => ({ id: 'l1', name: 'Shows' })),
  loadEpisode: vi.fn(async (id: string) => episode(Number(id.slice(1)))),
}))

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })))
  vi.stubGlobal('scrollTo', vi.fn())
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const selected = () => [...document.querySelectorAll<HTMLElement>('.td-ep.is-sel')].map((row) => row.dataset.ep)

test('a link to another episode of the series on screen selects that episode, also after a pick in the list', async () => {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/title/s1?episode=e2']}>
          <ToastProvider>
            <Link to="/title/s1?episode=e3">Found episode</Link>
            <Routes><Route path="title/:id" element={<TitlePage />} /></Routes>
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  await waitFor(() => expect(selected()).toEqual(['e2']))
  fireEvent.click(screen.getByRole('button', { name: 'Part 1' }))
  expect(selected()).toEqual(['e1'])
  fireEvent.click(screen.getByRole('link', { name: 'Found episode' }))
  await waitFor(() => expect(selected()).toEqual(['e3']))
})

test('a title that cannot open is a message in the sheet, without a second page frame', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  vi.mocked(loadTitle).mockRejectedValueOnce(new ApiError(404, 'not_found', 'item not found'))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/title/gone']}>
          <ToastProvider>
            <Routes><Route path="title/:id" element={<TitleSheet onClose={vi.fn()} />} /></Routes>
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  expect(await screen.findByRole('heading', { name: 'Title Not Found' })).toBeInTheDocument()
  expect(screen.getByRole('alert')).toHaveTextContent('It is not on this server, or your account cannot open its library.')
  expect(screen.getAllByRole('button', { name: 'Close' })).toHaveLength(1)
  expect(document.querySelectorAll('nav, header.tb, [role="search"], [role="banner"]')).toHaveLength(0)
})

test.each([['available', false], ['missing', true]] as const)('a link to an episode that is %s opens its page over the title, in grey when it is missing', async (availability, grey) => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  // With acquisition the title page lists the episodes that are missing.
  vi.stubGlobal('fetch', vi.fn(async (url: string) => (String(url).endsWith('/server') ? new Response(JSON.stringify({ acquisition: true })) : new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 }))))
  vi.mocked(loadSeriesEpisodes).mockResolvedValueOnce({ seasons: [{ number: 1, title: 'Season 1', episode_count: 3, available_count: 3 }], items: [1, 2, 3].map((n) => ({ ...episode(n), availability, playable: !grey })) } as never)
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/title/s1?episode=e2']}>
          <ToastProvider>
            <Routes><Route path="title/:id" element={<TitleSheet placed onClose={vi.fn()} />} /></Routes>
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  const page = (await screen.findByRole('dialog', { name: 'S1 · E2' })).querySelector('.drawer-page')!
  expect(page.querySelector('.td-wash-img')!.hasAttribute('data-missing')).toBe(grey)
  expect([...page.querySelectorAll('.big')].some((b) => b.textContent === 'Play')).toBe(!grey)
  expect([...page.querySelectorAll('button')].map((b) => b.getAttribute('aria-label') ?? b.textContent)[0]).toBe('Back')
})

test('Escape in File Info over the sheet of a film closes File Info alone', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  vi.mocked(loadTitle).mockResolvedValueOnce({ kind: 'movie', movie: { id: 'm1', library_id: 'l1', title: 'Ashfall', year: 2024, genres: [], files: [], spoken_languages: [], production_companies: [], production_countries: [], keywords: [], ratings: [] } } as never)
  const onClose = vi.fn()
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/title/m1']}>
          <ToastProvider>
            <Routes><Route path="title/:id" element={<TitleSheet placed onClose={onClose} />} /></Routes>
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  fireEvent.click((await screen.findAllByRole('button', { name: 'More Actions' }))[0]!)
  fireEvent.click(await screen.findByRole('menuitem', { name: 'File Info' }))
  const info = await screen.findByRole('dialog', { name: 'File Info' })
  fireEvent.keyDown(info, { key: 'Escape' })
  expect(onClose).not.toHaveBeenCalled()
  expect(document.querySelector('.td-sheet-page')).not.toHaveAttribute('data-closing')
})
