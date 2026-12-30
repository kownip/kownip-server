import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider, RequireAuth, writeStored } from '@kow/shared'
import { BAR_PAGES, BOTTOM_BAR, CALENDAR_ENABLED, type BarPage } from '../storageKeys'
import { useBackToMore } from './barPages'
import { PhoneChrome } from './PhoneChrome'
import { MorePage, MorePreferencesPage, MoreSystemPage, systemGroups } from './MorePage'

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
let admin = false
let phone = true

beforeEach(() => {
  localStorage.clear()
  admin = false
  phone = true
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: phone && query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  vi.stubGlobal('scrollTo', vi.fn())
  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL) => {
    const path = String(url)
    if (path.includes('/server/info') || path.includes('/info')) return json({ name: 'Den', signin: { methods: ['password'] } })
    if (path.includes('/watch-party/rooms')) return json({ items: [] })
    return json({ id: 'u2', username: 'bo', display_name: 'Bo', is_admin: admin })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function Where() {
  const { pathname, search } = useLocation()
  return <output data-testid="where">{pathname + search}</output>
}
function Arrival() {
  return <output data-testid="arrival">{JSON.stringify(useLocation().state)}</output>
}
const where = () => screen.getByTestId('where').textContent

function mount(at: string, page = <PhoneChrome hidden={false} />) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[at]}>
          <Routes><Route path="*" element={page} /></Routes>
          <Where />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

/* ---- More ---- */


test('the Preferences screen goes back to More', async () => {
  mount('/more/preferences', <MorePreferencesPage />)
  expect(await screen.findByRole('heading', { name: 'Preferences' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(where()).toBe('/more'))
})

test('the System screen lists every system page in the side rail groups, each opening it in the portal', () => {
  const go = vi.fn()
  const groups = systemGroups(true, go)
  expect(groups.map((g) => g.label)).toEqual(['Media', 'Server', 'Diagnostics'])
  expect(groups.flatMap((g) => g.items.map((i) => i.label))).toEqual(['Dashboard', 'Insights', 'Library', 'Requests', 'Downloads', 'Users', 'Security', 'Networking', 'Playback', 'Settings', 'Jobs', 'Logs'])
  const plain = systemGroups(false, go).flatMap((g) => g.items.map((i) => i.label))
  expect(plain).toEqual(['Dashboard', 'Insights', 'Library', 'Users', 'Security', 'Networking', 'Playback', 'Settings', 'Jobs', 'Issues', 'Logs'])
  groups[2]?.items[0]?.onSelect()
  expect(go).toHaveBeenCalledWith('/admin/jobs')
})

test('for an admin, System on More opens its own screen, which goes back to More', async () => {
  admin = true
  mount('/more', <MorePage />)
  fireEvent.click(await screen.findByRole('button', { name: 'System' }))
  await waitFor(() => expect(where()).toBe('/more/system'))
  cleanup()
  mount('/more/system', <MoreSystemPage />)
  expect(await screen.findByRole('heading', { name: 'System' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: 'Jobs' })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(where()).toBe('/more'))
})

const signedIn = <RequireAuth><PhoneChrome hidden={false} /></RequireAuth>
const tabs = (bar: HTMLElement) => within(bar).getAllByRole('link').map((t) => t.getAttribute('aria-label'))
const marked = (bar: HTMLElement) => within(bar).getAllByRole('link').filter((t) => t.getAttribute('aria-current') === 'page').map((t) => t.getAttribute('aria-label'))

test('the bar has Home, the chosen pages and More: three at most between them, and at least one', async () => {
  mount('/', signedIn)
  const bar = await screen.findByRole('navigation', { name: 'Main' })
  expect(tabs(bar)).toEqual(['Home', 'Library', 'Search', 'Calendar', 'More'])
  act(() => writeStored<BarPage[]>(BAR_PAGES, ['watchParty', 'search']))
  expect(tabs(bar)).toEqual(['Home', 'Search', 'Watch Party', 'More'])
  act(() => writeStored<BarPage[]>(BAR_PAGES, ['library', 'search', 'calendar', 'watchParty']))
  expect(tabs(bar)).toEqual(['Home', 'Library', 'Search', 'Calendar', 'More'])
  act(() => { writeStored<BarPage[]>(BAR_PAGES, ['calendar']); writeStored(CALENDAR_ENABLED, false) })
  expect(tabs(bar)).toEqual(['Home', 'Library', 'More'])
})

test('a tap on a tab opens its page and makes it the only current one', async () => {
  mount('/', signedIn)
  const bar = await screen.findByRole('navigation', { name: 'Main' })
  for (const [name, to] of [['Library', '/library'], ['Calendar', '/calendar'], ['More', '/more'], ['Home', '/']] as const) {
    fireEvent.click(within(bar).getByRole('link', { name }))
    await waitFor(() => expect(where()).toBe(to))
    expect(marked(bar)).toEqual([name])
  }
})

test('More lists every page that can be in the bar, but not Home, which always is; one without a tab marks More and has Back to it', async () => {
  mount('/more', <MorePage />)
  await screen.findByRole('heading', { name: 'More' })
  expect(screen.queryByRole('button', { name: 'Home' })).toBeNull()
  for (const name of ['Library', 'Search', 'Calendar', 'Watch Party']) expect(screen.getByRole('button', { name })).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Watch Party' }))
  await waitFor(() => expect(where()).toBe('/watch-party'))
  expect(marked(screen.getByRole('navigation', { name: 'Main' }))).toEqual(['More'])
  cleanup()
  const Back = () => { const back = useBackToMore('search'); return <PhoneChrome hidden={false} onBack={back} /> }
  mount('/search', <Back />)
  expect(screen.queryByRole('button', { name: 'Back' })).toBeNull()
  act(() => writeStored<BarPage[]>(BAR_PAGES, ['library']))
  fireEvent.click(screen.getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(where()).toBe('/more'))
})

test('More has no Back; from a page under it the tab slides back to it', async () => {
  mount('/more', <MorePage />)
  await screen.findByRole('heading', { name: 'More' })
  expect(screen.queryByRole('button', { name: 'Back' })).toBeNull()
  cleanup()
  const modes: (string | undefined)[] = []
  Object.defineProperty(document, 'startViewTransition', { configurable: true, value: (update: () => void) => {
    modes.push(document.documentElement.dataset.reveal)
    update()
    return { finished: Promise.resolve(), skipTransition: () => {} }
  } })
  try {
    for (const at of ['/more/preferences', '/preferences/player', '/admin/jobs', '/requests', '/watch-party']) {
      mount(at)
      const bar = screen.getByRole('navigation', { name: 'Main' })
      expect(marked(bar)).toEqual(['More'])
      fireEvent.click(within(bar).getByRole('link', { name: 'More' }))
      await waitFor(() => expect(where()).toBe('/more'))
      cleanup()
    }
    expect(modes).toEqual(Array(5).fill('close'))
  } finally {
    Reflect.deleteProperty(document, 'startViewTransition')
  }
})

test('the bottom bar is as wide as its tabs, and spreads out when the person chose the full width', async () => {
  mount('/', signedIn)
  const bar = (await screen.findByRole('navigation', { name: 'Main' })).parentElement!
  expect(bar).not.toHaveAttribute('data-wide')
  act(() => writeStored(BOTTOM_BAR, 'full'))
  expect(bar).toHaveAttribute('data-wide')
})

test('the Search tab opens the search page marked current, and asks for the cursor in its field', async () => {
  mount('/', <><PhoneChrome hidden={false} /><Arrival /></>)
  const bar = screen.getByRole('navigation', { name: 'Main' })
  fireEvent.click(within(bar).getByRole('link', { name: 'Search' }))
  await waitFor(() => expect(where()).toBe('/search'))
  expect(within(bar).getByRole('link', { name: 'Search' })).toHaveAttribute('aria-current', 'page')
  expect(screen.getByTestId('arrival').textContent).toBe('{"focusSearch":true}')
})

test('the mark is on Home only, and nothing else is at the top of a page without Back', () => {
  for (const [at, marks] of [['/', 1], ['/library', 0], ['/search', 0], ['/calendar', 0]] as const) {
    mount(at)
    expect(screen.queryAllByRole('img', { name: 'kownip' })).toHaveLength(marks)
    expect(screen.queryByRole('banner')).toBeNull()
    cleanup()
  }
})
