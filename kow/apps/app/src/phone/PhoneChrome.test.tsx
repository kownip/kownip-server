import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AuthProvider, PhoneBarActions, RequireAuth, writeStored } from '@kow/shared'
import { BOTTOM_BAR, CALENDAR_ENABLED } from '../storageKeys'
import { setWatchPartyPlace } from '../watch-party/enabled'
import { PHONE_BAR_ACTIONS, PhoneChrome } from './PhoneChrome'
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
const where = () => screen.getByTestId('where').textContent

function mount(at: string, page = <PhoneChrome hidden={false} />, actions = PHONE_BAR_ACTIONS) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={[at]}>
          <PhoneBarActions.Provider value={actions}><Routes><Route path="*" element={page} /></Routes></PhoneBarActions.Provider>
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

test('the bar has Home, Library, Calendar and Watch Party in that order, and Watch Party opens /watch-party marked current', async () => {
  mount('/', <RequireAuth><PhoneChrome hidden={false} /></RequireAuth>)
  const bar = await screen.findByRole('navigation', { name: 'Main' })
  expect(within(bar).getAllByRole('link').map((t) => t.textContent)).toEqual(['Home', 'Library', 'Calendar', 'Watch Party'])
  fireEvent.click(within(bar).getByRole('link', { name: 'Watch Party' }))
  await waitFor(() => expect(where()).toBe('/watch-party'))
  expect(within(bar).getByRole('link', { name: 'Watch Party' })).toHaveAttribute('aria-current', 'page')
})

const signedIn = <RequireAuth><PhoneChrome hidden={false} /></RequireAuth>

test('a tap on a tab makes it the only current one', async () => {
  mount('/', signedIn)
  const bar = await screen.findByRole('navigation', { name: 'Main' })
  const current = () => within(bar).getAllByRole('link').filter((tab) => tab.getAttribute('aria-current') === 'page').map((tab) => tab.textContent)
  expect(current()).toEqual(['Home'])
  fireEvent.click(within(bar).getByRole('link', { name: 'Library' }))
  await waitFor(() => expect(current()).toEqual(['Library']))
})

test('place top: the bottom bar has Home, Library and Calendar, and the top bar has Watch Party left of Account', async () => {
  setWatchPartyPlace('u2', 'top')
  mount('/', signedIn)
  const bar = await screen.findByRole('navigation', { name: 'Main' })
  expect(within(bar).getAllByRole('link').map((t) => t.textContent)).toEqual(['Home', 'Library', 'Calendar'])
  const buttons = within(screen.getByRole('banner')).getAllByRole('button').map((b) => b.getAttribute('aria-label'))
  expect(buttons.slice(-2)).toEqual(['Watch Party', 'Account'])
})

test('the Calendar tab opens /calendar marked current, and goes when the calendar is off', async () => {
  mount('/', signedIn)
  const bar = await screen.findByRole('navigation', { name: 'Main' })
  fireEvent.click(within(bar).getByRole('link', { name: 'Calendar' }))
  await waitFor(() => expect(where()).toBe('/calendar'))
  expect(within(bar).getByRole('link', { name: 'Calendar' })).toHaveAttribute('aria-current', 'page')
  act(() => writeStored(CALENDAR_ENABLED, false))
  expect(within(bar).getAllByRole('link').map((t) => t.textContent)).toEqual(['Home', 'Library', 'Watch Party'])
})

test('place top: the button opens /watch-party and is marked there; tapping it again goes back', async () => {
  setWatchPartyPlace('u2', 'top')
  mount('/', signedIn)
  const button = await screen.findByRole('button', { name: 'Watch Party' })
  expect(button).not.toHaveAttribute('aria-current')
  fireEvent.click(button)
  await waitFor(() => expect(where()).toBe('/watch-party'))
  expect(screen.getByRole('button', { name: 'Watch Party' })).toHaveAttribute('aria-current', 'page')
  fireEvent.click(screen.getByRole('button', { name: 'Watch Party' }))
  await waitFor(() => expect(where()).toBe('/'))
})


test('the avatar in the top bar opens More, where the mark is Back and the avatar stays', async () => {
  mount('/', <PhoneChrome hidden={false} />)
  const bar = screen.getByRole('banner')
  expect(within(bar).queryByRole('button', { name: 'Account menu' })).toBeNull()
  fireEvent.click(within(bar).getByRole('button', { name: 'Account' }))
  await waitFor(() => expect(where()).toBe('/more'))
  cleanup()
  mount('/more', <MorePage />)
  const moreBar = await screen.findByRole('banner')
  expect(within(moreBar).getByRole('button', { name: 'Back' })).toBeInTheDocument()
  expect(within(moreBar).queryByRole('link', { name: 'kownip home' })).toBeNull()
  expect(within(moreBar).getByRole('button', { name: 'Account' })).toHaveAttribute('aria-current', 'page')
  // Without view transitions the avatar closes More by plain navigation (no in-app history, so to Home).
  fireEvent.click(within(moreBar).getByRole('button', { name: 'Account' }))
  await waitFor(() => expect(where()).not.toBe('/more'))
})

test('Back on More always goes Home, even with in-app history', async () => {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter initialEntries={['/library', '/more/preferences', '/more']} initialIndex={2}>
          <PhoneBarActions.Provider value={PHONE_BAR_ACTIONS}><Routes><Route path="*" element={<MorePage />} /></Routes></PhoneBarActions.Provider>
          <Where />
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
  const bar = await screen.findByRole('banner')
  fireEvent.click(within(bar).getByRole('button', { name: 'Back' }))
  await waitFor(() => expect(where()).toBe('/'))
})

test('from a page under More the avatar slides back to More, and from More it then goes Home, not into that page again', async () => {
  const modes: (string | undefined)[] = []
  Object.defineProperty(document, 'startViewTransition', { configurable: true, value: (update: () => void) => {
    modes.push(document.documentElement.dataset.reveal)
    update()
    return { finished: Promise.resolve(), skipTransition: () => {} }
  } })
  try {
    for (const at of ['/more/preferences', '/preferences/player', '/admin/jobs']) {
      mount(at, <PhoneChrome hidden={false} />)
      fireEvent.click(await screen.findByRole('button', { name: 'Account' }))
      await waitFor(() => expect(where()).toBe('/more'))
      fireEvent.click(screen.getByRole('button', { name: 'Account' }))
      await waitFor(() => expect(where()).toBe('/'))
      cleanup()
    }
    expect(modes).toEqual(Array(6).fill('close'))
    modes.length = 0
    mount('/library', <PhoneChrome hidden={false} />)
    fireEvent.click(await screen.findByRole('button', { name: 'Account' }))
    await waitFor(() => expect(where()).toBe('/more'))
    expect(modes).toEqual(['open'])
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
