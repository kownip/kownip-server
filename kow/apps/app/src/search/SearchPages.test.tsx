// The search page: what it says of a title that no library holds, and the round plus that asks for it.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import type { RequestList } from '../queries/requests'
import { SearchPage } from './SearchPages'
import { FILM_ASKED, FILM_HIT, FILM_OPTIONS, SERIES_HIT, asked, created, mount, server } from './testRequests'

beforeEach(() => { localStorage.clear(); vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear() })

test('search: a title somebody asked for reads Requested in its row, also right after the request', async () => {
  let others: RequestList['others'] = []
  server({
    'GET /api/v1/search': [200, { items: [], next_cursor: null }],
    'GET /api/v1/search/online': [200, { items: [{ ...FILM_HIT, subtitle: '2020 · Not in your libraries' }], providers: [] }],
    'GET /api/v1/requests': () => asked(others),
  })
  const client = mount(<SearchPage />, '/search?q=night')
  expect(await screen.findByText('2020 · Not in your libraries')).toBeInTheDocument()
  others = [FILM_ASKED]
  await act(() => client.invalidateQueries({ queryKey: ['my-requests'] }))
  expect(await screen.findByText('2020 · Requested')).toBeInTheDocument()
})

test('search: an outside title says which library has a title with its name and year; the result links to that title, in both views', async () => {
  const namesake = { id: 't5', library_id: 'films', library_name: 'Films' }
  server({
    'GET /api/v1/search': [200, { items: [], next_cursor: null }],
    'GET /api/v1/search/online': [200, { items: [{ ...FILM_HIT, library_namesake: namesake }, { ...SERIES_HIT }], providers: [] }],
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)],
  })
  mount(<SearchPage />, '/search?q=night')
  const outside = within(await screen.findByRole('region', { name: 'Not in your library' }))
  const check = (scope: typeof outside) => {
    expect(scope.getAllByText('Films has a title with this name and year.')).toHaveLength(1)
    const link = scope.getByRole('link', { name: 'Open Night Train in Films' })
    expect(link).toHaveAttribute('href', '/title/t5')
    expect(link.parentElement!.closest('a, button')).toBeNull()
    return link
  }
  await outside.findByRole('button', { name: /^Night Train/ })
  check(outside)
  fireEvent.click(screen.getByRole('radio', { name: 'Cards' }))
  check(outside)
})

test('search page: an emoji in the address says nothing was found, without a search or an error', async () => {
  server({})
  mount(<SearchPage />, `/search?${new URLSearchParams({ q: '🎬' })}`)
  expect(await screen.findByText('No library has a match.')).toBeInTheDocument()
  expect(screen.queryByText(/Couldn't search/)).toBeNull()
  expect(screen.getByRole('searchbox', { name: 'Search' })).toHaveAttribute('maxLength', '200')
  expect(vi.mocked(fetch).mock.calls.map(([url]) => String(url)).filter((url) => url.includes('/search'))).toEqual([])
})

test('search: the plus of a title that no library holds asks for it at once, and is gone once it is requested', async () => {
  let others: RequestList['others'] = []
  const moss = server({
    'GET /api/v1/search': [200, { items: [], next_cursor: null }],
    'GET /api/v1/search/online': [200, { items: [FILM_HIT, SERIES_HIT], providers: [] }],
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)],
    'GET /api/v1/requests': () => asked(others),
    'POST /api/v1/requests': () => { others = [FILM_ASKED]; return [201, created('pending')] },
  })
  mount(<SearchPage />, '/search?q=night')
  fireEvent.click(await screen.findByRole('button', { name: 'Request Night Train' }))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 'm1' }]))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Request Night Train' })).toBeNull())
  expect(screen.getByRole('button', { name: 'Request Ashfall' })).toBeInTheDocument()
})

test('search: the plus opens the Request dialog when the server cannot choose the library', async () => {
  const film = FILM_OPTIONS(false)
  const libraries = ['films', 'classics'].map((id) => ({ ...film.libraries[0]!, id, name: id, default: false }))
  const moss = server({
    'GET /api/v1/search': [200, { items: [], next_cursor: null }],
    'GET /api/v1/search/online': [200, { items: [FILM_HIT], providers: [] }],
    'GET /api/v1/requests/options': [200, { ...film, libraries, defaults: { ...film.defaults, library_id: null } }],
  })
  mount(<SearchPage />, '/search?q=night')
  fireEvent.click(await screen.findByRole('button', { name: 'Request Night Train' }))
  expect(await screen.findByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(moss.posts()).toEqual([])
})
