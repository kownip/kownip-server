// The window of a title (its hero, scenes and shelves) and the Request dialog: the window's states, the quick request body, the dialog's body per kind,
// the single-server dropdown, the advanced fields only with `request_advanced`, and moss's refusals.
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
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
  metadata_id: 's1', kind: 'series', advanced, needs_approval: false,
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
  metadata_id: 'm1', kind: 'movie', advanced, needs_approval: false,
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
const scene = (role: 'shown' | 'under' | 'next') => document.querySelector<HTMLImageElement>(`[data-scene="${role}"]`)
const sceneName = (role: 'shown' | 'under' | 'next') => scene(role)?.getAttribute('src')
/** The next scene loads. */
const sceneLoads = () => fireEvent.load(scene('next')!)
const bars = () => within(screen.getByRole('group', { name: 'Scenes' })).getAllByRole('button')
/** The time of the scene is over: the animation of its bar ends. */
const barEnds = () => animationEnds(document.querySelector('[data-fill="runs"]')!, 'rqr-fill')
/** jsdom knows no animations: React listens for the old name there, and the animation's name is put on a plain event. */
const animationEnds = (on: Element, animationName: string) => fireEvent(on, Object.assign(new Event('webkitAnimationEnd', { bubbles: true }), { animationName }))
const fact = (name: string) => within(document.querySelector<HTMLElement>('.rqc-facts')!).queryByText(name)?.nextElementSibling?.textContent
const line = () => [...document.querySelectorAll('.rqc-line span')].map((s) => s.textContent)
const note = () => screen.getByRole('status')
const ready = (name = 'Request') => waitFor(() => expect(cardButton(name)).not.toHaveAttribute('aria-disabled'))
const card = () => within(screen.getByRole('dialog', { name: /Night Train|Ashfall/ }))
const cardButton = (name: string) => card().getByRole('button', { name })
const foot = () => document.querySelector<HTMLElement>('.drawer.tdlg .drawer-foot')!
const footButton = (name: string | RegExp) => within(foot()).getByRole('button', { name })
/** The Request dialog's second view. */
const openMore = async () => fireEvent.click(await screen.findByRole('button', { name: 'More Options' }))
const done = () => fireEvent.click(footButton('Done'))
/** The columns of a season's row: name, episodes, year. */
const seasonRow = (name: string) => [...screen.getByRole('checkbox', { name }).closest('label')!.children].slice(1).map((cell) => cell.textContent)

/* ---- the hero ---- */

test('the hero: the title, one line of facts, what it is about and the actions', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(screen.getByRole('heading', { level: 2, name: 'Night Train' })).toBeInTheDocument()
  expect(line()).toEqual(['Drama', 'Mystery', '2h 15m', '2020', 'PG-13'])
  await waitFor(() => expect(note()).toHaveTextContent(/^It joins your library as soon as it is found\.$/))
  expect(cardButton('Request')).not.toHaveAttribute('aria-disabled')
  expect(cardButton('Choose Quality')).toBeEnabled()
})

test('the hero: how close the title is to what the person watches, with the titles that lead to it', async () => {
  server()
  mount(<RequestCard hit={FILM_HIT} match={{ percent: 91, because: ['Monster', 'Sherlock'] }} onClose={vi.fn()} />)
  const match = (await screen.findByText('91% match')).closest('p')!
  expect(match).toHaveTextContent('91% match Because you watched Monster and Sherlock')
})

test('the hero: a series with one season names its episodes, one with more its seasons', async () => {
  const seasons = [{ number: 0, episode_count: 3 }, { number: 1, episode_count: 24 }]
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons })] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(line()).toContain('24 episodes'))
  cleanup()
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons: GUIDE_SEASONS })] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(line()).toContain('2 seasons')) // the specials do not count
})

test('the hero: two lines of the overview, and More only when there is more', async () => {
  const tall = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(90)
  server()
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  fireEvent.click(await screen.findByRole('button', { name: 'More' }))
  expect(screen.getByRole('button', { name: 'Less' })).toHaveAttribute('aria-expanded', 'true')
  cleanup()
  tall.mockRestore()
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await screen.findByText('A train at night.')
  expect(screen.queryByRole('button', { name: 'More' })).toBeNull()
})

test('the hero: the stored row and the actions show while the details are on the way', async () => {
  const wait = held([200, details(meta('m1', 'movie'))])
  const moss = server({ 'GET /api/v1/metadata/m1/details': wait.reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  // Skeletons hold the places of the shelves.
  for (const name of ['More Like This', 'Cast & Crew']) expect(screen.getByRole('region', { name })).toHaveAttribute('aria-busy', 'true')
  await ready()
  fireEvent.click(cardButton('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 'm1' }]))
  wait.release()
  expect(await screen.findByText('Ana Lead', { selector: 'li b' })).toBeInTheDocument()
})

test('details that fail leave the stored row, with a note', async () => {
  server({ 'GET /api/v1/metadata/m1/details': refuse(502, 'provider_error', 'no answer') })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('More details could not be loaded.')).toBeInTheDocument()
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  await ready()
  expect(screen.queryByRole('region', { name: 'Cast & Crew' })).toBeNull()
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/movie/1')
})

/* ---- the scenes ---- */

const SCENES = ['https://img.example/a.jpg', 'https://img.example/b.jpg', 'https://img.example/c.jpg']
const withScenes = (scenes: string[]) => server({ 'GET /api/v1/metadata/m1/details': [200, details(meta('m1', 'movie'), { backdrop_url: scenes[0], scenes })] })

test('scenes: each is asked of TMDB at the size it is drawn, and the picture that loads is the one that shows', async () => {
  const at = (size: string, name: string) => `https://image.tmdb.org/t/p/${size}/${name}.jpg`
  withScenes([at('original', 'a'), at('original', 'b')])
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(sceneName('next')).toBe(at('w1280', 'a')))
  const first = scene('next')
  sceneLoads()
  expect(scene('shown')).toBe(first)
  expect(sceneName('shown')).toBe(at('w1280', 'a'))
  expect(sceneName('next')).toBe(at('w1280', 'b'))
})

test('scenes: the next one comes when the time of the first is over, and never before its picture is there', async () => {
  withScenes(SCENES)
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(sceneName('next')).toBe(SCENES[0]))
  expect(scene('shown')).toBeNull()
  sceneLoads()
  expect([sceneName('shown'), sceneName('next')]).toEqual([SCENES[0], SCENES[1]])
  barEnds()
  expect(sceneName('shown')).toBe(SCENES[0]) // b.jpg still loads
  sceneLoads()
  expect([sceneName('under'), sceneName('shown'), sceneName('next')]).toEqual(SCENES)
  animationEnds(scene('shown')!, 'rqr-in')
  expect(scene('under')).toBeNull()
  // The third fails: the first comes again, which is there already.
  fireEvent.error(scene('next')!)
  expect(bars()).toHaveLength(2)
  barEnds()
  expect(sceneName('shown')).toBe(SCENES[0])
})

test('scenes: a bar shows its scene and keeps it, and a second press lets the scenes go on', async () => {
  withScenes(SCENES)
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(scene('next')).not.toBeNull())
  sceneLoads()
  fireEvent.click(bars()[2]!)
  expect(sceneName('next')).toBe(SCENES[2])
  sceneLoads()
  expect(sceneName('shown')).toBe(SCENES[2])
  expect(bars().map((bar) => bar.getAttribute('aria-pressed'))).toEqual(['false', 'false', 'true'])
  expect(document.querySelector('[data-fill="runs"]')).toBeNull() // no bar runs, so no scene follows
  fireEvent.click(bars()[2]!)
  expect(document.querySelector('[data-fill="runs"]')).not.toBeNull()
})

test('scenes: they stand still while the tab is hidden, the hero is out of view or a trailer plays', async () => {
  let seen: (isIntersecting: boolean) => void = () => {}
  vi.stubGlobal('IntersectionObserver', class {
    constructor(told: (entries: { isIntersecting: boolean }[]) => void) { seen = (isIntersecting) => told([{ isIntersecting }]) }
    observe() {} disconnect() {}
  })
  server({ 'GET /api/v1/metadata/m1/details': [200, details(meta('m1', 'movie'), { scenes: SCENES, trailers: [{ name: 'Teaser', youtube_id: 'abcdefghijk' }] })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  const paused = () => document.querySelector('.rqr-bars')!.hasAttribute('data-paused')
  await screen.findByRole('group', { name: 'Scenes' })
  expect(paused()).toBe(false)
  act(() => seen(false))
  expect(paused()).toBe(true)
  act(() => seen(true))
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
  fireEvent(document, new Event('visibilitychange'))
  expect(paused()).toBe(true)
  hidden.mockRestore()
  fireEvent(document, new Event('visibilitychange'))
  expect(paused()).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Watch Trailer' }))
  expect(paused()).toBe(true)
})

test('scenes: the bar that runs is the only clock, so reduced motion, which stops animations, changes no scene', () => {
  const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'card', 'Reel.css'), 'utf8')
  const fill = css.split('\n').find((rule) => rule.includes('animation: rqr-fill'))!
  expect(fill).not.toContain('--reduced-animation')
})

test('one scene has no bars, and a title with none has its poster beside the words', async () => {
  pictures()
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/p.jpg' }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(sceneName('next')).toBe('https://img.example/back.jpg'))
  // The poster, blurred, holds the place until the scene is there.
  await waitFor(() => expect(ambient()?.style.backgroundImage).toContain('https://img.example/p.jpg'))
  sceneLoads()
  expect(screen.queryByRole('group', { name: 'Scenes' })).toBeNull()
  expect(posterImg()).toBeNull()
  cleanup()
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row, { backdrop_url: undefined })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(posterImg()?.src).toBe('https://img.example/p.jpg'))
})

test('the poster that was clicked stays when the provider has another one', async () => {
  pictures()
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/provider.jpg' }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mount(<RequestCard hit={{ ...FILM_HIT, poster_url: 'https://img.example/clicked.jpg' }} onClose={vi.fn()} />)
  await waitFor(() => expect(scene('next')).not.toBeNull())
  expect(ambient()?.style.backgroundImage).toContain('https://img.example/clicked.jpg')
})

/* ---- the trailers ---- */

test('the logo, the rating and the trailers of the provider; YouTube is asked only when a trailer plays', async () => {
  pictures()
  const row = meta('m1', 'movie')
  const trailers = [{ name: 'Official Trailer', youtube_id: 'abcdefghijk' }, { name: 'Teaser', youtube_id: 'lmnopqrstuv' }]
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { logo_url: 'https://img.example/logo.png', rating: { source: 'tmdb', value: 8.24, votes: 900 }, trailers })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  const watch = await screen.findByRole('button', { name: 'Watch Trailer' })
  expect(screen.getByText('★ 8.2')).toBeInTheDocument()
  await waitFor(() => expect(document.querySelector('.rqc-text h2 img')).toHaveAttribute('src', expect.stringContaining('logo.png')))
  expect(screen.getByRole('heading', { level: 2, name: 'Night Train' })).toBeInTheDocument()
  const youtube = () => [...document.querySelectorAll('iframe, img')].filter((el) => /youtube|ytimg/.test(el.getAttribute('src') ?? ''))
  expect(within(screen.getByRole('region', { name: 'Trailers' })).getAllByRole('listitem')).toHaveLength(2)
  expect(youtube()).toEqual([])
  fireEvent.click(watch)
  expect(screen.getByTitle('Official Trailer')).toHaveAttribute('src', expect.stringContaining('youtube-nocookie.com/embed/abcdefghijk'))
  fireEvent.click(screen.getByRole('button', { name: 'Teaser' }))
  expect(screen.getByTitle('Teaser')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Details' }))
  expect(youtube()).toEqual([])
  expect(screen.getByRole('button', { name: 'Watch Trailer' })).toHaveFocus()
})

/* ---- the shelves ---- */

const seasonAnswer = (number: number, ...names: string[]): Answer => [200, { number, episodes: names.map((name, i) => ({ number: i + 1, name, overview: `About ${name}.` })) }]

test('episodes: the first season shows, and the picker has the specials last', async () => {
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons: GUIDE_SEASONS })],
    'GET /api/v1/metadata/s1/seasons/1': seasonAnswer(1, 'The Line'), 'GET /api/v1/metadata/s1/seasons/2': seasonAnswer(2, 'The Snow', 'The Thaw') })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  const first = await screen.findByRole('region', { name: 'Season 1' })
  expect(within(first).getByText('10 episodes · 2019')).toBeInTheDocument()
  expect(await within(first).findByText('The Line')).toBeInTheDocument()
  fireEvent.click(within(first).getByRole('button', { name: 'Season: Season 1' }))
  expect(screen.getAllByRole('menuitemradio').map((item) => item.textContent)).toEqual(['Season 1', 'Season 2', 'Specials'])
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Season 2' }))
  expect(within(await screen.findByRole('region', { name: 'Season 2' })).getAllByText(/^Episode/)).toHaveLength(2)
})

test('episodes: one season has no picker, and a season that fails can be asked for again', async () => {
  let fails = true
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons: [{ number: 1, episode_count: 1 }] })],
    'GET /api/v1/metadata/s1/seasons/1': () => (fails ? refuse(502, 'provider_error', 'no') : seasonAnswer(1, 'The Line')) })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  const again = await screen.findByRole('button', { name: 'Try Again' })
  expect(screen.getByRole('region', { name: 'Season 1' }).querySelector('.kow-select')).toBeNull()
  expect(await screen.findByText('Ana Lead', { selector: 'li b' })).toBeInTheDocument() // the other shelves do not mind
  fails = false
  fireEvent.click(again)
  expect(await screen.findByText('The Line')).toBeInTheDocument()
})

test('episodes: a season that the library has files of says how much of it is here', async () => {
  const options = SERIES_OPTIONS(false)
  options.libraries[0]!.seasons = GUIDE_SEASONS.map((s) => (s.number === 1 ? { ...s, available_count: 4 } : s))
  const row = meta('s1', 'series', [{ id: 'lib1', kind: 'series', library_id: 'tv' }])
  server({ 'GET /api/v1/metadata/s1': [200, row], 'GET /api/v1/metadata/s1/details': [200, details(row, { seasons: GUIDE_SEASONS })], 'GET /api/v1/requests/options': [200, options] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('4 of 10 episodes in your library · 2019')).toBeInTheDocument()
})

test('More Like This: a title opens in the same window, and Back and Escape return step by step', async () => {
  const snow: SearchHit = { ...FILM_HIT, id: 'm2', title: 'Snow Line', poster_url: 'https://img.example/snow.jpg' }
  const thaw: SearchHit = { ...FILM_HIT, id: 'm3', title: 'Thaw', poster_url: 'https://img.example/thaw.jpg' }
  const film = (id: string, title: string) => ({ ...meta(id, 'movie'), title, overview: `About ${title}.` })
  const close = vi.fn()
  server({
    'GET /api/v1/metadata/m1/similar': [200, { items: [snow] }], 'GET /api/v1/metadata/m2/similar': [200, { items: [thaw] }],
    'GET /api/v1/metadata/m2': [200, film('m2', 'Snow Line')], 'GET /api/v1/metadata/m2/details': [200, details(film('m2', 'Snow Line'))],
    'GET /api/v1/metadata/m3': [200, film('m3', 'Thaw')], 'GET /api/v1/metadata/m3/details': [200, details(film('m3', 'Thaw'))],
  })
  mount(<RequestCard hit={FILM_HIT} onClose={close} />)
  const title = (name: string) => screen.findByRole('heading', { level: 2, name })
  const poster = async (name: string) => { const button = await screen.findByRole('button', { name }); button.focus(); fireEvent.click(button) }
  await title('Night Train')
  expect(screen.queryByRole('button', { name: 'Back' })).toBeNull()
  await poster('Snow Line')
  expect(await title('Snow Line')).toHaveFocus()
  await poster('Thaw')
  await title('Thaw')
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  await title('Snow Line')
  expect(screen.getByRole('button', { name: 'Thaw' })).toHaveFocus()
  fireEvent(screen.getByRole('dialog'), new Event('cancel', { cancelable: true })) // Escape
  await title('Night Train')
  expect(screen.queryByRole('button', { name: 'Back' })).toBeNull()
  expect(close).not.toHaveBeenCalled()
})

test('More Like This: without any title there is no shelf', async () => {
  server({ 'GET /api/v1/metadata/m1/similar': [200, { items: [] }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await screen.findByText('Ana Lead', { selector: 'li b' })
  await waitFor(() => expect(screen.queryByRole('region', { name: 'More Like This' })).toBeNull())
})

test('Cast & Crew: the cast, the guest stars, then the key crew with their jobs, and the whole crew folded', async () => {
  const row = meta('m1', 'movie')
  const cast = [person('Gus Guest', { character: 'The Guest', order: 500 }), person('Ana Lead', { character: 'The Guard', order: 0 })]
  const crew = [person('Cam Era', { department: 'Camera', job: 'Camera Operator' }), person('Dee Rector', { department: 'Writing', job: 'Writer' }), person('Dee Rector', { department: 'Directing', job: 'Director' })]
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { cast, crew })] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await screen.findByText('The Guard')
  const people = within(screen.getByRole('region', { name: 'Cast & Crew' }))
  expect(within(people.getAllByRole('list')[0]!).getAllByRole('listitem').map((li) => [li.querySelector('b')!.textContent, li.querySelector('b + span')!.textContent]))
    .toEqual([['Ana Lead', 'The Guard'], ['Gus Guest', 'The Guest'], ['Dee Rector', 'Director, Writer']])
  expect(people.getByRole('button', { name: 'Show Crew' })).toHaveTextContent('3')
})

test('the facts: what is known, and other names only when they are few; the links at the end', async () => {
  const row = { ...meta('m1', 'movie'), tagline: 'Last stop.', status: 'Released', original_title: 'Nachtzug', production_companies: ['Fen', 'Moor'], aliases: ['Nachtzug', 'Night Train', 'Le train'].map((text) => ({ text })) }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('Last stop.')).toBeInTheDocument()
  await waitFor(() => expect(fact('Director')).toBe('Dee Rector'))
  expect([fact('Original Title'), fact('Status'), fact('Studios'), fact('Other Names')]).toEqual(['Nachtzug', 'Released', 'Fen, Moor', 'Le train'])
  expect(screen.getByRole('link', { name: /IMDb/ })).toHaveAttribute('href', 'https://www.imdb.com/title/tt77/')
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/movie/77')
  cleanup()
  const many = { ...row, aliases: ['A', 'B', 'C', 'D', 'E'].map((text) => ({ text })) }
  server({ 'GET /api/v1/metadata/m1': [200, many], 'GET /api/v1/metadata/m1/details': [200, details(many)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('Released')).toBeInTheDocument()
  expect(fact('Other Names')).toBeUndefined()
})

/* ---- what can be done with the title ---- */

test('card, available: links to the title and has no request actions', async () => {
  server({ 'GET /api/v1/metadata/m1': [200, meta('m1', 'movie', [{ kind: 'movie', id: 't9', library_id: 'films', playable: true }])] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('In your library.')).toBeInTheDocument()
  expect(card().getByRole('link', { name: 'Open' })).toHaveAttribute('href', '/title/t9')
  expect(requestButtons()).toEqual([])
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

test('card, requested: the button says so and does nothing, and the line says what happens next', async () => {
  const moss = server({ 'GET /api/v1/requests': [200, { items: [created('wanted')] }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  expect(await screen.findByText('kownip searches until it finds a release.')).toBeInTheDocument()
  expect(requestButtons()).toEqual([])
  expect(cardButton('Requested')).toHaveAttribute('aria-disabled', 'true')
  expect(cardButton('Requested')).not.toHaveAttribute('data-sweep') // the light is for a request that is made here
  fireEvent.click(cardButton('Requested'))
  expect(moss.posts()).toEqual([])
})

test('card: a declined request does not block a new one', async () => {
  server({ 'GET /api/v1/requests': [200, { items: [created('declined')] }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await ready()
})

test('Request sends only the metadata id, then the button says Requested, with its light', async () => {
  const record = { ...created('pending'), metadata_id: 's1' }
  let made = false
  const moss = server({ 'GET /api/v1/requests': () => [200, { items: made ? [record] : [], others: [] }], 'POST /api/v1/requests': () => { made = true; return [201, record] } })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await ready()
  const button = cardButton('Request')
  fireEvent.click(button)
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1' }]))
  await waitFor(() => expect(cardButton('Requested')).toHaveAttribute('data-sweep'))
  expect(cardButton('Requested')).toBe(button) // the same element, so one grows out of the other and the focus stays
  expect(await screen.findAllByText('Requested. Waiting for approval.')).not.toHaveLength(0) // the toast
})

test('the quiet line promises only what is true: a request that waits for approval, and an answer that is missing', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': [200, { ...FILM_OPTIONS(false), needs_approval: true }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(note()).toHaveTextContent('Once an administrator approves it, it joins your library as soon as it is found.'))
  cleanup()
  server({ 'GET /api/v1/requests/options': refuse(500, 'internal', 'no') })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(note()).toHaveTextContent(/^Not in your library yet\.$/))
})

test('a request that is refused says why under the actions', async () => {
  server({ 'POST /api/v1/requests': refuse(400, 'invalid_request', 'No library can hold this title.') })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await ready()
  fireEvent.click(cardButton('Request'))
  expect(await card().findByRole('alert')).toHaveTextContent('No library can hold this title.')
})

test('Choose Quality opens the Request dialog in place of the window, and Cancel comes back to it', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Choose Quality')).toBeEnabled())
  fireEvent.click(cardButton('Choose Quality'))
  expect(await screen.findByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(await screen.findByRole('group', { name: 'Library: Films' })).toBeInTheDocument()
  fireEvent.click(footButton('Cancel'))
  expect(await screen.findByRole('dialog', { name: 'Night Train' })).toBeInTheDocument()
})

test('Request opens the dialog when several libraries can take the title and none is the default', async () => {
  const film = FILM_OPTIONS(false)
  const libraries = ['films', 'classics'].map((id) => ({ ...film.libraries[0]!, id, name: id, default: false }))
  const calls = server({ 'GET /api/v1/requests/options': [200, { ...film, libraries, defaults: { ...film.defaults, library_id: null } }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Choose Quality')).toBeEnabled())
  fireEvent.click(cardButton('Request'))
  expect(await screen.findByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(calls.posts()).toEqual([])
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
const requestButtons = () => card().queryAllByRole('button', { name: /^(Request|Request More…|Choose .*)$/ })

test('card: a user with no library for the title gets the reason and no request buttons, and none shows first', async () => {
  const options = held(noLibraries(FILM_OPTIONS(false)))
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': options.reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  // The rest of the card has loaded; the library check still holds the buttons back, unseen.
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(screen.getByRole('status')).toHaveTextContent('Checking your library…')
  expect(cardButton('Request')).toHaveAttribute('data-checking')
  options.release()
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('You have no library for movies. Ask an administrator for access.'))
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
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('This server has no library for movies. Add one in the admin portal, under Libraries.'))
  expect(requestButtons()).toEqual([])
})

test('card: a user with a library gets both request buttons once the check ends', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('It joins your library as soon as it is found.'))
  expect(cardButton('Request')).not.toHaveAttribute('data-checking')
  await ready()
  expect(cardButton('Choose Quality')).toBeEnabled()
})

test('card: a failed or slow library check does not block the request', async () => {
  server({ 'GET /api/v1/requests/options': [500, { error: { code: 'internal', message: 'no' } }] })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await ready()
  expect(cardButton('Request')).not.toHaveAttribute('data-checking')
  cleanup()
  server({ 'GET /api/v1/requests/options': held([200, FILM_OPTIONS(false)]).reply })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(cardButton('Request')).not.toHaveAttribute('aria-disabled'), { timeout: 3000 })
  expect(cardButton('Request')).not.toHaveAttribute('data-checking')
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
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Already requested on this server.'))
  expect(requestButtons()).toEqual([])
})

test('card: with one of two seasons asked for, the rest can still be requested', async () => {
  server({ 'GET /api/v1/requests': asked([season(1)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Some seasons are already requested on this server.'))
  expect(cardButton('Request More…')).toBeEnabled()
  expect(card().queryByRole('button', { name: 'Request' })).toBeNull()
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
  await ready()
  fireEvent.click(cardButton('Request'))
  await waitFor(() => expect(screen.getByText('Already requested on this server.')).toBeInTheDocument())
  expect(card().queryByRole('alert')).toBeNull()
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

test('card: two seasons that nothing is found for yet are told once, though each has a reason of its own', async () => {
  server({ 'GET /api/v1/requests': [200, mine(
    { state: 'wanted', season: 2, episodes_total: 13, episodes_covered: 0, reason: 'No release found yet for 13 of 13 episodes (E1–E13)' },
    { state: 'wanted', season: 1, episodes_total: 11, episodes_covered: 0, reason: 'No release found yet for 11 of 11 episodes (E1–E11)' },
  )], 'GET /api/v1/requests/options': options() })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/^Seasons 1 and 2 requested\. kownip searches until it finds a release\. 0 of 24 episodes\.$/))
  expect(cardButton('Cancel Request for Seasons 1 and 2')).toBeEnabled()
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
  expect(requestButtons()).toEqual([])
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
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('It joins your library as soon as it is found.'))
  await ready()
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
  await ready()
  expect(screen.getByRole('status')).toHaveTextContent('It joins your library as soon as it is found.')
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
  await ready()
  fireEvent.click(elsewhere())
  await waitFor(() => expect(cardButton('Request')).toHaveAttribute('aria-disabled', 'true'))
  expect(cardButton('Choose Quality')).toBeDisabled()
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
  await ready()
  const before = moss.gets('/api/v1/metadata/m1')
  fireEvent.click(cardButton('Request'))
  expect(await screen.findByText('Added to your library. Searching for releases.')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Open' })).toBeInTheDocument()
  await waitFor(() => expect(moss.gets('/api/v1/metadata/m1')).toBeGreaterThan(before))
})

test('a 200 answer (an open request already covers it) says "Already requested."', async () => {
  // The open record is a quick request that moss has not split per season yet.
  const record = { ...created('wanted'), metadata_id: 's1', kind: 'episode', season: null }
  let open = false
  server({
    'GET /api/v1/requests': () => [200, { items: open ? [record] : [] }],
    'POST /api/v1/requests': () => { open = true; return [200, record] },
  })
  mount(<RequestCard hit={SERIES_HIT} onClose={vi.fn()} />)
  await ready()
  fireEvent.click(cardButton('Request'))
  expect(await screen.findByText('Already requested.')).toBeInTheDocument()
  expect(await screen.findByText('kownip searches until it finds a release.')).toBeInTheDocument()
})

test('request_exists: "Already requested.", and the reloaded list shows the open request', async () => {
  let open = false
  server({
    'GET /api/v1/requests': () => [200, { items: open ? [created('wanted')] : [] }],
    'POST /api/v1/requests': () => { open = true; return refuse(409, 'request_exists', 'exists', { request_id: 'r1' }) },
  })
  mount(<RequestCard hit={FILM_HIT} onClose={vi.fn()} />)
  await ready()
  fireEvent.click(cardButton('Request'))
  expect(await screen.findByText('Already requested.')).toBeInTheDocument()
  expect(await screen.findByText('kownip searches until it finds a release.')).toBeInTheDocument()
  expect(card().queryByRole('button', { name: 'Request' })).toBeNull()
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
