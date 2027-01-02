import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { titlePeek } from '../title/transition'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { AuthProvider, installInputModality } from '@kow/shared'
import { AppRoutes } from '../App'
import { removeTitleNow } from '../title/dropTitle'
import { PlayerProvider } from '../player/PlayerHost'
import { HOME_LAYOUT } from '../storageKeys'
import { seriesAnswer, seriesFixtureAnswer } from '../title/seriesFixture'
import { acquisitionClient } from '../testAcquisition'

let uninstallModality: () => void
beforeEach(() => {
  localStorage.setItem('kow.tip.slash', '1') // the first-search tip has its own test
  uninstallModality = installInputModality() // main.tsx installs it in the app
})

afterEach(() => {
  uninstallModality()
  cleanup()
  vi.unstubAllGlobals()
  gone.clear()
  for (const key of Object.keys(localStorage)) if (key.startsWith('kow.home.')) localStorage.removeItem(key)
  rowGate = undefined
  libraries = FILMS
  noTitles = false
  broken = ''
  requests = []
  justAdded = undefined
  asAdmin = false
  rowDelay = 0
  heroGate = undefined
})

/** Whether `home()` signs in an admin (who also gets admin hits in Search). */
let asAdmin = false
/** The answer to a DELETE, and the query client and fetched paths of the last `home()`. */
/** The saved place of the episode in Continue watching. 0: the next episode, not started. */
let episodePlace = 600_000
let deleteAnswer: Promise<Response> = Promise.resolve(new Response(null, { status: 204 }))
let lastClient: QueryClient
const fetched: string[] = []
/** Titles moss has deleted: its lists leave them out (e1 is an episode of t1). */
const gone = new Set<string>()
/** While set, moss does not answer for the libraries, the collections and the rows. */
let rowGate: Promise<void> | undefined
/** The libraries moss lists. */
const FILMS = [{ id: 'l1', name: 'Films' }] as object[]
let libraries: object[] | 'error' = FILMS
/** Whether moss has no titles: its rows and Continue watching are empty. */
let noTitles = false
/** A path of moss that fails. */
let broken = ''
/** The caller's requests. */
let requests: object[] = []
/** While set, the titles of Just added, with nothing to resume. */
let justAdded: object[] | undefined
/** How long moss takes to answer each of those, in ms. */
let rowDelay = 0
/** While set, moss does not answer for the series Ashfall Tapes (the hero's detail). */
let heroGate: Promise<void> | undefined

/** moss's answer to starting playback of a file it remuxes, with no subtitle and no skip segments. */
const PLAYBACK = {
  processing: { video: 'remux', audio: 'remux' }, mode: 'remux', url: '/video/f1/index.m3u8', expires_at: '2099-01-01T00:00:00Z', file_id: 'f1',
  protocol: 'hls', packager: 'mpegts', tracks: { video: 1, audio: 1, subtitle: 0 }, subtitle: null, unavailable: [], resume_position_ms: null, next_episode: null, segments: [],
}

function Where() {
  const { pathname, search } = useLocation()
  return <output data-testid="where">{pathname + search}</output>
}

/** Home, signed in, with a probe that prints the current route. */
async function home(withPlayer = false, continueGate?: Promise<void>, backdrop = false, initialBackdrop = false, withCanvas = false, laterCardGate?: Promise<void>, withLogo = false, withSeries = false) {
  const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
  const added = { kind: 'movie', id: 't1', library_id: 'l1', title: 'Ashfall Tapes', year: 2021, genres: ['Drama'], poster_url: '/api/v1/images/t1', playable: true, added_at: '2026-11-01T00:00:00Z' }
  fetched.length = 0
  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    const path = String(url)
    fetched.push(`${init?.method ?? 'GET'} ${path}`)
    if (init?.method === 'DELETE') return deleteAnswer
    if (justAdded && path.includes('/api/v1/rows/just_added')) return json({ items: justAdded, has_more: false })
    if (justAdded && path.includes('/api/v1/continue-watching')) return json({ items: [] })
    if (noTitles && /\/api\/v1\/(continue-watching|collections|rows|libraries\/)/.test(path)) return json({ items: [], has_more: false })
    // Continue watching: an episode of Ashfall Tapes (S2 E4) and the movie Saltmarsh.
    if (path.includes('/api/v1/continue-watching')) { await continueGate; return json({ items: [
      { item_id: 'e1', kind: 'episode', series_id: 't1', season_number: 2, episode_number: 4, title: 'Ashfall Tapes', year: 2024, library_id: 'l1', genres: ['Drama'], poster_url: '/api/v1/images/t1', tagline: 'Play it back.', overview: 'A box of tapes turns up in the ash.', ...(initialBackdrop ? { backdrop_url: '/api/v1/images/initial' } : {}), position_ms: episodePlace, duration_ms: 2_400_000, updated_at: '2026-11-04T00:00:00Z', next_episode: null, next_missing: null },
      { item_id: 't2', kind: 'movie', series_id: null, season_number: null, episode_number: null, title: 'Saltmarsh', year: 2023, library_id: 'l1', genres: ['Thriller'], poster_url: '/api/v1/images/t2', ...(backdrop ? { backdrop_url: '/api/v1/images/backdrop' } : {}), ...(withLogo ? { logo_url: '/api/v1/images/logo' } : {}), position_ms: 1_000_000, duration_ms: 6_800_000, updated_at: '2026-11-03T00:00:00Z', next_episode: null, next_missing: null },
    ].filter((entry) => !gone.has(entry.item_id === 'e1' ? 't1' : entry.item_id)) }) }
    if (path.endsWith('/api/v1/items/t2')) { await laterCardGate; return json({ kind: 'movie', movie: { id: 't2', library_id: 'l1', title: 'Saltmarsh', year: 2023, genres: ['Thriller'], overview: 'A long synopsis.', ratings: [], files: [], keywords: [], production_companies: [], production_countries: [], spoken_languages: [], poster_url: '/api/v1/images/t2', ...(backdrop ? { backdrop_url: '/api/v1/images/backdrop' } : {}), ...(withLogo ? { logo_url: '/api/v1/images/logo' } : {}) } }) }
    if (path.endsWith('/api/v1/items/e1')) return json({ kind: 'episode', episode: { id: 'e1', series_id: 't1', season_id: 't1-s2', number: 4, files: [] } })
    if (path.endsWith('/api/v1/episodes/e1')) return json({ id: 'e1', series_id: 't1', season_id: 't1-s2', number: 4, files: [] })
    if (path.endsWith('/api/v1/items/t1')) { await heroGate; return json({ kind: 'series', series: seriesAnswer({ overview: 'A box of tapes turns up in the ash.', genres: ['Drama'], ...(initialBackdrop ? { backdrop_url: '/api/v1/images/initial' } : {}) }) }) }
    if (path.endsWith('/api/v1/series/t1')) { await heroGate; return json(seriesAnswer({ overview: 'A box of tapes turns up in the ash.', genres: ['Drama'], ...(initialBackdrop ? { backdrop_url: '/api/v1/images/initial' } : {}) })) }
    if (path.includes('/acquisition')) return json({ items: [] })
    const fixture = seriesFixtureAnswer(path)
    if (fixture) return fixture
    if (/\/api\/v1\/(libraries|collections|rows)/.test(path)) { await rowGate; if (rowDelay) await new Promise((resolve) => setTimeout(resolve, rowDelay)) }
    if (path.includes('/api/v1/libraries/l1/titles')) return json({ items: gone.has('t1') ? [] : [added], has_more: false })
    if (path.includes('/api/v1/libraries')) return libraries === 'error' ? new Response('{}', { status: 500 }) : json({ items: libraries })
    if (broken && path.includes(broken)) return new Response('{}', { status: 500 })
    if (path.endsWith('/api/v1/requests')) return json({ items: requests, others: [] })
    if (path.includes('/api/v1/collections')) return json({ items: [{ id: 'c1', library_id: 'l1', name: 'Slow-burn mysteries', item_count: 2 }] })
    if (path.includes('/api/v1/rows/just_added')) return json({ items: [...(gone.has('t1') ? [] : [added]), ...(withSeries ? [{ ...added, kind: 'series', id: 'series1', title: 'A series with a poster' }] : [])], has_more: false })
    if (path.includes('/api/v1/rows/')) return json({ items: [], has_more: false })
    if (path.includes('/api/v1/search/areas')) return json({ items: [{ area: 'playback', keys: [{ id: 'user.settings.playback.audio_language', key: 'audio_language', label: 'Default Audio Language', scope: 'user' }] }] })
    if (path.includes('/api/v1/search/online')) return json({ items: [], providers: [] })
    if (path.includes('/api/v1/search?')) return json({ items: [], next_cursor: null })
    if (path.includes('/api/v1/admin/search?')) return json({ items: [{ kind: 'job', id: 'j1', title: 'Scan · Films', subtitle: 'Job · completed', matched: 'name' }] })
    if (path.endsWith('/api/v1/auth/me')) return json({ id: 'u2', username: 'bo', display_name: 'Bo', is_admin: asAdmin })
    if (init?.method === 'POST' && /\/api\/v1\/items\/[^/]+\/playback$/.test(path)) return json(PLAYBACK)
    return new Response(JSON.stringify({ error: { code: 'not_found', message: 'no such path' } }), { status: 404 })
  }))
  const client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })
  lastClient = client
  const container = withCanvas ? document.body.appendChild(Object.assign(document.createElement('main'), { className: 'canvas' })) : undefined
  render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/']}>
          {withPlayer ? <PlayerProvider><AppRoutes /><Where /></PlayerProvider> : <><AppRoutes /><Where /></>}
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
    { container },
  )
  return (name: string) => within(screen.getByRole('heading', { name }).closest('section')!)
}

const where = () => screen.getByTestId('where').textContent

test('mouse movement clears the keyboard-focused Home item', async () => {
  const shelf = await home()
  const card = await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ }))
  fireEvent.keyDown(document.body, { key: 'ArrowDown' })
  card.focus()
  expect(card).toHaveFocus()
  const now = vi.spyOn(Date, 'now')
  try {
    for (const [time, x] of [[0, 0], [100, 1], [200, 2], [300, 3]]) {
      now.mockReturnValue(time!)
      const event = new MouseEvent('pointermove', { bubbles: true, clientX: x })
      Object.defineProperty(event, 'pointerType', { value: 'mouse' })
      document.body.dispatchEvent(event)
    }
    expect(card).not.toHaveFocus()
    expect(document.documentElement).not.toHaveAttribute('data-input-mode')
  } finally { now.mockRestore() }
})

test('reveals Home artwork when it loads and falls back if it fails', async () => {
  const shelf = await home()
  await screen.findByRole('heading', { name: 'Continue Watching' })
  const card = await shelf('Continue Watching').findByRole('button', { name: /^Ashfall Tapes/ })
  const image = card.querySelector<HTMLImageElement>('.hm-image')!
  expect(image).not.toHaveAttribute('data-ready')
  expect(card.querySelector('.hm-image-loading')).toBeInTheDocument()
  fireEvent.load(image)
  expect(image).toHaveAttribute('data-ready', 'loaded')
  expect(card.querySelector('.hm-image-loading')).toBeInTheDocument() // fades out under the picture
  // jsdom has no AnimationEvent, so React listens for the prefixed name there.
  fireEvent(image, new Event('webkitAnimationEnd', { bubbles: true }))
  expect(image).toHaveAttribute('data-ready', 'shown')
  expect(card.querySelector('.hm-image-loading')).not.toBeInTheDocument()
  fireEvent.error(image)
  expect(card.querySelector('.hm-image')).not.toBeInTheDocument()
  expect(card.querySelector('.hm-ph')).toHaveTextContent('Ashfall Tapes')
})

test('Continue watching opens a series at the episode on its card', async () => {
  const shelf = await home()
  await screen.findByRole('heading', { name: 'Continue Watching' })
  const card = await shelf('Continue Watching').findByRole('button', { name: /^Ashfall Tapes/ })
  fireEvent.click(card)
  await waitFor(() => expect(where()).toBe('/title/t1?episode=e1'))
})

test('Home with no metadata looks finished, and fills in when the row is read again', async () => {
  const bare = (id: string, title: string) => ({ kind: 'movie', id, library_id: 'l1', title, genres: [], playable: true, added_at: '2026-11-01T00:00:00Z' })
  justAdded = [bare('b1', 'Look Back'), bare('b2', 'Saltmarsh')]
  const shelf = await home()
  const hero = await screen.findByRole('region', { name: 'Featured Look Back' })
  expect(hero.querySelector('.hero-meta')).toBeNull()
  const card = await waitFor(() => shelf('Just Added').getByRole('button', { name: 'Saltmarsh' }))
  expect(card.querySelector('.hm-d')).toBeEmptyDOMElement()
  expect(card.querySelector('.hm-ph')).toHaveTextContent('Saltmarsh')
  expect(card.querySelector('.hm-image, .sk')).toBeNull()

  justAdded = [bare('b0', 'A new one'), justAdded[0]!, { ...justAdded[1], year: 2023, genres: ['Thriller'], poster_url: '/api/v1/images/b2' }]
  card.focus()
  await act(() => lastClient.invalidateQueries({ queryKey: ['row'] }))
  await waitFor(() => expect(card.querySelector('.hm-d')).toHaveTextContent('2023 · Thriller'))
  // The same card, in a row that grew at its front.
  expect(shelf('Just Added').getByRole('button', { name: 'A new one' })).toBeInTheDocument()
  expect(card).toHaveFocus()
  // The placeholder stays under the picture until it has faded in.
  const image = card.querySelector('.hm-image')!
  expect(card.querySelector('.hm-ph')).toBeInTheDocument()
  expect(card.querySelector('.sk')).toBeNull()
  fireEvent.load(image)
  expect(card.querySelector('.hm-ph')).toBeInTheDocument()
  fireEvent(image, new Event('webkitAnimationEnd', { bubbles: true }))
  expect(card.querySelector('.hm-ph')).toBeNull()
})

test('a featured title with no poster gives way once to one that has it, with no loading hero between', async () => {
  const bare = (id: string, title: string, poster_url?: string) => ({ kind: 'movie', id, library_id: 'l1', title, genres: [], playable: true, poster_url, added_at: '2026-11-01T00:00:00Z' })
  justAdded = [bare('b1', 'Look Back'), bare('b2', 'Saltmarsh')]
  await home()
  await screen.findByRole('region', { name: 'Featured Look Back' })
  justAdded = [bare('b1', 'Look Back'), bare('b2', 'Saltmarsh', '/api/v1/images/b2')]
  let loading = false
  const watch = new MutationObserver(() => { loading ||= !!document.querySelector('.hero[aria-label="Loading"]') })
  watch.observe(document.body, { childList: true, subtree: true })
  await act(() => lastClient.invalidateQueries({ queryKey: ['row'] }))
  expect(await screen.findByRole('region', { name: 'Featured Saltmarsh' })).toBeInTheDocument()
  justAdded = [bare('b1', 'Look Back', '/api/v1/images/b1'), justAdded[1]!]
  await act(() => lastClient.invalidateQueries({ queryKey: ['row'] }))
  await act(() => new Promise((resolve) => setTimeout(resolve, 50)))
  expect(screen.getByRole('region', { name: 'Featured Saltmarsh' })).toBeInTheDocument()
  watch.disconnect()
  expect(loading).toBe(false)
})

test('the shelf end card uses the poster frame and links to its library', async () => {
  const shelf = await home()
  await screen.findByRole('heading', { name: 'Films' })
  const films = shelf('Films')
  const poster = await films.findByRole('button', { name: /^Ashfall Tapes/ })
  const browse = films.getByRole('link', { name: 'Browse all from Films' })
  expect(browse).toHaveAttribute('href', '/library/l1')
  expect(browse.querySelector('.poster-art')).toHaveAttribute('data-material', 'tile')

  poster.focus()
  fireEvent.keyDown(poster, { key: 'ArrowRight' })
  expect(browse).toHaveFocus()
  fireEvent.click(browse)
  expect(where()).toBe('/library/l1')
})

test('fetches a library shelf near the viewport, unloads it, and restores cached cards', async () => {
  const observers: Array<{ callback: IntersectionObserverCallback; targets: Set<Element> }> = []
  class Observer {
    callback: IntersectionObserverCallback
    targets = new Set<Element>()
    constructor(callback: IntersectionObserverCallback) { this.callback = callback; observers.push(this) }
    observe(target: Element) { this.targets.add(target) }
    disconnect() { this.targets.clear() }
    unobserve(target: Element) { this.targets.delete(target) }
  }
  vi.stubGlobal('IntersectionObserver', Observer)
  await home()
  const slot = await waitFor(() => {
    const el = document.querySelector('[data-row-key="library:l1"]')
    expect(el).toBeInTheDocument()
    return el!
  })
  const calls = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes('/api/v1/libraries/l1/titles'))
  expect(calls()).toHaveLength(0)
  const intersect = (isIntersecting: boolean) => act(() => {
    for (const observer of observers) if (observer.targets.has(slot)) observer.callback([{ target: slot, isIntersecting } as IntersectionObserverEntry], observer as unknown as IntersectionObserver)
  })
  intersect(true)
  await within(slot as HTMLElement).findByRole('button', { name: /^Ashfall Tapes/ })
  expect(screen.getByRole('heading', { name: 'Films' })).toBeInTheDocument()
  await waitFor(() => expect(calls()).toHaveLength(1))
  intersect(false)
  expect(screen.queryByRole('heading', { name: 'Films' })).not.toBeInTheDocument()
  intersect(true)
  expect(screen.getByRole('heading', { name: 'Films' })).toBeInTheDocument()
  expect(calls()).toHaveLength(1)
})

test('keyboard focus changes the hero without waiting for the hover dwell', async () => {
  const shelf = await home()
  await screen.findByRole('region', { name: /Resume.*Ashfall Tapes/i })
  const card = await shelf('Continue Watching').findByRole('button', { name: /^Saltmarsh/ })
  fireEvent.focus(card)
  expect(await screen.findByRole('region', { name: /Resume.*Saltmarsh/i }, { timeout: 400 })).toBeInTheDocument()
})

test('Enter on the focused Home hero activates its play action', async () => {
  await home()
  const hero = await screen.findByRole('region', { name: /Resume|Featured/ })
  const play = within(hero).getByRole('button', { name: /^(Play|Resume)/ })
  const clicked = vi.fn()
  play.addEventListener('click', clicked)
  hero.focus()
  fireEvent.keyDown(hero, { key: 'Enter' })
  expect(clicked).toHaveBeenCalledOnce()
  expect(where()).not.toMatch(/^\/title\//)
})

test('keyboard navigation enters the movie hero after clicking its background', async () => {
  const scrollHeight = vi.spyOn(Element.prototype, 'scrollHeight', 'get').mockReturnValue(100)
  const clientHeight = vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(50)
  try {
    const shelf = await home()
    fireEvent.click(await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Saltmarsh/ })))
    const hero = await screen.findByRole('region', { name: 'Saltmarsh' })
    const stop = await waitFor(() => hero.querySelector<HTMLElement>('.hero-stop')!)
    fireEvent.pointerMove(hero, { pointerType: 'mouse' })
    fireEvent.pointerDown(hero, { pointerType: 'mouse' })
    hero.focus()
    fireEvent.keyDown(hero, { key: 'ArrowDown' })
    expect(stop).toHaveFocus()
    fireEvent.keyDown(stop, { key: 'ArrowDown' })
    expect(hero.querySelector('.hero-actions button')).toHaveFocus()
  } finally { scrollHeight.mockRestore(); clientHeight.mockRestore() }
})

test.each([['mobile', true], ['desktop', false]])('on %s Space on the selected episode opens its details, and Close closes them', async (_device, mobile) => {
  // The old narrow list (821px and below), not the phone layout (760px and below), which has its own rows.
  vi.stubGlobal('matchMedia', vi.fn().mockImplementation((query: string) => ({ matches: mobile && query.includes('max-width') && !query.includes('760px'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  const shelf = await home()
  fireEvent.click(await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ })))
  await waitFor(() => expect(document.querySelectorAll('.td-pick').length).toBeGreaterThan(1))
  const first = document.querySelector<HTMLElement>('.td-pick')!
  first.focus()
  await waitFor(() => expect(first).toHaveAttribute('aria-expanded', 'true'))
  expect(document.querySelector('.td-details-panel')).toBeNull()
  fireEvent.keyDown(first, { key: ' ' })
  const panel = await waitFor(() => { const el = document.querySelector<HTMLElement>('.td-details-panel'); expect(el).not.toBeNull(); return el! })
  fireEvent.click(within(panel).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(document.querySelector('.td-details-panel')).toBeNull())
  vi.unstubAllGlobals()
})

test('episode arrows visit its controls before the menu and return to the episode', async () => {
  const shelf = await home()
  fireEvent.click(await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ })))
  await waitFor(() => expect(document.querySelector('.td-pick')).not.toBeNull())
  const pick = document.querySelector<HTMLElement>('.td-pick')!
  pick.focus()
  const row = pick.closest('.td-ep')!
  const controls = [...row.querySelectorAll<HTMLButtonElement>('.td-acts button, .td-kebab')].filter((el) => !el.disabled && !el.closest('[inert]'))
  for (const control of controls) {
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
    expect(control).toHaveFocus()
  }
  for (const control of [pick, ...controls.slice(0, -1)].reverse()) {
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft' })
    expect(control).toHaveFocus()
  }
  expect(row).toHaveAttribute('data-episode-playable')
})

test('Enter plays the focused episode and Escape restores it', async () => {
  const tracks = Object.assign([], { addEventListener: vi.fn(), removeEventListener: vi.fn() })
  const historyState = vi.spyOn(window.history, 'state', 'get').mockReturnValue({ idx: 2 })
  const original = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'textTracks')
  Object.defineProperty(HTMLMediaElement.prototype, 'textTracks', { configurable: true, get: () => tracks })
  try {
    const shelf = await home(true)
    fireEvent.click(await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ })))
    const season = await screen.findByRole('group', { name: 'Season' })
    fireEvent.click(within(season).getAllByRole('button')[1]!)
    await waitFor(() => expect(document.querySelectorAll('.td-pick').length).toBeGreaterThan(1))
    const pick = document.querySelectorAll<HTMLElement>('.td-pick')[1]!
    const id = pick.closest<HTMLElement>('.td-ep')!.dataset.ep!
    pick.focus()
    fireEvent.keyDown(pick, { key: 'Enter' })
    await waitFor(() => expect(where()).toMatch(/^\/watch\//))
    fireEvent.keyDown(await screen.findByLabelText('Player'), { key: 'Escape' })
    fireEvent.click(await screen.findByRole('button', { name: 'Close' }))
    await waitFor(() => expect(where()).toBe('/title/t1'))
    await waitFor(() => {
      const restored = [...document.querySelectorAll<HTMLElement>('.td-ep')].find((row) => row.dataset.ep === id)?.querySelector('.td-pick')
      expect(restored).toHaveFocus()
      expect(restored).toHaveAttribute('aria-expanded', 'true')
    })
  } finally {
    historyState.mockRestore()
    if (original) Object.defineProperty(HTMLMediaElement.prototype, 'textTracks', original)
    else Reflect.deleteProperty(HTMLMediaElement.prototype, 'textTracks')
  }
})

test('the / key is just a character while typing in a field', async () => {
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  const field = await screen.findByRole('searchbox', { name: 'Search' })
  fireEvent.keyDown(field, { key: '/' })
  expect(screen.getAllByRole('searchbox')).toHaveLength(1)
  fireEvent.keyDown(document.body, { key: 'Escape' })
  await waitFor(() => expect(screen.queryByRole('searchbox')).toBeNull())
})

test('triple-clicking the search panel\'s grip puts it back where it was, and never resizes it', async () => {
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  const grip = (await screen.findByRole('searchbox', { name: 'Search' })).closest('.hm-finder')!.querySelector<HTMLElement>('.hm-grip')!
  const panel = grip.closest<HTMLElement>('.hm-pop-panel')!
  fireEvent.keyDown(grip, { key: 'ArrowDown' })
  await waitFor(() => expect(panel.style.getPropertyValue('--dy')).toBe('16px'))
  for (const detail of [1, 2, 3]) fireEvent.click(grip, { detail })
  await waitFor(() => expect(panel.style.getPropertyValue('--dy')).toBe('0px'))
  expect(panel).toHaveAttribute('data-glide') // the reset glides
  await new Promise((r) => setTimeout(r, 450)) // longer than the wait for a third click
  expect(panel.style.getPropertyValue('--finder-w')).toBe('620px')
})

test('an admin also finds admin hits in Search, under a System filter, and they open in the admin portal', async () => {
  asAdmin = true
  try {
    await home()
    await screen.findByRole('button', { name: 'Search' })
    fireEvent.keyDown(document.body, { key: '/' })
    const field = await screen.findByRole('searchbox', { name: 'Search' })
    expect(screen.getByRole('button', { name: 'Server Settings' })).toBeInTheDocument()
    fireEvent.change(field, { target: { value: 'scan' } })
    fireEvent.click(await screen.findByRole('button', { name: /Scan · Films/ }))
    await waitFor(() => expect(where()).toBe('/admin/jobs/j1'))
  } finally {
    asAdmin = false
  }
})

test('a viewer gets no System filter and asks moss for no admin hits', async () => {
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  const field = await screen.findByRole('searchbox', { name: 'Search' })
  expect(screen.queryByRole('button', { name: 'Server Settings' })).toBeNull()
  fireEvent.change(field, { target: { value: 'scan' } })
  await new Promise((r) => setTimeout(r, 250)) // longer than the type-ahead pause
  const calls = (fetch as unknown as { mock: { calls: unknown[][] } }).mock.calls
  expect(calls.some(([url]) => String(url).includes('/api/v1/admin/search'))).toBe(false)
})

test('search leaves Tab to the browser and supports arrows within results', async () => {
  localStorage.setItem('kow.recentSearches', JSON.stringify(['dune', 'andor']))
  try {
    await home()
    await screen.findByRole('button', { name: 'Search' })
    fireEvent.keyDown(document.body, { key: '/' })
    const field = await screen.findByRole('searchbox', { name: 'Search' })
    expect(fireEvent.keyDown(field, { key: 'Tab' })).toBe(true)
    fireEvent.keyDown(field, { key: 'ArrowDown' })
    const hits = [...document.querySelectorAll<HTMLElement>('.hm-hit')]
    expect(hits[0]).toHaveFocus()
    fireEvent.keyDown(hits[0]!, { key: 'ArrowDown' })
    expect(hits[1]).toHaveFocus()
    expect(fireEvent.keyDown(hits[1]!, { key: 'Tab', shiftKey: true })).toBe(true)
  } finally {
    localStorage.removeItem('kow.recentSearches')
  }
})

/** A request of the caller, as moss lists it. */
const request = (id: string, title: string, extra: object = {}) => ({
  id, user_id: 'u2', requested_by: 'Bo', metadata_id: `meta-${id}`, title, year: 2020, kind: 'movie', library_id: 'l1', title_id: null, profile_id: 'p1', season: null, episodes: [],
  state: 'pending', reason: null, grab_id: null, approved_by: null, searched_at: null, created_at: '2026-12-20T10:00:00Z', updated_at: '2026-12-20T10:00:00Z', options: {}, searching: false,
  job_id: null, episodes_total: null, episodes_covered: null, next_search_at: null, ...extra,
})

test('the search is a dialog with a name, and My Requests finds the requests of the caller', async () => {
  requests = [request('r1', 'Dune'), request('r2', 'Heat', { state: 'available', title_id: 't1' })]
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  const search = within(await screen.findByRole('dialog', { name: 'Search' }))
  fireEvent.click(search.getByRole('button', { name: 'My Requests' }))
  expect(await search.findByRole('button', { name: /^Dune/ })).toBeInTheDocument()
  fireEvent.change(search.getByRole('searchbox'), { target: { value: 'hea' } })
  expect(search.queryByRole('button', { name: /^Dune/ })).toBeNull()
  fireEvent.click(search.getByRole('button', { name: /^Heat/ }))
  await waitFor(() => expect(where()).toContain('/title/t1'))
})

test('My Requests in the search says when none fits, and when they could not be loaded', async () => {
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  const search = within(await screen.findByRole('dialog', { name: 'Search' }))
  fireEvent.click(search.getByRole('button', { name: 'My Requests' }))
  expect(await search.findByText('The movies and series that you request show here.')).toBeInTheDocument()
  broken = '/api/v1/requests'
  await act(() => lastClient.resetQueries({ queryKey: ['my-requests'] }))
  expect(await search.findByText('unavailable')).toBeInTheDocument()
})

test('Browse libraries goes straight to the library page', async () => {
  await home()
  fireEvent.click(await screen.findByRole('button', { name: 'Browse Libraries' }))
  await waitFor(() => expect(screen.getByTestId('where')).toHaveTextContent('/library'))
  expect(screen.queryByRole('menu')).toBeNull()
})

test('keyboard focus opens Account without entering its menu', async () => {
  await home()
  const homeButton = await screen.findByRole('button', { name: 'Home' })
  homeButton.focus()
  fireEvent.keyDown(homeButton, { key: 'ArrowRight' })
  const browse = screen.getByRole('button', { name: 'Browse Libraries' })
  expect(browse).toHaveFocus()
  expect(browse).not.toHaveAttribute('aria-expanded')
  const account = screen.getByRole('button', { name: 'Account Menu' })
  for (let i = 0; i < 6 && document.activeElement !== account; i++) fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
  expect(account).toHaveFocus()
  expect(account).toHaveAttribute('aria-expanded', 'true')
  expect(await screen.findByRole('menu', { name: 'Account' })).toBeInTheDocument()
  expect(account).toHaveFocus()
  fireEvent.keyDown(account, { key: 'ArrowDown' })
  const first = within(screen.getByRole('menu', { name: 'Account' })).getAllByRole('menuitem')[0]!
  expect(first).toHaveFocus()
  fireEvent.keyDown(first, { key: 'ArrowUp' })
  expect(account).toHaveFocus()
  expect(account).toHaveAttribute('aria-expanded', 'true')
})

test('typing a query marks the first result, and Enter in the field opens it', async () => {
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  const field = await screen.findByRole('searchbox', { name: 'Search' })
  expect(document.querySelector('[data-pick]')).toBeNull()
  fireEvent.change(field, { target: { value: 'dune' } })
  // no titles in this mock moss, so the first result is the link to the search page
  await waitFor(() => expect(document.querySelector('.hm-hit')).toHaveAttribute('data-pick'))
  fireEvent.keyDown(field, { key: 'Enter' })
  await waitFor(() => expect(screen.getByTestId('where')).toHaveTextContent('/search?q=dune'))
})

test('Tab and Shift+Tab keep normal browser navigation on Home', async () => {
  await home()
  const nav = await screen.findByRole('button', { name: 'Search' })
  nav.focus()
  expect(fireEvent.keyDown(nav, { key: 'Tab' })).toBe(true)
  expect(fireEvent.keyDown(nav, { key: 'Tab', shiftKey: true })).toBe(true)
})

test('scrolling the hero row to the middle leaves hero keyboard focus', async () => {
  await home(false, undefined, false, false, true)
  const hero = await screen.findByRole('region', { name: /Resume|Featured/ })
  const row = await waitFor(() => {
    const found = document.querySelector<HTMLElement>('.hm-row[data-hero-row]')
    expect(found).not.toBeNull()
    return found!
  })
  const canvas = hero.closest<HTMLElement>('.canvas')!
  vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({ top: 100, height: 800 } as DOMRect)
  const bounds = vi.spyOn(row, 'getBoundingClientRect').mockReturnValue({ top: 501 } as DOMRect)
  fireEvent.keyDown(document.body, { key: 'ArrowDown' })
  expect(hero).toHaveFocus()
  canvas.scrollTop = 100
  fireEvent.scroll(canvas)
  expect(hero).toHaveFocus()
  bounds.mockReturnValue({ top: 500 } as DOMRect)
  canvas.scrollTop = 101
  fireEvent.scroll(canvas)
  expect(hero).not.toHaveFocus()
})

test('Up and Down move between the navigation, hero, actions and rows', async () => {
  const shelf = await home()
  const poster = await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Ashfall Tapes/ }))
  const hint = vi.fn()
  document.addEventListener('kow:poster-hint', hint, { once: true })
  const hero = await screen.findByRole('region', { name: /Resume|Featured/ })
  const action = within(hero).getAllByRole('button')[0]!
  const nav = screen.getByRole('link', { name: 'kownip home' })
  nav.focus()
  fireEvent.keyDown(nav, { key: 'ArrowDown' })
  expect(hero).toHaveFocus()
  expect(hero).toHaveClass('hm-scope-pulse')
  fireEvent.keyDown(hero, { key: 'ArrowDown' })
  expect(action).toHaveFocus()
  expect(action).toHaveClass('hm-scope-pulse')
  fireEvent.keyDown(action, { key: 'ArrowDown' })
  expect(poster).toHaveFocus()
  expect(poster).toHaveClass('hm-scope-pulse')
  expect(hint).toHaveBeenCalledOnce()
  fireEvent.keyDown(poster, { key: 'ArrowUp' })
  expect(action).toHaveFocus()
  fireEvent.keyDown(action, { key: 'ArrowUp' })
  expect(hero).toHaveFocus()
  fireEvent.keyDown(hero, { key: 'ArrowUp' })
  expect(nav).toHaveFocus()
})

test('episode hint starts on entering the list and dismisses on leaving it', async () => {
  const shelf = await home()
  fireEvent.click(await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ })))
  const season = await screen.findByRole('group', { name: 'Season' })
  await waitFor(() => expect(document.querySelectorAll('.td-pick').length).toBeGreaterThan(1))
  const chip = within(season).getByRole('button', { pressed: true })
  const events: unknown[] = []
  const hint = (event: Event) => events.push((event as CustomEvent<unknown>).detail)
  document.addEventListener('kow:poster-hint', hint)
  try {
    chip.focus()
    fireEvent.keyDown(chip, { key: 'ArrowDown' })
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' })
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' })
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' })
    expect(events).toEqual(['episode', false])
  } finally { document.removeEventListener('kow:poster-hint', hint) }
})

test('moving between poster rows centers the destination', async () => {
  const shelf = await home()
  const first = await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Ashfall Tapes/ }))
  const next = await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ }))
  const scroll = vi.fn()
  next.scrollIntoView = scroll
  first.focus()
  fireEvent.keyDown(first, { key: 'ArrowDown' })
  expect(next).toHaveFocus()
  expect(next).toHaveClass('hm-scope-pulse')
  expect(scroll).toHaveBeenCalledWith({ behavior: 'smooth', block: 'center', inline: 'nearest' })
})

test('arrow keys step through the hero after its content loads', async () => {
  let release!: () => void
  const gate = new Promise<void>((resolve) => { release = resolve })
  await home(false, gate)
  expect(screen.queryByRole('region', { name: /Resume|Featured/ })).not.toBeInTheDocument()
  release()
  const hero = await screen.findByRole('region', { name: /Resume.*Ashfall Tapes/i })
  hero.focus()
  fireEvent.keyDown(hero, { key: 'ArrowRight' })
  await screen.findByRole('region', { name: /Resume.*Saltmarsh/i })
  fireEvent.keyDown(hero, { key: 'ArrowLeft' })
  await screen.findByRole('region', { name: /Resume.*Ashfall Tapes/i })
})

test('hero steps wait for artwork while repeated keys supersede pending steps', async () => {
  await home(false, undefined, true)
  const hero = await screen.findByRole('region', { name: /Resume.*Ashfall Tapes/i })
  const images: ControlledImage[] = []
  class ControlledImage {
    onload: (() => void) | null = null
    onerror: (() => void) | null = null
    src = ''
    constructor() { images.push(this) }
    decode() { return Promise.resolve() }
  }
  vi.stubGlobal('Image', ControlledImage)
  hero.focus()
  fireEvent.keyDown(hero, { key: 'ArrowRight' })
  await waitFor(() => expect(images.some((image) => image.src.includes('/images/backdrop'))).toBe(true))
  const first = images.find((image) => image.src.includes('/images/backdrop'))!
  expect(hero).toHaveAttribute('aria-label', expect.stringMatching(/Ashfall Tapes/))
  fireEvent.keyDown(hero, { key: 'ArrowLeft', repeat: true })
  expect(hero).toHaveAttribute('aria-label', expect.stringMatching(/Ashfall Tapes/))
  await act(async () => { first.onload?.(); await Promise.resolve() })
  expect(hero).toHaveAttribute('aria-label', expect.stringMatching(/Ashfall Tapes/))
  fireEvent.keyDown(hero, { key: 'ArrowRight', repeat: true })
  await waitFor(() => expect(hero).toHaveAttribute('aria-label', expect.stringMatching(/Saltmarsh/)))
  expect((hero.querySelector('.hero-fill > .hero-picture') as HTMLElement).style.background).toContain('/images/backdrop')
})

test('the first time search opens, a tip spotlights the / shortcut once', async () => {
  localStorage.removeItem('kow.tip.slash')
  await home()
  await screen.findByRole('button', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: '/' })
  expect(await screen.findByRole('dialog', { name: 'Tip: Search Shortcut' })).toBeInTheDocument()
  const gotIt = screen.getByRole('button', { name: 'Got It' })
  fireEvent.pointerDown(gotIt)
  fireEvent.click(gotIt)
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Tip: Search Shortcut' })).toBeNull())
  expect(screen.getByRole('searchbox', { name: 'Search' })).toHaveFocus() // search stays open, ready to type in
  expect(localStorage.getItem('kow.tip.slash')).toBe('1')
})

/** A 390px phone: every phone query matches, hover does not. */
const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))

test('at phone width a poster tap opens its title at once, with no hero preview first', async () => {
  phoneWidth()
  const shelf = await home()
  const card = await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ }))
  fireEvent.pointerEnter(card.closest('.hm-card')!, { pointerType: 'touch' })
  fireEvent.click(card)
  expect(where()).toBe('/title/t1')
})

test('at phone width the hero Resume button has a dot before the episode, and a tap opens the whole overview', async () => {
  phoneWidth()
  await home()
  const hero = await screen.findByRole('region', { name: /Resume/ })
  const page = await waitFor(() => { const el = hero.querySelector<HTMLElement>('.ph-page[data-current]'); expect(el).not.toBeNull(); return el! })
  expect(within(page).getByRole('button', { name: /^Resume · \S/ })).toBeInTheDocument()
  const lede = await waitFor(() => { const el = page.querySelector<HTMLButtonElement>('.ph-lede'); expect(el).not.toBeNull(); return el! })
  expect(lede).toHaveTextContent('A box of tapes turns up in the ash.') // the series' overview, from the entry
  expect(lede).toHaveAttribute('aria-expanded', 'false')
  fireEvent.click(lede)
  expect(lede).toHaveAttribute('aria-expanded', 'true')
  fireEvent.click(lede)
  expect(lede).toHaveAttribute('aria-expanded', 'false')
})

test('at phone width the title page has no hero: a header, then the season chips and the episodes in one list', async () => {
  phoneWidth()
  const shelf = await home()
  fireEvent.click(await waitFor(() => shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/ })))
  const header = await screen.findByRole('banner', { name: 'Ashfall Tapes' })
  expect(header).toHaveClass('td-ph')
  expect(document.querySelector('.td .hero')).toBeNull()
  // A sheet over Home: its round X closes it, and Home stays underneath.
  const sheet = screen.getByRole('dialog', { name: 'Ashfall Tapes' })
  expect(within(sheet).getByRole('button', { name: 'Close' })).toBeInTheDocument()
  expect(shelf('Just Added').getByRole('button', { name: /^Ashfall Tapes/, hidden: true })).toBeInTheDocument()
})

test('at phone width a Continue watching tap opens the title, then the episode\'s page over it, once', async () => {
  phoneWidth()
  const shelf = await home()
  fireEvent.click(await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Ashfall Tapes/ })))
  expect(screen.getByRole('dialog', { name: 'Ashfall Tapes' })).toBeInTheDocument() // the title is the first to come, with the name from the card
  const episode = await screen.findByRole('dialog', { name: 'S2 · E4' })
  expect(episode.querySelector('.drawer-page')).not.toBeNull()
  expect(screen.getByRole('dialog', { name: 'Ashfall Tapes', hidden: true })).toBeInTheDocument()
  fireEvent.click(within(episode).getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'S2 · E4' })).toBeNull())
  expect(screen.getByRole('dialog', { name: 'Ashfall Tapes' })).toBeInTheDocument()
  expect(titlePeek('t1')?.episode).toBeUndefined() // coming back to the title does not ask for it again
})

test('a title moss refuses to delete comes back, with a toast', async () => {
  let answer!: (response: Response) => void
  deleteAnswer = new Promise((resolve) => { answer = resolve })
  const shelf = await home()
  await waitFor(() => expect(shelf('Continue Watching').getAllByText('Saltmarsh').length).toBeGreaterThan(0))
  const toast = vi.fn()
  const done = removeTitleNow(lastClient, { kind: 'movie', id: 't2', title: 'Saltmarsh' }, 'delete', toast)
  await waitFor(() => expect(shelf('Continue Watching').queryByText('Saltmarsh')).toBeNull())
  await act(async () => { answer(new Response(JSON.stringify({ error: { code: 'library_busy', message: 'busy' } }), { status: 409 })); await done })
  await waitFor(() => expect(shelf('Continue Watching').getAllByText('Saltmarsh').length).toBeGreaterThan(0))
  expect(toast).toHaveBeenCalledWith(expect.stringMatching(/^Couldn't delete "Saltmarsh"\./), { lasting: true })
  deleteAnswer = Promise.resolve(new Response(null, { status: 204 }))
})

test('a series leaves Continue watching by its menu, and Undo puts it back', async () => {
  const shelf = await home()
  const more = await waitFor(() => shelf('Continue Watching').getByRole('button', { name: 'More Actions for Ashfall Tapes' }))
  fireEvent.click(more)
  gone.add('t1')
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Remove From Continue Watching' }))
  await waitFor(() => expect(shelf('Continue Watching').queryByText('Ashfall Tapes')).toBeNull())
  expect(shelf('Continue Watching').getAllByText('Saltmarsh').length).toBeGreaterThan(0)
  await screen.findByRole('region', { name: 'Resume Saltmarsh' }) // the banner lets go of it too
  await waitFor(() => expect(fetched).toContain('DELETE /api/v1/continue-watching/e1'))
  const undo = await screen.findByRole('button', { name: 'Undo' })
  gone.delete('t1')
  fireEvent.click(undo)
  await waitFor(() => expect(shelf('Continue Watching').getAllByText('Ashfall Tapes').length).toBeGreaterThan(0))
  expect(fetched).toContain('PUT /api/v1/continue-watching/e1')
})

test('a title that cannot be removed from Continue watching comes back in its place', async () => {
  deleteAnswer = Promise.resolve(new Response(JSON.stringify({ error: { code: 'internal', message: 'no' } }), { status: 500 }))
  const shelf = await home()
  fireEvent.click(await waitFor(() => shelf('Continue Watching').getByRole('button', { name: 'More Actions for Ashfall Tapes' })))
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Remove From Continue Watching' }))
  await screen.findByText(/^Couldn't remove Ashfall Tapes from Continue Watching/)
  expect(shelf('Continue Watching').getAllByRole('button', { name: /^Play / }).map((b) => b.getAttribute('aria-label'))).toEqual(['Play Ashfall Tapes', 'Play Saltmarsh'])
  deleteAnswer = Promise.resolve(new Response(null, { status: 204 }))
})

test('the next episode of a series says so, without a bar, and Play starts it', async () => {
  episodePlace = 0
  try {
    const shelf = await home()
    const card = await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Ashfall Tapes/ }))
    expect(card).toHaveTextContent('S2 E4 · Next Episode')
    expect(card.querySelector('.hm-bar-progress')).toBeNull()
    const hero = await screen.findByRole('region', { name: 'Play Ashfall Tapes' })
    expect(within(hero).getByRole('button', { name: 'Play S2 E4' })).toBeInTheDocument()
    expect(hero.querySelector('.hm-bar-progress')).toBeNull()
  } finally { episodePlace = 600_000 }
})

const savedHome = (scope: string, over: Record<string, unknown> = {}) => localStorage.setItem(`kow.home.copy:${scope}`, JSON.stringify({
  v: 1, at: Date.now(), shelves: [], deferred: {}, fixed: { just_added: [], top_rated: [] }, ...over,
}))
const savedCard = (id: string) => ({ id, title: id, year: 2020, kind: 'movie', genres: [], hue: 1, meta: '', playable: true })
const mine = () => `${location.origin}:u2`

const savedContinue = (id: string, title: string, playId: string, label: string, kind: 'movie' | 'series' = 'series') => ({
  ...savedCard(id), title, kind, playId, resume: { label, pos: 0.9, at: 1000, left: '1 min left' },
})
/** The player needs a text track list, which jsdom does not have. */
async function withPlayer(run: () => Promise<void>) {
  const tracks = Object.assign([], { addEventListener: vi.fn(), removeEventListener: vi.fn() })
  const original = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'textTracks')
  Object.defineProperty(HTMLMediaElement.prototype, 'textTracks', { configurable: true, get: () => tracks })
  try { await run() } finally {
    if (original) Object.defineProperty(HTMLMediaElement.prototype, 'textTracks', original)
    else Reflect.deleteProperty(HTMLMediaElement.prototype, 'textTracks')
  }
}

test('Play on a saved card never plays the saved item: it waits for moss and plays the one it names now', async () => {
  savedHome(mine(), { continue: [savedContinue('t1', 'Ashfall Tapes', 'e0', 'S1 E1')] })
  let open!: () => void
  const gate = new Promise<void>((resolve) => { open = resolve })
  await withPlayer(async () => {
    const shelf = await home(true, gate)
    fireEvent.click(await waitFor(() => shelf('Continue Watching').getByRole('button', { name: 'Play Ashfall Tapes' })))
    await new Promise((resolve) => setTimeout(resolve, 100))
    expect(where()).toBe('/') // moss has not answered: nothing plays, and not the saved item
    open()
    await waitFor(() => expect(where()).toMatch(/^\/watch\/e1/))
    expect(new URLSearchParams(where()!.split('?')[1]).get('t')).toBe('600000')
    expect(fetched.some((call) => call.includes('/e0'))).toBe(false)
  })
})

test('Resume in the hero starts at the saved place', async () => {
  await withPlayer(async () => {
    await home(true)
    const hero = await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })
    fireEvent.click(within(hero).getByRole('button', { name: /^Resume/ }))
    await waitFor(() => expect(where()).toMatch(/^\/watch\/e1/))
    expect(new URLSearchParams(where()!.split('?')[1]).get('t')).toBe('600000')
    fireEvent.click(await screen.findByRole('button', { name: 'Back' })) // Home comes back at this hero, once
    await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })
  })
})

test('a card that moss no longer lists leaves with the answer, and the hero follows the first card that is left', async () => {
  savedHome(mine(), { continue: [savedContinue('gone', 'Finished Show', 'g1', 'S3 E9'), savedContinue('t1', 'Ashfall Tapes', 'e1', 'S2 E4')], heroes: { 'series:gone': {} } })
  let open!: () => void
  const gate = new Promise<void>((resolve) => { open = resolve })
  const shelf = await home(false, gate)
  expect(await screen.findByRole('region', { name: 'Resume Finished Show' })).toBeInTheDocument()
  expect(shelf('Continue Watching').getAllByText('Finished Show').length).toBeGreaterThan(0)
  open()
  await waitFor(() => expect(shelf('Continue Watching').queryAllByText('Finished Show')).toEqual([]))
  expect(await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })).toBeInTheDocument()
  expect(screen.queryByRole('region', { name: 'Resume Finished Show' })).toBeNull()
})


test('with no library an admin is sent to add one', async () => {
  asAdmin = true
  noTitles = true
  libraries = []
  await home()
  expect(await screen.findByRole('heading', { level: 1, name: 'Add Your First Library' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('link', { name: 'Add a Library' }))
  expect(where()).toBe('/admin/library?add')
})

test('with nothing to watch a viewer gets no admin link', async () => {
  noTitles = true
  libraries = []
  await home()
  expect(await screen.findByRole('heading', { level: 1, name: 'Nothing to watch yet' })).toBeInTheDocument()
  expect(screen.queryByRole('link', { name: 'Add a Library' })).not.toBeInTheDocument()
})

test('with libraries that hold no titles an admin is sent to the scans', async () => {
  asAdmin = true
  noTitles = true
  libraries = [{ id: 'l1', name: 'Films', kind: 'movies', counts: { movies: 0, files: 0, unprobed: 0, unmatched: 0 } }]
  await home()
  expect(await screen.findByRole('heading', { level: 1, name: 'No titles yet' })).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'View Scans' })).toHaveAttribute('href', '/admin/jobs')
})

test('a library list that fails to load is an error, not an empty Home', async () => {
  asAdmin = true
  noTitles = true
  libraries = 'error'
  await home()
  expect(await screen.findByText("Couldn't load the libraries")).toBeInTheDocument()
  expect(screen.queryByText('Add Your First Library')).not.toBeInTheDocument()
})

/** Saves what the person chose for Home, as the follower does with moss's answer. */
const layout = (chosen: object) => localStorage.setItem(HOME_LAYOUT.key, JSON.stringify(chosen))
/** The shelves of Home from the top to the bottom. */
const shelfNames = () => [...document.querySelectorAll('.hm-main h2')].map((h) => h.textContent).filter(Boolean)
const asked = (path: string) => fetched.filter((call) => call.includes(path))

test('with Continue Watching off, Home has no such row and the hero still shows what the person can resume', async () => {
  layout({ shownRows: { 'row:continue': false } })
  await home()
  expect(await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })).toBeInTheDocument()
  await waitFor(() => expect(shelfNames()).toEqual(['Just Added', 'Slow-burn mysteries', 'Films']))
})

test('with the hero banner off there is no hero, no space for one while Home loads, and no request for one', async () => {
  layout({ heroBanner: false })
  let open!: () => void
  rowGate = new Promise((resolve) => { open = resolve })
  const heroes: Element[] = []
  const watch = new MutationObserver(() => heroes.push(...document.querySelectorAll('.hero')))
  watch.observe(document.body, { childList: true, subtree: true })
  const shelf = await home(false, rowGate, true)
  await waitFor(() => expect(document.querySelector('.hm-row--sk')).toBeInTheDocument())
  open()
  const card = await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Saltmarsh/ }))
  // Neither the pointer nor the focus on a card asks for a hero.
  fireEvent.pointerEnter(card.closest('.hm-card')!)
  act(() => card.focus())
  await new Promise((resolve) => setTimeout(resolve, 600))
  watch.disconnect()
  expect(heroes).toEqual([])
  expect(asked('/api/v1/items/t2')).toEqual([])
  expect(within(card.closest<HTMLElement>('.hm-card')!).getByRole('button', { name: 'Play Saltmarsh' })).toBeInTheDocument()
})

test('with no hero the arrow keys start at the first card and move between the bar and the rows', async () => {
  layout({ heroBanner: false })
  const shelf = await home()
  const card = await waitFor(() => shelf('Continue Watching').getByRole('button', { name: /^Ashfall Tapes/ }))
  fireEvent.keyDown(document.body, { key: 'ArrowDown' })
  expect(card).toHaveFocus()
  fireEvent.keyDown(card, { key: 'ArrowUp' })
  expect(document.activeElement?.closest('.hm-bar')).not.toBeNull()
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' })
  expect(card).toHaveFocus()
})

test('with both off, Home does not ask for the Continue watching list', async () => {
  layout({ heroBanner: false, shownRows: { 'row:continue': false } })
  await home()
  await waitFor(() => expect(shelfNames()).toEqual(['Just Added', 'Slow-burn mysteries', 'Films']))
  expect(asked('/continue-watching')).toEqual([])
  expect(document.querySelector('.hero')).toBeNull()
})

test('an empty Home with both off still says what to do, and asks for no Continue watching list', async () => {
  layout({ heroBanner: false, shownRows: { 'row:continue': false } })
  noTitles = true
  libraries = []
  await home()
  expect(await screen.findByRole('heading', { level: 1, name: 'Nothing to watch yet' })).toBeInTheDocument()
  expect(asked('/continue-watching')).toEqual([])
})

test('a custom order decides which shelf is where, and an id that moss does not list is skipped', async () => {
  layout({ customOrder: ['library:gone', 'library:l1', 'row:just_added', 'row:continue'] })
  const shelf = await home()
  await waitFor(() => expect(shelfNames()).toEqual(['Films', 'Just Added', 'Slow-burn mysteries', 'Continue Watching']))
  // Just added and what follows it by default are where they are; the hero does not follow the order.
  expect(await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })).toBeInTheDocument()
  expect(shelf('Films').getByRole('link', { name: 'Browse all from Films' })).toBeInTheDocument()
})

test('a shelf in one of the first places is drawn without waiting for the observer, so that it does not push the others down', async () => {
  vi.stubGlobal('IntersectionObserver', class { observe() {} disconnect() {} unobserve() {} })
  layout({ customOrder: ['library:l1', 'row:continue'] })
  await home()
  await waitFor(() => expect(shelfNames().slice(0, 2)).toEqual(['Films', 'Continue Watching']))
})

test('a row that is off is not on Home and asks moss for nothing; the others are where they were', async () => {
  layout({ heroBanner: false, customOrder: ['library:l1', 'row:just_added', 'row:continue'], shownRows: { 'library:l1': false, 'row:just_added': false } })
  await home()
  await waitFor(() => expect(shelfNames()).toEqual(['Slow-burn mysteries', 'Continue Watching']))
  expect(asked('/rows/just_added?').filter((call) => !call.includes('collection_id'))).toEqual([])
  expect(asked('/libraries/l1/titles')).toEqual([])
})

test('the banner takes its titles from Just Added also when that row is off', async () => {
  justAdded = [{ kind: 'movie', id: 't1', library_id: 'l1', title: 'Ashfall Tapes', genres: [], playable: true, added_at: '2026-11-01T00:00:00Z' }]
  layout({ shownRows: { 'row:just_added': false } })
  await home()
  expect(await screen.findByRole('region', { name: 'Featured Ashfall Tapes' })).toBeInTheDocument()
  expect(shelfNames()).not.toContain('Just Added')
})

const ALL_OFF = { 'row:continue': false, 'row:just_added': false, 'row:top_rated': false, 'collection:c1': false, 'library:l1': false }

test('with every row and the banner off, Home says so and leads to the settings of Home', async () => {
  layout({ heroBanner: false, shownRows: ALL_OFF })
  await home()
  expect(await screen.findByRole('heading', { level: 1, name: 'Every Row Is Off' })).toBeInTheDocument()
  expect(shelfNames()).toEqual([])
  expect(asked('/continue-watching')).toEqual([])
  fireEvent.click(screen.getByRole('link', { name: 'Choose Rows' }))
  expect(await screen.findByRole('list', { name: 'Rows of Home' })).toBeInTheDocument()
})

test('with every row off and the banner on, Home is the banner alone', async () => {
  layout({ shownRows: ALL_OFF })
  await home()
  expect(await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })).toBeInTheDocument()
  expect(shelfNames()).toEqual([])
  expect(screen.queryByText('Every Row Is Off')).toBeNull()
})

test('when the only rows that are on have no titles, Home says so, not that there are none', async () => {
  layout({ heroBanner: false, shownRows: { ...ALL_OFF, 'row:top_rated': true } })
  await home()
  expect(await screen.findByRole('heading', { level: 1, name: 'Nothing in These Rows Yet' })).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'Choose Rows' })).toBeInTheDocument()
})

test.each([
  ['the collections, with one of them on', { ...ALL_OFF, 'collection:c1': true }, '/api/v1/collections'],
  ['the only row that is on', { ...ALL_OFF, 'row:top_rated': true }, '/api/v1/rows/top_rated'],
])('a Home that could not load %s is an error, not a Home with no rows', async (_, shownRows, path) => {
  broken = path
  layout({ heroBanner: false, shownRows })
  await home()
  expect(await screen.findByText("Couldn't load Home")).toBeInTheDocument()
  expect(screen.queryByRole('link', { name: 'Choose Rows' })).toBeNull()
})

test('while the libraries are on their way, a row that is off holds no place', async () => {
  layout({ customOrder: ['row:continue', 'library:l1', 'row:just_added'], shownRows: { 'library:l1': false } })
  rowGate = new Promise(() => {})
  const shelf = await home()
  await waitFor(() => expect(shelf('Continue Watching').getAllByRole('button').length).toBeGreaterThan(0))
  expect(asked('/rows/just_added')).toHaveLength(1)
})

test('while the libraries are on their way, no shelf shows above the place of one that cannot be named yet', async () => {
  layout({ customOrder: ['row:continue', 'library:l1', 'row:just_added'] })
  let open!: () => void
  rowGate = new Promise((resolve) => { open = resolve })
  const shelf = await home()
  await waitFor(() => expect(shelf('Continue Watching').getAllByRole('button').length).toBeGreaterThan(0))
  expect(shelfNames()).toEqual(['Continue Watching'])
  open()
  await waitFor(() => expect(shelfNames()).toEqual(['Continue Watching', 'Films', 'Just Added', 'Slow-burn mysteries']))
})

test('the saved copy paints in the person\'s order, before moss answers', async () => {
  savedHome(mine(), { continue: [savedContinue('t1', 'Ashfall Tapes', 'e1', 'S2 E4')], fixed: { just_added: [savedCard('t9')] }, shelves: [{ id: 'l1', name: 'Films', kind: 'library', to: '/library/l1' }], deferred: { 'library:l1': [savedCard('t8')] } })
  layout({ customOrder: ['library:l1', 'row:just_added', 'row:continue'] })
  rowGate = new Promise(() => {})
  await home(false, rowGate)
  await waitFor(() => expect(shelfNames()).toEqual(['Films', 'Just Added', 'Continue Watching']))
})

test('a change of the layout in another tab shows on the open Home', async () => {
  await home()
  await waitFor(() => expect(shelfNames()).toHaveLength(4))
  await screen.findByRole('region', { name: 'Resume Ashfall Tapes' })
  layout({ heroBanner: false, customOrder: ['library:l1', 'row:continue'] })
  act(() => { window.dispatchEvent(new StorageEvent('storage', { key: HOME_LAYOUT.key })) })
  await waitFor(() => expect(shelfNames()).toEqual(['Films', 'Continue Watching', 'Just Added', 'Slow-burn mysteries']))
  expect(document.querySelector('.hero')).toBeNull()
})
