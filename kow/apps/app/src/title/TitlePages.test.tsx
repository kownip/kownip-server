// The title page as a route: what an episode link does while the page is open.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { Link, MemoryRouter, Route, Routes } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { TitlePage } from './TitlePages'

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
