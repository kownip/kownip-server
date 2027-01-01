// The request card and the Request dialog: the card's states, the quick request body, the dialog's body per kind,
// the single-server dropdown, the advanced fields only with `request_advanced`, and moss's refusals.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { PHONE_QUERY, AuthProvider, ToastProvider, type SearchHit } from '@kow/shared'
import { RequestCard } from './RequestCard'
import { SearchPage } from './SearchPages'
import { RequestDialog } from './RequestDialog'
import { draftFrom, folderProblem, requestBody, requestStateText, useCreateRequest } from './requests'
import type { RequestList, RequestOptions, TitleRequest } from '../queries/requests'
import { acquisitionClient } from '../testAcquisition'

beforeEach(() => { vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const FILM_HIT: SearchHit = { kind: 'movie', id: 'm1', title: 'Night Train', subtitle: '2020', tier: 'exact', matched: 'title', discovery: true, year: 2020 }
const SERIES_HIT: SearchHit = { kind: 'series', id: 's1', title: 'Ashfall', subtitle: '2019', tier: 'exact', matched: 'title', discovery: true, year: 2019 }

const meta = (id: string, kind: 'movie' | 'series', libraryItems: unknown[] = []) => ({
  id, kind, provider: 'tmdb', provider_id: '1', title: kind === 'movie' ? 'Night Train' : 'Ashfall', year: kind === 'movie' ? 2020 : 2019,
  runtime_s: kind === 'movie' ? 8100 : undefined, content_rating: 'PG-13', overview: 'A train at night.', genres: ['Drama', 'Mystery'], keywords: [], production_companies: [],
  networks: [], detailed: true, fetched_at: '2026-11-01T00:00:00Z', aliases: [], library_items: libraryItems,
})

const person = (name: string, extra: object) => ({
  provider: 'tmdb', provider_id: name, credit_id: name, name, original_name: name, gender: 0, known_for_department: '', popularity: 0,
  profile_url: '', character: '', department: '', job: '', order: 0, episode_count: 0, ...extra,
})
/** What the provider says about the title, with the stored row in it. */
const details = (row: object, extra: object = {}) => ({
  ...row, backdrop_url: 'https://img.example/back.jpg', external_ids: { tmdb: '77', imdb: 'tt77' },
  cast: [person('Ana Lead', { character: 'The Guard' })], crew: [person('Dee Rector', { department: 'Directing', job: 'Director' })], ...extra,
})

const DEFAULTS = { library_id: 'tv', profile_id: 'p1', client_id: null, tags: [], folder: null, search: true }
const GUIDE_SEASONS = [
  { number: 0, name: 'Specials', episode_count: 2, available_count: 0, air_date: null },
  { number: 1, name: 'Season 1', episode_count: 10, available_count: 0, air_date: '2019-04-01' },
  { number: 2, name: 'Season 2', episode_count: 8, available_count: 0, air_date: '2021-04-01' },
]
const SERIES_OPTIONS = (advanced: boolean, animeSeasons = GUIDE_SEASONS): RequestOptions => ({
  metadata_id: 's1', kind: 'series', advanced,
  libraries: [
    { id: 'tv', name: 'TV', profile_id: 'p1', default: true, seasons: GUIDE_SEASONS },
    { id: 'anime', name: 'Anime', profile_id: 'p2', default: false, seasons: animeSeasons },
  ],
  profiles: advanced ? [{ id: 'p1', name: 'HD-1080p', default: true }, { id: 'p2', name: 'Ultra-HD', default: false }] : [],
  clients: advanced ? [{ id: 'c1', name: 'SABnzbd', protocol: 'usenet', default: true }] : [],
  tags: advanced ? ['anime', 'kids'] : [],
  seasons: GUIDE_SEASONS,
  defaults: { ...DEFAULTS, monitor: 'all', monitor_new_seasons: null, series_type: 'standard', minimum_availability: null, seasons: [1, 2] },
})
const FILM_OPTIONS = (advanced: boolean): RequestOptions => ({
  metadata_id: 'm1', kind: 'movie', advanced,
  libraries: [{ id: 'films', name: 'Films', profile_id: 'p1', default: true, seasons: [] }],
  profiles: advanced ? [{ id: 'p1', name: 'HD-1080p', default: true }, { id: 'p2', name: 'Ultra-HD', default: false }] : [],
  clients: advanced ? [{ id: 'c1', name: 'SABnzbd', protocol: 'usenet', default: true }] : [],
  tags: [],
  seasons: [],
  defaults: { ...DEFAULTS, library_id: 'films', monitor: null, monitor_new_seasons: null, series_type: null, minimum_availability: 'released', seasons: [] },
})

const created = (state: string) => ({
  id: 'r1', user_id: 'u1', requested_by: 'Ada', metadata_id: 'm1', title: 'Night Train', year: 2020, kind: 'movie', library_id: 'films',
  profile_id: 'p1', season: null, episodes: [], state, reason: null, grab_id: null, approved_by: null, searched_at: null,
  created_at: '2026-11-26T10:00:00Z', updated_at: '2026-11-26T10:00:00Z', options: {}, title_id: null, searching: false,
  next_search_at: null, job_id: null, episodes_total: null, episodes_covered: null,
})

type Call = { method: string; path: string; query: string; body?: unknown }
type Answer = [number, unknown?]
/** A fixed answer, or a function that gives one (for an answer that changes or waits). */
type Reply = Answer | (() => Answer | Promise<Answer>)
function server(answers: Record<string, Reply> = {}) {
  const calls: Call[] = []
  const fixed: Record<string, Reply> = {
    'GET /api/v1/auth/me': [200, { id: 'u1', username: 'ada', display_name: 'Ada', is_admin: true }],
    'GET /api/v1/metadata/m1': [200, meta('m1', 'movie')],
    'GET /api/v1/metadata/s1': [200, meta('s1', 'series')],
    'GET /api/v1/metadata/m1/details': [200, details(meta('m1', 'movie'))],
    'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'))],
    'GET /api/v1/requests': [200, { items: [], others: [] }],
    'POST /api/v1/requests': [201, created('pending')],
  }
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const [path = '', query = ''] = String(url).split('?')
    const method = init?.method ?? 'GET'
    calls.push({ method, path, query, body: init?.body ? JSON.parse(String(init.body)) : undefined })
    const reply = answers[`${method} ${path}`] ?? fixed[`${method} ${path}`] ?? [404, { error: { code: 'not_found', message: 'no' } }]
    const answer = typeof reply === 'function' ? await reply() : reply
    return new Response(JSON.stringify(answer[1] ?? {}), { status: answer[0] })
  }))
  return {
    posts: () => calls.filter((c) => c.method === 'POST').map((c) => c.body),
    gets: (path: string) => calls.filter((c) => c.method === 'GET' && c.path === path).length,
  }
}
const refuse = (status: number, code: string, message: string, details?: unknown): Answer => [status, { error: { code, message, details } }]

function mount(node: React.ReactNode, at = '/') {
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <AuthProvider><MemoryRouter initialEntries={[at]}><ToastProvider>{node}</ToastProvider></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  return client
}
/** Pictures "load" as soon as they are asked for, as jsdom loads none. `fail` names the ones that cannot load. */
function pictures(fail: (src: string) => boolean = () => false) {
  vi.stubGlobal('Image', class { naturalWidth = 780; onload?: () => void; onerror?: () => void; set src(src: string) { queueMicrotask(() => (fail(src) ? this.onerror : this.onload)?.()) } })
}
const ambient = () => document.querySelector<HTMLElement>('.rqc-ambient')
const posterImg = () => document.querySelector<HTMLImageElement>('.rqc-poster img')
const backdrop = () => document.querySelector<HTMLElement>('.rqc-backdrop')
const art = () => document.querySelector<HTMLElement>('.rqc-art')
const card = () => within(screen.getByRole('dialog', { name: /Night Train|Ashfall/ }))
const cardButton = (name: string) => card().getByRole('button', { name })
const foot = () => document.querySelector<HTMLElement>('.drawer.tdlg .drawer-foot')!
const footButton = (name: string | RegExp) => within(foot()).getByRole('button', { name })
/** The Request dialog's second view. */
const openMore = async () => fireEvent.click(await screen.findByRole('button', { name: 'More Options' }))
const done = () => fireEvent.click(footButton('Done'))
/** The columns of a season's row: name, episodes, year. */
const seasonRow = (name: string) => [...screen.getByRole('checkbox', { name }).closest('label')!.children].slice(1).map((cell) => cell.textContent)

/* ---- the card ---- */

test('card, not requested: shows the facts and both request actions', async () => {
  server()
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(screen.getByRole('heading', { level: 3, name: 'Night Train (2020)' })).toBeInTheDocument()
  expect([...document.querySelectorAll('.rqc-line span')].map((s) => s.textContent)).toEqual(['PG-13', '2h 15m', 'Drama, Mystery'])
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Not in your library. Not requested.'))
  expect(cardButton('Quick Request')).toBeEnabled()
  expect(cardButton('Request…')).toBeEnabled()
})

test('card: the facts name what is known, and other names only when they are few', async () => {
  const row = { ...meta('m1', 'movie'), tagline: 'Last stop.', status: 'Released', original_title: 'Nachtzug', production_companies: ['Fen', 'Moor'], aliases: ['Nachtzug', 'Night Train', 'Le train'].map((text) => ({ text })) }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('Last stop.')).toBeInTheDocument()
  const fact = (name: string) => screen.queryByText(name)?.nextElementSibling?.textContent
  expect([fact('Original Title'), fact('Status'), fact('Studios'), fact('Other Names')]).toEqual(['Nachtzug', 'Released', 'Fen, Moor', 'Le train'])
  cleanup()
  const many = { ...row, aliases: ['A', 'B', 'C', 'D', 'E'].map((text) => ({ text })) }
  server({ 'GET /api/v1/metadata/m1': [200, many], 'GET /api/v1/metadata/m1/details': [200, details(many)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('Released')).toBeInTheDocument()
  expect(fact('Other Names')).toBeUndefined()
})

test("card: the provider's details fill in the cast, the crew and the links", async () => {
  server()
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(within(await screen.findByRole('region', { name: 'Cast' })).getByText('Ana Lead')).toBeInTheDocument()
  expect(within(document.querySelector<HTMLElement>('.rqc-crew')!).getByText('Director').nextElementSibling).toHaveTextContent('Dee Rector')
  expect(screen.queryByText('Directed By')).toBeNull() // the key crew names the director once
  expect(screen.getByRole('link', { name: /IMDb/ })).toHaveAttribute('href', 'https://www.imdb.com/title/tt77/')
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/movie/77')
})

test('card: the cast comes first in the row of people, then the guest stars under their own label, then the key crew', async () => {
  const row = meta('m1', 'movie')
  const cast = [person('Gus Guest', { character: 'The Guest', order: 500 }), person('Ana Lead', { character: 'The Guard', order: 0 })]
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row, { cast })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  const main = await screen.findByRole('region', { name: 'Cast' })
  const guests = screen.getByRole('region', { name: 'Guest Stars' })
  expect(within(main).getAllByRole('listitem').map((li) => li.querySelector('b')!.textContent)).toEqual(['Ana Lead'])
  expect(within(guests).getByText('Gus Guest')).toBeInTheDocument()
  expect(main.parentElement).toBe(guests.parentElement) // one row that scrolls
  expect(main.compareDocumentPosition(guests) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  expect(guests.compareDocumentPosition(screen.getByLabelText('Key Crew')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Show Cast' })).toBeNull()
})

test('card: a season unfolds to its first air date and overview; one with nothing more to say does not', async () => {
  const row = meta('s1', 'series')
  const seasons = [{ number: 0, name: 'Specials', episode_count: 2 }, { number: 1, name: 'Season 1', episode_count: 10, available_count: 0, air_date: '2019-04-01', overview: 'The line opens.' }]
  server({ 'GET /api/v1/metadata/s1': [200, row], 'GET /api/v1/metadata/s1/details': [200, details(row, { seasons })] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  const toggle = await screen.findByRole('button', { name: 'Show Season 1' })
  expect(toggle).toHaveAttribute('aria-expanded', 'false')
  fireEvent.click(toggle)
  const season = screen.getByRole('button', { name: 'Hide Season 1' }).closest('li')!
  expect(within(season).getByText('The line opens.')).toBeInTheDocument()
  expect(within(season).getByText('First Aired').nextElementSibling).toHaveTextContent('April 1, 2019')
  expect(screen.queryByRole('button', { name: 'Show Specials' })).toBeNull()
  expect(screen.getByText('Specials')).toBeInTheDocument()
})

test('card: a season of a series in the library also shows how much of it is here and its cast, read when it unfolds', async () => {
  const row = meta('s1', 'series', [{ id: 'lib1', kind: 'series', library_id: 'tv' }])
  const read = vi.fn()
  const stored = { id: 'se1', series_id: 'lib1', number: 1, title: 'Season 1', overview: '', air_date: '', episode_count: 10, available_count: 4, added_at: '', updated_at: '', cast: [person('Sia Season', { order: 0 })], crew: [] }
  const options = SERIES_OPTIONS(false)
  options.libraries[0]!.seasons = GUIDE_SEASONS.map((s) => (s.number === 1 ? { ...s, available_count: 4 } : s))
  const sent = server({ 'GET /api/v1/metadata/s1': [200, row], 'GET /api/v1/metadata/s1/details': [200, details(row, { seasons: GUIDE_SEASONS })],
    'GET /api/v1/requests/options': [200, options], 'GET /api/v1/series/lib1/seasons/1': () => { read(); return [200, stored] } })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  const toggle = await screen.findByRole('button', { name: 'Show Season 1' })
  expect(read).not.toHaveBeenCalled()
  fireEvent.click(toggle)
  expect((await screen.findByText('In Your Library')).nextElementSibling).toHaveTextContent('4 of 10')
  expect(within(toggle.closest('li')!).getByText('Sia Season')).toBeInTheDocument()
  // moss has no details of a season that the library has no file of: the card shows what the guide says, and does not ask.
  fireEvent.click(screen.getByRole('button', { name: 'Show Season 2' }))
  const second = screen.getByRole('button', { name: 'Hide Season 2' }).closest('li')!
  expect(within(second).getByText('April 1, 2021')).toBeInTheDocument()
  expect(within(second).queryByText('In Your Library')).toBeNull()
  await act(async () => {})
  expect(read).toHaveBeenCalledOnce()
  expect(sent.gets('/api/v1/series/lib1/seasons/2')).toBe(0)
})

test('card on a phone: the cast is right after the overview, then the key crew, seasons, facts and links, and the crew fold', async () => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('max-width: 760px'), addEventListener: vi.fn(), removeEventListener: vi.fn() }))
  const row = { ...meta('s1', 'series'), status: 'Ended' }
  const wait = held([200, details(row, { seasons: GUIDE_SEASONS })])
  server({ 'GET /api/v1/metadata/s1': [200, row], 'GET /api/v1/metadata/s1/details': wait.reply })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  const overview = await screen.findByText('A train at night.')
  expect(document.querySelector('.drawer-bottom')).not.toBeNull()
  const inOrder = (...parts: Element[]) => {
    for (const [i, part] of parts.slice(1).entries()) expect(parts[i]!.compareDocumentPosition(part) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  }
  // The skeleton holds the cast's place.
  inOrder(overview, screen.getByLabelText('Loading series details'), screen.getByText('Ended'))
  wait.release()
  inOrder(overview, await screen.findByRole('region', { name: 'Cast' }), screen.getByLabelText('Key Crew'), screen.getByRole('region', { name: 'Seasons' }),
    screen.getByText('Ended'), screen.getByRole('link', { name: /IMDb/ }), screen.getByRole('region', { name: 'Crew' }))
})

test('card: a title with a crew but no cast leaves no gap, and one with neither says so', async () => {
  const row = meta('m1', 'movie')
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { cast: [] })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByLabelText('Key Crew')).toBeInTheDocument()
  expect(document.querySelector('.rqc .ef')).toBeNull()
  cleanup()
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { cast: [], crew: [] })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('No cast or crew is known for this movie.')).toBeInTheDocument()
})

test('card: the stored row and the request actions show while the details are on the way', async () => {
  const wait = held([200, details(meta('m1', 'movie'))])
  const moss = server({ 'GET /api/v1/metadata/m1/details': wait.reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(screen.getByLabelText('Loading movie details')).toBeInTheDocument()
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(cardButton('Quick Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 'm1' }]))
  wait.release()
  expect(await screen.findByRole('region', { name: 'Cast' })).toBeInTheDocument()
})

test('card: details that fail leave the stored row, with a note', async () => {
  server({ 'GET /api/v1/metadata/m1/details': refuse(502, 'provider_error', 'no answer') })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('More details could not be loaded.')).toBeInTheDocument()
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(cardButton('Quick Request')).toBeEnabled()
  expect(screen.queryByText(/No cast or crew/)).toBeNull()
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/movie/1')
})

test('card: the poster, blurred, holds the place of the backdrop, and both come in one fade', async () => {
  pictures()
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/p.jpg' }
  const wait = held([200, details(row)])
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': wait.reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(ambient()?.style.backgroundImage).toContain('https://img.example/p.jpg'))
  // Whether a poster stands beside the title is not known yet.
  expect(posterImg()).toBeNull()
  expect(backdrop()).toBeNull()
  // The band waits for the backdrop, so it shows once, not first as the blurred poster and then again.
  expect(art()).not.toHaveAttribute('data-shown')
  wait.release()
  await waitFor(() => expect(backdrop()?.style.backgroundImage).toContain('https://img.example/back.jpg'))
  expect(art()).toHaveAttribute('data-shown')
  // The backdrop fades in over the blurred poster; the poster stays under it, so the band does not jump.
  expect(ambient()?.style.backgroundImage).toContain('https://img.example/p.jpg')
  expect(ambient()!.compareDocumentPosition(backdrop()!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  expect(posterImg()).toBeNull()
})

test('card: the poster that was clicked stays when the provider\'s poster is another picture', async () => {
  pictures()
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/provider.jpg' }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mount(<RequestCard hit={{ ...FILM_HIT, poster_url: 'https://img.example/clicked.jpg' }} onClose={vi.fn()} />)
  expect(await screen.findByRole('region', { name: 'Cast' })).toBeInTheDocument()
  await waitFor(() => expect(backdrop()).not.toBeNull())
  expect(ambient()?.style.backgroundImage).toContain('https://img.example/clicked.jpg')
})

test('card: without a backdrop the poster stands beside the title', async () => {
  pictures((src) => src.includes('back'))
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/p.jpg' }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByRole('region', { name: 'Cast' })).toBeInTheDocument()
  expect(backdrop()).toBeNull()
  expect(ambient()?.style.backgroundImage).toContain('https://img.example/p.jpg')
  // A failed backdrop does not hold the band back.
  await waitFor(() => expect(art()).toHaveAttribute('data-shown'))
  expect(posterImg()?.src).toContain('https://img.example/p.jpg')
})

test('card: the logo, the rating and the trailers of the provider; YouTube is asked only when a trailer plays', async () => {
  pictures()
  const row = meta('m1', 'movie')
  const trailers = [{ name: 'Official Trailer', youtube_id: 'abcdefghijk' }, { name: 'Teaser', youtube_id: 'lmnopqrstuv' }]
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { logo_url: 'https://img.example/logo.png', rating: { source: 'tmdb', value: 8.24, votes: 900 }, trailers })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  const watch = await screen.findByRole('button', { name: 'Watch Trailer' })
  expect(screen.getByText('★ 8.2')).toBeInTheDocument()
  await waitFor(() => expect(document.querySelector('.rqc-title img')).toHaveAttribute('src', expect.stringContaining('logo.png')))
  expect(screen.getByRole('heading', { level: 3, name: 'Night Train (2020)' })).toBeInTheDocument()
  expect(document.querySelector('iframe')).toBeNull()
  fireEvent.click(watch)
  expect(screen.getByTitle('Official Trailer')).toHaveAttribute('src', expect.stringContaining('youtube-nocookie.com/embed/abcdefghijk'))
  fireEvent.click(screen.getByRole('button', { name: 'Teaser' }))
  expect(screen.getByTitle('Teaser')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Details' }))
  expect(document.querySelector('iframe')).toBeNull()
  expect(screen.getByRole('button', { name: 'Watch Trailer' })).toBeInTheDocument()
})

test('card, a series: its seasons, and no directors or writers on top', async () => {
  server({ 'GET /api/v1/metadata/s1/details': [200, details({ ...meta('s1', 'series'), networks: ['Moss TV'] }, { seasons: GUIDE_SEASONS.map((s) => ({ ...s, air_date: s.air_date ?? undefined })) })] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  const seasons = within(await screen.findByRole('region', { name: 'Seasons' })).getAllByRole('listitem')
  expect(seasons.map((li) => [...li.querySelectorAll('.rqc-season > :is(b, span)')].map((c) => c.textContent))).toEqual([['Specials', '2 episodes'], ['Season 1', '10 episodes · 2019'], ['Season 2', '8 episodes · 2021']])
  expect([...document.querySelectorAll('.rqc-line span')].map((s) => s.textContent)).toEqual(['PG-13', '2 seasons', 'Drama, Mystery']) // the specials do not count
  expect(screen.getByText('Network').nextElementSibling).toHaveTextContent('Moss TV')
  expect(screen.queryByText('Directed By')).toBeNull()
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/tv/77')
})

test('card, a series with many seasons: they are folded', async () => {
  const seasons = Array.from({ length: 13 }, (_, i) => ({ number: i + 1, episode_count: 1 }))
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons })] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  expect(await screen.findByRole('button', { name: 'Show Seasons' })).toHaveAttribute('aria-expanded', 'false')
})

test('card, available: links to the title and has no request actions', async () => {
  server({ 'GET /api/v1/metadata/m1': [200, meta('m1', 'movie', [{ kind: 'movie', id: 't9', library_id: 'films', playable: true }])] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('In your library.')).toBeInTheDocument()
  expect(card().getByRole('link', { name: 'Open' })).toHaveAttribute('href', '/title/t9')
  expect(card().queryByRole('button', { name: 'Quick Request' })).toBeNull()
  expect(card().queryByRole('button', { name: 'Request…' })).toBeNull()
})

test('Open closes the card, so that Back from the title leads to the results; a click for a new tab does not', async () => {
  server({
    'GET /api/v1/search': [200, { items: [{ ...FILM_HIT, id: 't9', discovery: undefined, library_id: 'films', subtitle: 'Films' }], next_cursor: null }],
    'GET /api/v1/items/t9': [200, { kind: 'movie', movie: { id: 't9', metadata_id: 'm1', title: 'Night Train', files: [], genres: [] } }],
    'GET /api/v1/metadata/m1': [200, meta('m1', 'movie', [{ kind: 'movie', id: 't9', library_id: 'films', playable: true }])],
  })
  mount(<SearchPage />, '/search?q=night') // stays mounted when the address changes, as under a title sheet
  fireEvent.click(await within(await screen.findByRole('region', { name: 'In Your Library' })).findByRole('button', { name: /^Night Train/ }))
  const link = await screen.findByRole('link', { name: 'Open' })
  link.addEventListener('click', (e) => e.preventDefault(), { once: true }) // jsdom has no new tab
  fireEvent.click(link, { metaKey: true })
  expect(screen.getByRole('dialog', { name: 'Night Train' })).toBeInTheDocument()
  fireEvent.click(link)
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Night Train' })).toBeNull())
})

test('card, requested: shows the status and has no request actions', async () => {
  server({ 'GET /api/v1/requests': [200, { items: [created('wanted')] }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('Requested. kownip searches until it finds a release.')).toBeInTheDocument()
  expect(card().queryByRole('button', { name: 'Quick Request' })).toBeNull()
  expect(card().queryByRole('button', { name: 'Request…' })).toBeNull()
})

test('card: a declined request does not block a new one', async () => {
  server({ 'GET /api/v1/requests': [200, { items: [created('declined')] }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
})

test('quick request sends only the metadata id, then shows the request state', async () => {
  const moss = server()
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(cardButton('Quick Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1' }]))
  expect(await screen.findAllByText('Requested. Waiting for approval.')).not.toHaveLength(0)
})

test('quick request: a refusal shows under the actions', async () => {
  server({ 'POST /api/v1/requests': refuse(400, 'invalid_request', 'No library can hold this title.') })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(cardButton('Quick Request'))
  expect(await card().findByRole('alert')).toHaveTextContent('No library can hold this title.')
})

test('Request… opens the Request dialog in place of the card, and Cancel comes back to it', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Request…')).toBeEnabled())
  fireEvent.click(cardButton('Request…'))
  expect(await screen.findByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(await screen.findByRole('group', { name: 'Library: Films' })).toBeInTheDocument()
  fireEvent.click(footButton('Cancel'))
  expect(await screen.findByRole('dialog', { name: 'Night Train' })).toBeInTheDocument()
})

/* ---- one request in flight per title, and moss's answers ---- */

/** A POST answer that waits until `release` is called. */
function held(answer: Answer) {
  let release = () => {}
  const wait = new Promise<void>((resolve) => { release = resolve })
  return { reply: async (): Promise<Answer> => { await wait; return answer }, release: () => release() }
}

/* ---- no library open to the caller ---- */

const NOT_ADMIN: Answer = [200, { id: 'u2', username: 'kit', display_name: 'Kit', is_admin: false }]
const noLibraries = (o: RequestOptions): Answer => [200, { ...o, libraries: [], seasons: [], defaults: { ...o.defaults, library_id: null } }]
const requestButtons = () => card().queryAllByRole('button', { name: /^(Quick request|Request…)$/ })

test('card: a user with no library for the title gets the reason and no request buttons, and none shows first', async () => {
  const options = held(noLibraries(FILM_OPTIONS(false)))
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': options.reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  // The rest of the card has loaded; the library check still holds the buttons back, unseen.
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(screen.getByRole('status')).toHaveTextContent('Checking your library…')
  expect(cardButton('Quick Request')).toHaveAttribute('data-checking')
  options.release()
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Not in your library. You have no library for movies. Ask an administrator for access.'))
  expect(requestButtons()).toEqual([])
})

test('card: a series asked by a user who has no series library names series', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': noLibraries(SERIES_OPTIONS(false)) })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('You have no library for series. Ask an administrator for access.'))
  expect(requestButtons()).toEqual([])
})

test('card: an administrator of a server with no library of the kind is told to add one', async () => {
  server({ 'GET /api/v1/requests/options': noLibraries(FILM_OPTIONS(true)) })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Not in your library. This server has no library for movies. Add one in the admin portal, under Libraries.'))
  expect(requestButtons()).toEqual([])
})

test('card: a user with a library gets both request buttons once the check ends', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Not in your library. Not requested.'))
  expect(cardButton('Quick Request')).not.toHaveAttribute('data-checking')
  expect(cardButton('Quick Request')).toBeEnabled()
  expect(cardButton('Request…')).toBeEnabled()
})

test('card: a failed or slow library check does not block the request', async () => {
  server({ 'GET /api/v1/requests/options': [500, { error: { code: 'internal', message: 'no' } }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  expect(cardButton('Quick Request')).not.toHaveAttribute('data-checking')
  cleanup()
  server({ 'GET /api/v1/requests/options': held([200, FILM_OPTIONS(false)]).reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled(), { timeout: 3000 })
  expect(cardButton('Quick Request')).not.toHaveAttribute('data-checking')
})

test('dialog: with no library open, the reason stands in place of the form and there is no Request button', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': noLibraries(SERIES_OPTIONS(false)) })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  expect(await screen.findByText('You have no library for series. Ask an administrator for access.')).toBeInTheDocument()
  expect(screen.queryByRole('checkbox')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Request' })).toBeNull()
  expect(footButton('Close')).toBeEnabled()
})

/* ---- what other users asked for ---- */

const asked = (others: RequestList['others']): Answer => [200, { items: [], total: 0, others }]
const FILM_ASKED: RequestList['others'][number] = { metadata_id: 'm1', library_id: 'films', season: null }
const season = (n: number): RequestList['others'][number] => ({ metadata_id: 's1', library_id: 'tv', season: n })

test('card: a film another user asked for says so and offers no request', async () => {
  server({ 'GET /api/v1/requests': asked([FILM_ASKED]), 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Not in your library. Already requested on this server.'))
  expect(requestButtons()).toEqual([])
})

test('card: with one of two seasons asked for, the rest can still be requested', async () => {
  server({ 'GET /api/v1/requests': asked([season(1)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Some seasons are already requested on this server.'))
  expect(cardButton('Request More…')).toBeEnabled()
  expect(card().queryByRole('button', { name: 'Quick Request' })).toBeNull()
})

test('card: with every season of the default library asked for, only Request more… is left, for another library', async () => {
  server({ 'GET /api/v1/requests': asked([season(1), season(2)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Some seasons are already requested on this server.'))
  expect(cardButton('Request More…')).toBeEnabled()
})

test('dialog: a season another user asked for is marked, cannot be picked and is not sent', async () => {
  const moss = server({ 'GET /api/v1/requests': asked([season(1)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  const first = await screen.findByRole('checkbox', { name: 'Season 1' })
  await waitFor(() => expect(first).toBeDisabled())
  expect(first).not.toBeChecked()
  expect(screen.getByText('Requested')).toBeInTheDocument()
  expect(screen.getByRole('checkbox', { name: 'Season 2' })).toBeChecked()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'tv', seasons: [2] }]))
})

test('card: a request that another user made between the load and the press changes the card, with one message', async () => {
  let taken = false
  server({
    'GET /api/v1/requests': () => asked(taken ? [FILM_ASKED] : []),
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)],
    'POST /api/v1/requests': () => { taken = true; return refuse(409, 'request_exists', 'request: already requested') },
  })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(cardButton('Quick Request'))
  await waitFor(() => expect(screen.getByText('Not in your library. Already requested on this server.')).toBeInTheDocument())
  expect(card().queryByRole('alert')).toBeNull()
  expect(screen.queryByText(/Not requested/)).toBeNull()
  expect(requestButtons()).toEqual([])
})

/* ---- series: seasons, several requests, and what counts as in the library ---- */

const row = (playable: boolean) => [{ kind: 'series', id: 'lib1', library_id: 'tv', playable }]
const seriesMeta = (playable: boolean): Answer => [200, meta('s1', 'series', row(playable))]
const mine = (...items: Array<Partial<TitleRequest>>) => ({ items: items.map((r, i) => ({ ...created('pending'), id: `r${i}`, metadata_id: 's1', kind: 'episode', library_id: 'tv', ...r })), total: items.length, others: [] })
const options = (have: Record<number, number> = {}): Answer => {
  const seasons = GUIDE_SEASONS.map((s) => ({ ...s, available_count: have[s.number] ?? 0 }))
  const o = SERIES_OPTIONS(false, seasons)
  return [200, { ...o, seasons, libraries: [{ ...o.libraries[0]!, seasons }] }]
}

test('card: an approved series with nothing to play shows its request and Cancel, with Open beside it', async () => {
  server({ 'GET /api/v1/metadata/s1': seriesMeta(false), 'GET /api/v1/requests': [200, mine({ state: 'wanted', season: 1, episodes_total: 10, episodes_covered: 0 })], 'GET /api/v1/requests/options': options() })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Season 1 requested. kownip searches until it finds a release. 0 of 10 episodes.'))
  expect(screen.getByRole('status')).not.toHaveTextContent('In Your Library')
  expect(cardButton('Cancel Request for Season 1')).toBeEnabled()
  expect(card().getByRole('link', { name: 'Open' })).toHaveAttribute('href', '/title/lib1')
  expect(card().getByRole('link', { name: 'Open' })).not.toHaveClass('primary')
  expect(cardButton('Request More…')).toBeEnabled()
})

test('card: a series with some episodes reads as in the library, with the request beside it', async () => {
  server({ 'GET /api/v1/metadata/s1': seriesMeta(true), 'GET /api/v1/requests': [200, mine({ state: 'grabbed', season: 2, episodes_total: 8, episodes_covered: 3 })], 'GET /api/v1/requests/options': options({ 1: 10, 2: 3 }) })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('In your library. Season 2 requested. Found a release; downloading. 3 of 8 episodes.'))
  expect(card().getByRole('link', { name: 'Open' })).toHaveClass('primary')
  expect(card().queryByRole('button', { name: /Cancel/ })).toBeNull()
})

test('card: several open requests are all told, and Cancel names the seasons it takes', async () => {
  const moss = server({
    'GET /api/v1/requests': [200, mine({ season: 1 }, { season: 2 })], 'GET /api/v1/requests/options': options(),
    'DELETE /api/v1/requests/r0': [200, {}], 'DELETE /api/v1/requests/r1': [200, {}],
  })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Seasons 1 and 2 requested. Waiting for approval.'))
  // Every season but the specials is asked for: nothing is left.
  expect(card().queryByRole('button', { name: /^Request/ })).toBeNull()
  fireEvent.click(cardButton('Cancel Request for Seasons 1 and 2'))
  await waitFor(() => expect(moss.gets('/api/v1/requests')).toBeGreaterThan(1))
})

test('card: a library series with a season missing offers to request more, and the dialog ticks only that', async () => {
  const moss = server({ 'GET /api/v1/metadata/s1': seriesMeta(true), 'GET /api/v1/requests/options': options({ 1: 10 }) })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Request More…' }))
  const first = await screen.findByRole('checkbox', { name: 'Season 1' })
  expect(first).toBeDisabled()
  expect(screen.getByText('In Library')).toBeInTheDocument()
  expect(screen.getByRole('checkbox', { name: 'Season 2' })).toBeChecked()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'tv', seasons: [2] }]))
})

test('card: a series with every season in the library offers no request', async () => {
  server({ 'GET /api/v1/metadata/s1': seriesMeta(true), 'GET /api/v1/requests/options': options({ 1: 10, 2: 8 }) })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('In your library.')).toBeInTheDocument()
  await waitFor(() => expect(screen.queryByRole('button', { name: /Request/ })).toBeNull())
})

test('card: a film with a library row and no file is not in the library, and Open still leads to it', async () => {
  server({ 'GET /api/v1/metadata/m1': [200, meta('m1', 'movie', [{ kind: 'movie', id: 't9', library_id: 'films', playable: false }])], 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Not in your library. Not requested.'))
  expect(cardButton('Quick Request')).toBeEnabled()
  expect(card().getByRole('link', { name: 'Open' })).toHaveAttribute('href', '/title/t9')
})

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

test('search: an outside title says which library has a title with its name and year; the result and its card link to that title and still offer a request', async () => {
  localStorage.clear()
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
  fireEvent.click(outside.getByRole('button', { name: /^Night Train/ }))
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  expect(screen.getByRole('status')).toHaveTextContent('Not in your library. Not requested.')
  fireEvent.click(check(card()))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  localStorage.clear()
})

/** A request button of another component for the same title. */
function OtherRequest() {
  const quick = useCreateRequest('m1')
  return <button type="button" onClick={() => quick.mutate({ metadata_id: 'm1' })}>Elsewhere</button>
}
// The page behind an open dialog is hidden from roles, so the button is found by its text.
const elsewhere = () => screen.getByText('Elsewhere')

test('a request in flight in one component disables the request buttons of the card for that title', async () => {
  const post = held([201, created('pending')])
  const moss = server({ 'POST /api/v1/requests': post.reply })
  mount(<><RequestCard hit={FILM_HIT} onClose={vi.fn()} /><OtherRequest /></>)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(elsewhere())
  await waitFor(() => expect(cardButton('Quick Request')).toBeDisabled())
  expect(cardButton('Request…')).toBeDisabled()
  post.release()
  await waitFor(() => expect(moss.posts()).toHaveLength(1))
})

test('a request in flight elsewhere disables the Request button of the dialog', async () => {
  const post = held([201, created('pending')])
  server({ 'POST /api/v1/requests': post.reply, 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<><RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} /><OtherRequest /></>)
  await waitFor(() => expect(footButton('Request')).toBeEnabled())
  fireEvent.click(elsewhere())
  await waitFor(() => expect(footButton('Request')).toBeDisabled())
  post.release()
})

test('a request moss added to the library: the toast says so, Open goes to the title, and the details are read again', async () => {
  const moss = server({ 'POST /api/v1/requests': [201, { ...created('wanted'), title_id: 't5', searching: true }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  const before = moss.gets('/api/v1/metadata/m1')
  fireEvent.click(cardButton('Quick Request'))
  expect(await screen.findByText('Added to your library. Searching for releases.')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Open' })).toBeInTheDocument()
  await waitFor(() => expect(moss.gets('/api/v1/metadata/m1')).toBeGreaterThan(before))
})

test('a 200 answer (an open request already covers it) says "Already requested."', async () => {
  // The open record is a Quick request that moss has not split per season yet.
  const record = { ...created('wanted'), metadata_id: 's1', kind: 'episode', season: null }
  let open = false
  server({
    'GET /api/v1/requests': () => [200, { items: open ? [record] : [] }],
    'POST /api/v1/requests': () => { open = true; return [200, record] },
  })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(cardButton('Quick Request'))
  expect(await screen.findByText('Already requested.')).toBeInTheDocument()
  expect(await screen.findByText('Requested. kownip searches until it finds a release.')).toBeInTheDocument()
})

test('request_exists: "Already requested.", and the reloaded list shows the open request', async () => {
  let open = false
  server({
    'GET /api/v1/requests': () => [200, { items: open ? [created('wanted')] : [] }],
    'POST /api/v1/requests': () => { open = true; return refuse(409, 'request_exists', 'exists', { request_id: 'r1' }) },
  })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Quick Request')).toBeEnabled())
  fireEvent.click(cardButton('Quick Request'))
  expect(await screen.findByText('Already requested.')).toBeInTheDocument()
  expect(await screen.findByText('Requested. kownip searches until it finds a release.')).toBeInTheDocument()
  expect(card().queryByRole('button', { name: 'Quick Request' })).toBeNull()
})

/* ---- the dialog ---- */

test('dialog: the server dropdown shows the one server and is disabled', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  const serverPick = await screen.findByRole('group', { name: /^Server: / })
  expect(serverPick).toHaveAttribute('aria-disabled', 'true')
  expect(screen.getByText('kownip knows one server.')).toBeInTheDocument()
})

test('dialog without request_advanced: only the library and the seasons, and the body has only those', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  expect(await screen.findByRole('button', { name: 'Library: TV' })).toBeInTheDocument()
  for (const name of [/^Quality Profile/, /^Download Client/, /^Monitor/, /^Series Type/]) expect(screen.queryByRole('button', { name })).toBeNull()
  expect(screen.queryByLabelText('Tags')).toBeNull()
  expect(screen.queryByLabelText('Folder Name')).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Search Now' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'More Options' })).toBeNull()
  // Specials are not picked by default; seasons 1 and 2 are.
  expect(screen.getByRole('checkbox', { name: 'Specials' })).not.toBeChecked()
  expect(screen.getByRole('checkbox', { name: 'Season 1' })).toBeChecked()
  expect(seasonRow('Season 1')).toEqual(['Season 1', '10 episodes', '2019'])
  fireEvent.click(screen.getByRole('checkbox', { name: 'Season 2' }))
  fireEvent.click(screen.getByRole('button', { name: 'Library: TV' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'anime', seasons: [1] }]))
})

test('dialog: the seasons follow the library, so a library holding the series in absolute order lists its own', async () => {
  const absolute = [{ number: 1, name: 'Season 1', episode_count: 18, available_count: 0, air_date: '2019-04-01' }]
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false, absolute)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  await screen.findByRole('checkbox', { name: 'Season 1' })
  expect(seasonRow('Season 1')).toEqual(['Season 1', '10 episodes', '2019'])
  fireEvent.click(screen.getByRole('button', { name: 'Library: TV' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  await waitFor(() => expect(seasonRow('Season 1')).toEqual(['Season 1', '18 episodes', '2019']))
  expect(screen.queryByRole('checkbox', { name: 'Season 2' })).toBeNull()
  expect(screen.getByRole('checkbox', { name: 'Season 1' })).toBeChecked()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'anime', seasons: [1] }]))
})

test('dialog: a series with no season picked cannot be requested', async () => {
  server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  // Partly picked (no specials): the first click picks every season, the second clears them.
  fireEvent.click(await screen.findByRole('checkbox', { name: 'All Seasons' }))
  expect(screen.getByRole('checkbox', { name: 'Specials' })).toBeChecked()
  fireEvent.click(screen.getByRole('checkbox', { name: 'All Seasons' }))
  expect(footButton('Select Seasons')).toBeDisabled()
  expect(within(foot()).queryByRole('button', { name: 'Request' })).toBeNull()
  fireEvent.click(screen.getByRole('checkbox', { name: 'Season 2' }))
  expect(footButton('Request')).toBeEnabled()
})

test('dialog, series with request_advanced: the body has the changed advanced fields', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(true)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Quality Profile: HD-1080p' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Ultra-HD' }))
  fireEvent.change(screen.getByLabelText('Tags'), { target: { value: 'kids' } })
  await openMore()
  fireEvent.click(screen.getByRole('button', { name: 'Download Client: Automatic' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'SABnzbd (Usenet)' }))
  fireEvent.click(screen.getByRole('button', { name: 'Monitor: All Episodes' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Future Episodes' }))
  fireEvent.click(screen.getByRole('button', { name: 'Monitor New Seasons: Automatic' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'None' }))
  fireEvent.click(screen.getByRole('button', { name: 'Series Type: Standard' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Anime' }))
  fireEvent.change(screen.getByLabelText('Folder Name'), { target: { value: 'Ashfall (2019)' } })
  fireEvent.click(screen.getByRole('switch', { name: 'Search Now' }))
  expect(screen.queryByRole('button', { name: /^Minimum Availability/ })).toBeNull()
  done()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{
    metadata_id: 's1', library_id: 'tv', seasons: [1, 2], profile_id: 'p2', client_id: 'c1', tags: ['kids'], folder: 'Ashfall (2019)',
    search: false, monitor: 'future', monitor_new_seasons: 'none', series_type: 'anime',
  }]))
})

test('dialog, film with request_advanced: minimum availability and no series fields', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.click(await screen.findByRole('button', { name: 'Minimum Availability: Released' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'In Cinemas' }))
  expect(screen.queryByRole('button', { name: /^Monitor/ })).toBeNull()
  expect(screen.queryByRole('button', { name: /^Series Type/ })).toBeNull()
  done()
  expect(screen.queryByRole('group', { name: 'Seasons' })).toBeNull()
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 'm1', library_id: 'films', minimum_availability: 'in_cinemas' }]))
})

test('dialog: a bad folder name is refused before it is sent', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.change(await screen.findByLabelText('Folder Name'), { target: { value: 'Films/Night Train' } })
  expect(screen.getByRole('alert')).toHaveTextContent('cannot contain "/"')
  done()
  expect(screen.getByRole('button', { name: 'More Options' })).toHaveAccessibleDescription('Check the folder name.')
  expect(footButton('Request')).toBeDisabled()
  expect(moss.posts()).toEqual([])
})

test('dialog: folder_taken shows under the folder field', async () => {
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)],
    'POST /api/v1/requests': refuse(409, 'folder_taken', 'taken', { field: 'folder', path: 'Night Train (2020)' }),
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.change(await screen.findByLabelText('Folder Name'), { target: { value: 'Night Train (2020)' } })
  done()
  expect(screen.queryByLabelText('Folder Name')).toBeNull()
  fireEvent.click(footButton('Request'))
  expect(await screen.findByText('The folder "Night Train (2020)" holds other files. Choose another folder.')).toBeInTheDocument()
  expect(screen.getByRole('dialog', { name: 'More Options' })).toBeInTheDocument()
  expect(screen.getByLabelText('Folder Name')).toHaveFocus()
})

test('dialog: an invalid client shows under the client field', async () => {
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)],
    'POST /api/v1/requests': refuse(400, 'invalid_request', 'The download client cannot take this title.', { field: 'client_id' }),
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.click(await screen.findByRole('button', { name: 'Download Client: Automatic' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'SABnzbd (Usenet)' }))
  done()
  fireEvent.click(footButton('Request'))
  expect(await screen.findByText('The download client cannot take this title.')).toBeInTheDocument()
  expect(within(foot()).queryByRole('alert')).toBeNull()
})

test('dialog: missing_permission names the field in the footer', async () => {
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)],
    'POST /api/v1/requests': refuse(403, 'missing_permission', 'no', { permission: 'request_advanced', field: 'minimum_availability' }),
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await openMore()
  fireEvent.click(await screen.findByRole('button', { name: 'Minimum Availability: Released' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Announced' }))
  done()
  fireEvent.click(footButton('Request'))
  expect(await within(foot()).findByRole('alert')).toHaveTextContent('You do not have permission to set the minimum availability.')
})

test('dialog: options that cannot load show the reason', async () => {
  server({ 'GET /api/v1/requests/options': refuse(400, 'invalid_request', 'Unknown title.') })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  expect(await screen.findByRole('alert')).toHaveTextContent('Unknown title.')
  expect(footButton('Request')).toBeDisabled()
})

/* ---- the dialog's two views ---- */

const ADVANCED_SELECTS = [/^Download Client/, /^Monitor:/, /^Monitor New Seasons/, /^Series Type/]

test('dialog: the advanced fields are in More options, not in the first view, and Tags are in the first view', async () => {
  server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(true)] })
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={vi.fn()} />)
  expect(await screen.findByRole('dialog', { name: 'Request Series' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Quality Profile: HD-1080p' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'More Options' })).toHaveAccessibleDescription('Download client, monitoring, folder name')
  expect(screen.getByLabelText('Tags')).toBeInTheDocument()
  for (const name of ADVANCED_SELECTS) expect(screen.queryByRole('button', { name })).toBeNull()
  expect(screen.queryByLabelText('Folder Name')).toBeNull()
  expect(screen.queryByRole('switch', { name: 'Search Now' })).toBeNull()
  expect(screen.queryByRole('group', { name: /^Server: / })).toBeNull()

  await openMore()
  expect(screen.getByRole('dialog', { name: 'More Options' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Download Client: Automatic' })).toHaveFocus()
  for (const name of ADVANCED_SELECTS) expect(screen.getByRole('button', { name })).toBeInTheDocument()
  expect(screen.getByLabelText('Folder Name')).toBeInTheDocument()
  expect(screen.queryByLabelText('Tags')).toBeNull()
  expect(screen.getByRole('switch', { name: 'Search Now' })).toBeInTheDocument()
  expect(screen.queryByRole('checkbox', { name: 'Season 1' })).toBeNull()
  expect(within(foot()).queryByRole('button', { name: 'Request' })).toBeNull()
})

test.each([
  ['Escape', () => fireEvent.keyDown(screen.getByLabelText('Folder Name'), { key: 'Escape' })],
  ['a close request', () => fireEvent(screen.getByRole('dialog'), new Event('cancel', { cancelable: true }))],
  ['the back arrow', () => fireEvent.click(screen.getByRole('button', { name: 'Back to the Request' }))],
])('dialog: %s in More options goes back to the request and keeps the choices', async (_how, close) => {
  const moss = server({ 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(true)] })
  const onClose = vi.fn()
  mount(<RequestDialog metadataId="s1" title="Ashfall" onClose={onClose} />)
  fireEvent.click(await screen.findByRole('checkbox', { name: 'Season 2' }))
  // A tag that is typed and not added stays too.
  fireEvent.change(screen.getByLabelText('Tags'), { target: { value: 'kids' } })
  await openMore()
  fireEvent.click(screen.getByRole('switch', { name: 'Search Now' }))
  close()
  expect(onClose).not.toHaveBeenCalled()
  expect(screen.getByRole('dialog', { name: 'Request Series' })).toBeInTheDocument()
  const more = screen.getByRole('button', { name: 'More Options' })
  expect(more).toHaveFocus()
  expect(more).toHaveAccessibleDescription('Changed: Search Now')
  expect(screen.getByRole('checkbox', { name: 'Season 2' })).not.toBeChecked()
  expect(screen.getByLabelText('Tags')).toHaveValue('kids')
  fireEvent.click(footButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'tv', seasons: [1], tags: ['kids'], search: false }]))
})

test('dialog: on a phone a close in More options closes the whole dialog, and the back arrow goes back', async () => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === PHONE_QUERY, addEventListener: vi.fn(), removeEventListener: vi.fn() }))
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  const onClose = vi.fn()
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={onClose} />)
  await openMore()
  fireEvent.click(screen.getByRole('button', { name: 'Back to the Request' }))
  expect(onClose).not.toHaveBeenCalled()
  await openMore()
  fireEvent.keyDown(screen.getByLabelText('Folder Name'), { key: 'Escape' })
  expect(onClose).toHaveBeenCalledTimes(1)
})

test('dialog: a typed tag that is not valid is shown on the first view and is not sent', async () => {
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(true)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  fireEvent.change(await screen.findByLabelText('Tags'), { target: { value: 'not_valid!' } })
  fireEvent.click(footButton('Request'))
  expect(screen.getByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(screen.getByRole('alert')).toBeInTheDocument()
  expect(screen.getByLabelText('Tags')).toHaveFocus()
  expect(moss.posts()).toEqual([])
})

test('dialog: the poster of the title is behind the header, and a title without one has no picture', async () => {
  vi.stubGlobal('devicePixelRatio', 1)
  server({
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)],
    'GET /api/v1/metadata/m1': [200, { ...meta('m1', 'movie'), poster_url: '/images/movies/m1/poster' }],
  })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await waitFor(() => expect(document.querySelector('.drawer img')).toHaveAttribute('src', '/images/movies/m1/poster?w=960'))
  cleanup()
  const moss = server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestDialog metadataId="m1" title="Night Train" onClose={vi.fn()} />)
  await screen.findByRole('dialog', { name: 'Request Movie' })
  await waitFor(() => expect(moss.gets('/api/v1/metadata/m1')).toBe(1))
  expect(document.querySelector('.drawer img')).toBeNull()
})

/* ---- the body and the folder rule ---- */

test('requestBody: the defaults give the library and seasons only', () => {
  const o = SERIES_OPTIONS(true)
  expect(requestBody(o, draftFrom(o))).toEqual({ metadata_id: 's1', library_id: 'tv', seasons: [1, 2] })
  const f = FILM_OPTIONS(true)
  expect(requestBody(f, draftFrom(f))).toEqual({ metadata_id: 'm1', library_id: 'films' })
})

test('requestBody: the library profile is not sent as a pick, and advanced fields never go without the permission', () => {
  const o = SERIES_OPTIONS(true)
  expect(requestBody(o, { ...draftFrom(o), library_id: 'anime', profile_id: 'p2' })).toEqual({ metadata_id: 's1', library_id: 'anime', seasons: [1, 2] })
  const basic = SERIES_OPTIONS(false)
  expect(requestBody(basic, { ...draftFrom(basic), search: false, monitor: 'none', folder: 'X' })).toEqual({ metadata_id: 's1', library_id: 'tv', seasons: [1, 2] })
})

test('folderProblem: one path segment', () => {
  expect(folderProblem('')).toBeNull()
  expect(folderProblem('Night Train (2020)')).toBeNull()
  expect(folderProblem('.')).toMatch(/"\."/)
  expect(folderProblem('..')).toMatch(/"\.\."/)
  expect(folderProblem('a\\b')).toMatch(/cannot contain/)
  expect(folderProblem('a\u0001b')).toMatch(/control/)
  expect(folderProblem('é'.repeat(128))).toMatch(/too long/)
})

test('requestStateText: a series request adds its episode count; a partly found one reads Not found yet with the reason and the next try', () => {
  const now = Date.parse('2026-11-27T12:00:00Z')
  const r = (over: object) => ({ ...created('wanted'), kind: 'episode', ...over }) as unknown as TitleRequest
  expect(requestStateText(r({ state: 'grabbed', episodes_total: 12, episodes_covered: 6 }), now)).toBe('Found a release; downloading. 6 of 12 episodes.')
  expect(requestStateText(r({ episodes_total: 12, episodes_covered: 8, reason: 'No release found yet for 4 of 12 episodes (E2–E5)', next_search_at: '2026-11-27T12:10:00Z' }), now))
    .toBe('Not found yet. No release found yet for 4 of 12 episodes (E2–E5). Tries again in 10 min. 8 of 12 episodes.')
  expect(requestStateText(r({ episodes_total: 12, episodes_covered: 0 }), now)).toBe('Requested. kownip searches until it finds a release. 0 of 12 episodes.')
  // A film and a single episode: no count.
  expect(requestStateText(created('grabbed') as unknown as TitleRequest, now)).toBe('Found a release; downloading.')
  expect(requestStateText(r({ state: 'grabbed', episodes_total: 1, episodes_covered: 0 }), now)).toBe('Found a release; downloading.')
})

test('search page: an emoji in the address says nothing was found, without a search or an error', async () => {
  server({})
  mount(<SearchPage />, `/search?${new URLSearchParams({ q: '🎬' })}`)
  expect(await screen.findByText('No library has a match.')).toBeInTheDocument()
  expect(screen.queryByText(/Couldn't search/)).toBeNull()
  expect(screen.getByRole('searchbox', { name: 'Search' })).toHaveAttribute('maxLength', '200')
  expect(vi.mocked(fetch).mock.calls.map(([url]) => String(url)).filter((url) => url.includes('/search'))).toEqual([])
})
