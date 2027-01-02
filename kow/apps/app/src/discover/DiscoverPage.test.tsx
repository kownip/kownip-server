// Discover: the rows moss made, what a title of each kind opens, and what the page says while there are none.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useNavigate } from 'react-router'
import { AuthProvider, ToastProvider, readStored, writeStored, type DiscoverAnswer, type SearchHit } from '@kow/shared'
import { acquisitionClient } from '../testAcquisition'
import { BADGE_CHOICES } from '../badges/model'
import { waiting } from '../queries/discover'
import { DiscoverPage } from './DiscoverPage'
import { DISCOVER_CHOICES, genreName, parseTopic, topicName } from './topics'

const asked: string[] = []
beforeEach(() => { asked.length = 0; vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear() })

const hit = (id: string, title: string, extra: Partial<SearchHit> = {}): SearchHit =>
  ({ kind: 'series', id, title, subtitle: '2024 · Not in your libraries', year: 2024, tier: 'other', matched: 'title', discovery: true, ...extra })
const held = hit('t1', 'Foundation', { discovery: undefined, library_id: 'tv', library_name: 'TV' })

const PAGE: DiscoverAnswer = {
  status: 'ready', built_at: '2027-01-01T00:00:00Z', genres: [], studios: [], languages: [], eras: [],
  rows: [
    { id: 'mystery-shows', kind: 'taste', title: 'Mystery Shows', topic: { type: 'shows', genre: 'mystery' }, because: ['Silo', 'Severance', 'Lost'], best: 'd1', items: [{ ...hit('d1', 'Dark Matter'), match: { percent: 87, because: ['Silo', 'Severance'] }, showcase: { genres: ['Drama'], rating: { source: 'tmdb', value: 8.24, votes: 900 } } }, held] },
    { id: 'netflix', kind: 'service', title: 'Popular on Netflix', because: [], items: [hit('d2', 'Night Train', { kind: 'movie' })] },
  ],
}

const GENRES = [{ id: 'anime', name: 'Anime' }, { id: 'crime', name: 'Crime' }, { id: 'noir', name: 'Noir' }]
const TOPIC: DiscoverAnswer = {
  ...PAGE, genres: GENRES, languages: [{ code: 'fr', name: 'French' }, { code: 'ko', name: 'Korean' }], eras: [{ id: 'latest', name: 'Latest Releases' }, { id: 'spring-2027', name: 'Spring 2027' }, { id: 'fall-2026', name: 'Fall 2026' }, { id: 'before-1980', name: 'Before 1980' }],
  rows: GENRES.slice(1).map(({ id, name }) => ({ id, kind: 'genre' as const, title: name, topic: { type: 'movies', genre: id }, because: [], items: [hit(`g-${id}`, `${name} Film`, { kind: 'movie' })] })),
}
const STUDIOS = [{ id: 'a24', name: 'A24' }, { id: 'new-line-cinema', name: 'New Line Cinema' }]
/** What moss answers for one genre: its own titles in groups, and a row of a studio unless it is of one. */
const genrePage = (type: 'movies' | 'shows', genre: string, studio: string | null): DiscoverAnswer => {
  const of = studio ?? genre
  const studioRow = { id: 'a24', kind: 'studio' as const, title: 'A24', topic: { type, genre, studio: 'a24' }, because: [], items: [hit(`s-${genre}`, `A24 ${genre}`, { kind: 'movie' })] }
  return { ...TOPIC, studios: STUDIOS, rows: [{ id: 'popular', kind: 'group', title: 'Most Popular', because: [], items: [hit(`o-${of}`, `Only ${of}`, { kind: 'movie' })] }, ...(studio ? [] : [studioRow])] }
}

function Back() {
  const navigate = useNavigate()
  return <button type="button" onClick={() => void navigate(-1)}>Browser Back</button>
}

function mount(answer: DiscoverAnswer, at = '/discover', pinned: unknown[] = [], view?: string) {
  writeStored(BADGE_CHOICES, {})
  localStorage.setItem(DISCOVER_CHOICES.key, JSON.stringify({ pinned, view }))
  vi.stubGlobal('fetch', vi.fn((input: RequestInfo | URL) => {
    const url = input instanceof Request ? input.url : String(input)
    if (url.includes('/api/v1/discover')) { const { search, searchParams: of } = new URL(url, 'http://x'); asked.push(search); const genre = of.get('genre'); return Promise.resolve(Response.json(genre ? genrePage(of.get('type') as 'movies', genre, of.get('studio')) : url.includes('type=') ? TOPIC : answer)) }
    if (url.includes('/api/v1/auth/me')) return Promise.resolve(Response.json({ id: 'u1', username: 'ann', display_name: 'Ann', is_admin: false }))
    if (url.includes('/api/v1/requests?') || url.endsWith('/api/v1/requests')) return Promise.resolve(Response.json({ items: [], others: [{ metadata_id: 'd2' }], next_cursor: null }))
    return Promise.resolve(Response.json({ error: { code: 'not_found', message: '' } }, { status: 404 }))
  }))
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } })
  render(
    <QueryClientProvider client={client}><AuthProvider><ToastProvider>
      <MemoryRouter initialEntries={[at]} useTransitions={false}><DiscoverPage /><Back /></MemoryRouter>
    </ToastProvider></AuthProvider></QueryClientProvider>,
  )
}

test('each row has its name, what led to it, and its titles', async () => {
  mount(PAGE)
  const row = await screen.findByRole('region', { name: 'Mystery Shows' })
  expect(within(row).getByText('Because you watched Silo, Severance, and Lost')).toBeInTheDocument()
  expect(within(row).getByRole('button', { name: /Dark Matter/ })).not.toHaveTextContent('Not in')
  expect(within(row).getByRole('button', { name: /Foundation, 2024, In Library/ })).toBeInTheDocument()
  // The best rated title says so, and each score shows.
  expect(within(row).getByRole('button', { name: /Dark Matter.*best rated of Mystery Shows.*8\.2 on TMDB/ })).toBeInTheDocument()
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

const headings = () => screen.getAllByRole('region').map((row) => within(row).getByRole('heading').textContent)
const genreButton = (name: string) => screen.findByRole('button', { name: `Genre: ${name}` })
/** Opens the menu of genres, which says what is chosen now, and takes another one. */
const chooseGenre = async (from: string, to: string) => {
  fireEvent.click(await genreButton(from))
  fireEvent.click(screen.getByRole('menuitemradio', { name: to }))
}

const rowLink = (name: string) => within(screen.getByRole('region', { name })).getByRole('link', { name })

test('a chosen genre shows only its own titles, in every view', async () => {
  mount(PAGE, '/discover?type=movies')
  await screen.findByRole('region', { name: 'Crime' })
  expect(headings()).toEqual(['Crime', 'Noir'])
  expect(screen.getByRole('tab', { name: 'Movies' })).toHaveAttribute('aria-selected', 'true')
  await chooseGenre('All Genres', 'Noir')
  await screen.findByRole('region', { name: 'Most Popular' })
  expect(asked).toEqual(['?type=movies', '?type=movies&genre=noir'])
  expect(headings()).toEqual(['Most Popular', 'A24'])
  expect(await genreButton('Noir')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('radio', { name: 'Shelves' }))
  await vi.waitFor(() => expect(screen.getByRole('radio', { name: 'Shelves' })).toBeChecked())
  expect(screen.getByRole('button', { name: /Only noir/ })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: /Crime Film/ })).toBeNull()
})

test('the name of a studio opens only its titles, and the menu leads back to the whole genre', async () => {
  mount(PAGE, '/discover?type=movies&genre=noir&language=fr')
  await screen.findByRole('region', { name: 'A24' })
  fireEvent.click(rowLink('A24'))
  await screen.findByRole('button', { name: /Only a24/ })
  expect(asked.at(-1)).toBe('?type=movies&genre=noir&studio=a24&language=fr')
  // A genre with the same studios keeps it, and one without drops it.
  await chooseGenre('Noir', 'Crime')
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=movies&genre=crime&studio=a24&language=fr'))
  fireEvent.click(await screen.findByRole('button', { name: 'Studio: A24' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'All Studios' }))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=movies&genre=crime&language=fr'))
  fireEvent.click(await screen.findByRole('button', { name: 'Studio: All Studios' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'New Line Cinema' }))
  await vi.waitFor(() => expect(asked.at(-1)).toContain('studio=new-line-cinema'))
  await chooseGenre('Crime', 'Anime')
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=movies&genre=anime'))
})

test('the name of a row opens its genre with the language and years that are set, and Back returns', async () => {
  mount(PAGE, '/discover?type=movies&language=fr&era=before-1980')
  await screen.findByRole('region', { name: 'Noir' })
  fireEvent.click(rowLink('Noir'))
  await screen.findByRole('region', { name: 'Most Popular' })
  expect(asked.at(-1)).toBe('?type=movies&genre=noir&language=fr&era=before-1980')
  // A part of a genre has no page of its own.
  expect(within(screen.getByRole('region', { name: 'Most Popular' })).queryByRole('link')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Browser Back' }))
  await screen.findByRole('region', { name: 'Crime' })
  cleanup()
  mount(PAGE)
  await screen.findByRole('region', { name: 'Mystery Shows' })
  fireEvent.click(rowLink('Mystery Shows'))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=shows&genre=mystery'))
})

test('the button names a genre inside anime, and the menu marks Anime', async () => {
  mount(PAGE, '/discover?type=shows&genre=adventure-anime&language=fr')
  await screen.findByRole('region', { name: 'Most Popular' })
  // Anime is only Japanese, so the language goes.
  expect(asked).toEqual(['?type=shows&genre=adventure-anime'])
  fireEvent.click(await genreButton('Adventure Anime'))
  expect(screen.getByRole('menuitemradio', { name: 'Anime' })).toBeChecked()
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Anime' }))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=shows&genre=anime'))
})

test('a season is chosen beside the genre, and a pin of it is a tab', async () => {
  mount(PAGE, '/discover?type=shows&genre=anime&era=before-1980')
  await screen.findByRole('region', { name: 'Most Popular' })
  // Anime is only Japanese.
  expect(screen.queryByRole('button', { name: /Language/ })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Released: Before 1980' }))
  expect(screen.getAllByRole('menuitemradio').map((item) => item.textContent)).toEqual(['Any Time', 'Custom Range…', 'Latest Releases', 'Spring 2027', 'Fall 2026', 'Before 1980'])
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Fall 2026' }))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=shows&genre=anime&era=fall-2026'))
  fireEvent.click(await screen.findByRole('button', { name: 'Pin' }))
  expect(screen.getByRole('tab', { name: 'Fall 2026 Anime Shows' })).toHaveAttribute('aria-selected', 'true')
  // Another genre keeps the season.
  await chooseGenre('Anime', 'Crime')
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=shows&genre=crime&era=fall-2026'))
})

test('a person sets the first and the last day', async () => {
  mount(PAGE, '/discover?type=movies&genre=noir')
  fireEvent.click(await screen.findByRole('button', { name: 'Released: Any Time' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Custom Range…' }))
  const show = await screen.findByRole('button', { name: 'Show' })
  expect(show).toBeDisabled()
  fireEvent.change(screen.getByLabelText('From'), { target: { value: '2020-03-01' } })
  fireEvent.change(screen.getByLabelText('To'), { target: { value: '2019-03-01' } })
  expect(screen.getByText('The last day is before the first.')).toBeInTheDocument()
  expect(show).toBeDisabled()
  fireEvent.change(screen.getByLabelText('To'), { target: { value: '2021-08-31' } })
  fireEvent.click(show)
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=movies&genre=noir&era=2020-03-01..2021-08-31'))
  expect(screen.queryByRole('button', { name: 'Show' })).toBeNull()
  // It opens again with the days that are set.
  fireEvent.click(screen.getByRole('button', { name: 'Released: Mar 1, 2020 – Aug 31, 2021' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Custom Range…' }))
  expect(await screen.findByLabelText('From')).toHaveValue('2020-03-01')
})

test('a rating narrows the page, and its pin is another tab than the one without', async () => {
  mount(PAGE, '/discover?type=movies&genre=noir', [{ type: 'movies', genre: 'noir' }, { type: 'movies', genre: 'noir', rating: 7 }])
  fireEvent.click(await screen.findByRole('button', { name: 'Rating: Any Rating' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Rated 7+' }))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=movies&genre=noir&rating=7'))
  expect(screen.getByRole('tab', { name: 'Noir Movies Rated 7+' })).toHaveAttribute('aria-selected', 'true')
  expect(parseTopic({ type: 'movies', rating: '5' })).toEqual({ type: 'movies' })
})

test('the language is a button of its own', async () => {
  mount(PAGE, '/discover?type=movies&language=fr&era=before-1980')
  fireEvent.click(await screen.findByRole('button', { name: 'Language: French' }))
  fireEvent.click(await screen.findByRole('menuitemradio', { name: 'Korean' }))
  await vi.waitFor(() => expect(asked.at(-1)).toBe('?type=movies&language=ko&era=before-1980'))
})

test('a pinned topic is a tab of its own, and a type alone cannot be pinned', async () => {
  mount(PAGE, '/discover?type=movies')
  await screen.findByRole('region', { name: 'Crime' })
  expect(screen.queryByRole('button', { name: /Pin/ })).toBeNull()
  await chooseGenre('All Genres', 'Noir')
  fireEvent.click(await screen.findByRole('button', { name: 'Pin' }))
  expect(screen.getByRole('tab', { name: 'Noir Movies' })).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(screen.getByRole('tab', { name: 'For You' }))
  await screen.findByRole('region', { name: 'Mystery Shows' })
  expect(screen.queryByRole('button', { name: /Pin/ })).toBeNull()
  fireEvent.click(screen.getByRole('tab', { name: 'Noir Movies' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Pinned' }))
  expect(screen.queryByRole('tab', { name: 'Noir Movies' })).toBeNull()
})

test('pins of an older kownip become the same topics, and no tab is there twice', async () => {
  const old = [
    { type: 'anime' }, { type: 'films' }, { type: 'series', language: 'fr', genre: 'Noir' }, { type: 'shows', language: 'fr', genre: 'noir' },
    { type: 'anime', genre: 'Isekai' }, { type: 'films', genre: 'Action & Adventure', era: 'before-1980' },
  ]
  mount(PAGE, '/discover', old)
  await screen.findByRole('region', { name: 'Mystery Shows' })
  const tabs = screen.getAllByRole('tab')
  expect(tabs.map((tab) => tab.textContent)).toEqual(['For You', 'Movies', 'Shows', 'Anime Shows', 'French Noir Shows', 'Isekai Anime Shows', 'Action & Adventure Movies Before 1980'])
  expect(new Set(tabs.map((tab) => tab.id)).size).toBe(tabs.length)
})

test('a topic has a name', () => {
  expect(topicName({ type: 'shows', genre: 'anime', studio: 'mappa' })).toBe('MAPPA Anime Shows')
  expect(topicName({ type: 'shows', language: 'fr', genre: 'noir' })).toBe('French Noir Shows')
  expect(topicName({ type: 'movies', era: '1980s', language: 'zh' })).toBe('1980s Chinese Movies')
  expect(topicName({ type: 'shows', era: 'fall-2026', genre: 'anime' })).toBe('Fall 2026 Anime Shows')
  expect(topicName({ type: 'movies', era: 'latest' })).toBe('Latest Movies')
  expect(['sci-fi-fantasy-anime', 'slice-of-life-anime', 'high-school', 'cartoons'].map(genreName)).toEqual(['Sci-Fi & Fantasy Anime', 'Slice of Life Anime', 'High School', 'Cartoons'])
})

test('an old address opens the same page', () => {
  expect(parseTopic({ type: 'anime', genre: 'Action & Adventure', language: 'ja' })).toEqual({ type: 'shows', genre: 'adventure-anime' })
  expect(parseTopic({ type: 'series', genre: 'Historical' })).toEqual({ type: 'shows', genre: 'history' })
  expect(parseTopic({ type: 'films', genre: 'Sci-Fi & Fantasy', era: '1800s', language: 'French' })).toEqual({ type: 'movies', genre: 'sci-fi-fantasy' })
  expect(parseTopic({ type: 'cartoons' })).toEqual({ type: 'shows', genre: 'cartoons' })
  expect(parseTopic({ language: 'fr' })).toBeUndefined()
  // An older season keeps its page, and what is no season has none.
  for (const era of ['fall-2019', '2019', '2020s', '1980s']) expect(parseTopic({ type: 'shows', era })).toEqual({ type: 'shows', era })
  expect(topicName({ type: 'shows', era: '2019', genre: 'anime' })).toBe('2019 Anime Shows')
  expect(topicName({ type: 'shows', era: '2019-03-01..2019-08-31', genre: 'anime' })).toBe('Anime Shows Mar 1 – Aug 31, 2019')
  for (const era of ['2019-02-30..2019-03-01', '2020-01-01..2019-01-01', '2019-01-01..']) expect(parseTopic({ type: 'shows', era })).toEqual({ type: 'shows' })
  expect(parseTopic({ type: 'shows', era: 'autumn-2026' })).toEqual({ type: 'shows' })
  // A studio needs a genre.
  expect(parseTopic({ type: 'movies', studio: 'a24' })).toEqual({ type: 'movies' })
})

test('the card says how close the title is to what the person watches, and the posters do not', async () => {
  mount(PAGE)
  const poster = await screen.findByRole('button', { name: /Dark Matter/ })
  expect(poster).not.toHaveTextContent('match')
  fireEvent.click(poster)
  const card = await screen.findByRole('dialog')
  expect(within(card).getByText('87% match')).toBeInTheDocument()
  expect(card).toHaveTextContent('Because you watched Silo and Severance')
  cleanup()
  // A low number would speak against the title.
  const row = PAGE.rows[0]!
  mount({ ...PAGE, rows: [{ ...row, items: [{ ...row.items[0]!, match: { percent: 69, because: ['Silo'] } }] }] })
  fireEvent.click(await screen.findByRole('button', { name: /Dark Matter/ }))
  const low = await screen.findByRole('dialog')
  expect(low).toHaveTextContent('Because you watched Silo')
  expect(low).not.toHaveTextContent('% match')
  cleanup()
  // A title that is close to nothing they watch has neither.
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

test('the view goes with the account, and the view that is gone shows bands', async () => {
  mount(PAGE)
  await screen.findByRole('region', { name: 'Mystery Shows' })
  expect(screen.getAllByRole('radio')).toHaveLength(2)
  const shelves = { ...readStored(DISCOVER_CHOICES), view: 'shelves' as const }
  fireEvent.click(screen.getByRole('radio', { name: 'Shelves' }))
  await vi.waitFor(() => expect(readStored(DISCOVER_CHOICES)).toEqual(shelves))
  expect(await screen.findByRole('region', { name: 'Mystery Shows' })).toBeInTheDocument()
  cleanup()
  mount(PAGE, '/discover', [], 'wall')
  await screen.findByRole('region', { name: 'Mystery Shows' })
  expect(screen.getByRole('radio', { name: 'Bands' })).toBeChecked()
})

test('the rows of a new page fly in one by one, each when it is on the screen, and only once', async () => {
  let tell: (rows: [HTMLElement, boolean][]) => void = () => {}
  vi.stubGlobal('IntersectionObserver', class {
    constructor(callback: IntersectionObserverCallback, options?: IntersectionObserverInit) {
      // The one of the rows, not those of the lights.
      if (options) tell = (rows) => callback(rows.map(([target, isIntersecting]) => ({ target, isIntersecting }) as unknown as IntersectionObserverEntry), this as unknown as IntersectionObserver)
    }
    observe() {}
    unobserve() {}
    disconnect() {}
  })
  const row = (name: string) => screen.getByRole('region', { name })
  // No other test opens this page.
  mount(PAGE, '/discover?type=movies&rating=6')
  const first = await screen.findByRole('region', { name: 'Crime' })
  const second = row('Noir')
  const states = () => [first, second].map((el) => el.dataset.arrive)
  expect(states()).toEqual(['later', 'later'])
  tell([[second, false]])
  expect(states()).toEqual(['later', 'later'])
  // The upper one is first, in whatever order the browser tells of them.
  tell([[second, true], [first, true]])
  expect(states()).toEqual(['now', 'now'])
  const wait = (el: HTMLElement) => Number(el.style.getPropertyValue('--dv-wait'))
  expect(wait(second)).toBeGreaterThan(wait(first))
  // The end of a picture in it is not its own.
  fireEvent.animationEnd(first.querySelector('li')!)
  expect(states()).toEqual(['now', 'now'])
  fireEvent.animationEnd(first)
  expect(states()).toEqual([undefined, 'now'])
  // In the other view that row is there at once, and the one that was not done comes in.
  fireEvent.click(screen.getByRole('radio', { name: 'Shelves' }))
  await vi.waitFor(() => expect(row('Crime')).not.toBe(first))
  expect([row('Crime'), row('Noir')].map((el) => el.dataset.arrive)).toEqual([undefined, 'later'])
})
