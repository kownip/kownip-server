// The calendar page against a small stand-in for moss: what each view shows, how it moves, and adding and removing series.
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { PlayContext } from '../player/context'
import { CalendarGate } from './CalendarGate'
import { CalendarPage } from './CalendarPage'
import { episode, series } from './fixtures'
import type { CalendarEpisode, CalendarSeries } from './model'

// A Saturday. December 2026 runs from Sunday November 29 to Saturday January 2 in the grid.
const NOW = new Date(2026, 11, 19, 12)

let episodes: CalendarEpisode[]
let mine: CalendarSeries[]
/** The kinds of the libraries open to the signed-in user. */
let libraries: string[]
let library: CalendarSeries[]
let refuse: boolean
let requests: string[]
const play = vi.fn()

const json = (body: unknown, status = 200) => new Response(status === 204 ? null : JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

async function moss(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = new URL(String(input), 'http://moss')
  const path = url.pathname.replace('/api/v1', '')
  const method = init?.method ?? 'GET'
  requests.push(`${method} ${path}${url.search}`)
  const inMine = (id: string) => mine.some((s) => s.id === id)
  if (path === '/libraries') return json({ items: libraries.map((kind) => ({ id: kind, name: kind, kind })) })
  if (path === '/me/calendar') {
    const [from, to] = [url.searchParams.get('from')!, url.searchParams.get('to')!]
    return json({ items: episodes.filter((e) => inMine(e.series_id) && e.air_date >= from && e.air_date <= to).sort((a, b) => a.air_date.localeCompare(b.air_date)) })
  }
  if (path === '/me/calendar/series') return json({ items: mine })
  if (path === '/me/calendar/suggestions') return json({ items: library.filter((s) => !inMine(s.id)) })
  const one = /^\/me\/calendar\/series\/(.+)$/.exec(path)?.[1]
  if (one) {
    if (refuse) return json({ error: { code: 'internal', message: 'The server has a problem.' } }, 500)
    mine = mine.filter((s) => s.id !== one)
    if (method === 'PUT') mine = [...mine, library.find((s) => s.id === one)!]
    return json(null, 204)
  }
  if (path === '/search') return json({ items: library.filter((s) => s.title.toLowerCase().includes(url.searchParams.get('q')!.toLowerCase())).map((s) => ({ kind: 'series', id: s.id, title: s.title, subtitle: '2022', year: 2022 })) })
  if (path === '/auth/me') return json({ id: 'u1', username: 'bo', display_name: 'Bo', is_admin: false })
  return json({ items: [] })
}

beforeEach(() => {
  localStorage.clear()
  vi.useFakeTimers({ toFake: ['Date'], now: NOW })
  requests = []
  refuse = false
  libraries = ['movies', 'shows']
  play.mockReset()
  episodes = [
    episode({ id: 'sev5', series_id: 'sev', series_title: 'Severance', season_number: 2, number: 5, title: 'Trojan’s Horse', air_date: '2026-12-25' }),
    ...Array.from({ length: 8 }, (_, i) => episode({ id: `and${i + 1}`, series_id: 'and', series_title: 'Andor', season_number: 2, number: i + 1, air_date: '2026-12-19', available: i < 2, watched: i < 1 })),
  ]
  mine = [
    series({ id: 'and', title: 'Andor', next_episode: episodes[1]! }),
    series({ id: 'sev', title: 'Severance', next_episode: episodes[0]! }),
  ]
  library = [...mine, series({ id: 'bear', title: 'The Bear', next_episode: episode({ series_id: 'bear', season_number: 4, number: 1, air_date: '2026-12-24' }) })]
  vi.stubGlobal('fetch', vi.fn(moss))
  vi.stubGlobal('scrollTo', vi.fn())
})
afterEach(() => { cleanup(); vi.useRealTimers(); vi.unstubAllGlobals() })

const Where = () => { const { pathname, search } = useLocation(); return <output data-testid="where">{pathname + search}</output> }
const where = () => screen.getByTestId('where').textContent

function mount({ phone = false } = {}) {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: phone && query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/calendar']}>
          <ToastProvider><PlayContext.Provider value={play}>
            <Routes><Route path="/calendar" element={<CalendarGate><CalendarPage /></CalendarGate>} /><Route path="*" element={null} /></Routes>
          </PlayContext.Provider></ToastProvider>
          <Where />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}
const period = (name: string) => screen.findByRole('heading', { level: 1, name })
const cell = (name: string) => screen.getByRole('cell', { name })
const switchTo = (view: string) => fireEvent.click(screen.getByRole('radio', { name: view }))

/* ---- the month ---- */

test('the month shows each release on its day, a season drop as one, and says what each is', async () => {
  mount()
  expect(await screen.findByRole('link', { name: 'Severance, season 2 episode 5, Friday December 25' })).toBeInTheDocument()
  await period('December 2026')
  expect(screen.getAllByRole('columnheader').map((h) => h.getAttribute('aria-label'))).toEqual(['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'])
  const today = cell('Saturday, December 19')
  expect(today).toHaveAttribute('aria-current', 'date')
  const drop = within(today).getByRole('link')
  expect(drop).toHaveAccessibleName('Andor, season 2 episodes 1 to 8, Saturday December 19, season premiere, 2 of 8 available')
  expect(drop).toHaveTextContent('S2 · E1–E8')
  expect(requests).toContain('GET /me/calendar?from=2026-11-29&to=2027-01-02')
  // A press opens the episode that the viewer can watch next.
  fireEvent.click(drop)
  expect(where()).toBe('/title/and?episode=and2')
})

test('a day with more releases than fit opens the rest beside it, and Escape gives the focus back', async () => {
  for (let i = 0; i < 5; i++) {
    episodes.push(episode({ series_id: `x${i}`, series_title: `Show ${i}`, air_date: '2026-12-22' }))
    mine.push(series({ id: `x${i}`, title: `Show ${i}` }))
  }
  mount()
  const more = await screen.findByRole('button', { name: '2 more on Tuesday, December 22' })
  expect(more).toHaveTextContent(/^\+2 more$/)
  expect(within(cell('Tuesday, December 22')).getAllByRole('link')).toHaveLength(3)
  fireEvent.click(more)
  const panel = screen.getByRole('dialog', { name: 'Tuesday, December 22' })
  expect(within(panel).getAllByRole('link')).toHaveLength(5)
  expect(panel).toHaveFocus()
  fireEvent.keyDown(panel, { key: 'Escape' })
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(more).toHaveFocus()
})

test('the period moves with the buttons and with the keys, but not while a control has the focus', async () => {
  mount()
  await period('December 2026')
  fireEvent.click(screen.getByRole('button', { name: 'Next month' }))
  await period('January 2027')
  fireEvent.click(screen.getByRole('button', { name: 'Today' }))
  await period('December 2026')
  fireEvent.keyDown(document.body, { key: 'ArrowLeft' })
  await period('November 2026')
  fireEvent.keyDown(document.body, { key: 't' })
  await period('December 2026')
  fireEvent.keyDown(screen.getByRole('button', { name: 'Today' }), { key: 'ArrowRight' })
  fireEvent.keyDown(document.body, { key: 'ArrowRight', metaKey: true })
  await period('December 2026')
})

test('a period with nothing in it keeps the grid, names the next release and goes to it', async () => {
  mount()
  await screen.findByRole('link', { name: /^Severance, season/ })
  fireEvent.click(screen.getByRole('button', { name: 'Next month' }))
  fireEvent.click(screen.getByRole('button', { name: 'Next month' }))
  expect(await screen.findByText('Nothing airs in February 2027.')).toBeInTheDocument()
  expect(screen.getByText('Next: Andor, Saturday, December 19.')).toBeInTheDocument()
  expect(screen.getByRole('table', { name: 'February 2027' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Show that day' }))
  await period('December 2026')
})

test('the week starts on the day of the preference, and specials show only when they are asked for', async () => {
  localStorage.setItem('kow.calendar.weekStart', '"monday"')
  episodes.push(episode({ series_id: 'sev', series_title: 'Severance', season_number: 0, number: 3, air_date: '2026-12-28' }))
  mount()
  await screen.findByRole('link', { name: /^Severance, season 2/ })
  expect(screen.getAllByRole('columnheader')[0]).toHaveAccessibleName('Monday')
  expect(requests).toContain('GET /me/calendar?from=2026-11-30&to=2027-01-03')
  expect(screen.queryByRole('link', { name: /special/ })).toBeNull()
  act(() => { localStorage.setItem('kow.calendar.specials', 'true'); window.dispatchEvent(new StorageEvent('storage', { key: 'kow.calendar.specials' })) })
  expect(await screen.findByRole('link', { name: /^Severance, special 3/ })).toBeInTheDocument()
})

/* ---- week and list ---- */

test('the week and the list show the same releases, and the choice is kept', async () => {
  mount()
  await screen.findByRole('link', { name: /^Severance, season/ })
  switchTo('Week')
  await period('Dec 13 – 19, 2026')
  expect(await screen.findByRole('link', { name: /^Andor, season 2 episodes 1 to 8/ })).toBeInTheDocument()
  await waitFor(() => expect(screen.queryByRole('link', { name: /^Severance, season/ })).toBeNull())
  expect(localStorage.getItem('kow.calendar.view')).toBe('"week"')
  switchTo('List')
  await period('Dec 19, 2026 – Jan 15, 2027')
  const days = await screen.findAllByRole('heading', { level: 2 })
  expect(days.map((h) => h.textContent)).toEqual(['Today Saturday, December 19', 'Friday, December 25 In 6 days'])
  const row = screen.getByRole('link', { name: /^Severance, season/ }).closest('li')!
  expect(row).toHaveTextContent('SeveranceS2 · E5 · Trojan’s Horse')
  expect(within(row).queryByRole('button', { name: /^Play/ })).toBeNull()
})

test('a list row plays the next episode that can be watched', async () => {
  localStorage.setItem('kow.calendar.view', '"list"')
  mount()
  fireEvent.click(await screen.findByRole('button', { name: 'Play Andor, season 2 episode 2' }))
  expect(play).toHaveBeenCalledWith(expect.objectContaining({ id: 'and2', sub: 'Andor · S2 · E2' }))
})

/* ---- adding and removing ---- */

test('removing a series from a row takes it out at once, and Undo puts it back', async () => {
  localStorage.setItem('kow.calendar.view', '"list"')
  mount()
  fireEvent.click(await screen.findByRole('button', { name: 'More actions for Severance' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Remove from calendar' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: /^Severance, season/ })).toBeNull())
  expect(await screen.findByText('Severance is not in your calendar now.')).toBeInTheDocument()
  expect(mine.map((s) => s.id)).toEqual(['and'])
  fireEvent.click(screen.getByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('link', { name: /^Severance, season/ })).toBeInTheDocument()
})

test('when moss refuses a removal the series comes back and a message says so', async () => {
  localStorage.setItem('kow.calendar.view', '"list"')
  mount()
  const open = await screen.findByRole('button', { name: 'More actions for Severance' })
  refuse = true
  fireEvent.click(open)
  fireEvent.click(screen.getByRole('menuitem', { name: 'Remove from calendar' }))
  expect(await screen.findByText(/^Couldn't remove Severance from your calendar/)).toBeInTheDocument()
  expect(screen.getByRole('link', { name: /^Severance, season/ })).toBeInTheDocument()
})

test('Add shows offers what airs soon, searches the library, and stays open', async () => {
  mount()
  await screen.findByRole('link', { name: /^Severance, season/ })
  fireEvent.click(screen.getByRole('button', { name: 'Add shows' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add shows' })
  const add = await within(dialog).findByRole('button', { name: 'Add The Bear to calendar' })
  expect(add.closest('li')).toHaveTextContent('The BearIn 5 days · S4 · E1')
  fireEvent.click(add)
  // The row keeps its place, with the opposite action.
  expect(await within(dialog).findByRole('button', { name: 'Remove The Bear from calendar' })).toBeInTheDocument()
  await waitFor(() => expect(mine.map((s) => s.id)).toContain('bear'))
  fireEvent.change(within(dialog).getByRole('searchbox'), { target: { value: 'seve' } })
  const found = await within(dialog).findByRole('button', { name: 'Remove Severance from calendar' })
  expect(within(dialog).getAllByRole('listitem')).toHaveLength(1)
  fireEvent.click(found)
  expect(await within(dialog).findByRole('button', { name: 'Add Severance to calendar' })).toBeInTheDocument()
  fireEvent.change(within(dialog).getByRole('searchbox'), { target: { value: 'nothing like it' } })
  expect(await within(dialog).findByText(/^No series in your library matches/)).toBeInTheDocument()
})

/* ---- no series, off, broken ---- */

test('with no series the page offers what airs soon, and the first one opens the calendar', async () => {
  mine = []
  mount()
  expect(await screen.findByRole('heading', { level: 1, name: 'Your calendar is empty' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Add shows' })).toBeInTheDocument()
  fireEvent.click(await screen.findByRole('button', { name: 'Add Severance to calendar' }))
  await period('December 2026')
  expect(await screen.findByRole('link', { name: /^Severance, season 2 episode 5/ })).toBeInTheDocument()
})

test('the Add shows dialog stays as it is when the first series goes in', async () => {
  mine = []
  mount()
  await period('Your calendar is empty')
  fireEvent.click(screen.getByRole('button', { name: 'Add shows' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add shows' })
  const field = within(dialog).getByRole('searchbox')
  fireEvent.change(field, { target: { value: 'andor' } })
  fireEvent.click(await within(dialog).findByRole('button', { name: 'Add Andor to calendar' }))
  expect(await within(dialog).findByRole('button', { name: 'Remove Andor from calendar' })).toBeInTheDocument()
  expect(field).toBeInTheDocument()
  expect(field).toHaveValue('andor')
})

test('while the calendar is off the page says so and turns it on', async () => {
  localStorage.setItem('kow.calendar.enabled', 'false')
  mount()
  expect(screen.getByRole('heading', { level: 1, name: 'Calendar is off' })).toBeInTheDocument()
  expect(requests.filter((r) => r.includes('/me/calendar'))).toEqual([])
  fireEvent.click(screen.getByRole('button', { name: 'Turn on Calendar' }))
  await period('December 2026')
  expect(localStorage.getItem('kow.calendar.enabled')).toBe('true')
})

test('a failed load says so, and Retry reads it again', async () => {
  vi.mocked(fetch).mockImplementation(async (input, init) => (String(input).includes('/me/calendar?') ? json({ error: { code: 'internal', message: 'no' } }, 500) : moss(input as string, init)))
  mount()
  expect(await screen.findByText("Couldn't load your calendar")).toBeInTheDocument()
  vi.mocked(fetch).mockImplementation(moss as typeof fetch)
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(await screen.findByRole('link', { name: /^Severance, season/ })).toBeInTheDocument()
})

/* ---- phone ---- */

test('the phone has a small month and the releases from the picked day on', async () => {
  mount({ phone: true })
  expect(await screen.findByRole('link', { name: /^Andor, season/ })).toBeInTheDocument()
  expect(screen.getByRole('heading', { level: 1, name: 'December 2026' })).toBeInTheDocument()
  expect(screen.queryByRole('radio')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Today' })).toBeNull()
  expect(screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent)).toEqual(['Today Saturday, December 19', 'Friday, December 25 In 6 days'])
  fireEvent.click(screen.getByRole('button', { name: 'Thursday, December 24' }))
  expect(screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent)).toEqual(['Nothing airs on Thursday, December 24', 'Friday, December 25 In 6 days'])
  expect(screen.getByRole('button', { name: 'Friday, December 25, 1 release' })).toHaveAttribute('aria-pressed', 'false')
  // Another month opens at its first day, and the way back is one press.
  fireEvent.click(screen.getByRole('button', { name: 'Next month' }))
  expect(screen.getByRole('heading', { level: 1, name: 'January 2027' })).toBeInTheDocument()
  expect(await screen.findByText('Next: Andor, Saturday, December 19.')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Today' }))
  expect(screen.getByRole('heading', { level: 1, name: 'December 2026' })).toBeInTheDocument()
})

test('a sideways swipe on the phone month turns it, and a vertical one does not', async () => {
  mount({ phone: true })
  await screen.findByRole('link', { name: /^Andor, season/ })
  const swipe = (dx: number, dy: number) => {
    const grid = screen.getByRole('table')
    Object.defineProperty(grid, 'offsetWidth', { value: 380, configurable: true })
    const at = { pointerId: 1, isPrimary: true, pointerType: 'touch', bubbles: true }
    fireEvent(grid, new PointerEvent('pointerdown', { ...at, clientX: 200, clientY: 200 }))
    fireEvent(grid, new PointerEvent('pointerup', { ...at, clientX: 200 + dx, clientY: 200 + dy }))
  }
  swipe(10, 150)
  expect(screen.getByRole('heading', { level: 1, name: 'December 2026' })).toBeInTheDocument()
  swipe(-150, 10)
  expect(screen.getByRole('heading', { level: 1, name: 'January 2027' })).toBeInTheDocument()
})

test('with no library the calendar says what Home says and offers no Add shows', async () => {
  libraries = []
  mine = []
  mount()
  expect(await screen.findByRole('heading', { name: 'Nothing to watch yet' })).toBeInTheDocument()
  expect(screen.getByText('Titles appear here when an admin adds them. Ask your admin if you expected to see some.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Add shows' })).toBeNull()
})

test.each([false, true])('with movie libraries only the calendar says there is no series library (phone %s)', async (phone) => {
  libraries = ['movies']
  mine = []
  mount({ phone })
  expect(await screen.findByText('You have no library for series. Ask an administrator for access.')).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Add shows' })).toBeNull()
})
