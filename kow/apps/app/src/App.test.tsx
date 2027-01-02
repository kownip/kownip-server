import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, unstable_HistoryRouter as HistoryRouter, useLocation, useNavigate } from 'react-router'
import { AuthProvider, createLayerHistory, writeStored } from '@kow/shared'
import { CALENDAR_ENABLED } from './storageKeys'
import { AppRoutes } from './App'
import { watchPartyEnabled, setWatchPartyEnabled } from './watch-party/enabled'
import { seriesFixtureAnswer } from './title/seriesFixture'

const admin = { id: 'u1', username: 'ada', display_name: 'Ada Lovelace', is_admin: true }
const viewer = { id: 'u2', username: 'bo', display_name: 'Bo', is_admin: false }

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })

/** moss as a table of `METHOD path` to responses. */
function moss(routes: Record<string, () => Response>) {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const make = routes[`${init?.method ?? 'GET'} ${url}`]
      return make ? make() : seriesFixtureAnswer(url) ?? json(200, { items: [] }) // an empty list is what moss answers for rows and shortcuts
    }),
  )
}

function renderAt(path: string | { pathname: string; state: unknown }, client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  return render(
    <QueryClientProvider client={client}>
      <AuthProvider>
        <MemoryRouter initialEntries={[path]}>
          <AppRoutes />
          <Location />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

function Location() {
  const { pathname } = useLocation()
  return <output data-testid="location">{pathname}</output>
}

test.each(['/nope/there', '/movies/m1'])('an address that does not exist (%s) says so and links to Home', async (path) => {
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt(path)
  expect(await screen.findByText('There is no such page.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('link', { name: 'Go to Home' }))
  await waitFor(() => expect(screen.getByTestId('location').textContent).toBe('/'))
  expect(screen.queryByText('There is no such page.')).toBeNull()
})

test('G navigation respects typing, cancellation and admin access', async () => {
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt('/search')
  const search = await screen.findByRole('searchbox', { name: 'Search' })
  fireEvent.keyDown(search, { key: 'g' })
  expect(document.documentElement).not.toHaveAttribute('data-go-hints')
  fireEvent.keyDown(document.body, { key: 'g' })
  fireEvent.keyDown(document.body, { key: '.' })
  expect(screen.getByTestId('location')).toHaveTextContent('/search')
  fireEvent.keyDown(document.body, { key: 'g' })
  fireEvent.keyDown(document.body, { key: 'Escape' })
  fireEvent.keyDown(document.body, { key: 'h' })
  expect(screen.getByTestId('location')).toHaveTextContent('/search')
  expect(document.documentElement).not.toHaveAttribute('data-go-hints')
})

test('G then C opens the calendar, unless it is off', async () => {
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  writeStored(CALENDAR_ENABLED, false)
  renderAt('/search')
  await screen.findByRole('searchbox', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: 'g' })
  fireEvent.keyDown(document.body, { key: 'c' })
  expect(screen.getByTestId('location')).toHaveTextContent('/search')
  act(() => writeStored(CALENDAR_ENABLED, true))
  fireEvent.keyDown(document.body, { key: 'g' })
  fireEvent.keyDown(document.body, { key: 'c' })
  await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('/calendar'))
})

test('G then 3 navigates to the third rail item while the account menu is open', async () => {
  vi.spyOn(HTMLElement.prototype, 'getClientRects').mockReturnValue([{}] as unknown as DOMRectList)
  moss({ 'GET /api/v1/auth/me': () => json(200, admin) })
  renderAt('/search')
  await screen.findByRole('searchbox', { name: 'Search' })
  fireEvent.keyDown(document.body, { key: 'g' })
  expect(await screen.findByRole('menu', { name: 'Account' })).toBeInTheDocument()
  fireEvent.keyDown(document.body, { key: '3' })
  await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('/discover'))
  vi.restoreAllMocks()
})

test.each(['/search', '/preferences', '/admin/logs'])('G numbers every visible rail item in %s', async (path) => {
  vi.spyOn(HTMLElement.prototype, 'getClientRects').mockReturnValue([{}] as unknown as DOMRectList)
  moss({ 'GET /api/v1/auth/me': () => json(200, admin) })
  renderAt(path)
  await screen.findByRole('button', { name: 'Account Menu' })
  await waitFor(() => expect(document.querySelector('.side-rail-list a')).toBeInTheDocument())
  fireEvent.keyDown(document.body, { key: 'g' })
  const links = document.querySelectorAll<HTMLAnchorElement>('.side-rail-list > li.exit > a, .side-rail-list > li > a[data-to]')
  expect(links.length).toBeGreaterThan(1)
  Array.from(links).slice(0, 9).forEach((link, index) => {
    expect(link.querySelector('.side-rail-go-hint')).toHaveTextContent(String(index + 1))
  })
  fireEvent.keyDown(document.body, { key: 'Escape' })
  expect(document.documentElement).not.toHaveAttribute('data-go-hints')
  vi.restoreAllMocks()
})

beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

// The address moss puts in a TV's QR code (`verification_url_complete`).
test('the page of a device code opens with the code filled in, and approves nothing', async () => {
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt('/device/123456')
  expect(await screen.findByLabelText('Code')).toHaveValue('123456')
  expect(screen.getByRole('button', { name: 'Continue' })).toBeEnabled()
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  expect(vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes('device-sign-in'))).toEqual([])
})

test('a signed-out person who opens a device code signs in first, then gets the code', async () => {
  let signedIn = false
  moss({
    'GET /api/v1/auth/me': () => (signedIn ? json(200, viewer) : json(401, { error: { code: 'unauthenticated', message: 'sign in' } })),
    'POST /api/v1/auth/login': () => { signedIn = true; return json(200, { expires_at: '2030-01-01T00:00:00Z', user: viewer }) },
  })
  renderAt('/device/123456')
  fireEvent.change(await screen.findByLabelText('Username'), { target: { value: 'bo' } })
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'password' } })
  fireEvent.click(screen.getByRole('button', { name: 'Sign in' }))
  expect(await screen.findByLabelText('Code')).toHaveValue('123456')
})

test('a signed-out visit lands on the sign-in page', async () => {
  moss({ 'GET /api/v1/auth/me': () => json(401, { error: { code: 'unauthenticated', message: 'no session' } }) })
  renderAt('/')
  expect(await screen.findByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument()
})

const openAccount = async () => fireEvent.click(await screen.findByRole('button', { name: 'Account Menu' }))

test('signing out asks first, then returns to the sign-in page', async () => {
  moss({
    'GET /api/v1/auth/me': () => json(200, viewer),
    'POST /api/v1/auth/logout': () => new Response(null, { status: 204 }),
  })
  renderAt('/')
  await openAccount()
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Sign Out' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }))
  expect(vi.mocked(fetch)).not.toHaveBeenCalledWith('/api/v1/auth/logout', expect.anything())
  await openAccount()
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Sign Out' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Sign Out' }))
  await waitFor(() => expect(screen.getByRole('heading', { name: /^Sign in to/ })).toBeInTheDocument())
})


test('with Watch Party off a join link shows a notice; turning it on shows the room', async () => {
  setWatchPartyEnabled(viewer.id, false)
  moss({
    'GET /api/v1/auth/me': () => json(200, viewer),
    'GET /api/v1/watch-party/rooms/by-code/ABC': () => json(200, { id: 'r1', name: 'Movie Night', host: { id: 'u1', name: 'Ada' }, member_count: 1 }),
  })
  renderAt('/watch-party/ABC')
  expect(await screen.findByRole('heading', { name: 'Watch Party Is Off' })).toBeInTheDocument()
  expect(screen.getByTestId('location').textContent).toBe('/watch-party/ABC')
  fireEvent.click(screen.getByRole('button', { name: 'Turn on Watch Party' }))
  expect(await screen.findByRole('heading', { name: 'Join a Room' })).toBeInTheDocument()
  expect(watchPartyEnabled(viewer.id)).toBe(true)
})

/** A window whose width can change: `turn` tells the page, as a phone that turns does. */
function phone() {
  let narrow = true
  const heard = new Set<() => void>()
  vi.stubGlobal('matchMedia', (media: string) => ({
    media,
    get matches() { return narrow && media.includes('max-width: 760px') },
    addEventListener: (_: string, tell: () => void) => heard.add(tell),
    removeEventListener: (_: string, tell: () => void) => heard.delete(tell),
  }))
  return (upright: boolean) => act(() => { narrow = upright; heard.forEach((tell) => tell()) })
}

test('a phone that turns keeps the open title, its dialog and the typed text', async () => {
  const turn = phone()
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt('/title/t1')
  fireEvent.click((await screen.findAllByRole('button', { name: 'More Actions' })).at(-1)!)
  fireEvent.click(await screen.findByRole('menuitem', { name: 'Report a Problem' }))
  fireEvent.change(screen.getByRole('textbox', { name: /Note/ }), { target: { value: 'The sound is late' } })
  turn(false)
  expect(screen.getByRole('textbox', { name: /Note/ })).toHaveValue('The sound is late')
  expect(document.querySelector('.td-sheet-page')).toBeInTheDocument()
  turn(true)
  expect(screen.getByRole('textbox', { name: /Note/ })).toHaveValue('The sound is late')
})

test('a title that is opened on a wide window stays a page when the window narrows', async () => {
  const turn = phone()
  turn(false)
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt('/title/t1')
  await screen.findByRole('heading', { name: 'Ashfall Tapes' })
  turn(true)
  expect(document.querySelector('.td-sheet-page')).toBeNull()
  expect(document.querySelector('.td--phone')).toBeInTheDocument()
})

test('phone: a title sheet that the person comes back to from the player closes to the page under it, never to the player', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  const none = () => json(404, { error: { code: 'not_found', message: 'no' } }) // the sheet says so; how it closes is the same
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer), 'GET /api/v1/items/m1': none })
  const Go = () => { const go = useNavigate(); return <>{['/search', '/watch/m1', '/title/m1'].map((to) => <button key={to} type="button" onClick={() => void go(to)}>go {to}</button>)}</> }
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider><MemoryRouter><AppRoutes /><Location /><Go /></MemoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
  for (const to of ['/search', '/watch/m1', '/title/m1']) {
    fireEvent.click(screen.getByRole('button', { name: `go ${to}`, hidden: true }))
    await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent(to))
  }
  await waitFor(() => expect(document.querySelector('dialog[open]')).not.toBeNull())
  fireEvent(document.querySelector('dialog[open]')!, new Event('cancel', { cancelable: true }))
  await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('/search'))
})

/** The app with the browser's own history, as `App` makes it. */
function renderInBrowser(address: string) {
  window.history.pushState(null, '', `#${address}`)
  renderInBrowserAgain()
}
/** The app loaded anew on the entry that the browser is on. */
function renderInBrowserAgain() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider><HistoryRouter history={createLayerHistory()}><AppRoutes /></HistoryRouter></AuthProvider>
    </QueryClientProvider>,
  )
}
/** Until the open layers have their history entries. */
const layers = (count: number) => waitFor(() => expect((window.history.state as { kowLayer?: number }).kowLayer ?? 0).toBe(count))

test('phone: browser Back from the title of a search result leads to the same search', async () => {
  phone()
  const hit = { id: 'm9', kind: 'movie', title: 'Harvest Moon', year: 2020, library_id: 'l1', library_name: 'Movies' }
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (url === '/api/v1/auth/me') return json(200, viewer)
    if (url === '/api/v1/items/m9') return json(200, { kind: 'movie', movie: { ...hit, files: [], genres: [], ratings: [], spoken_languages: [], production_companies: [], production_countries: [], keywords: [] } })
    return url.startsWith('/api/v1/search?') ? json(200, { items: [hit] }) : json(200, { items: [] })
  }))
  renderInBrowser('/search?q=harvest')
  fireEvent.click(await screen.findByText('Harvest Moon'))
  await waitFor(() => expect(window.location.hash).toBe('#/title/m9'))
  await waitFor(() => expect(document.querySelectorAll('dialog[open]')).toHaveLength(1))
  act(() => window.history.back())
  await waitFor(() => expect(document.querySelector('dialog[open]')).toBeNull())
  expect(window.location.hash).toBe('#/search?q=harvest')
  expect(screen.getByText('Harvest Moon')).toBeInTheDocument()
})

test('phone: browser Back closes the episode\'s page and keeps the title sheet under it', async () => {
  phone()
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderInBrowser('/title/t1')
  fireEvent.click((await screen.findAllByText('Windfall'))[0]!)
  await layers(1)
  expect(document.querySelectorAll('dialog[open]')).toHaveLength(2)
  act(() => window.history.back())
  await waitFor(() => expect(document.querySelectorAll('dialog[open]')).toHaveLength(1))
  expect(document.querySelector('.td-sheet-page')).toBeInTheDocument()
  expect(window.location.hash).toBe('#/title/t1')
})

/** A tablet whose window can be made narrow. */
function tabletWindow() {
  let wide = true
  const heard = new Set<() => void>()
  vi.stubGlobal('matchMedia', (media: string) => ({
    media,
    get matches() { return media.includes('hover: none') ? wide || (!media.includes('min-width') && !media.includes('max-width')) : !wide && media.includes('max-width: 760px') },
    addEventListener: (_: string, tell: () => void) => heard.add(tell),
    removeEventListener: (_: string, tell: () => void) => heard.delete(tell),
  }))
  return (now: boolean) => act(() => { wide = now; heard.forEach((tell) => tell()) })
}
const pages = () => [...document.querySelectorAll('dialog[open] > .drawer')].map((el) => (el.matches('.drawer-page') ? el.matches('.ep') ? 'episode' : 'title' : 'other'))
const back = () => act(() => window.history.back())

test('tablet: a title and an episode are pages in a row, and browser Back goes one step at a time', async () => {
  tabletWindow()
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderInBrowser('/search')
  await screen.findByRole('searchbox', { name: 'Search' })
  act(() => { window.location.hash = '#/title/t1' })
  fireEvent.click((await screen.findAllByText('Windfall'))[0]!)
  await layers(1)
  expect(pages()).toEqual(['title', 'episode'])
  expect(screen.getByRole('searchbox', { name: 'Search', hidden: true })).toBeInTheDocument() // the page below stays
  expect(window.location.hash).toMatch(/^#\/title\/t1\?episode=/)
  back()
  await waitFor(() => expect(pages()).toEqual(['title']))
  expect(window.location.hash).toBe('#/title/t1')
  act(() => window.history.forward())
  await waitFor(() => expect(pages()).toEqual(['title', 'episode']))
  back()
  await waitFor(() => expect(pages()).toEqual(['title']))
  back()
  await waitFor(() => expect(pages()).toEqual([]))
  expect(window.location.hash).toBe('#/search')
})

test('tablet: a title that opens from a title lies over it, and Back leads to the first', async () => {
  tabletWindow()
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer), 'GET /api/v1/items/t2': () => json(404, { error: { code: 'not_found', message: 'no' } }) }) // the page says so; how it moves is the same
  renderInBrowser('/search')
  await screen.findByRole('searchbox', { name: 'Search' })
  act(() => { window.location.hash = '#/title/t1' })
  await waitFor(() => expect(pages()).toEqual(['title']))
  const first = document.querySelector('.td-sheet-page')
  act(() => { window.location.hash = '#/title/t2' })
  await waitFor(() => expect(pages()).toEqual(['title', 'title']))
  back()
  await waitFor(() => expect(pages()).toEqual(['title']))
  expect(document.querySelector('.td-sheet-page')).toBe(first)
})

test('tablet: a link to an episode opens it over its title, and the title alone once it was closed', async () => {
  tabletWindow()
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderInBrowser('/title/t1?episode=t1-s2-e5')
  await waitFor(() => expect(pages()).toEqual(['title', 'episode']))
  fireEvent.click(document.querySelector('.ep .drawer-back')!)
  await waitFor(() => expect(pages()).toEqual(['title']))
  await layers(0)
  cleanup()
  renderInBrowserAgain()
  await waitFor(() => expect(pages()).toEqual(['title']))
  await screen.findAllByText('Windfall')
  expect(pages()).toEqual(['title'])
})

test('a tablet window that is made narrow keeps the open title as the page it is', async () => {
  const size = tabletWindow()
  moss({ 'GET /api/v1/auth/me': () => json(200, viewer) })
  renderAt('/title/t1')
  await screen.findAllByText('Windfall')
  const title = document.querySelector('.td-sheet-page.drawer-page')
  expect(title).not.toBeNull()
  size(false)
  expect(document.querySelector('.td-sheet-page.drawer-page')).toBe(title)
})
