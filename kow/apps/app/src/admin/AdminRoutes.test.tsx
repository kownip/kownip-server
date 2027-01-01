import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { AdminPages } from './AdminRoutes'
import { adminPath } from './router'
import { emptyAnswer } from './testEmptyAnswer'
import { acquisitionClient } from '../testAcquisition'

/** The pages as the app mounts them, at admin/*; `path` is the page's own path ('/library'). */
function Address() {
  const { pathname, search } = useLocation()
  return <output data-testid="address" hidden>{pathname + search}</output>
}

function renderAt(path: string, client = acquisitionClient({ defaultOptions: { queries: { retry: false } } })) {
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath(path)]}>
        <Routes>
          <Route path="admin/*" element={<AdminPages />} />
          <Route path="more/system" element={<p>System list</p>} />
        </Routes>
        <Address />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

beforeEach(() => {
  localStorage.clear()
  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL) => new Response(JSON.stringify(emptyAnswer(String(url))), { status: 200 })))
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const width800 = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: /max-width:\s*(8[0-9]{2}|9[0-9]{2}|\d{4,})px/.test(query), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
const plainClient = () => new QueryClient({ defaultOptions: { queries: { retry: false } } })
const ACQUISITION_ROUTE = /\/(requests|indexers|download|release|grabs|blocklist|quality-profiles|custom-formats|tags)/
const asked = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url))
/** moss answers GET /server with `info`. */
const serverSays = (info: Response | Promise<Response>) => vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL) =>
  String(url).endsWith('/api/v1/server') ? info : new Response(JSON.stringify(emptyAnswer(String(url))), { status: 200 })))
const serverInfo = (acquisition: boolean) => new Response(JSON.stringify({ name: '', acquisition }), { status: 200 })

test('the libraries route serves the live page by default', () => {
  renderAt('/library')
  expect(screen.queryByText(/Counts, sizes, queued state and settings are mock data/)).toBeNull()
})

const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))


test('at phone width the portal\'s own More screen gives way to the app\'s More → System list', async () => {
  phoneWidth()
  renderAt('/more')
  expect(await screen.findByText('System list')).toBeInTheDocument()
})


test('without acquisition the side rail has no Requests or Downloads, and moss is asked for none of them', async () => {
  serverSays(serverInfo(false))
  renderAt('/dashboard', plainClient())
  await waitFor(() => expect(asked().some((url) => url.endsWith('/server'))).toBe(true))
  await act(async () => {})
  const nav = within(screen.getByRole('navigation', { name: 'Main' }))
  expect(nav.getByRole('link', { name: 'Users' })).toBeInTheDocument()
  for (const name of ['Requests', 'Downloads']) expect(nav.queryByRole('link', { name })).toBeNull()
  expect(asked().filter((url) => ACQUISITION_ROUTE.test(url))).toEqual([])
})

test('with acquisition the side rail has Requests and Downloads and no Releases, and moss is asked for the waiting requests', async () => {
  serverSays(serverInfo(true))
  renderAt('/dashboard', plainClient())
  const nav = within(screen.getByRole('navigation', { name: 'Main' }))
  for (const name of ['Requests', 'Downloads']) expect(await nav.findByRole('link', { name })).toBeInTheDocument()
  expect(nav.queryByRole('link', { name: 'Releases' })).toBeNull()
  await waitFor(() => expect(asked().some((url) => ACQUISITION_ROUTE.test(url))).toBe(true))
})

test.each(['/requests', '/requests/settings', '/requests/settings/sizes', '/releases', '/releases/profiles', '/download', '/download/indexers', '/download/settings', '/acquisition'])('without acquisition %s is not found', async (path) => {
  serverSays(serverInfo(false))
  renderAt(path, plainClient())
  expect(await screen.findByRole('heading', { name: 'Not Found' })).toBeInTheDocument()
  expect(asked().filter((url) => ACQUISITION_ROUTE.test(url))).toEqual([])
})

test('an unknown address says so in words and links to the Dashboard', async () => {
  serverSays(serverInfo(true))
  renderAt('/nowhere', plainClient())
  expect(await screen.findByText('There is no such page.')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'Go to the Dashboard' })).toHaveAttribute('href', '/admin/dashboard')
})

test('a page of acquisition opened by its address does not say Not found while moss has not answered', async () => {
  let answer: (info: Response) => void = () => {}
  serverSays(new Promise<Response>((resolve) => { answer = resolve }))
  renderAt('/requests', plainClient())
  await act(async () => {})
  expect(screen.queryByText('Not Found')).toBeNull()
  await act(async () => answer(serverInfo(true)))
  expect(await screen.findByRole('heading', { name: 'Requests', level: 1 })).toBeInTheDocument()
})

test('without acquisition the tab bar at 800px has Users and Settings in the place of Requests and Download', () => {
  width800()
  renderAt('/dashboard', plainClient())
  const tabs = [...screen.getByRole('navigation', { name: 'Main' }).querySelectorAll('.side-rail-list > li:not(.secondary):not(.exit):not(.gap) > a')].map((a) => a.getAttribute('aria-label'))
  expect(tabs).toEqual(['Dashboard', 'Library', 'Users', 'Settings', 'More'])
})

test.each([true, false])('the phone top bar has no Downloads button (acquisition %s)', async (acquisition) => {
  phoneWidth()
  serverSays(serverInfo(acquisition))
  renderAt('/dashboard', plainClient())
  await act(async () => {})
  expect(within(document.querySelector<HTMLElement>('header.ph-bar')!).queryByRole('button', { name: /^Downloads/ })).toBeNull()
  if (!acquisition) expect(asked().filter((url) => ACQUISITION_ROUTE.test(url))).toEqual([])
})

/* The Library settings button: on the Library page's title row; the rail's Library item unfolds its tabs. */

test('choosing a tab in the side rail keeps the page tab strip, so its glass fades to the tab', async () => {
  for (const [path, item, target] of [
    ['/download/history', 'Downloads', 'Blocklist'],
    ['/library/settings/defaults', 'Library', 'Naming'],
    ['/requests/profiles', 'Requests', 'Quality'],
    ['/requests/quality', 'Requests', 'Formats'],
    ['/download/indexers', 'Downloads', 'Clients'],
    ['/download/blocklist', 'Downloads', 'Indexers'],
  ] as const) {
    renderAt(path)
    const strip = await screen.findByRole('tablist', { name: /./ })
    const sub = screen.getByRole('link', { name: item }).closest('li')!.querySelector('.side-rail-sub') as HTMLElement
    fireEvent.click(within(sub).getByRole('link', { name: target }))
    await waitFor(() => expect(screen.getByRole('tab', { name: target })).toHaveAttribute('aria-selected', 'true'))
    expect(screen.getByRole('tablist', { name: /./ })).toBe(strip)
    cleanup()
  }
})

/** The address the portal shows, with its query. */
const address = () => screen.getByTestId('address').textContent

test.each([
  ['/releases', '/requests/profiles', 'Quality Profiles'],
  ['/releases/formats', '/requests/formats', 'Custom Formats'],
  ['/releases/sizes', '/requests/quality', 'Quality Definitions'],
  ['/releases/settings/sizes', '/requests/quality', 'Quality Definitions'],
  ['/acquisition?area=sizes', '/requests/quality', 'Quality Definitions'],
  ['/acquisition?area=search', '/requests/profiles', 'Quality Profiles'],
  ['/requests/settings/profiles', '/requests/profiles', 'Quality Profiles'],
  ['/requests/settings/formats?from=mail', '/requests/formats?from=mail', 'Custom Formats'],
  ['/requests/settings/sizes', '/requests/quality', 'Quality Definitions'],
  ['/requests/settings/general?setting=x', '/requests/settings?setting=x', 'Requests'],
  ['/requests/settings/nothing', '/requests/settings', 'Requests'],
])('the old address %s opens %s', async (path, now, title) => {
  renderAt(path)
  expect(await screen.findByRole('heading', { name: title, level: 1 })).toBeInTheDocument()
  await waitFor(() => expect(address()).toBe(adminPath(now)))
})

test('the side rail lists Issues, the three release rules and Settings under Requests, and Settings has no tabs', async () => {
  renderAt('/requests/formats')
  const item = (await screen.findByRole('link', { name: 'Requests' })).closest('li')!
  const sub = within(item.querySelector('.side-rail-sub') as HTMLElement)
  expect(sub.getAllByRole('link').map((l) => l.textContent)).toEqual(['Issues', 'Profiles', 'Formats', 'Quality', 'Settings'])
  expect(sub.getByRole('link', { name: 'Quality' })).toHaveAttribute('href', adminPath('/requests/quality'))
  expect(sub.getByRole('link', { name: 'Formats' })).toHaveAttribute('aria-current', 'page')
  fireEvent.click(sub.getByRole('link', { name: 'Settings' }))
  expect(await screen.findByRole('heading', { name: 'Requests', level: 1 })).toBeInTheDocument()
  expect(screen.queryByRole('tablist')).toBeNull()
})

test('the side rail lists Settings last under Downloads, and the old settings links still open their pages', async () => {
  renderAt('/download')
  const item = (await screen.findByRole('link', { name: /^Downloads/ })).closest('li')!
  const sub = within(item.querySelector('.side-rail-sub') as HTMLElement)
  expect(sub.getAllByRole('link').map((l) => l.textContent)).toEqual(['History', 'Blocklist', 'Indexers', 'Clients', 'Settings'])
  fireEvent.click(sub.getByRole('link', { name: 'Settings' }))
  await waitFor(() => expect(address()).toBe(adminPath('/download/settings')))
  expect(await screen.findByRole('heading', { name: 'Downloads', level: 1 })).toBeInTheDocument()
  expect(screen.queryByRole('tablist')).toBeNull()
  cleanup()
  renderAt('/download/settings/indexers')
  await waitFor(() => expect(address()).toBe(adminPath('/download/indexers')))
})

test('at phone width the gear of Downloads opens its settings', async () => {
  phoneWidth()
  renderAt('/download')
  const gear = await screen.findByRole('button', { name: 'Downloads Settings' })
  expect(gear).toHaveClass('section-gear')
  fireEvent.click(gear)
  await waitFor(() => expect(address()).toBe(adminPath('/download/settings')))
  expect(screen.getByRole('button', { name: 'Downloads Settings' })).toHaveAttribute('aria-pressed', 'true')
})

test('at phone width the page selector lists the pages of Requests, and the gear opens the settings', async () => {
  phoneWidth()
  renderAt('/requests/quality')
  const pages = await screen.findByRole('tablist', { name: 'Requests pages' })
  expect(within(pages).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Requests', 'Issues', 'Profiles', 'Formats', 'Quality'])
  expect(within(pages).getByRole('tab', { name: 'Quality' })).toHaveAttribute('aria-selected', 'true')
  fireEvent.click(screen.getByRole('button', { name: 'Requests Settings' }))
  await waitFor(() => expect(address()).toBe(adminPath('/requests/settings')))
  expect(screen.getByRole('button', { name: 'Requests Settings' })).toHaveAttribute('aria-pressed', 'true')
})

test('at 844px, a phone on its side, the selector lists the pages of Downloads, and the header has the labelled Settings', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: Number(/max-width: (\d+)px/.exec(query)?.[1] ?? 0) >= 844, media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  renderAt('/download/history')
  const pages = await screen.findByRole('tablist', { name: 'Queue pages' })
  expect(within(pages).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Queue', 'History', 'Blocklist', 'Indexers', 'Clients'])
  expect(screen.getAllByRole('tablist')).toHaveLength(1)
  expect(screen.getByRole('button', { name: /Settings/ })).toHaveClass('settings-toggle')
})

test('at phone width the selector opens Issues, and the gear is there too', async () => {
  phoneWidth()
  renderAt('/requests')
  fireEvent.click(within(screen.getByRole('tablist', { name: 'Requests pages' })).getByRole('tab', { name: 'Issues' }))
  expect(await screen.findByRole('heading', { name: 'Issues', level: 1 })).toBeInTheDocument()
  expect(within(screen.getByRole('tablist', { name: 'Requests pages' })).getByRole('tab', { name: 'Issues' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('button', { name: 'Requests Settings' })).toHaveClass('section-gear')
})

test('at phone width a section with one page and settings has a gear for its settings and no page chips', async () => {
  phoneWidth()
  renderAt('/library')
  const gear = screen.getByRole('button', { name: 'Library Settings' })
  expect(gear).toHaveClass('section-gear')
  expect(document.querySelector('.section-nav')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Library Settings' }))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Library Settings' })).toHaveAttribute('aria-pressed', 'true'))
})

/* Jobs: the jobs list, Scheduled and Jobs settings. */

test('the side rail lists Activity, Scheduled and Settings under Jobs', async () => {
  renderAt('/jobs')
  const item = (await screen.findByRole('link', { name: 'Jobs' })).closest('li')!
  const sub = within(item.querySelector('.side-rail-sub') as HTMLElement)
  expect(sub.getAllByRole('link').map((l) => l.textContent)).toEqual(['Activity', 'Scheduled', 'Settings'])
  expect(sub.getByRole('link', { name: 'Activity' })).toHaveAttribute('href', adminPath('/jobs/activity'))
  expect(sub.getByRole('link', { name: 'Scheduled' })).toHaveAttribute('href', adminPath('/jobs/scheduled'))
})

test('at phone width Jobs has chips for its pages, and the gear on each', async () => {
  phoneWidth()
  renderAt('/jobs')
  const chips = screen.getByRole('tablist', { name: 'Jobs pages' })
  expect(within(chips).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Jobs', 'Activity', 'Scheduled'])
  fireEvent.click(within(chips).getByRole('tab', { name: 'Scheduled' }))
  expect(await screen.findByRole('region', { name: 'Scheduled' })).toBeInTheDocument()
  expect(within(screen.getByRole('tablist', { name: 'Jobs pages' })).getByRole('tab', { name: 'Scheduled' })).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('button', { name: 'Jobs Settings' })).toHaveClass('section-gear')
})

test.each([
  ['/jobs/scheduled', 'Back to Server Settings'],
  ['/jobs/activity', 'Back to Server Settings'],
  ['/jobs/j7', 'Back to Jobs'],
  ['/security/apps', 'Back to Server Settings'],
])('at phone width %s goes back with %s', async (path, label) => {
  phoneWidth()
  // The job is not known: its page still sits under Jobs.
  vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL) => (String(url).includes('/api/v1/jobs/j7')
    ? new Response(JSON.stringify({ error: { code: 'not_found', message: 'no job' } }), { status: 404 })
    : new Response(JSON.stringify(emptyAnswer(String(url))), { status: 200 }))))
  renderAt(path)
  expect(await screen.findByRole('button', { name: label })).toBeInTheDocument()
})

test('/jobs/scheduled is the Scheduled page, not a job', async () => {
  renderAt('/jobs/scheduled')
  expect(await screen.findByRole('region', { name: 'Scheduled' })).toBeInTheDocument()
  expect(asked().some((url) => url.includes('/api/v1/jobs/scheduled'))).toBe(false)
})

test('/jobs/activity is the Activity page, and the old /queue goes there', async () => {
  renderAt('/queue')
  expect(await screen.findByRole('heading', { level: 1, name: 'Activity' })).toBeInTheDocument()
  expect(screen.getByTestId('address')).toHaveTextContent(adminPath('/jobs/activity'))
  expect(asked().some((url) => url.includes('/api/v1/jobs/activity'))).toBe(false)
})

/* Security: Sign-in, Apps and Access keys. Apps is no side rail item of its own. */

test('the side rail lists the three Security tabs under Security, and no Apps item', async () => {
  renderAt('/security/keys')
  const nav = within(screen.getByRole('navigation', { name: 'Main' }))
  const item = (await nav.findByRole('link', { name: 'Security' })).closest('li')!
  const sub = within(item.querySelector('.side-rail-sub') as HTMLElement)
  expect(sub.getAllByRole('link').map((l) => [l.textContent, l.getAttribute('href')])).toEqual([
    ['Sign-in', adminPath('/security/signin')],
    ['Apps', adminPath('/security/apps')],
    ['Access Keys', adminPath('/security/keys')],
  ])
  expect(sub.getByRole('link', { name: 'Access Keys' })).toHaveAttribute('aria-current', 'page')
  expect([...document.querySelectorAll('.side-rail-list > li > a')].map((a) => a.getAttribute('href'))).not.toContain(adminPath('/apps'))
})

test('at phone width the Security tabs are chips', async () => {
  phoneWidth()
  renderAt('/security/apps')
  const chips = await screen.findByRole('tablist', { name: 'Security areas' })
  expect(within(chips).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Sign-in', 'Apps', 'Access Keys'])
  expect(within(chips).getByRole('tab', { name: 'Apps' })).toHaveAttribute('aria-selected', 'true')
  expect(document.querySelector('.section-gear')).toBeNull()
})

/** moss says that `open` issues are open and that `waiting` requests wait for approval. */
const counts = (open: number, waiting: number) => vi.stubGlobal('fetch', vi.fn(async (url: RequestInfo | URL) => {
  const u = String(url)
  if (u.includes('/api/v1/admin/issues/summary')) return new Response(JSON.stringify({ open, total: open }), { status: 200 })
  if (u.includes('/api/v1/requests') && u.includes('state=pending')) return new Response(JSON.stringify({ items: [], total: waiting }), { status: 200 })
  return new Response(JSON.stringify(emptyAnswer(u)), { status: 200 })
}))

test('Issues is a page of Requests: listed under it in the side rail with the open count, and no item of its own', async () => {
  counts(3, 2)
  renderAt('/requests/issues')
  expect(await screen.findByRole('heading', { name: 'Issues', level: 1 })).toBeInTheDocument()
  const nav = within(screen.getByRole('navigation', { name: 'Main' }))
  const requests = nav.getByRole('link', { name: /^Requests/ }).closest('li')!
  const sub = within(requests.querySelector('.side-rail-sub') as HTMLElement)
  const issues = await sub.findByRole('link', { name: 'Issues, 3 open' })
  expect(issues).toHaveAttribute('href', adminPath('/requests/issues'))
  expect(issues).toHaveAttribute('aria-current', 'page')
  // Unfolded, the Requests item counts only the waiting requests; the open issues are on Issues.
  await waitFor(() => expect(nav.getByRole('link', { name: 'Requests, 2 waiting' })).toBeInTheDocument())
  expect([...document.querySelectorAll('.side-rail-list > li > a')].map((a) => a.getAttribute('href'))).not.toContain(adminPath('/requests/issues'))
})

test('while Requests is folded, its badge sums the waiting requests and the open issues', async () => {
  counts(3, 2)
  renderAt('/dashboard')
  const nav = within(screen.getByRole('navigation', { name: 'Main' }))
  expect(await nav.findByRole('link', { name: 'Requests, 2 waiting, 3 open issues' })).toBeInTheDocument()
})

test('without acquisition Issues is its own side rail item at the same address', async () => {
  serverSays(serverInfo(false))
  renderAt('/requests/issues', plainClient())
  expect(await screen.findByRole('heading', { name: 'Issues', level: 1 })).toBeInTheDocument()
  await act(async () => {})
  const nav = within(screen.getByRole('navigation', { name: 'Main' }))
  expect(nav.getByRole('link', { name: 'Issues' })).toHaveAttribute('href', adminPath('/requests/issues'))
  expect(nav.queryByRole('link', { name: /^Requests/ })).toBeNull()
  expect(document.querySelector('.section-nav')).toBeNull()
})

test.each([
  ['/issues', '/requests/issues'],
  ['/issues?issue=i7', '/requests/issues?issue=i7'],
])('the old address %s opens %s', async (from, to) => {
  renderAt(from)
  await waitFor(() => expect(address()).toBe(adminPath(to)))
  expect(await screen.findByRole('heading', { name: 'Issues', level: 1 })).toBeInTheDocument()
})

test.each([
  ['/security', '/security/signin', 'Security'],
  ['/security?setting=admin.settings.signin.artwork', '/security/signin?setting=admin.settings.signin.artwork', 'Security'],
  ['/apps', '/security/apps', 'Security'],
  ['/apps?x=1', '/security/apps?x=1', 'Security'],
  ['/apps/keys', '/security/keys', 'Security'],
  ['/apps/keys?x=1', '/security/keys?x=1', 'Security'],
  ['/apps/c-42', '/security/apps', 'Security'],
  ['/apps/strm', '/library/settings/sharing', 'Library'],
  ['/apps/webdav', '/library/settings/sharing', 'Library'],
  ['/apps/mount?x=1', '/library/settings/sharing?x=1', 'Library'],
  ['/settings/signin', '/security/signin', 'Security'],
  ['/settings/signin?setting=admin.settings.signin.artwork', '/security/signin?setting=admin.settings.signin.artwork', 'Security'],
  ['/settings?area=signin', '/security/signin', 'Security'],
  ['/settings?area=signin&setting=admin.settings.signin.artwork', '/security/signin?setting=admin.settings.signin.artwork', 'Security'],
  ['/settings?area=network', '/networking', 'Networking'],
])('the address %s opens %s', async (from, to, title) => {
  renderAt(from)
  await waitFor(() => expect(address()).toBe(adminPath(to)))
  expect(await screen.findByRole('heading', { name: title, level: 1 })).toBeInTheDocument()
})

test('at phone width Download has a chip for every page, and a gear for its settings', () => {
  phoneWidth()
  renderAt('/download')
  expect(screen.getByRole('button', { name: 'Downloads Settings' })).toHaveClass('section-gear')
  const chips = screen.getByRole('tablist', { name: 'Queue pages' })
  expect(within(chips).getAllByRole('tab').map((t) => t.textContent)).toEqual(['Queue', 'History', 'Blocklist', 'Indexers', 'Clients'])
})

