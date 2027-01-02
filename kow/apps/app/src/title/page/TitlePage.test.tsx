// The page of a title by its metadata id: its pictures and shelves, and what can be done with it while no library holds it.
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { ReactNode } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { Route, Routes, useLocation } from 'react-router'
import type { SearchHit } from '@kow/shared'
import { foundPath, foundState, type Found } from '../found'
import { TitlePage } from '../TitlePages'
import { FILM_ASKED, FILM_HIT, FILM_OPTIONS, GUIDE_SEASONS, NOT_ADMIN, OtherRequest, SERIES_HIT, SERIES_OPTIONS, asked, created, details, held, meta, mine, mount, noLibraries, options, person, refuse, season, seriesMeta, server, type Answer } from '../../search/testRequests'

beforeEach(() => { vi.stubGlobal('scrollTo', vi.fn()) })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

/** Pictures "load" as soon as they are asked for, as jsdom loads none. `fail` names the ones that cannot load. */
function pictures(fail: (src: string) => boolean = () => false) {
  vi.stubGlobal('Image', class { naturalWidth = 780; onload?: () => void; onerror?: () => void; set src(src: string) { queueMicrotask(() => (fail(src) ? this.onerror : this.onload)?.()) } })
}
const ambient = () => document.querySelector<HTMLElement>('.tt-ambient i')
const posterImg = () => document.querySelector<HTMLImageElement>('.tt-poster img')
const scene = (role: 'shown' | 'under' | 'next') => document.querySelector<HTMLImageElement>(`[data-scene="${role}"]`)
const sceneName = (role: 'shown' | 'under' | 'next') => scene(role)?.getAttribute('src')
/** The next scene loads. */
const sceneLoads = () => fireEvent.load(scene('next')!)
const bars = () => within(screen.getByRole('group', { name: 'Scenes' })).getAllByRole('button')
/** The time of the scene is over: the animation of its bar ends. */
const barEnds = () => animationEnds(document.querySelector('[data-fill="runs"]')!, 'reel-fill')
/** jsdom knows no animations: React listens for the old name there, and the animation's name is put on a plain event. */
const animationEnds = (on: Element, animationName: string) => fireEvent(on, Object.assign(new Event('webkitAnimationEnd', { bubbles: true }), { animationName }))
const fact = (name: string) => within(document.querySelector<HTMLElement>('.tt-facts')!).queryByText(name)?.nextElementSibling?.textContent
const line = () => [...document.querySelectorAll('.tt-line span')].map((s) => s.textContent)
/** The quiet line under the buttons. */
const note = () => document.querySelector<HTMLElement>('.tt-under [role="status"]')
/** The large button, once it can be pressed. */
const ready = async (name = 'Request') => { const button = await screen.findByRole('button', { name }); await waitFor(() => expect(button).not.toHaveAttribute('aria-disabled')); return button }
const large = (name: string) => screen.getByRole('button', { name })
/** Opens the "…" beside the large button. */
const openMore = async () => {
  fireEvent.click(screen.getAllByRole('button', { name: 'More Actions' }).at(-1)!)
  return within(await screen.findByRole('menu', { name: 'More Actions' }))
}
const noRequest = () => expect(screen.queryByRole('button', { name: /^Request( More…)?$/ })).toBeNull()

const Where = () => <output data-testid="where">{useLocation().pathname}</output>
/** The page of a title that a list (a search, Discover) opened. */
const mountTitle = (hit: SearchHit, match?: Found['match'], beside?: ReactNode) => mount(
  <>{beside}<Routes><Route path="discover/:id" element={<TitlePage discovery />} /></Routes><Where /></>,
  { pathname: foundPath(hit.id), state: foundState({ ...hit, match }) },
)

test('the top: the title, one line of facts, what it is about and the actions', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mountTitle(FILM_HIT)
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(screen.getByRole('heading', { level: 1, name: 'Night Train' })).toBeInTheDocument()
  expect(line()).toEqual(['Drama', 'Mystery', '2h 15m', '2020', 'PG-13'])
  await waitFor(() => expect(note()).toHaveTextContent(/^It joins your library as soon as it is found\.$/))
  expect(large('Request')).not.toHaveAttribute('aria-disabled')
  expect((await openMore()).getByRole('menuitem', { name: 'Choose Quality…' })).toBeInTheDocument()
})

test('the top: how close the title is to what the person watches, with the titles that lead to it; a low number is not said', async () => {
  server()
  mountTitle(FILM_HIT, { percent: 91, because: ['Monster', 'Sherlock'] })
  const match = (await screen.findByText('91% match')).closest('p')!
  expect(match).toHaveTextContent('91% match Because you watched Monster and Sherlock')
  cleanup()
  mountTitle(FILM_HIT, { percent: 69, because: ['Monster'] })
  expect((await screen.findByText(/^Because you watched/)).closest('p')).toHaveTextContent(/^Because you watched Monster$/)
})

test('the top: a series with one season names its episodes, one with more its seasons', async () => {
  const seasons = [{ number: 0, episode_count: 3 }, { number: 1, episode_count: 24 }]
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons })] })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(line()).toContain('24 episodes'))
  cleanup()
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons: GUIDE_SEASONS })] })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(line()).toContain('2 seasons')) // the specials do not count
})

test('the top: two lines of the overview, and More only when there is more', async () => {
  const tall = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(90)
  server()
  mountTitle(FILM_HIT)
  fireEvent.click(await screen.findByRole('button', { name: 'More' }))
  expect(screen.getByRole('button', { name: 'Less' })).toHaveAttribute('aria-expanded', 'true')
  cleanup()
  tall.mockRestore()
  mountTitle(FILM_HIT)
  await screen.findByText('A train at night.')
  expect(screen.queryByRole('button', { name: 'More' })).toBeNull()
})

test('the top: the stored row and the actions show while the details are on the way', async () => {
  const wait = held([200, details(meta('m1', 'movie'))])
  const moss = server({ 'GET /api/v1/metadata/m1/details': wait.reply })
  mountTitle(FILM_HIT)
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  // A skeleton holds the place of the cast.
  expect(screen.getByRole('region', { name: 'Cast & Crew' })).toHaveAttribute('aria-busy', 'true')
  await ready()
  fireEvent.click(large('Request'))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 'm1' }]))
  wait.release()
  expect(await screen.findByText('Ana Lead', { selector: 'li b' })).toBeInTheDocument()
})

test('details that fail leave the stored row, with a note', async () => {
  server({ 'GET /api/v1/metadata/m1/details': refuse(502, 'provider_error', 'no answer') })
  mountTitle(FILM_HIT)
  expect(await screen.findByText('The cast and the facts could not be loaded.')).toBeInTheDocument()
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  await ready()
  expect(screen.queryByRole('region', { name: 'Cast & Crew' })).toBeNull()
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/movie/1')
})

const SCENES = ['https://img.example/a.jpg', 'https://img.example/b.jpg', 'https://img.example/c.jpg']
const withScenes = (scenes: string[]) => server({ 'GET /api/v1/metadata/m1/details': [200, details(meta('m1', 'movie'), { backdrop_url: scenes[0], scenes })] })

test('scenes: each is asked of TMDB at the size it is drawn, and the picture that loads is the one that shows', async () => {
  const at = (size: string, name: string) => `https://image.tmdb.org/t/p/${size}/${name}.jpg`
  withScenes([at('original', 'a'), at('original', 'b')])
  mountTitle(FILM_HIT)
  await waitFor(() => expect(sceneName('next')).toBe(at('w1280', 'a')))
  const first = scene('next')
  sceneLoads()
  expect(scene('shown')).toBe(first)
  expect(sceneName('shown')).toBe(at('w1280', 'a'))
  expect(sceneName('next')).toBe(at('w1280', 'b'))
})

test('scenes: the next one comes when the time of the first is over, and never before its picture is there', async () => {
  withScenes(SCENES)
  mountTitle(FILM_HIT)
  await waitFor(() => expect(sceneName('next')).toBe(SCENES[0]))
  expect(scene('shown')).toBeNull()
  sceneLoads()
  expect([sceneName('shown'), sceneName('next')]).toEqual([SCENES[0], SCENES[1]])
  barEnds()
  expect(sceneName('shown')).toBe(SCENES[0]) // b.jpg still loads
  sceneLoads()
  expect([sceneName('under'), sceneName('shown'), sceneName('next')]).toEqual(SCENES)
  animationEnds(scene('shown')!, 'reel-in')
  expect(scene('under')).toBeNull()
  // The third fails: the first comes again, which is there already.
  fireEvent.error(scene('next')!)
  expect(bars()).toHaveLength(2)
  barEnds()
  expect(sceneName('shown')).toBe(SCENES[0])
})

test('scenes: a bar shows its scene and keeps it, and a second press lets the scenes go on', async () => {
  withScenes(SCENES)
  mountTitle(FILM_HIT)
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

test('scenes: a swipe over the pictures goes to the next one or the one before, and the reel goes on', async () => {
  withScenes(SCENES)
  mountTitle(FILM_HIT)
  await waitFor(() => expect(scene('next')).not.toBeNull())
  sceneLoads()
  const swipe = (from: number, to: number) => {
    const hero = document.querySelector('.tt-hero')!
    fireEvent.touchStart(hero, { touches: [{ clientX: from, clientY: 100 }] })
    fireEvent.touchEnd(hero, { changedTouches: [{ clientX: to, clientY: 104 }] })
  }
  swipe(300, 180)
  sceneLoads()
  expect(sceneName('shown')).toBe(SCENES[1])
  swipe(180, 300)
  expect(sceneName('shown')).toBe(SCENES[0])
  expect(document.querySelector('[data-fill="runs"]')).not.toBeNull()
})

test('scenes: they stand still while the tab is hidden, the hero is out of view or a trailer plays', async () => {
  let seen: (isIntersecting: boolean) => void = () => {}
  vi.stubGlobal('IntersectionObserver', class {
    constructor(told: (entries: { isIntersecting: boolean }[]) => void) { seen = (isIntersecting) => told([{ isIntersecting }]) }
    observe() {} disconnect() {}
  })
  server({ 'GET /api/v1/metadata/m1/details': [200, details(meta('m1', 'movie'), { scenes: SCENES, trailers: [{ name: 'Teaser', youtube_id: 'abcdefghijk' }] })] })
  mountTitle(FILM_HIT)
  const paused = () => document.querySelector('.reel-bars')!.hasAttribute('data-paused')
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
  const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'Reel.css'), 'utf8')
  const fill = css.split('\n').find((rule) => rule.includes('animation: reel-fill'))!
  expect(fill).not.toContain('--reduced-animation')
})

test('one scene has no bars, and a title with none has its poster beside the words', async () => {
  pictures()
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/p.jpg' }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mountTitle(FILM_HIT)
  await waitFor(() => expect(sceneName('next')).toBe('https://img.example/back.jpg'))
  // The poster, blurred, holds the place until the scene is there.
  await waitFor(() => expect(ambient()?.style.backgroundImage).toContain('https://img.example/p.jpg'))
  sceneLoads()
  expect(screen.queryByRole('group', { name: 'Scenes' })).toBeNull()
  expect(posterImg()).toBeNull()
  cleanup()
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row, { backdrop_url: undefined })] })
  mountTitle(FILM_HIT)
  await waitFor(() => expect(posterImg()?.src).toBe('https://img.example/p.jpg'))
})

test('the poster that was clicked stays when the provider has another one', async () => {
  pictures()
  const row = { ...meta('m1', 'movie'), poster_url: 'https://img.example/provider.jpg' }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mountTitle({ ...FILM_HIT, poster_url: 'https://img.example/clicked.jpg' })
  await waitFor(() => expect(scene('next')).not.toBeNull())
  expect(ambient()?.style.backgroundImage).toContain('https://img.example/clicked.jpg')
})

test('the logo, the rating and the trailers of the provider; YouTube is asked only when a trailer plays', async () => {
  pictures()
  const row = meta('m1', 'movie')
  const trailers = [{ name: 'Official Trailer', youtube_id: 'abcdefghijk' }, { name: 'Teaser', youtube_id: 'lmnopqrstuv' }]
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { logo_url: 'https://img.example/logo.png', rating: { source: 'tmdb', value: 8.24, votes: 900 }, trailers })] })
  mountTitle(FILM_HIT)
  const watch = await screen.findByRole('button', { name: 'Watch Trailer' })
  expect(screen.getByText('★ 8.2')).toBeInTheDocument()
  await waitFor(() => expect(document.querySelector('.tt-copy h1 img')).toHaveAttribute('src', expect.stringContaining('logo.png')))
  expect(screen.getByRole('heading', { level: 1, name: 'Night Train' })).toBeInTheDocument()
  const youtube = () => [...document.querySelectorAll('iframe, img')].filter((el) => /youtube|ytimg/.test(el.getAttribute('src') ?? ''))
  expect(within(screen.getByRole('region', { name: 'Trailers' })).getAllByRole('listitem')).toHaveLength(2)
  expect(youtube()).toEqual([])
  fireEvent.click(watch)
  expect(screen.getByTitle('Official Trailer')).toHaveAttribute('src', expect.stringContaining('youtube-nocookie.com/embed/abcdefghijk'))
  fireEvent.click(screen.getByRole('button', { name: 'Teaser' }))
  expect(screen.getByTitle('Teaser')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back to Title' }))
  expect(youtube()).toEqual([])
  expect(screen.getByRole('button', { name: 'Watch Trailer' })).toHaveFocus()
})

const seasonAnswer = (number: number, ...names: string[]): Answer => [200, { number, episodes: names.map((name, i) => ({ number: i + 1, name, overview: `About ${name}.` })) }]

test('episodes: the first season shows, and the picker has the specials last', async () => {
  server({ 'GET /api/v1/metadata/s1/details': [200, details(meta('s1', 'series'), { seasons: GUIDE_SEASONS })],
    'GET /api/v1/metadata/s1/seasons/1': seasonAnswer(1, 'The Line'), 'GET /api/v1/metadata/s1/seasons/2': seasonAnswer(2, 'The Snow', 'The Thaw') })
  mountTitle(SERIES_HIT)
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
  mountTitle(SERIES_HIT)
  const again = await screen.findByRole('button', { name: 'Try Again' })
  expect(screen.getByRole('region', { name: 'Season 1' }).querySelector('.kow-select')).toBeNull()
  expect(await screen.findByText('Ana Lead', { selector: 'li b' })).toBeInTheDocument() // the other shelves do not mind
  fails = false
  fireEvent.click(again)
  expect(await screen.findByText('The Line')).toBeInTheDocument()
})

test('More Like This: one row that unfolds; a title opens its own page, and the last box the page of Discover with more', async () => {
  const snow: SearchHit = { ...FILM_HIT, id: 'm2', title: 'Snow Line' }
  const film = { ...meta('m2', 'movie'), title: 'Snow Line' }
  server({
    'GET /api/v1/metadata/m1/similar': [200, { items: [snow], more: { title: 'More Mystery Films', topic: { type: 'movies', genre: 'mystery' } } }],
    'GET /api/v1/metadata/m2': [200, film], 'GET /api/v1/metadata/m2/details': [200, details(film)],
  })
  mountTitle(FILM_HIT)
  fireEvent.click(await screen.findByRole('button', { name: 'Show More' }))
  const shelf = within(screen.getByRole('region', { name: 'More Like This' }))
  expect(shelf.getByRole('link', { name: /More Mystery Films/ })).toHaveAttribute('href', '/discover?type=movies&genre=mystery')
  expect(shelf.getByRole('button', { name: /^Snow Line/ })).toHaveFocus()
  fireEvent.click(shelf.getByRole('button', { name: /^Snow Line/ }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Snow Line' })).toBeInTheDocument()
  expect(screen.getByTestId('where')).toHaveTextContent('/discover/m2')
})

test('More Like This: without any title there is no shelf', async () => {
  server({ 'GET /api/v1/metadata/m1/similar': [200, { items: [] }] })
  mountTitle(FILM_HIT)
  await screen.findByText('Ana Lead', { selector: 'li b' })
  await waitFor(() => expect(screen.queryByRole('region', { name: 'More Like This' })).toBeNull())
})

test('Cast & Crew: the cast, the guest stars, then the key crew with their jobs, and the whole crew folded', async () => {
  const row = meta('m1', 'movie')
  const cast = [person('Gus Guest', { character: 'The Guest', order: 500 }), person('Ana Lead', { character: 'The Guard', order: 0 })]
  const crew = [person('Cam Era', { department: 'Camera', job: 'Camera Operator' }), person('Dee Rector', { department: 'Writing', job: 'Writer' }), person('Dee Rector', { department: 'Directing', job: 'Director' })]
  server({ 'GET /api/v1/metadata/m1/details': [200, details(row, { cast, crew })] })
  mountTitle(FILM_HIT)
  await screen.findByText('The Guard')
  const people = within(screen.getByRole('region', { name: 'Cast & Crew' }))
  expect(within(people.getAllByRole('list')[0]!).getAllByRole('listitem').map((li) => [li.querySelector('b')!.textContent, li.querySelector('b + span')!.textContent]))
    .toEqual([['Ana Lead', 'The Guard'], ['Gus Guest', 'The Guest'], ['Dee Rector', 'Director, Writer']])
  expect(people.getByRole('button', { name: 'Show Crew' })).toHaveTextContent('3')
})

test('the facts: what is known, and other names only when they are few; the links at the end', async () => {
  const row = { ...meta('m1', 'movie'), tagline: 'Last stop.', status: 'Released', original_title: 'Nachtzug', production_companies: ['Fen', 'Moor'], aliases: ['Nachtzug', 'Night Train', 'Le train'].map((text) => ({ text })) }
  server({ 'GET /api/v1/metadata/m1': [200, row], 'GET /api/v1/metadata/m1/details': [200, details(row)] })
  mountTitle(FILM_HIT)
  expect(await screen.findByText('Last stop.')).toBeInTheDocument()
  await waitFor(() => expect(fact('Director')).toBe('Dee Rector'))
  expect([fact('Original Title'), fact('Status'), fact('Studios'), fact('Other Names')]).toEqual(['Nachtzug', 'Released', 'Fen, Moor', 'Le train'])
  expect(screen.getByRole('link', { name: /IMDb/ })).toHaveAttribute('href', 'https://www.imdb.com/title/tt77/')
  expect(screen.getByRole('link', { name: /TMDB/ })).toHaveAttribute('href', 'https://www.themoviedb.org/movie/77')
  cleanup()
  const many = { ...row, aliases: ['A', 'B', 'C', 'D', 'E'].map((text) => ({ text })) }
  server({ 'GET /api/v1/metadata/m1': [200, many], 'GET /api/v1/metadata/m1/details': [200, details(many)] })
  mountTitle(FILM_HIT)
  expect(await screen.findByText('Released')).toBeInTheDocument()
  expect(fact('Other Names')).toBeUndefined()
})

test('card, requested: the button says so and does nothing, and the line says what happens next', async () => {
  const moss = server({ 'GET /api/v1/requests': [200, { items: [created('wanted')] }] })
  mountTitle(FILM_HIT)
  expect(await screen.findByText('kownip searches until it finds a release.')).toBeInTheDocument()
  noRequest()
  expect(large('Requested')).toHaveAttribute('aria-disabled', 'true')
  expect(large('Requested')).not.toHaveAttribute('data-sweep') // the light is for a request that is made here
  fireEvent.click(large('Requested'))
  expect(moss.posts()).toEqual([])
})

test('a declined request does not block a new one', async () => {
  server({ 'GET /api/v1/requests': [200, { items: [created('declined')] }] })
  mountTitle(FILM_HIT)
  await ready()
})

test('Request sends only the metadata id, then the button says Requested, with its light', async () => {
  const record = { ...created('pending'), metadata_id: 's1' }
  let made = false
  const moss = server({ 'GET /api/v1/requests': () => [200, { items: made ? [record] : [], others: [] }], 'POST /api/v1/requests': () => { made = true; return [201, record] } })
  mountTitle(SERIES_HIT)
  await ready()
  const button = large('Request')
  fireEvent.click(button)
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1' }]))
  await waitFor(() => expect(large('Requested')).toHaveAttribute('data-sweep'))
  expect(large('Requested')).toBe(button) // the same element, so one grows out of the other and the focus stays
  expect(await screen.findAllByText('Requested. Waiting for approval.')).not.toHaveLength(0) // the toast
})

test('the quiet line promises only what is true: a request that waits for approval, and an answer that is missing', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': [200, { ...FILM_OPTIONS(false), needs_approval: true }] })
  mountTitle(FILM_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('Once an administrator approves it, it joins your library as soon as it is found.'))
  cleanup()
  server({ 'GET /api/v1/requests/options': refuse(500, 'internal', 'no') })
  mountTitle(FILM_HIT)
  await waitFor(() => expect(note()).toHaveTextContent(/^Not in your library yet\.$/))
})

test('a request that is refused says why under the actions', async () => {
  server({ 'POST /api/v1/requests': refuse(400, 'invalid_request', 'No library can hold this title.') })
  mountTitle(FILM_HIT)
  await ready()
  fireEvent.click(large('Request'))
  expect(await screen.findByRole('alert')).toHaveTextContent('No library can hold this title.')
})

test('Choose Quality opens the Request dialog over the page', async () => {
  server({ 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mountTitle(FILM_HIT)
  await ready()
  fireEvent.click((await openMore()).getByRole('menuitem', { name: 'Choose Quality…' }))
  expect(await screen.findByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(await screen.findByRole('group', { name: 'Library: Films' })).toBeInTheDocument()
})

test('Request opens the dialog when several libraries can take the title and none is the default', async () => {
  const film = FILM_OPTIONS(false)
  const libraries = ['films', 'classics'].map((id) => ({ ...film.libraries[0]!, id, name: id, default: false }))
  const calls = server({ 'GET /api/v1/requests/options': [200, { ...film, libraries, defaults: { ...film.defaults, library_id: null } }] })
  mountTitle(FILM_HIT)
  fireEvent.click(await ready())
  expect(await screen.findByRole('dialog', { name: 'Request Movie' })).toBeInTheDocument()
  expect(calls.posts()).toEqual([])
})

test('a user with no library for the title gets the reason and no Request, and none shows first', async () => {
  const wait = held(noLibraries(FILM_OPTIONS(false)))
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': wait.reply })
  mountTitle(FILM_HIT)
  // The rest of the page has loaded; the library check still holds the button back, unseen.
  expect(await screen.findByText('A train at night.')).toBeInTheDocument()
  expect(note()).toHaveTextContent('Checking your library…')
  noRequest()
  wait.release()
  await waitFor(() => expect(note()).toHaveTextContent('You have no library for movies. Ask an administrator for access.'))
  noRequest()
})

test('a series asked by a user who has no series library names series', async () => {
  server({ 'GET /api/v1/auth/me': NOT_ADMIN, 'GET /api/v1/requests/options': noLibraries(SERIES_OPTIONS(false)) })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('You have no library for series. Ask an administrator for access.'))
  noRequest()
})

test('an administrator of a server with no library of the kind is told to add one', async () => {
  server({ 'GET /api/v1/requests/options': noLibraries(FILM_OPTIONS(true)) })
  mountTitle(FILM_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('This server has no library for movies. Add one in the admin portal, under Libraries.'))
  noRequest()
})

test('a failed or slow library check does not block the request', async () => {
  server({ 'GET /api/v1/requests/options': [500, { error: { code: 'internal', message: 'no' } }] })
  mountTitle(FILM_HIT)
  await ready()
  cleanup()
  server({ 'GET /api/v1/requests/options': held([200, FILM_OPTIONS(false)]).reply })
  mountTitle(FILM_HIT)
  await screen.findByRole('button', { name: 'Request' }, { timeout: 3000 })
})

test('a film another user asked for says so and offers no request', async () => {
  server({ 'GET /api/v1/requests': asked([FILM_ASKED]), 'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)] })
  mountTitle(FILM_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('Already requested on this server.'))
  noRequest()
})

test('with one of two seasons asked for, the rest can still be requested', async () => {
  server({ 'GET /api/v1/requests': asked([season(1)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('Some seasons are already requested on this server.'))
  expect(large('Request More…')).toBeEnabled()
  expect(screen.queryByRole('button', { name: 'Request' })).toBeNull()
})

test('with every season of the default library asked for, only Request more… is left, for another library', async () => {
  server({ 'GET /api/v1/requests': asked([season(1), season(2)]), 'GET /api/v1/requests/options': [200, SERIES_OPTIONS(false)] })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('Some seasons are already requested on this server.'))
  expect(large('Request More…')).toBeEnabled()
})

test('a request that another user made between the load and the press changes the card, with one message', async () => {
  let taken = false
  server({
    'GET /api/v1/requests': () => asked(taken ? [FILM_ASKED] : []),
    'GET /api/v1/requests/options': [200, FILM_OPTIONS(false)],
    'POST /api/v1/requests': () => { taken = true; return refuse(409, 'request_exists', 'request: already requested') },
  })
  mountTitle(FILM_HIT)
  await ready()
  fireEvent.click(large('Request'))
  await waitFor(() => expect(screen.getByText('Already requested on this server.')).toBeInTheDocument())
  expect(screen.queryByRole('alert')).toBeNull()
  noRequest()
})

test('two seasons that nothing is found for yet are told once, though each has a reason of its own', async () => {
  server({ 'GET /api/v1/requests': [200, mine(
    { state: 'wanted', season: 2, episodes_total: 13, episodes_covered: 0, reason: 'No release found yet for 13 of 13 episodes (E1–E13)' },
    { state: 'wanted', season: 1, episodes_total: 11, episodes_covered: 0, reason: 'No release found yet for 11 of 11 episodes (E1–E11)' },
  )], 'GET /api/v1/requests/options': options() })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(note()).toHaveTextContent(/^Seasons 1 and 2 requested\. kownip searches until it finds a release\. 0 of 24 episodes\.$/))
  expect((await openMore()).getByRole('menuitem', { name: 'Cancel Request for Seasons 1 and 2' })).toBeInTheDocument()
})

test('several open requests are all told, and Cancel names the seasons it takes', async () => {
  const moss = server({
    'GET /api/v1/requests': [200, mine({ season: 1 }, { season: 2 })], 'GET /api/v1/requests/options': options(),
    'DELETE /api/v1/requests/r0': [200, {}], 'DELETE /api/v1/requests/r1': [200, {}],
  })
  mountTitle(SERIES_HIT)
  await waitFor(() => expect(note()).toHaveTextContent('Seasons 1 and 2 requested. Waiting for approval.'))
  // Every season but the specials is asked for: nothing is left.
  noRequest()
  fireEvent.click((await openMore()).getByRole('menuitem', { name: 'Cancel Request for Seasons 1 and 2' }))
  await waitFor(() => expect(moss.gets('/api/v1/requests')).toBeGreaterThan(1))
})

const HELD = { id: 'lib1', metadata_id: 's1', library_id: 'tv', title: 'Ashfall', year: 2019, genres: [], ratings: [], seasons: [{ id: 'se1', number: 1, available_count: 10 }] }

test('a library series with a season missing offers to request more in the "…", and the dialog ticks only that', async () => {
  const moss = server({ 'GET /api/v1/metadata/s1': seriesMeta(true), 'GET /api/v1/requests/options': options({ 1: 10 }), 'GET /api/v1/items/lib1': [200, { kind: 'series', series: HELD }] })
  mountTitle(SERIES_HIT)
  await waitFor(async () => fireEvent.click((await openMore()).getByRole('menuitem', { name: 'Request More…' })))
  const first = await screen.findByRole('checkbox', { name: 'Season 1' })
  expect(first).toBeDisabled()
  expect(screen.getByText('In Library')).toBeInTheDocument()
  expect(screen.getByRole('checkbox', { name: 'Season 2' })).toBeChecked()
  fireEvent.click(within(screen.getByRole('dialog', { name: /^Request/ })).getByRole('button', { name: 'Request' }))
  await waitFor(() => expect(moss.posts()).toEqual([{ metadata_id: 's1', library_id: 'tv', seasons: [2] }]))
})

test('a request in flight in one component disables Request on the page of that title', async () => {
  const post = held([201, created('pending')])
  const moss = server({ 'POST /api/v1/requests': post.reply })
  mountTitle(FILM_HIT, undefined, <OtherRequest />)
  await ready()
  fireEvent.click(screen.getByText('Elsewhere'))
  await waitFor(() => expect(large('Request')).toHaveAttribute('aria-disabled', 'true'))
  post.release()
  await waitFor(() => expect(moss.posts()).toHaveLength(1))
})

test('after Request the page stays and becomes the page of the library title: its large button shows the download', async () => {
  const live = { status: 'downloading', total_bytes: 100, remaining_bytes: 38, eta_seconds: 240, message: null, seeding: false, step: null, step_percent: null }
  const grab = { id: 'g1', state: 'downloading', release_title: 'Night.Train', quality: null, size: null, client_name: 'SABnzbd', protocol: 'usenet', live, researching: false }
  let made = false
  server({
    'GET /api/v1/metadata/m1': () => [200, meta('m1', 'movie', made ? [{ kind: 'movie', id: 't5', library_id: 'films', playable: false }] : [])],
    'GET /api/v1/requests': () => [200, { items: made ? [{ ...created('grabbed'), title_id: 't5' }] : [], others: [] }],
    'POST /api/v1/requests': () => { made = true; return [201, { ...created('wanted'), title_id: 't5', searching: true }] },
    'GET /api/v1/items/t5': [200, { kind: 'movie', movie: { id: 't5', metadata_id: 'm1', library_id: 'films', title: 'Night Train', year: 2020, files: [], genres: [], ratings: [], spoken_languages: [], production_companies: [], production_countries: [], keywords: [] } }],
    'GET /api/v1/titles/t5/acquisition': [200, { items: [{ season: null, episodes: [], request: null, grab }] }],
  })
  mountTitle(FILM_HIT)
  fireEvent.click(await ready())
  expect(await screen.findByText('Added to your library. Searching for releases.')).toBeInTheDocument()
  const button = await screen.findByRole('button', { name: /^Downloading 62%/ })
  expect(button.style.getPropertyValue('--big-fill')).toBe('62%')
  expect(screen.getByTestId('where')).toHaveTextContent('/discover/m1')
})

test('a 200 answer (an open request already covers it) says "Already requested."', async () => {
  // The open record is a quick request that moss has not split per season yet.
  const record = { ...created('wanted'), metadata_id: 's1', kind: 'episode', season: null }
  let open = false
  server({
    'GET /api/v1/requests': () => [200, { items: open ? [record] : [] }],
    'POST /api/v1/requests': () => { open = true; return [200, record] },
  })
  mountTitle(SERIES_HIT)
  await ready()
  fireEvent.click(large('Request'))
  expect(await screen.findByText('Already requested.')).toBeInTheDocument()
  expect(await screen.findByText('kownip searches until it finds a release.')).toBeInTheDocument()
})

test('request_exists: "Already requested.", and the reloaded list shows the open request', async () => {
  let open = false
  server({
    'GET /api/v1/requests': () => [200, { items: open ? [created('wanted')] : [] }],
    'POST /api/v1/requests': () => { open = true; return refuse(409, 'request_exists', 'exists', { request_id: 'r1' }) },
  })
  mountTitle(FILM_HIT)
  await ready()
  fireEvent.click(large('Request'))
  expect(await screen.findByText('Already requested.')).toBeInTheDocument()
  expect(await screen.findByText('kownip searches until it finds a release.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Request' })).toBeNull()
})
