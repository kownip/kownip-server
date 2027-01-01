import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter, useLocation } from 'react-router'
import { PagesMount } from '../testMount'
import { adminPath } from '../router'

beforeEach(() => {
  localStorage.clear()
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
const notFound = () => json({ error: { code: 'not_found', message: 'x' } }, 404)

const lib = (id: string, name: string, extra: object = {}) => ({
  id, name, kind: 'movies', storage_type: 'local', root_path: `/media/${id}`,
  scan_interval_s: 21600, created_at: '2026-01-01T00:00:00Z', can_delete_files: true,
  auto_metadata: true, ...extra,
})
const hoursAgo = (h: number) => new Date(Date.now() - h * 36e5).toISOString()

const scanJob = (key: string, result: object, extra: object = {}) => ({
  id: `job-${key}`, kind: 'scan', key, state: 'succeeded',
  tasks: { total: 5, done: 5, failed: 0 },
  started_at: hoursAgo(2), finished_at: hoursAgo(1.9), result, ...extra,
})
const okResult = { found: 5, added: 5, updated: 0, unchanged: 0, restored: 0, removed: 0, purged: 0, failed: [], failed_total: 0, skipped: [], skipped_total: 0 }

const countOf = (libraryId: string, values: { movies?: number; series?: number; seasons?: number; episodes?: number; size_bytes?: number; files?: number; unprobed?: number; unmatched?: number } = {}) => ({
  library_id: libraryId, movies: 0, series: 0, episodes: 0, files: 0, unprobed: 0, unmatched: 0, ...values,
})

const dashboard = (counts: unknown[] = []) => ({
  generated_at: hoursAgo(0.1),
  unavailable: [],
  health: { status: 'ok' },
  server: { version: 'dev', spec_version: '0.6.0', uptime_s: 100, started_at: hoursAgo(1) },
  jobs: { running: 0, queued: 0, paused: 0, recent: [] },
  activity: { dropped: 0, recent: [] },
  library_counts: counts,
})

/**
 * GET routes are keyed by path and get the full URL (with the query); other methods by "METHOD path".
 * Handlers build a fresh Response on every call, because a Response body can be read only once.
 */
function stub(
  routes: Record<string, (url: string) => Response>,
  handlers: Record<string, () => Response | Promise<Response>> = {},
) {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const path = String(url).split('?')[0] ?? ''
      const method = init?.method ?? 'GET'
      if (method === 'POST' && path === '/api/v1/admin/schedules/check') {
        const text = String(JSON.parse(String(init?.body)).schedule)
        return json({ schedule: text, kind: 'interval', time_zone: 'UTC', next_runs: [] })
      }
      const handler = handlers[`${method} ${path}`]
      if (handler) return handler()
      return (method === 'GET' ? routes[path]?.(String(url)) : undefined) ?? notFound()
    }),
  )
}

/** Where the router is now, so a test can see a page of the app being opened. */
function Where() { return <output data-testid="where">{useLocation().pathname}</output> }

function renderLibraries(path = '/library') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[adminPath(path)]}>
        <PagesMount />
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const failedScan = scanJob('b', {
  ...okResult, added: 2, failed: [{ path: 'Dune (2021).mkv', message: 'failed to identify the file format' }], failed_total: 1,
})

const libraryList = () => screen.getByRole('list', { name: 'Libraries' })
/** A library's toggle: the button that unfolds its details (or selects it in select mode). */
const rowOf = (name: string) => within(libraryList()).getByRole('button', { name })
const selectedIds = () =>
  within(libraryList()).getAllByRole('listitem')
    .filter((card) => card.hasAttribute('data-selected'))
    .map((card) => card.querySelector('.nm')?.textContent)
const bulkButton = (name: string | RegExp) =>
  within(screen.getByRole('toolbar', { name: 'Library Actions' })).getByRole('button', { name })
/** Enter select mode through the toolbar, without selecting anything. */
const enterSelectMode = () => fireEvent.click(bulkButton('Select Mode'))

function standard() {
  stub({
    '/api/v1/libraries': () => json({ items: [
      lib('a', 'Films', { last_scan_at: hoursAgo(1.9) }),
      lib('b', 'Series', { kind: 'shows', last_scan_at: hoursAgo(1.9) }),
      lib('c', 'Home videos'),
    ] }),
    '/api/v1/jobs': () => json({ items: [
      scanJob('a', okResult), failedScan,
    ] }),
    '/api/v1/libraries/a/scan': () => json(scanJob('a', okResult)),
    '/api/v1/libraries/b/scan': () => json(failedScan),
    '/api/v1/libraries/c/scan': notFound,
    '/api/v1/admin/dashboard': () => json(dashboard([
      countOf('a', { movies: 1284, files: 1400, size_bytes: 4831838208, unprobed: 12, unmatched: 3 }),
      countOf('b', { series: 142, seasons: 11, size_bytes: 1649267441664, episodes: 9870, files: 9900, unprobed: 5, unmatched: 7 }),
      countOf('c'),
    ])),
  })
}

test('a filter with no matching library shows one empty message', async () => {
  standard()
  renderLibraries()
  await screen.findByText('Films')

  fireEvent.click(screen.getByRole('button', { name: 'Filter Libraries' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: /^Running \(0\)/ }))
  expect(screen.getByText('No library matches this view.')).toBeInTheDocument()
  expect(screen.queryByRole('list', { name: 'Libraries' })).toBeNull()
  expect(screen.queryByText(/No movies libraries/)).toBeNull()
})

test('expanded details show the numbers, what needs attention, and read-only facts', async () => {
  standard()
  stub({
    '/api/v1/libraries': () => json({ items: [lib('b', 'Series', { kind: 'shows', last_scan_at: hoursAgo(1.9), auto_metadata: false })] }),
    '/api/v1/jobs': () => json({ items: [failedScan] }),
    '/api/v1/libraries/b/scan': () => json(failedScan),
    '/api/v1/admin/schedules': () => json({ items: [
      { id: 'b', label: 'Scan Series', scope: 'library', library_id: 'b', schedule: '6h0m0s', cadence_s: 21600, last_run: null, next_run: hoursAgo(-1), runs_as_task: true },
    ] }),
    '/api/v1/admin/dashboard': () => json(dashboard([
      countOf('b', { series: 142, seasons: 11, size_bytes: 1649267441664, episodes: 9870, files: 9900, unprobed: 5, unmatched: 7 }),
    ])),
  })
  renderLibraries()
  await screen.findByText('Series')
  fireEvent.click(rowOf('Series'))

  const details = await screen.findByRole('group', { name: 'Series details' })
  expect(details.closest('li')).toBe(rowOf('Series').closest('li'))
  for (const text of ['142', '9,870', '9,900', '11', '1.5 TB', 'Folder', '/media/b', 'local', 'Scan Schedule', 'Every 6 Hours', 'Last Scan', 'Metadata Lookup', 'Manual']) {
    expect(within(details).getByText(text)).toBeInTheDocument()
  }
  expect(within(details).queryByText('In This Library')).toBeNull()
  expect(within(details).queryByText('Added')).toBeNull()
  expect(await within(details).findByText(/^Next /)).toBeInTheDocument()

  const attention = within(details).getByRole('list', { name: 'Needs Attention' })
  expect(within(attention).getAllByRole('listitem').map((li) => li.textContent)).toEqual([
    '1 file failed in the last scanView Files',
    '7 titles have no metadata match',
    '5 files are not probed',
  ])
  expect(within(attention).getByRole('link', { name: 'View Files' })).toHaveAttribute('href', expect.stringContaining('/jobs/job-b'))
  // Settings are changed in the Edit library window: the details hold no schedule input and no switch.
  expect(within(details).queryByRole('switch')).toBeNull()
  expect(within(details).queryByRole('button', { name: /^Scan Schedule/ })).toBeNull()
  expect(within(details).queryByRole('textbox')).toBeNull()
})

test('a scan that left out video files says so, with an example and why', async () => {
  const skippedScan = scanJob('b', {
    ...okResult, found: 3, added: 1,
    skipped: [{ path: 'Clips/a.mp4', message: 'no episode number in the name' }], skipped_total: 2,
  })
  stub({
    '/api/v1/libraries': () => json({ items: [lib('b', 'Series', { kind: 'shows', last_scan_at: hoursAgo(1.9) })] }),
    '/api/v1/jobs': () => json({ items: [skippedScan] }),
    '/api/v1/admin/dashboard': () => json(dashboard([countOf('b', { series: 1, episodes: 1, files: 1 })])),
  })
  renderLibraries()
  await screen.findByText('Series')
  fireEvent.click(rowOf('Series'))
  const details = await screen.findByRole('group', { name: 'Series details' })
  expect(within(details).getByText(/left out 2 video files \(not named like episodes\), such as Clips\/a\.mp4\. no episode number/)).toBeInTheDocument()
})

test('the attention list says singular counts, unavailable counts and queued jobs, and is absent when nothing needs a look', async () => {
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Films', { last_scan_at: hoursAgo(1) }), lib('b', 'Clean', { last_scan_at: hoursAgo(1) }), lib('c', 'Home videos')] }),
    '/api/v1/jobs': () => json({ items: [
      { id: 'q1', kind: 'scan', key: 'a', state: 'queued', tasks: { total: 0, done: 0, failed: 0 }, created_at: hoursAgo(0.1) },
    ] }),
    '/api/v1/admin/dashboard': () => json(dashboard([
      countOf('a', { unprobed: 1, unmatched: 1 }),
      countOf('b'),
    ])),
  })
  renderLibraries()
  await screen.findByText('Films')

  fireEvent.click(rowOf('Films'))
  const films = within(await screen.findByRole('group', { name: 'Films details' }))
  expect(films.getAllByRole('listitem').map((li) => li.textContent)).toEqual([
    '1 title has no metadata match',
    '1 file is not probed',
    'Scan is queued.',
  ])

  fireEvent.click(rowOf('Clean'))
  const clean = within(await screen.findByRole('group', { name: 'Clean details' }))
  expect(clean.queryByRole('list', { name: 'Needs Attention' })).toBeNull()

  fireEvent.click(rowOf('Home videos'))
  const fresh = within(await screen.findByRole('group', { name: 'Home videos details' }))
  const rows = fresh.getAllByRole('listitem').map((li) => li.textContent)
  expect(rows).toContain('This library has never been scanned.')
  expect(rows).toContain('Counts are unavailable right now.')
})

test('the details actions target that library', async () => {
  const films = lib('a', 'Films')
  stub({
    '/api/v1/libraries': () => json({ items: [films] }),
    '/api/v1/jobs': () => json({ items: [] }),
    '/api/v1/admin/dashboard': () => json(dashboard()),
  }, {
    'POST /api/v1/libraries/a/scan': () => json({ id: 'scan', promoted: false }),
    'POST /api/v1/libraries/a/metadata/refresh': () => json({ id: 'metadata', promoted: false }),
  })
  renderLibraries()
  await screen.findByText('Films')
  fireEvent.click(rowOf('Films'))

  const details = within(await screen.findByRole('group', { name: 'Films details' }))
  fireEvent.click(details.getByRole('button', { name: 'Scan Library' }))
  fireEvent.click(details.getByRole('button', { name: 'Refresh Metadata' }))
  await waitFor(() => expect(vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === 'POST').map(([url]) => url)).toEqual([
    '/api/v1/libraries/a/scan', '/api/v1/libraries/a/metadata/refresh',
  ]))

  fireEvent.click(details.getByRole('button', { name: 'Edit Library' }))
  const drawer = await screen.findByRole('dialog', { name: 'Edit Library' })
  fireEvent.keyDown(drawer, { key: 'Escape' })
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  fireEvent.click(details.getByRole('button', { name: 'Open Library' }))
  expect(screen.getByTestId('where')).toHaveTextContent('/library/a')
})

test('a shift-click with no anchor starts the range for the next shift-click', async () => {
  standard()
  renderLibraries()
  await screen.findByText('Films')

  enterSelectMode()
  // No plain click first: the shift-click toggles and becomes the anchor, so a second one extends.
  fireEvent.click(rowOf('Films'), { shiftKey: true })
  expect(selectedIds()).toEqual(['Films'])
  fireEvent.click(rowOf('Series'), { shiftKey: true })
  expect(selectedIds()).toEqual(['Films', 'Home videos', 'Series'])
})

test('on a wide screen the row has three zones: the chevron unfolds, the middle opens the library, the menu strip opens the menu', async () => {
  standard()
  renderLibraries()
  await screen.findByText('Films')
  const card = rowOf('Films').closest('li')!
  expect(card).toHaveAttribute('data-zones')
  // One highlight per row; CSS moves it between the zones.
  expect(card.querySelectorAll('.library-card-header > .library-card-hl')).toHaveLength(1)

  // Left zone: the toggle unfolds and folds.
  expect(rowOf('Films')).toHaveAttribute('aria-expanded', 'false')
  fireEvent.click(rowOf('Films'))
  expect(rowOf('Films')).toHaveAttribute('aria-expanded', 'true')
  expect(await screen.findByRole('group', { name: 'Films details' })).toBeInTheDocument()
  expect(screen.getByTestId('where')).toHaveTextContent(/\/library$/)
  fireEvent.click(rowOf('Films'))
  expect(rowOf('Films')).toHaveAttribute('aria-expanded', 'false')

  // A double-click does not edit on a wide screen (Edit library is in the menu).
  fireEvent.doubleClick(rowOf('Films'))
  expect(screen.queryByRole('dialog', { name: 'Edit Library' })).toBeNull()

  // Right zone: the menu trigger opens the menu.
  fireEvent.click(within(card).getByRole('button', { name: 'Actions for Films' }))
  expect(screen.getByRole('menuitem', { name: 'Edit Library' })).toBeInTheDocument()
  fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' })

  // Middle zone: the name link, named by the library and described by its facts, opens the library.
  const link = within(card).getByRole('link', { name: 'Films' })
  expect(link).toHaveAccessibleDescription(/1,284 movies/)
  fireEvent.click(link)
  expect(screen.getByTestId('where')).toHaveTextContent('/library/a')
})

test('in select mode the whole row selects: no zones and no link', async () => {
  standard()
  renderLibraries()
  await screen.findByText('Films')
  enterSelectMode()
  const card = rowOf('Films').closest('li')!
  expect(card).not.toHaveAttribute('data-zones')
  expect(within(card).queryByRole('link')).toBeNull()
  fireEvent.click(rowOf('Films'))
  expect(selectedIds()).toEqual(['Films'])
  expect(screen.getByTestId('where')).toHaveTextContent(/\/library$/)
})

test('the details list the disabled titles, and Enable sends all paths of one', async () => {
  let titles = [
    { title: 'Loose', paths: ['loose-1.mkv', 'loose-2.mkv'], disabled_at: hoursAgo(1) },
    { title: 'Heat', paths: ['Heat (1995)'], disabled_at: hoursAgo(2) },
  ]
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Films')] }),
    '/api/v1/jobs': () => json({ items: [] }),
    '/api/v1/admin/dashboard': () => json(dashboard()),
    '/api/v1/admin/libraries/a/disabled-titles': () => json({ items: titles }),
  }, {
    'POST /api/v1/admin/libraries/a/disabled-titles/enable': () => { titles = titles.slice(1); return new Response(null, { status: 204 }) },
  })
  renderLibraries()
  await screen.findByText('Films')
  fireEvent.click(rowOf('Films'))
  const list = within(await screen.findByRole('region', { name: 'Disabled Titles' }))
  fireEvent.click(list.getByRole('button', { name: 'Enable Loose' }))
  await waitFor(() => expect(list.queryByText('Loose')).toBeNull())
  expect(list.getByText('Heat')).toBeInTheDocument()
  expect(await screen.findByText('Enabled "Loose". The next scan adds it again.')).toBeInTheDocument()
  const post = vi.mocked(fetch).mock.calls.find(([, init]) => init?.method === 'POST')
  expect(JSON.parse(String(post?.[1]?.body))).toEqual({ paths: ['loose-1.mkv', 'loose-2.mkv'] })
})

test('on a phone a tap on the row opens the details sheet', async () => {
  vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))
  standard()
  renderLibraries()
  await screen.findByText('Films')
  const card = rowOf('Films').closest('li')!
  expect(card).not.toHaveAttribute('data-zones')
  expect(within(card).queryByRole('link')).toBeNull()
  fireEvent.click(rowOf('Films'))
  const sheet = await screen.findByRole('dialog', { name: 'Films' })
  expect(within(sheet).getByRole('group', { name: 'Films details' })).toBeInTheDocument()
})

test('the toolbar has one live region for the selection and announces clearing it', async () => {
  standard()
  renderLibraries()
  await screen.findByText('Films')

  const toolbar = screen.getByRole('toolbar', { name: 'Library Actions' })
  enterSelectMode()
  fireEvent.click(bulkButton('Select All 3 libraries'))

  const live = toolbar.querySelectorAll('[aria-live]')
  expect(live).toHaveLength(1)
  expect(live[0]).toHaveTextContent('3 libraries selected')
  // The visible count is a label, not a second announcement of the same change.
  expect(within(toolbar).getByText('3 selected')).not.toHaveAttribute('aria-live')

  fireEvent.click(within(toolbar).getByRole('button', { name: 'Leave Select Mode' }))
  expect(toolbar.querySelectorAll('[aria-live]')).toHaveLength(1)
  expect(toolbar.querySelector('[aria-live]')).toHaveTextContent('Selection cleared')
  expect(within(toolbar).queryByText('3 selected')).toBeNull()
})

test('a second bulk Scan click while the batch is pending posts nothing more', async () => {
  const posted: string[] = []
  let release: (() => void) | undefined
  const gate = new Promise<void>((resolve) => { release = resolve })
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const path = String(url).split('?')[0] ?? ''
      const method = init?.method ?? 'GET'
      if (method === 'POST' && path === '/api/v1/libraries/a/scan') {
        posted.push('a')
        await gate
        return json({ ...scanJob('a', okResult), state: 'running', finished_at: undefined }, 202)
      }
      if (path === '/api/v1/libraries') return json({ items: [lib('a', 'Films', { last_scan_at: hoursAgo(3) })] })
      if (path === '/api/v1/jobs') return json({ items: [] })
      return notFound()
    }),
  )
  renderLibraries()
  await screen.findByText('Films')

  enterSelectMode()
  fireEvent.click(rowOf('Films'))
  const scan = bulkButton('Scan 1 selected library')
  fireEvent.click(scan)
  await waitFor(() => expect(posted).toEqual(['a']))

  // Both bulk buttons are disabled while the batch runs, and the handler itself refuses a second
  // submit that arrives before that disabled state paints.
  expect(scan).toBeDisabled()
  expect(bulkButton('Refresh Metadata for 1 selected library')).toBeDisabled()
  fireEvent.click(scan)
  fireEvent.click(scan)
  expect(posted).toEqual(['a'])

  await act(async () => { release?.() })
  expect(await screen.findByText('Scanning 1 library.')).toBeInTheDocument()
  expect(posted).toEqual(['a'])
})

function stubDelete(libs: object[], urls: string[]) {
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    if (method === 'DELETE') {
      urls.push(String(url))
      return json({ files_deleted: 3, files_failed: 0, directories_removed: 1 })
    }
    const path = String(url).split('?')[0]
    if (path === '/api/v1/libraries') return json({ items: libs })
    if (path === '/api/v1/jobs') return json({ items: [] })
    return notFound()
  }))
}

async function openRemove(name: string) {
  await screen.findByText(name)
  fireEvent.click(screen.getByRole('button', { name: `Actions for ${name}` }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Remove Library' }))
  return screen.findByRole('alertdialog', { name: `Remove ${name}?` })
}

test('ticking delete files shows a red warning and sends the flag', async () => {
  const urls: string[] = []
  stubDelete([lib('a', 'Films', { last_scan_at: hoursAgo(3) })], urls)
  renderLibraries()
  const dialog = await openRemove('Films')

  const box = within(dialog).getByRole('checkbox', { name: 'Also Delete the Files From Disk' })
  expect(box).toBeEnabled()
  expect(within(dialog).queryByRole('alert')).toBeNull()

  fireEvent.click(box)
  expect(within(dialog).getByRole('alert')).toHaveTextContent("This can't be undone.")
  const confirm = within(dialog).getByRole('button', { name: 'Delete Library and Files' })
  expect(confirm).toBeEnabled()
  fireEvent.click(confirm)

  await waitFor(() => expect(urls).toEqual(['/api/v1/libraries/a?delete_files=true']))
})

test('a busy library keeps the page confirmation open and explains why it cannot be removed', async () => {
  stub(
    {
      '/api/v1/libraries': () => json({ items: [lib('a', 'Films', { last_scan_at: hoursAgo(3) })] }),
      '/api/v1/jobs': () => json({ items: [] }),
      '/api/v1/libraries/a/scan': notFound,
    },
    {
      'DELETE /api/v1/libraries/a': () =>
        json({ error: { code: 'library_busy', message: 'job running' } }, 409),
    },
  )
  renderLibraries()
  await screen.findByText('Films')
  fireEvent.click(screen.getByRole('button', { name: 'Actions for Films' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Remove Library' }))
  fireEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Remove Library' }))

  const dialog = await screen.findByRole('alertdialog', { name: 'Remove Films?' })
  expect(within(dialog).getByRole('alert')).toHaveTextContent(
    'A job is running for this library. Cancel it before removing the library.',
  )
  expect(within(dialog).getAllByText('Films').length).toBeGreaterThan(0)
  expect(screen.queryByRole('dialog')).toBeNull()
})


test('a link with ?add opens the wizard, and closing it leaves the page', async () => {
  stub({
    '/api/v1/libraries': () => json({ items: [] }),
    '/api/v1/jobs': () => json({ items: [] }),
  })
  renderLibraries('/library?add')
  const dialog = await screen.findByRole('dialog', { name: 'Add Library' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add Library' })).not.toBeInTheDocument())
})

async function openAddForm() {
  fireEvent.click(await screen.findByRole('button', { name: 'Add Library' }))
  return screen.getByRole('dialog', { name: 'Add Library' })
}

const next = (dialog: HTMLElement) => fireEvent.click(within(dialog).getByRole('button', { name: 'Next' }))
function fsAt(path: string) {
  return () => json({ path, parent: '/', entries: [], truncated: false })
}
const candidate = (name: string, extra: object = {}) => ({
  name, root_path: `/mnt/media/${name}`, kind: 'movies', confidence: 'high', reason: `${name} looks right`,
  existing_library: null, recommended: true, ...extra,
})
/** What moss answers when it looks inside the chosen folder. */
function detection(shape: 'library' | 'collection' | 'empty', extra: object = {}) {
  return () => json({
    path: '/srv/media/documentaries', name: 'documentaries', shape, kind: shape === 'empty' ? null : 'shows', confidence: 'high',
    reason: '3 of 3 sampled folders hold Season folders', existing_library: null,
    items: shape === 'collection' ? [candidate('movies'), candidate('tv', { kind: 'shows' }), candidate('lost+found', { kind: null, confidence: undefined, recommended: false, note: 'no video files found' })] : [],
    truncated: false, ...extra,
  })
}
const PREVIEW = '/api/v1/libraries/import/preview'
/** The folder stage: wait for the listing, then Next, which looks inside the folder and moves on. */
async function chooseFolder(dialog: HTMLElement) {
  await within(dialog).findByRole('button', { name: 'Parent Folder' })
  next(dialog)
  await within(dialog).findByRole('heading', { level: 3, name: /What do you want to call it\?|libraries/ })
}
/** Walk the single-library wizard: folder, name and type, options. Stops before submitting. */
async function walkAddForm(dialog: HTMLElement, values: { name?: string; kind?: 'Movies' | 'Series'; interval?: string } = {}) {
  await chooseFolder(dialog)
  if (values.name !== undefined) fireEvent.change(within(dialog).getByLabelText('Name'), { target: { value: values.name } })
  if (values.kind) fireEvent.click(within(dialog).getByRole('radio', { name: new RegExp(values.kind) }))
  next(dialog)
  if (values.interval !== undefined) {
    fireEvent.click(within(dialog).getByRole('button', { name: 'Scan Schedule: Every 6 Hours' }))
    fireEvent.click(screen.getByRole('menuitemradio', { name: values.interval }))
  }
}

/** The folder stage's line about the open folder: it arrives a moment after the folder opens. */
async function peekLine(dialog: HTMLElement, text: RegExp | string) {
  await within(dialog).findByRole('button', { name: 'Parent Folder' })
  return within(dialog).findByText(text)
}
async function openPicker(preview: () => Response) {
  stub({
    '/api/v1/admin/fs': fsAt('/srv/media/documentaries'),
    [PREVIEW]: preview,
    '/api/v1/libraries': () => json({ items: [] }),
    '/api/v1/jobs': () => json({ items: [] }),
  })
  renderLibraries()
  return openAddForm()
}

test('the folder stage says it looks like a Series library when moss is sure of one library', async () => {
  const dialog = await openPicker(detection('library'))
  expect(await peekLine(dialog, /Looks like a Series library\. 3 of 3 sampled folders hold Season folders\./)).toBeInTheDocument()
})

test('the folder stage softens the guess when moss is less sure', async () => {
  const medium = await openPicker(detection('library', { kind: 'movies', confidence: 'medium', reason: '5 of 8 sampled folders hold one big video' }))
  expect(await peekLine(medium, /Probably a Movie library\. 5 of 8 sampled folders hold one big video\./)).toBeInTheDocument()
})

test('the folder stage says when a folder has no video to go on', async () => {
  const dialog = await openPicker(detection('empty'))
  expect(await peekLine(dialog, 'No video files found here yet, so you will pick the type yourself.')).toBeInTheDocument()
})

test('the folder stage still announces a folder of libraries and a folder that is already a library', async () => {
  const dialog = await openPicker(detection('collection'))
  expect(await peekLine(dialog, /A folder of 3 libraries detected/)).toBeInTheDocument()
})

test('the folder stage says when the folder is already a library', async () => {
  const dialog = await openPicker(detection('library', { existing_library: { id: 'a', name: 'Documentaries' } }))
  expect(await peekLine(dialog, 'Already the library “Documentaries”.')).toBeInTheDocument()
})

test('picking Series for a folder with no episode names warns and offers Movies', async () => {
  const dialog = await openPicker(detection('library', { kind: 'movies', confidence: 'medium', reason: '4 of 5 sampled folders hold films named with a year' }))
  await chooseFolder(dialog)
  expect(within(dialog).queryByText(/found no episode numbers/)).toBeNull()
  fireEvent.click(within(dialog).getByRole('radio', { name: /Series/ }))
  expect(await within(dialog).findByText(/found no episode numbers/)).toBeInTheDocument()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Use Movies' }))
  expect(within(dialog).getByRole('radio', { name: /Movies/ })).toBeChecked()
  expect(within(dialog).queryByText(/found no episode numbers/)).toBeNull()
})

test('a folder moss takes for Series gets no warning when Series is picked', async () => {
  const dialog = await openPicker(detection('library'))
  await chooseFolder(dialog)
  expect(within(dialog).getByRole('radio', { name: /Series/ })).toBeChecked()
  expect(within(dialog).queryByText(/found no episode numbers/)).toBeNull()
})

test('a folder another library uses shows the moss error and keeps the form open', async () => {
  stub(
    {
      '/api/v1/admin/fs': fsAt('/media/a'),
      [PREVIEW]: detection('library', { path: '/media/a', name: 'a' }),
      '/api/v1/libraries': () => json({ items: [lib('a', 'Films')] }),
      '/api/v1/jobs': () => json({ items: [] }),
      '/api/v1/libraries/a/scan': notFound,
    },
    {
      'POST /api/v1/libraries': () =>
        json({ error: { code: 'library_exists', message: 'root_path already used', details: { library_id: 'a' } } }, 409),
    },
  )
  renderLibraries()
  const dialog = await openAddForm()
  await walkAddForm(dialog, { name: 'Films again' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add Library' }))
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('Another library already uses that folder.')
  expect(screen.getByRole('dialog', { name: 'Add Library' })).toBeInTheDocument()
})

test('importing a folder of libraries sends the chosen ones, renamed, and starts their scans', async () => {
  let body: { items: { name: string; kind: string; root_path: string }[]; scan_schedule: string } | undefined
  let scanned = false
  stub(
    {
      '/api/v1/admin/fs': fsAt('/mnt/media'),
      [PREVIEW]: detection('collection', { path: '/mnt/media', name: 'media' }),
      '/api/v1/libraries': () => json({ items: [lib('a', 'Films')] }),
      '/api/v1/jobs': () => json({ items: [] }),
      '/api/v1/libraries/a/scan': notFound,
    },
    {
      'POST /api/v1/libraries/import': () => {
        const call = vi.mocked(fetch).mock.calls.find(([u]) => String(u).endsWith('/libraries/import'))
        body = JSON.parse(String(call?.[1]?.body))
        return json({ results: body!.items.map((it, i) => ({ name: it.name, root_path: it.root_path, status: 'created', library: lib(`n${i}`, it.name) })) })
      },
      'POST /api/v1/libraries/n0/scan': () => { scanned = true; return json({ id: 'job', kind: 'scan', state: 'queued' }, 202) },
    },
  )
  renderLibraries()
  const dialog = await openAddForm()
  await chooseFolder(dialog)
  fireEvent.change(within(dialog).getByRole('textbox', { name: 'Name for tv' }), { target: { value: 'TV Shows' } })
  fireEvent.click(within(dialog).getByRole('checkbox', { name: 'Add movies' }))
  next(dialog)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add 1 Library' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(await screen.findByText('Added 1 library. Scans started.')).toBeInTheDocument()
  expect(body).toEqual({ scan_schedule: '6h', items: [{ name: 'TV Shows', kind: 'shows', root_path: '/mnt/media/tv' }] })
  await waitFor(() => expect(scanned).toBe(true))
})

/** Every call that changes something, in order: "METHOD /path body". */
const writes = () =>
  vi.mocked(fetch).mock.calls
    .filter(([, init]) => (init?.method ?? 'GET') !== 'GET')
    .map(([url, init]) => `${init?.method} ${String(url).split('?')[0]}${init?.body ? ` ${String(init.body)}` : ''}`)
    .filter((w) => !w.includes('/admin/schedules/check'))
const accepted = () => json({ id: 'job', kind: 'scan', state: 'queued' }, 202)
const refused = () => json({ error: { code: 'internal', message: 'boom' } }, 500)
const scopeOff = () => json({ library_id: 'n0', kind: 'shows', mode: 'off', since: null, budget_bytes: null, read_today_bytes: 0 })
const SCOPE = 'PUT /api/v1/admin/segments/scope/libraries/n0'
/** An answer that comes when the test says so. */
function held() {
  let answer!: (r: Response) => void
  const promise = new Promise<Response>((resolve) => { answer = resolve })
  return { wait: () => promise, answer }
}

/** The wizard at its last stage for one new library, n0; `handlers` add to or replace the answers that all work. */
async function atOptions(handlers: Record<string, () => Response | Promise<Response>> = {}) {
  stub(
    {
      '/api/v1/admin/fs': fsAt('/srv/media/documentaries'),
      [PREVIEW]: detection('library'),
      '/api/v1/libraries': () => json({ items: [] }),
      '/api/v1/jobs': () => json({ items: [] }),
    },
    {
      'POST /api/v1/libraries': () => json(lib('n0', 'documentaries'), 201),
      'PATCH /api/v1/libraries/n0': () => json(lib('n0', 'documentaries')),
      [SCOPE]: scopeOff,
      'POST /api/v1/libraries/n0/scan': accepted,
      ...handlers,
    },
  )
  renderLibraries()
  const dialog = await openAddForm()
  await walkAddForm(dialog)
  return dialog
}
const SCAN = 'Scan It Right Away'
const METADATA = 'Look Up Metadata for New Titles'
const DETECT = 'Detect Intros and Outros'
const untick = (dialog: HTMLElement, ...names: string[]) => {
  for (const name of names) fireEvent.click(within(dialog).getByRole('checkbox', { name }))
}
const addIt = (dialog: HTMLElement) => fireEvent.click(within(dialog).getByRole('button', { name: 'Add Library' }))
const created = (schedule: string) =>
  `POST /api/v1/libraries ${JSON.stringify({ name: 'documentaries', kind: 'shows', root_path: '/srv/media/documentaries', scan_schedule: schedule })}`

test('a new library is scanned right away by default, with metadata and detection left on', async () => {
  const dialog = await atOptions()
  for (const name of [SCAN, METADATA, DETECT]) expect(within(dialog).getByRole('checkbox', { name })).toBeChecked()
  addIt(dialog)
  expect(await screen.findByText('Added documentaries. Scan started.')).toBeInTheDocument()
  expect(writes()).toEqual([created('6h'), 'POST /api/v1/libraries/n0/scan'])
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('unchecked options turn metadata and detection off, and nothing is scanned', async () => {
  const dialog = await atOptions()
  untick(dialog, SCAN, METADATA, DETECT)
  addIt(dialog)
  expect(await screen.findByText('Added documentaries.')).toBeInTheDocument()
  // Manual until the settings are off: moss's timer would start the first scan of a library on an interval.
  expect(writes()).toEqual([
    created('manual'),
    'PATCH /api/v1/libraries/n0 {"auto_metadata":false}',
    `${SCOPE} {"mode":"off"}`,
    'PATCH /api/v1/libraries/n0 {"scan_schedule":"6h"}',
  ])
})

test('the scan and the schedule wait until each setting is answered', async () => {
  const [patch, scope] = [held(), held()]
  let patches = 0
  const dialog = await atOptions({
    'PATCH /api/v1/libraries/n0': () => (patches++ === 0 ? patch.wait() : json(lib('n0', 'documentaries'))),
    [SCOPE]: scope.wait,
  })
  untick(dialog, METADATA, DETECT)
  addIt(dialog)
  await waitFor(() => expect(writes()).toHaveLength(2))
  await act(async () => patch.answer(json(lib('n0', 'documentaries'))))
  await waitFor(() => expect(writes()).toHaveLength(3))
  await act(async () => { await Promise.resolve() })
  expect(writes()[2]).toBe(`${SCOPE} {"mode":"off"}`)
  await act(async () => scope.answer(scopeOff()))
  expect(await screen.findByText('Added documentaries. Scan started.')).toBeInTheDocument()
  expect(writes().slice(3)).toEqual(['PATCH /api/v1/libraries/n0 {"scan_schedule":"6h"}', 'POST /api/v1/libraries/n0/scan'])
})

test('a folder of libraries gets the same choices for each library it adds', async () => {
  stub(
    {
      '/api/v1/admin/fs': fsAt('/mnt/media'),
      [PREVIEW]: detection('collection', { path: '/mnt/media', name: 'media' }),
      '/api/v1/libraries': () => json({ items: [] }),
      '/api/v1/jobs': () => json({ items: [] }),
    },
    {
      'POST /api/v1/libraries/import': () => json({ results: ['movies', 'tv'].map((name, i) => ({ name, root_path: `/mnt/media/${name}`, status: 'created', library: lib(`n${i}`, name) })) }),
      'PATCH /api/v1/libraries/n0': () => json(lib('n0', 'movies')),
      'PATCH /api/v1/libraries/n1': refused,
      'POST /api/v1/libraries/n0/scan': accepted,
      'POST /api/v1/libraries/n1/scan': accepted,
    },
  )
  renderLibraries()
  const dialog = await openAddForm()
  await chooseFolder(dialog)
  next(dialog)
  untick(dialog, METADATA)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Add 2 Libraries' }))

  // One library's failure stays its own: the other is set up and scanned.
  expect(await screen.findByRole('heading', { name: 'Added 2 Libraries' })).toBeInTheDocument()
  expect(screen.getByText(/1 of the new libraries is being scanned\./)).toBeInTheDocument()
  const [row, ...others] = within(screen.getByRole('alert')).getAllByRole('listitem')
  expect(others).toEqual([])
  expect(row).toHaveTextContent(/^tvKownip could not turn off the metadata lookup\./)
  expect(writes()[0]).toContain('"scan_schedule":"manual"')
  expect(writes().filter((w) => w.includes('/n0'))).toEqual([
    'PATCH /api/v1/libraries/n0 {"auto_metadata":false}',
    'PATCH /api/v1/libraries/n0 {"scan_schedule":"6h"}',
    'POST /api/v1/libraries/n0/scan',
  ])
  expect(writes().filter((w) => w.includes('/n1'))).toEqual(['PATCH /api/v1/libraries/n1 {"auto_metadata":false}'])
})

test.each([
  [METADATA, 'PATCH /api/v1/libraries/n0', /could not turn off the metadata lookup\. Turn it off in Edit Library, under Metadata\./],
  [DETECT, SCOPE, /could not turn off the detection of intros and outros\. Turn it off in the Library settings, under Segments\./],
])('when "%s" cannot be turned off, the library is kept, not scanned, and the person is told what to change', async (box, call, told) => {
  const dialog = await atOptions({ [call]: refused })
  untick(dialog, box)
  addIt(dialog)
  expect(await screen.findByRole('heading', { name: 'Added 1 Library' })).toBeInTheDocument()
  expect(screen.getByRole('alert')).toHaveTextContent(told)
  expect(screen.getByRole('alert')).toHaveTextContent('added but not scanned, and its schedule is “Manual Only”')
  expect(writes()).toEqual([created('manual'), expect.stringContaining(call)])
  expect(screen.getByRole('button', { name: 'Done' })).toHaveFocus()
  fireEvent.click(screen.getByRole('button', { name: 'Done' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('a scan that could not start is named, and the library is kept', async () => {
  const dialog = await atOptions({ 'POST /api/v1/libraries/n0/scan': refused })
  addIt(dialog)
  expect(await screen.findByText('Kownip could not start the scan. Start it from the menu of the library.')).toBeInTheDocument()
})

test('a second submit while the library is added and set up sends nothing more', async () => {
  const create = held()
  const patch = held()
  const dialog = await atOptions({ 'POST /api/v1/libraries': create.wait, 'PATCH /api/v1/libraries/n0': patch.wait })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Scan Schedule: Every 6 Hours' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Manual Only' }))
  untick(dialog, METADATA)
  const form = within(dialog).getByRole('form', { name: 'Add Library' })
  fireEvent.submit(form)
  fireEvent.submit(form)
  const button = await within(dialog).findByRole('button', { name: 'Adding…' })
  expect(button).toBeDisabled()
  expect(within(dialog).getByRole('button', { name: 'Back' })).toBeDisabled()
  await act(async () => create.answer(json(lib('n0', 'documentaries'), 201)))
  await waitFor(() => expect(writes()).toHaveLength(2))
  // Still busy while the settings are sent.
  expect(within(dialog).getByRole('button', { name: 'Adding…' })).toBeDisabled()
  fireEvent.submit(form)
  await act(async () => patch.answer(json(lib('n0', 'documentaries'))))
  expect(await screen.findByText('Added documentaries. Scan started.')).toBeInTheDocument()
  expect(writes().map((w) => w.split(' {')[0])).toEqual(['POST /api/v1/libraries', 'PATCH /api/v1/libraries/n0', 'POST /api/v1/libraries/n0/scan'])
})

test('closing the wizard while it adds a library still sets the library up, and a toast says so', async () => {
  const create = held()
  const dialog = await atOptions({ 'POST /api/v1/libraries': create.wait })
  untick(dialog, DETECT)
  addIt(dialog)
  await within(dialog).findByRole('button', { name: 'Adding…' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  await act(async () => create.answer(json(lib('n0', 'documentaries'), 201)))
  expect(await screen.findByText('Added documentaries. Scan started.')).toBeInTheDocument()
  expect(writes().map((w) => w.split(' {')[0])).toEqual(['POST /api/v1/libraries', SCOPE, 'PATCH /api/v1/libraries/n0', 'POST /api/v1/libraries/n0/scan'])
})

test('closing the wizard does not hide a setting or a library that failed', async () => {
  const patch = held()
  const dialog = await atOptions({ 'PATCH /api/v1/libraries/n0': patch.wait })
  untick(dialog, METADATA)
  addIt(dialog)
  await within(dialog).findByRole('button', { name: 'Adding…' })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }))
  await act(async () => patch.answer(refused()))
  expect(await screen.findByText(/^Added documentaries\. Kownip could not turn off the metadata lookup\./)).toBeInTheDocument()

  cleanup()
  const create = held()
  const again = await atOptions({ 'POST /api/v1/libraries': create.wait })
  addIt(again)
  await within(again).findByRole('button', { name: 'Adding…' })
  fireEvent.click(within(again).getByRole('button', { name: 'Close' }))
  await act(async () => create.answer(json({ error: { code: 'library_exists', message: 'x' } }, 409)))
  expect(await screen.findByText('Nothing was added. Another library already uses that folder.')).toBeInTheDocument()
})

test('the buttons of the wizard stay under its scrolling body, and Cancel asks once a step was made', async () => {
  const dialog = await atOptions()
  for (const name of ['Back', 'Cancel', 'Add Library']) expect(within(dialog).getByRole('button', { name }).closest('.preview-body')).toBeNull()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Keep Editing' }))
  expect(within(dialog).getByRole('button', { name: 'Add Library' })).toBeInTheDocument()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Discard' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('with the scan box off, an interval schedule says that the first scan still comes', async () => {
  const dialog = await atOptions()
  const note = /This schedule still starts the first scan within a minute/
  expect(within(dialog).queryByText(note)).toBeNull()
  untick(dialog, SCAN)
  expect(within(dialog).getByRole('checkbox', { name: SCAN })).toHaveAccessibleDescription(note)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Scan Schedule: Every 6 Hours' }))
  fireEvent.click(screen.getByRole('menuitemradio', { name: 'Manual Only' }))
  expect(within(dialog).queryByText(note)).toBeNull()
})

const LOOKING = 'Looking inside this folder…'

test('the folder stage says that it looks inside the folder until moss answers, in one place', async () => {
  const preview = held()
  stub(
    { '/api/v1/admin/fs': fsAt('/srv/media/documentaries'), '/api/v1/libraries': () => json({ items: [] }), '/api/v1/jobs': () => json({ items: [] }) },
    { [`GET ${PREVIEW}`]: preview.wait },
  )
  renderLibraries()
  const dialog = await openAddForm()
  const line = await within(dialog).findByText(LOOKING)
  expect(line).toHaveAttribute('role', 'status')
  expect(line.querySelector('svg')).toHaveAttribute('aria-hidden', 'true')

  // Next waits for the same answer: the line stays the only sign of it.
  next(dialog)
  expect(within(dialog).getByRole('button', { name: 'Next' })).toBeDisabled()
  expect(within(dialog).getAllByText(/Looking inside/)).toHaveLength(1)

  await act(async () => preview.answer(detection('library')()))
  expect(await within(dialog).findByRole('heading', { name: 'What do you want to call it?' })).toBeInTheDocument()
  expect(within(dialog).queryByText(LOOKING)).toBeNull()
})

test('the folder check ends when moss cannot look inside, and Next says why', async () => {
  const dialog = await openPicker(() => json({ error: { code: 'permission_denied', message: 'x' } }, 403))
  await within(dialog).findByText(LOOKING)
  await waitFor(() => expect(within(dialog).queryByText(LOOKING)).toBeNull())
  next(dialog)
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('Kownip cannot read that folder.')
  expect(within(dialog).getByRole('button', { name: 'Next' })).toBeEnabled()
})

test('the answer about a folder that was left while Next waited is not used for the new folder', async () => {
  const slow = held()
  const at = (url: string) => new URL(url, 'http://kownip.test').searchParams.get('path') ?? '/'
  stub(
    {
      '/api/v1/admin/fs': (url) => json(at(url) === '/'
        ? { path: '/', parent: null, entries: [{ name: 'tv', path: '/tv' }], truncated: false }
        : { path: '/tv', parent: '/', entries: [], truncated: false }),
      '/api/v1/libraries': () => json({ items: [] }),
      '/api/v1/jobs': () => json({ items: [] }),
    },
    {
      [`GET ${PREVIEW}`]: () => at(String(vi.mocked(fetch).mock.lastCall?.[0])) === '/' ? slow.wait() : detection('library', { path: '/tv', name: 'tv' })(),
    },
  )
  renderLibraries()
  const dialog = await openAddForm()
  const tv = await within(dialog).findByRole('button', { name: 'tv' })
  next(dialog)
  fireEvent.click(tv)
  await within(dialog).findByRole('button', { name: 'Parent Folder' })
  await act(async () => slow.answer(detection('library', { path: '/', name: 'root' })()))
  await waitFor(() => expect(within(dialog).getByRole('button', { name: 'Next' })).toBeEnabled())
  expect(within(dialog).getByRole('heading', { name: 'Where is it?' })).toBeInTheDocument()
  next(dialog)
  expect(await within(dialog).findByLabelText('Name')).toHaveValue('tv')
})

test('an import that could not add a folder stays open and says which one', async () => {
  stub(
    {
      '/api/v1/admin/fs': fsAt('/mnt/media'),
      [PREVIEW]: detection('collection', { path: '/mnt/media', name: 'media' }),
      '/api/v1/libraries': () => json({ items: [] }),
      '/api/v1/jobs': () => json({ items: [] }),
    },
    {
      'POST /api/v1/libraries/import': () =>
        json({ results: [
          { name: 'tv', root_path: '/mnt/media/tv', status: 'created', library: lib('n0', 'tv') },
          { name: 'movies', root_path: '/mnt/media/movies', status: 'failed', error: { code: 'permission_denied', message: 'Cannot read that folder.' } },
        ] }),
      'POST /api/v1/libraries/n0/scan': () => json({ id: 'job', kind: 'scan', state: 'queued' }, 202),
    },
  )
  renderLibraries()
  const dialog = await openAddForm()
  await chooseFolder(dialog)
  next(dialog)
  fireEvent.click(within(dialog).getByRole('button', { name: /^Add \d+ Libraries$/ }))
  expect(await screen.findByRole('heading', { name: 'Added 1 Library' })).toBeInTheDocument()
  expect(screen.getByText('Cannot read that folder.')).toBeInTheDocument()
  expect(screen.getByText(/1 could not be added/)).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Done' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('the wizard folder step lists a ".." row and a Back button that returns to the previous folder', async () => {
  stub({
    '/api/v1/admin/fs': () => json({ path: '/mnt/media', parent: '/mnt', entries: [{ name: 'anime', path: '/mnt/media/anime' }], truncated: false }),
    '/api/v1/libraries': () => json({ items: [lib('a', 'Films')] }),
    '/api/v1/jobs': () => json({ items: [] }),
    '/api/v1/libraries/a/scan': notFound,
  })
  renderLibraries()
  const dialog = await openAddForm()
  expect(await within(dialog).findByRole('button', { name: 'Parent Folder' })).toHaveTextContent('..')
  fireEvent.click(within(dialog).getByRole('button', { name: 'anime' }))
  fireEvent.click(within(dialog).getByRole('button', { name: '← Back' }))
  expect(within(dialog).getByLabelText('Folder')).toHaveValue('/')
})

test('one checkbox at the top of the list selects and clears every folder that can be added', async () => {
  stub({
    '/api/v1/admin/fs': fsAt('/mnt/media'),
    [PREVIEW]: detection('collection', {
      path: '/mnt/media', name: 'media',
      items: [candidate('films', { existing_library: { id: 'a', name: 'Films' } }), candidate('classics'), candidate('docs', { recommended: false })],
    }),
    '/api/v1/libraries': () => json({ items: [lib('a', 'Films')] }),
    '/api/v1/jobs': () => json({ items: [] }),
  })
  renderLibraries()
  const dialog = await openAddForm()
  await chooseFolder(dialog)
  const all = within(dialog).getByRole('checkbox', { name: 'Select All' }) as HTMLInputElement
  expect(all.indeterminate).toBe(true)
  fireEvent.click(all)
  expect(within(dialog).getByRole('checkbox', { name: 'Add docs' })).toBeChecked()
  expect(within(dialog).getByRole('checkbox', { name: 'Add films' })).not.toBeChecked()
  expect(all).toBeChecked()
  fireEvent.click(all)
  expect(within(dialog).getByRole('checkbox', { name: 'Add classics' })).not.toBeChecked()
})


test('the Watch Party sharing switch saves watch_party_sharing, and a rename alone leaves it out', async () => {
  stub(
    {
      '/api/v1/libraries': () => json({ items: [lib('a', 'Films', { watch_party_sharing: false })] }),
      '/api/v1/jobs': () => json({ items: [] }),
      '/api/v1/libraries/a/scan': notFound,
    },
    { 'PATCH /api/v1/libraries/a': () => json(lib('a', 'Films', { watch_party_sharing: true })) },
  )
  renderLibraries()
  await screen.findByText('Films')
  fireEvent.click(screen.getByRole('button', { name: 'Actions for Films' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Edit Library' }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit Library' })
  expect(dialog).toHaveAccessibleDescription('Configure how “Films” is scanned and matched.')
  fireEvent.click(within(dialog).getByRole('tab', { name: 'Sharing' }))
  const sharing = within(dialog).getByRole('switch', { name: /Allow Sharing in Watch Party/ })
  expect(sharing).not.toBeChecked()
  fireEvent.click(sharing)
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save Changes' }))
  await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([, init]) => init?.method === 'PATCH')).toBe(true))
  const patch = vi.mocked(fetch).mock.calls.find(([, init]) => init?.method === 'PATCH')
  expect(JSON.parse(String(patch?.[1]?.body))).toEqual({ name: 'Films', scan_schedule: '6h', auto_metadata: true, watch_party_sharing: true })
})

/** moss with a media folder set, whose folder browser answers per path; a path in `missing` is not found. */
function stubMediaDir(mediaDir: string, missing: string[] = []) {
  const asked: string[] = []
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const [path, query = ''] = String(url).split('?')
    if (path === '/api/v1/admin/config') {
      return json({ items: [{ key: 'KOWNIP_MEDIA_DIR', type: 'path', value: mediaDir, source: 'env', writable: true, restart_required: false, description: '' }] })
    }
    if (path === '/api/v1/admin/fs') {
      const at = new URLSearchParams(query).get('path') ?? '/'
      asked.push(at)
      if (missing.includes(at)) return json({ error: { code: 'path_not_found', message: 'not found' } }, 404)
      return json({ path: at, parent: at === '/' ? null : '/', entries: [], truncated: false })
    }
    if (path === '/api/v1/libraries') return json({ items: [lib('a', 'Films')] })
    if (path === '/api/v1/jobs') return json({ items: [] })
    return notFound()
  }))
  return asked
}

test('the wizard folder step opens / and says why when the media folder is missing', async () => {
  stubMediaDir('/media', ['/media'])
  renderLibraries()
  const dialog = await openAddForm()
  expect(await within(dialog).findByText('Kownip cannot open the media folder /media. Showing / instead.')).toBeInTheDocument()
  expect(within(dialog).getByLabelText('Folder')).toHaveValue('/')
  expect(within(dialog).queryByRole('alert')).toBeNull()
})

test('library progress combines scan probes, metadata, and segments into the subtitle, the pill and the progress line', async () => {
  const startedAt = hoursAgo(0.1)
  const handedOffAt = hoursAgo(0.09)
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Anime', { kind: 'shows', last_scan_at: hoursAgo(0.1) })] }),
    '/api/v1/jobs': () => json({
      items: [
        { id: 'seg-1', kind: 'segments', key: 'a', state: 'running', started_at: handedOffAt, tasks: { total: 5, done: 1, failed: 0 } },
        { id: 'meta-1', kind: 'metadata', key: 'a', state: 'running', started_at: handedOffAt, tasks: { total: 16, done: 11, failed: 2 } },
        { id: 'scan-1', kind: 'scan', key: 'a', state: 'running', started_at: startedAt, progress: { phase: 'walked', found: 256, dir: '' }, tasks: { total: 257, done: 79, failed: 0 } },
      ],
    }),
    '/api/v1/admin/dashboard': () => json(dashboard([
      countOf('a', { series: 8, seasons: 20, episodes: 256, files: 256, unprobed: 178 }),
    ])),
  })
  renderLibraries()
  await screen.findByText('Anime')

  const card = rowOf('Anime').closest('li')!
  expect(within(card).getByText('Scanning')).toBeInTheDocument()
  // The subtitle holds the counts without the job's name, and the failed ones apart.
  const note = card.querySelector('.library-card-progress-note')!
  expect(note.textContent).toBe('91 of 278 · 2 failed')
  expect(within(note as HTMLElement).getByText('2 failed')).toHaveClass('neg-text')
  // The pill carries the share; the ring is decorative.
  expect(card.querySelector('.pill-pct')).toHaveTextContent('33%')
  expect(card.querySelector('.pill-ring')).toHaveAttribute('aria-hidden', 'true')
  const bar = within(card).getByRole('progressbar', { name: 'Anime progress' })
  expect(bar).toHaveAttribute('aria-valuenow', '33')
  expect(bar).toHaveAttribute('aria-valuemin', '0')
  expect(bar).toHaveAttribute('aria-valuemax', '100')
  expect(card.querySelector('.library-card-progress')).toBeNull()

  // Unfolded, a running job adds no row to the attention list: the header shows it.
  fireEvent.click(rowOf('Anime'))
  const details = await screen.findByRole('group', { name: 'Anime details' })
  expect(within(details).queryByText(/is running/)).toBeNull()
  expect(within(details).getByText('178 files are not probed')).toBeInTheDocument()
})

test('the subtitle has no failed part when nothing failed', async () => {
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Anime', { kind: 'shows', last_scan_at: hoursAgo(1) })] }),
    '/api/v1/jobs': () => json({ items: [
      { id: 'seg-1', kind: 'segments', key: 'a', state: 'running', started_at: hoursAgo(0.1), tasks: { total: 3640, done: 346, failed: 0 } },
    ] }),
    '/api/v1/admin/dashboard': () => json(dashboard()),
  })
  renderLibraries()
  await screen.findByText('Anime')
  const card = rowOf('Anime').closest('li')!
  expect(card.querySelector('.library-card-progress-note')!.textContent).toBe('346 of 3,640')
  expect(card.querySelector('.library-card-progress-note .neg-text')).toBeNull()
  expect(card.querySelector('.pill-pct')).toHaveTextContent('10%')
})

test('completed sibling jobs in the active batch stay counted while scan probes finish', async () => {
  const startedAt = hoursAgo(0.1)
  const handedOffAt = hoursAgo(0.09)
  const finishedAt = hoursAgo(0.05)
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Anime', { kind: 'shows', last_scan_at: hoursAgo(0.1) })] }),
    '/api/v1/jobs': () => json({
      items: [
        { id: 'seg-1', kind: 'segments', key: 'a', state: 'succeeded', started_at: handedOffAt, finished_at: finishedAt, tasks: { total: 5, done: 5, failed: 0 } },
        { id: 'meta-1', kind: 'metadata', key: 'a', state: 'succeeded', started_at: handedOffAt, finished_at: finishedAt, tasks: { total: 16, done: 16, failed: 0 } },
        { id: 'scan-1', kind: 'scan', key: 'a', state: 'running', started_at: startedAt, progress: { phase: 'walked', found: 256, dir: '' }, tasks: { total: 257, done: 200, failed: 0 } },
      ],
    }),
    '/api/v1/admin/dashboard': () => json(dashboard()),
  })
  renderLibraries()
  await screen.findByText('Anime')

  const card = rowOf('Anime').closest('li')!
  expect(card.querySelector('.library-card-progress-note')!.textContent).toBe('221 of 278')
  expect(within(card).getByRole('progressbar', { name: 'Anime progress' })).toHaveAttribute('aria-valuenow', '79')
})

test('a library walking files shows the found count and an indeterminate line; segments-only shows its share', async () => {
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Films'), lib('b', 'Anime', { kind: 'shows', last_scan_at: hoursAgo(1) })] }),
    '/api/v1/jobs': () => json({
      items: [
        { id: 'scan-a', kind: 'scan', key: 'a', state: 'running', started_at: hoursAgo(0.1), progress: { phase: 'walking', found: 42 }, tasks: { total: 1, done: 0, failed: 0 } },
        { id: 'seg-b', kind: 'segments', key: 'b', state: 'running', started_at: hoursAgo(0.1), tasks: { total: 5, done: 2, failed: 0 } },
      ],
    }),
    '/api/v1/admin/dashboard': () => json(dashboard()),
  })
  renderLibraries()
  await screen.findByText('Films')

  const films = rowOf('Films').closest('li')!
  expect(within(films).getByText('Walking files · 42 found')).toBeInTheDocument()
  const line = within(films).getByRole('progressbar', { name: 'Films progress' })
  expect(line).not.toHaveAttribute('aria-valuenow')
  expect(line).toHaveAttribute('data-indeterminate')
  expect(films.querySelector('.pill-pct')).toBeNull()
  expect(films.querySelector('.pill-ring')).toBeNull()

  const anime = rowOf('Anime').closest('li')!
  expect(within(anime).getByText('Detecting segments')).toBeInTheDocument()
  expect(anime.querySelector('.library-card-progress-note')!.textContent).toBe('2 of 5')
  expect(anime.querySelector('.pill-pct')).toHaveTextContent('40%')
})

test('Edit library splits its settings into sections and opens General for a name error', async () => {
  stub({
    '/api/v1/libraries': () => json({ items: [lib('a', 'Films')] }),
    '/api/v1/jobs': () => json({ items: [] }),
  })
  renderLibraries()
  await screen.findByText('Films')
  fireEvent.click(screen.getByRole('button', { name: 'Actions for Films' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Edit Library' }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit Library' })
  const tabs = within(dialog).getByRole('tablist', { name: 'Library Settings' })
  expect(within(tabs).getAllByRole('tab').map((t) => t.textContent)).toEqual(['General', 'Folders1', 'Metadata', 'Sharing'])

  fireEvent.change(within(dialog).getByLabelText('Name'), { target: { value: '  ' } })
  fireEvent.click(within(dialog).getByRole('tab', { name: 'Folders' }))
  expect(within(dialog).getByText('/media/a')).toBeInTheDocument()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save Changes' }))
  expect(within(dialog).getByRole('tab', { name: 'General, has an error' })).toHaveAttribute('aria-selected', 'true')
  expect(within(dialog).getByRole('alert')).toHaveTextContent('Give the library a name.')
  expect(vi.mocked(fetch).mock.calls.some(([, init]) => init?.method === 'PATCH')).toBe(false)
})
