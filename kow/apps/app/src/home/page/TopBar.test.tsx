/// <reference types="node" />
// The main navigation: the Calendar button, and what picking a result of the search does.
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { AuthProvider, ToastProvider, writeStored } from '@kow/shared'
import { CALENDAR_ENABLED } from '../../storageKeys'
import { ChromeProvider } from '../chrome'
import { tokensChrome } from '../TokensChrome'
import { TopNav } from './TopBar'

afterEach(() => { cleanup(); localStorage.clear(); vi.unstubAllGlobals() })

const HITS = [
  { kind: 'movie', id: 'd1', title: 'Dune: Part Two', subtitle: '2024', tier: 'other', matched: 'title', discovery: true, year: 2024 },
  { kind: 'movie', id: 'm1', title: 'Dune', subtitle: '2021 · Films', tier: 'exact', matched: 'title', library_id: 'l', library_name: 'Films' },
]

const Where = () => <output data-testid="where">{useLocation().pathname}</output>

function mount(current?: 'calendar' | null, path = '/') {
  vi.stubGlobal('scrollTo', vi.fn())
  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL) => {
    const path = String(url)
    if (path.includes('/api/v1/auth/me')) return new Response(JSON.stringify({ id: 'u', username: 'bo', display_name: 'Bo', is_admin: false }))
    if (path.includes('/api/v1/search?')) return new Response(JSON.stringify({ items: HITS }))
    if (/\/api\/v1\/(requests|libraries)$/.test(path)) return new Response(JSON.stringify({ items: [] }))
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no' } }), { status: 404 })
  }))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[path]}><ToastProvider><ChromeProvider value={tokensChrome}><TopNav current={current} /><Where /></ChromeProvider></ToastProvider></MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

async function search() {
  mount()
  fireEvent.click(screen.getByRole('button', { name: 'Search' }))
  fireEvent.change(await screen.findByRole('searchbox', { name: 'Search' }), { target: { value: 'dune' } })
}

test('a title that no library holds opens its request card in place, and closing it goes back to the Search button', async () => {
  await search()
  fireEvent.click(await screen.findByRole('button', { name: /^Dune: Part Two/ }))
  const card = await screen.findByRole('dialog', { name: 'Dune: Part Two' })
  expect(screen.queryByRole('searchbox', { hidden: true })).toBeNull()
  expect(screen.getByTestId('where')).toHaveTextContent(/^\/$/)
  fireEvent.click(within(card).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(screen.getByRole('button', { name: 'Search' })).toHaveFocus()
})

test('a title in a library opens its page', async () => {
  await search()
  fireEvent.click(await screen.findByRole('button', { name: /^Dune2021/ }))
  expect(screen.getByTestId('where')).toHaveTextContent('/title/m1')
  expect(screen.queryByRole('dialog')).toBeNull()
})

const names = () => within(screen.getByRole('toolbar', { name: 'Main' })).getAllByRole('button').map((b) => b.getAttribute('aria-label'))

test('Calendar is right of Search and opens the calendar; it is gone while the calendar is off', () => {
  mount()
  expect(names()).toEqual(['Home', 'Browse libraries', 'Discover', 'Search', 'Calendar'])
  const calendar = screen.getByRole('button', { name: 'Calendar' })
  // The arrow keys go over it as over the others.
  act(() => screen.getByRole('button', { name: 'Search' }).focus())
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
  expect(calendar).toHaveFocus()
  fireEvent.click(calendar)
  expect(screen.getByTestId('where')).toHaveTextContent('/calendar')
  act(() => writeStored(CALENDAR_ENABLED, false))
  expect(names()).toEqual(['Home', 'Browse libraries', 'Discover', 'Search'])
})

test('on a page that no item stands for, no item is current and Home goes to Home', () => {
  mount(null, '/watch-party')
  for (const name of names()) expect(screen.getByRole('button', { name: name! })).not.toHaveAttribute('aria-current')
  fireEvent.click(screen.getByRole('button', { name: 'Home' }))
  expect(screen.getByTestId('where')).toHaveTextContent(/^\/$/)
})

test('on the calendar its button is the current page', () => {
  mount('calendar')
  expect(screen.getByRole('button', { name: 'Calendar' })).toHaveAttribute('aria-current', 'page')
  expect(screen.getByRole('button', { name: 'Home' })).not.toHaveAttribute('aria-current')
})

// Read from disk because vitest blanks imported CSS.
const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), '..', 'HomePage.css'), 'utf8')
/** The buttons that show their glass: what the rule in HomePage.css selects. */
const lit = () => {
  const selector = /^(\.hm-nav \.hm-nav-btn:is\(.+\)) \{$/m.exec(css)![1]!
  return Array.from(document.querySelectorAll(selector), (button) => button.getAttribute('aria-label'))
}

test('the open search has the glass, and gives it back to the current page when it closes', async () => {
  mount()
  expect(lit()).toEqual(['Home'])
  fireEvent.click(screen.getByRole('button', { name: 'Search' }))
  await screen.findByRole('searchbox', { name: 'Search' })
  expect(lit()).toEqual(['Search'])
  fireEvent.click(screen.getByRole('button', { name: 'Search' }))
  await waitFor(() => expect(lit()).toEqual(['Home']))
})
