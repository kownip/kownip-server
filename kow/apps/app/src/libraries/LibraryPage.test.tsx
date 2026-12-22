import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { Link, MemoryRouter, Route, Routes } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { saveSize } from '../cardSize'
import { LibraryPage } from './LibraryPage'
import type { Library } from './model'

const libs = [{ id: 'l1', name: 'Films', kind: 'movies', counts: { movies: 1 } }, { id: 'l2', name: 'Anime', kind: 'shows', counts: { series: 1 } }] as unknown as Library[]
const titleUrls: string[] = []
/** What moss answers for a title search, by its `q`; without an entry every search finds Frieren. */
const answers = new Map<string, object | Promise<object>>()
const title = (name: string) => ({ id: name, kind: 'series', title: name, year: 2023, genres: [] })
const page = (names: string[], next_cursor: string | null = null) => ({ items: names.map(title), next_cursor })

beforeEach(() => {
  titleUrls.length = 0
  answers.clear()
  vi.stubGlobal('scrollTo', vi.fn())
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: false, media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input)
    if (url.includes('/titles')) {
      titleUrls.push(url)
      const q = new URL(url, 'http://moss').searchParams.get('q')
      const answer = q !== null && answers.get(q)
      if (answer) return new Response(JSON.stringify(await answer), { status: 200 })
      return new Response(JSON.stringify({ items: [{ id: 't1', kind: 'series', title: 'Frieren', year: 2023, genres: [] }], next_cursor: null }), { status: 200 })
    }
    if (url.includes('/api/v1/libraries') && !url.includes('/collections')) return new Response(JSON.stringify({ items: libs }), { status: 200 })
    if (url.includes('/auth/me')) return new Response(JSON.stringify({ id: 'u', username: 'bo', display_name: '', is_admin: false }), { status: 200 })
    return new Response(JSON.stringify({ items: [] }), { status: 200 })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

async function open(path: string) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider><MemoryRouter initialEntries={[path]}><ToastProvider>
        <Routes><Route path="library/:id" element={<><Link to="/library/l1">go to Films</Link><LibraryPage /></>} /></Routes>
      </ToastProvider></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  await waitFor(() => expect(document.querySelector('.lp-grid .lp-card')).not.toBeNull())
}
const sortChoices = () => {
  fireEvent.click(screen.getByRole('button', { name: /^Sort by:/ }))
  return screen.getAllByRole('menuitemradio').map((i) => i.textContent)
}

test('a library uses the full width of the window', async () => {
  await open('/library/l1')
  expect(document.querySelector('.canvas > .page')).toHaveAttribute('data-wide')
})

test('the posters follow the chosen poster size, as on Home', async () => {
  act(() => saveSize('large'))
  await open('/library/l1')
  expect(document.querySelector<HTMLElement>('.lp-grid')!.style.getPropertyValue('--cs')).toBe('1.4')
  act(() => saveSize('medium'))
  expect(document.querySelector<HTMLElement>('.lp-grid')!.style.getPropertyValue('--cs')).toBe('1')
})

test('Latest episode added asks moss for sort=episode_added_desc', async () => {
  await open('/library/l2')
  sortChoices()
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Latest episode added' }))
  await waitFor(() => expect(titleUrls.some((u) => u.includes('sort=episode_added_desc'))).toBe(true))
  expect(screen.getByRole('button', { name: /^Sort by:/ })).toHaveAccessibleName('Sort by: Latest episode added')
})

const names = () => [...document.querySelectorAll('.lp-name')].map((n) => n.textContent)
const type = (text: string) => fireEvent.change(screen.getByRole('searchbox', { name: /^Find in/ }), { target: { value: text } })
const searches = () => titleUrls.map((u) => new URL(u, 'http://moss').searchParams).filter((p) => p.has('q'))

test('the Find box shows titles that moss finds past the loaded page, after a pause in typing', async () => {
  answers.set('zor', page(['Zorro']))
  await open('/library/l2?genre=Drama&sort=added_desc')
  type('z')
  type(' zor ')
  await waitFor(() => expect(names()).toEqual(['Zorro']))
  expect(searches().map((p) => p.get('q'))).toEqual(['zor'])
  const asked = searches()[0]!
  expect([asked.get('library_id'), asked.get('genre'), asked.get('sort')]).toEqual(['l2', 'Drama', 'added_desc'])
})

test('Load more pages through the results of the search', async () => {
  answers.set('zor', page(['Zorro One'], 'next'))
  await open('/library/l2')
  type('zor')
  await waitFor(() => expect(names()).toEqual(['Zorro One']))
  answers.set('zor', page(['Zorro Two']))
  fireEvent.click(screen.getByRole('button', { name: 'Load more' }))
  await waitFor(() => expect(names()).toEqual(['Zorro One', 'Zorro Two']))
  expect(searches().at(-1)!.get('cursor')).toBe('next')
  expect(screen.queryByRole('button', { name: 'Load more' })).toBeNull()
})

test('the titles stay, marked busy, until moss answers, and an answer to an earlier search is not shown', async () => {
  let slow!: (body: object) => void
  answers.set('zor', new Promise<object>((resolve) => { slow = resolve }))
  answers.set('ali', page(['Alita']))
  await open('/library/l2')
  type('zor')
  await waitFor(() => expect(searches()).toHaveLength(1))
  expect(names()).toEqual(['Frieren'])
  expect(document.querySelector('.lp-layout')).toHaveAttribute('aria-busy', 'true')
  type('ali')
  await waitFor(() => expect(names()).toEqual(['Alita']))
  expect(document.querySelector('.lp-layout')).not.toHaveAttribute('aria-busy')
  await act(async () => slow(page(['Zorro'])))
  expect(names()).toEqual(['Alita'])
})

test('a search with no match says so, and clearing the box brings every title back at once', async () => {
  answers.set('nope', page([]))
  await open('/library/l2')
  type('nope')
  await screen.findByText('No titles match.')
  const asked = titleUrls.length
  type('')
  expect(names()).toEqual(['Frieren'])
  expect(titleUrls).toHaveLength(asked)
})

test('while the next search runs, "No titles match" of the last one is not shown', async () => {
  answers.set('nope', page([]))
  answers.set('zor', page(['Zorro']))
  await open('/library/l2')
  type('nope')
  await screen.findByText('No titles match.')
  type('zor')
  expect(screen.queryByText('No titles match.')).toBeNull()
  await waitFor(() => expect(names()).toEqual(['Zorro']))
})

test('another library starts with an empty box and never shows the titles of the last one', async () => {
  answers.set('zor', page(['Zorro']))
  await open('/library/l2')
  type('zor')
  await waitFor(() => expect(names()).toEqual(['Zorro']))
  fireEvent.click(screen.getByRole('link', { name: 'go to Films' }))
  expect(names()).toEqual([])
  expect(await screen.findByRole('searchbox', { name: 'Find in Films' })).toHaveValue('')
})
