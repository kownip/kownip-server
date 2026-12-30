// The title page's searches: Search Monitored and Search Movie (a job, followed in a toast), an episode's Automatic
// Search, and Manual Search (the release table and its grabs).
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router'
import { AuthProvider, ToastProvider } from '@kow/shared'
import { PlayContext } from '../player/context'
import { SessionContext, type WatchPartySession } from '../watch-party/session'
import { WatchPartyContext } from '../watch-party/useWatchParty'
import { TitleDetail } from './TitleDetail'
import { type LoadedTitle, loadSeriesEpisodes } from '../queries/titleCalls'
import { ReleaseSearch, splitRelease } from './ReleaseSearch'
import { searchTiming } from './searches'
import type { FoundRelease, GrabTarget, ReleaseSearchResult } from '../queries/releases'
import { acquisitionClient } from '../testAcquisition'

vi.mock('../queries/titleCalls', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../queries/titleCalls')>()),
  loadSeriesEpisodes: vi.fn(),
  loadSeriesProgress: vi.fn(async () => ({ items: [] })),
  loadContinue: vi.fn(async () => ({ items: [] })),
  loadLibrary: vi.fn(async () => ({ id: 'l1', name: 'Shows' })),
  loadMore: vi.fn(async () => []),
  loadEpisode: vi.fn(async () => { throw new Error('not found') }),
}))

const movie = { kind: 'movie', movie: { id: 'm1', library_id: 'l1', title: 'Dune', year: 2021, external_ids: { tmdb: '438631', imdb: 'tt1160419' }, genres: [], runtime_s: 7000, files: [{ id: 'f1', playable: true, tracks: [] }], spoken_languages: [], production_companies: [], production_countries: [], keywords: [], ratings: [] } } as unknown as LoadedTitle
const series = { kind: 'series', series: { id: 's1', library_id: 'l1', title: 'Ashfall', year: 2024, external_ids: { tvdb: '81189', tmdb: '1396' }, genres: [], seasons: [{ id: 'se1', number: 1 }], ratings: [] } } as unknown as LoadedTitle

// Episode 1 is held; 2 and 3 are not (3 is not monitored); 4 has not aired.
const guide = {
  seasons: [{ number: 1, title: 'Season 1' }],
  items: [
    { id: 'e1', series_id: 's1', season_number: 1, number: 1, title: 'Pilot', availability: 'available', playable: true, files: [] },
    { id: 'e2', series_id: 's1', season_number: 1, number: 2, title: 'Second', availability: 'missing' },
    { id: 'e3', series_id: 's1', season_number: 1, number: 3, title: 'Third', availability: 'missing' },
    { id: 'e4', series_id: 's1', season_number: 1, number: 4, title: 'Fourth', availability: 'unaired' },
  ],
}
const flags = {
  id: 's1', monitored: true,
  seasons: [{ id: 'se1', series_id: 's1', number: 1, monitored: true }],
  episodes: [1, 2, 3, 4].map((n) => ({ id: `e${n}`, series_id: 's1', season_id: 'se1', season: 1, number: n, monitored: n !== 3 })),
}

type Call = { method: string; path: string; body?: unknown }
type Answer = [status: number, body: unknown]
/** An answer, or one that a test sends later (see `held`). */
type Reply = Answer | Promise<Answer>
const json = ([status, body]: Answer) => new Response(JSON.stringify(body), { status })

const isReply = (v: Reply | Reply[]): v is Reply => !Array.isArray(v) || typeof v[0] === 'number'

/** A fake moss: the signed-in user, the monitoring flags, and whatever each test adds by "METHOD path". */
function server(is_admin: boolean, routes: Record<string, Reply | Reply[]> = {}) {
  const calls: Call[] = []
  const queue = Object.fromEntries(Object.entries(routes).map(([k, v]) => [k, isReply(v) ? [v] : [...v]]))
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const path = String(url).split('?')[0]!
    const method = init?.method ?? 'GET'
    calls.push({ method, path, body: init?.body ? JSON.parse(String(init.body)) : undefined })
    if (path.endsWith('/auth/me')) return json([200, { id: 'u1', username: 'ada', display_name: 'Ada', is_admin }])
    if (path === '/api/v1/admin/series/s1/monitoring') return json([200, flags])
    const answers = queue[`${method} ${path}`]
    if (answers?.length) return json(await (answers.length > 1 ? answers.shift()! : answers[0]!))
    return json([404, { error: { code: 'not_found', message: 'no' } }])
  }))
  return { calls, posts: () => calls.filter((c) => c.method === 'POST') }
}

function mount(title: LoadedTitle) {
  const session: WatchPartySession = { entered: null, enter: vi.fn(), claim: vi.fn(), release: vi.fn(), exit: vi.fn(), farewell: null, clearFarewell: vi.fn() }
  render(
    <QueryClientProvider client={acquisitionClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter>
          <ToastProvider>
            <SessionContext.Provider value={session}>
              <PlayContext.Provider value={vi.fn()}>
                <WatchPartyContext.Provider value={null}><TitleDetail title={title} startCollapsed={false} /></WatchPartyContext.Provider>
              </PlayContext.Provider>
            </SessionContext.Provider>
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const toastText = () => document.querySelector('.toast')?.textContent ?? ''

beforeEach(() => {
  vi.stubGlobal('scrollTo', vi.fn())
  localStorage.setItem('kow.tip.slash', '1')
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  searchTiming.pollMs = 1
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })


/* ---- an episode's Search ---- */

const openRowMenu = async (title: string) => {
  fireEvent.click(await screen.findByRole('button', { name: `Actions for ${title}` }))
  return screen.findByRole('menu', { name: `Actions for ${title}` })
}

const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))

test('phone: a film\u2019s More menu has one automatic search (Search Movie), then Manual Search', async () => {
  phoneWidth()
  server(true)
  mount(movie)
  fireEvent.click(await screen.findByRole('button', { name: 'More' }))
  const menu = await screen.findByRole('menu', { name: 'More actions' })
  const labels = within(menu).getAllByRole('menuitem').map((m) => m.textContent?.trim())
  expect(labels.filter((l) => /Search/.test(l ?? ''))).toEqual(['Search Movie', 'Manual Search'])
  expect(labels).not.toContain('Search')
})

test('phone: the episode sheet\u2019s Search shows Searching… until moss answers, then the toast says the result', async () => {
  phoneWidth()
  let answer!: (r: Response) => void
  const moss = server(true)
  const base = vi.mocked(fetch).getMockImplementation()!
  vi.mocked(fetch).mockImplementation(async (url, init) => {
    if (String(url).startsWith('/api/v1/admin/episodes/e2/search')) {
      moss.calls.push({ method: 'POST', path: '/api/v1/admin/episodes/e2/search', body: undefined })
      return new Promise<Response>((resolve) => { answer = resolve })
    }
    return base(url as string, init)
  })
  mount(series)
  fireEvent.click(await screen.findByRole('button', { name: /Second/ }))
  const sheet = await screen.findByRole('dialog', { name: 'S1 · E2' })
  fireEvent.click(within(sheet).getByRole('button', { name: 'Search' }))
  const busy = await within(sheet).findByRole('button', { name: 'Searching' })
  expect(busy).toBeDisabled()
  fireEvent.click(busy)
  expect(moss.posts()).toHaveLength(1)
  answer(json([200, { outcome: 'no_results', reasons: [], releases_found: 0, indexers_asked: 2 }]))
  await waitFor(() => expect(toastText()).toBe('No releases found'))
  expect(within(sheet).getByRole('button', { name: 'Search' })).toBeEnabled()
})

test('the selected row\u2019s Search turns into Searching while it runs, and the row shows no lane at the right', async () => {
  let answer!: (r: Response) => void
  const moss = server(true)
  const base = vi.mocked(fetch).getMockImplementation()!
  vi.mocked(fetch).mockImplementation(async (url, init) => {
    if (String(url).startsWith('/api/v1/admin/episodes/e2/search')) {
      moss.calls.push({ method: 'POST', path: '/api/v1/admin/episodes/e2/search', body: undefined })
      return new Promise<Response>((resolve) => { answer = resolve })
    }
    return base(url as string, init)
  })
  mount(series)
  const row = await waitFor(() => { const li = document.getElementById('episode-1-2'); if (!li) throw new Error('no row'); return li })
  fireEvent.click(row.querySelector('.td-pick')!)
  fireEvent.click(await within(row).findByRole('button', { name: 'Search' }))
  const busy = await within(row).findByRole('button', { name: 'Searching' })
  expect(busy).toBeDisabled()
  expect(row.querySelector('.acq-lane')).toBeNull()
  answer(json([200, { outcome: 'no_results', reasons: [], releases_found: 0, indexers_asked: 2 }]))
  await waitFor(() => expect(within(row).getByRole('button', { name: 'Search' })).toBeEnabled())
})

/* ---- Manual Search ---- */

const release = (over: Partial<FoundRelease>): FoundRelease => ({
  indexer_id: 'i1', indexer_name: 'Alpha', protocol: 'torrent', title: 'Release', guid: 'g', download_url: 'https://alpha/dl', magnet_url: null, info_url: null,
  published: null, age_minutes: null, size: 1e9, grabs: null, seeders: 10, peers: 12, info_hash: 'abc', categories: [], flags: [],
  quality: 'webdl-1080p', score: 0, accepted: true, rank: 1, rejections: [], languages: [], custom_formats: [], ...over,
})
const found: ReleaseSearchResult = {
  indexers_asked: 2, indexers_cached: [],
  releases: [
    release({ guid: 'a', title: 'Ashfall.S01E02.1080p.WEB', info_url: 'https://alpha/details/a', size: 2e9, rank: 1, languages: ['German', 'English'], score: 5, custom_formats: [{ name: 'Repack', score: 10 }, { name: 'Bad group', score: -5 }] }),
    release({ guid: 'b', title: 'Ashfall.S01E02.720p.HDTV', size: 8e8, rank: 2, languages: ['French'], quality: 'hdtv-720p', indexer_id: 'i2', indexer_name: 'Beta', protocol: 'usenet', download_url: 'https://beta/nzb', info_hash: null, seeders: null, peers: null }),
    release({ guid: 'c', title: 'Ashfall.S01E02.CAM', size: 5e9, accepted: false, rank: null, rejections: [{ code: 'quality_not_allowed', text: 'Quality not wanted' }] }),
  ],
  indexer_errors: [{ indexer_id: 'i3', indexer_name: 'Gamma', code: 'connect', message: 'timed out' }],
  indexers_skipped: [],
}
const target: GrabTarget = { kind: 'episode', library_id: 'l1', title: 'Ashfall', year: 2024, tvdb_id: 81189, season: 1, episodes: [{ number: 2, title: 'Second' }] }

function mountModal(load: (refresh: boolean) => Promise<ReleaseSearchResult> = vi.fn(async () => found)) {
  render(
    <QueryClientProvider client={acquisitionClient({ defaultOptions: { queries: { retry: false } } })}>
      <AuthProvider>
        <MemoryRouter>
          <ToastProvider>
            <ReleaseSearch what="Ashfall · S1 E2" queryKey={['episode', 'e2']} load={load} target={target} onClose={vi.fn()} />
          </ToastProvider>
        </MemoryRouter>
      </AuthProvider>
    </QueryClientProvider>,
  )
}

const qualityList: Record<string, Answer> = { 'GET /api/v1/admin/qualities': [200, { items: [
  { key: 'cam', name: 'CAM' }, { key: 'hdtv-720p', name: 'HDTV-720p' }, { key: 'webdl-1080p', name: 'WEBDL-1080p' },
] }] }

test('Manual Search: quality, name, language and size come first, then the group, the indexer and the numbers', async () => {
  server(true, qualityList)
  mountModal(vi.fn(async () => ({ ...found, releases: found.releases.map((r, i) => (i ? r : { ...r, title: 'Ashfall.S01E02.1080p.WEB-VARYG' })) })))
  const table = await screen.findByRole('table')
  expect(within(table).getAllByRole('columnheader').map((th) => th.textContent))
    .toEqual(['Quality', 'Release', 'Language', 'Size', 'Group', 'Indexer', 'Age', 'Score', 'Peers', 'Verdict', 'Grab'])
  const cells = (name: string) => within(within(table).getByRole('button', { name }).closest('tr')!).getAllByRole('cell')
  const torrent = cells('Ashfall.S01E02.1080p.WEB-VARYG')
  await waitFor(() => expect(torrent[0]!.textContent).toBe('WEBDL-1080p'))
  // The name is without its group, which has a column; a press on it shows all of it.
  expect(within(torrent[1]!).getByRole('button').textContent).toBe('Ashfall.S01E02.1080p.WEB')
  expect(torrent[1]!.querySelector('.rs-name-pop')).toHaveTextContent('Ashfall.S01E02.1080p.WEB-VARYG')
  expect(torrent[2]!.textContent).toBe('German, English')
  expect(torrent[4]!.textContent).toBe('VARYG')
  // This list has both protocols, so each row says its own.
  expect(torrent[5]!.textContent).toBe('Alphatorrent')
  expect(cells('Ashfall.S01E02.720p.HDTV')[5]!.textContent).toBe('Betanzb')
  // The verdict is the last cell before Grab.
  expect(cells('Ashfall.S01E02.CAM')[9]!.querySelector('button')).toHaveAttribute('aria-label', 'Refused: 1 reason')
})

test('Manual Search: a list with one protocol does not name it, and has no Peers without a torrent', async () => {
  server(true)
  mountModal(vi.fn(async () => ({ ...found, releases: found.releases.filter((r) => r.protocol === 'usenet') })))
  const table = await screen.findByRole('table')
  expect(within(table).queryByText('nzb')).toBeNull()
  expect(within(table).queryByRole('columnheader', { name: 'Peers' })).toBeNull()
})

test.each([
  ['[SubsPlease] Kusuriya no Hitorigoto - 02 (1080p) [ABCD1234].mkv', 'Kusuriya no Hitorigoto - 02 (1080p) [ABCD1234].mkv', 'SubsPlease'],
  ['Show.S01E02.1080p.WEB-DL.H.264-VARYG', 'Show.S01E02.1080p.WEB-DL.H.264', 'VARYG'],
  ['Show.S01E02.1080p-GROUP[rarbg].mkv', 'Show.S01E02.1080p', 'GROUP'],
  ['Show.S01E02.1080p.WEB-DL', 'Show.S01E02.1080p.WEB-DL', null],
  ['Show S01E01-E02', 'Show S01E01-E02', null],
  ['Show.S01E02.720p.HDTV', 'Show.S01E02.720p.HDTV', null],
])('the release group of %s', (title, name, group) => {
  expect(splitRelease(title)).toEqual({ name, group })
})

test('Manual Search: the table opens sorted by Score, best first', async () => {
  server(true, qualityList)
  mountModal()
  await screen.findByRole('table')
  expect(screen.getByRole('button', { name: 'Score' }).closest('th')).toHaveAttribute('aria-sort', 'descending')
  expect(screen.getByRole('button', { name: 'Quality' }).closest('th')).not.toHaveAttribute('aria-sort')
  const scores = () => screen.getAllByRole('row').slice(1).map((row) => within(within(row).getAllByRole('cell')[7]!).getByRole('button').textContent)
  expect(scores()).toEqual(['5', '0', '0'])
  fireEvent.click(screen.getByRole('button', { name: 'Score' }))
  expect(scores()).toEqual(['0', '0', '5'])
})

test('Manual Search: the Quality column sorts by its place in moss\'s list', async () => {
  server(true, qualityList)
  mountModal()
  await screen.findByRole('table')
  const qualities = () => screen.getAllByRole('row').slice(1).map((row) => within(row).getAllByRole('cell')[0]!.textContent)
  const column = screen.getByRole('button', { name: 'Quality' })
  await waitFor(() => expect(within(screen.getAllByRole('row')[1]!).getAllByRole('cell')[0]!.textContent).toBe('WEBDL-1080p'))
  // The list is worst first, so ascending puts the worst quality on top.
  fireEvent.click(column)
  expect(column.closest('th')).toHaveAttribute('aria-sort', 'ascending')
  expect(qualities()).toEqual(['HDTV-720p', 'WEBDL-1080p', 'WEBDL-1080p'])
  fireEvent.click(column)
  expect(column.closest('th')).toHaveAttribute('aria-sort', 'descending')
  expect(qualities()).toEqual(['WEBDL-1080p', 'WEBDL-1080p', 'HDTV-720p'])
})

test('Manual Search: the Language column lists the languages of each release and sorts by them', async () => {
  server(true)
  mountModal()
  await screen.findByRole('table')
  const languages = () => screen.getAllByRole('row').slice(1).map((row) => within(row).getAllByRole('cell')[2]!.textContent)
  expect(languages()).toEqual(['German, English', 'French', '—'])
  const column = screen.getByRole('button', { name: 'Language' })
  fireEvent.click(column)
  expect(column.closest('th')).toHaveAttribute('aria-sort', 'ascending')
  expect(languages()).toEqual(['French', 'German, English', '—'])
  fireEvent.click(column)
  // A release with no languages goes last both ways.
  expect(languages()).toEqual(['German, English', 'French', '—'])
})

test('Manual Search: an accepted release grabs at once, with the target, and its row shows it is grabbed', async () => {
  const moss = server(true, { 'POST /api/v1/admin/grabs': [201, { id: 'gr1', release_title: 'Ashfall.S01E02.1080p.WEB', client_name: 'qBittorrent' }] })
  mountModal()
  fireEvent.click(await screen.findByRole('button', { name: 'Grab Ashfall.S01E02.1080p.WEB' }))
  await screen.findByRole('button', { name: 'Grabbed Ashfall.S01E02.1080p.WEB' })
  expect(screen.getByRole('button', { name: 'Grabbed Ashfall.S01E02.1080p.WEB' })).toBeDisabled()
  expect(moss.posts()).toEqual([{ method: 'POST', path: '/api/v1/admin/grabs', body: {
    indexer_id: 'i1', title: 'Ashfall.S01E02.1080p.WEB', guid: 'a', protocol: 'torrent', download_url: 'https://alpha/dl', info_hash: 'abc', info_url: 'https://alpha/details/a', size: 2e9, quality: 'webdl-1080p',
    custom_formats: [{ name: 'Repack', score: 10 }, { name: 'Bad group', score: -5 }], languages: ['German', 'English'], target,
  } }])
  await waitFor(() => expect(toastText()).toBe('Sent Ashfall.S01E02.1080p.WEB to qBittorrent'))
})

test('Manual Search: no releases, and a failed search with Try again', async () => {
  server(true)
  mountModal(vi.fn(async () => ({ ...found, releases: [], indexer_errors: [] })))
  expect(await screen.findByText('No releases found.')).toBeInTheDocument()
  cleanup()
  const load = vi.fn<(refresh: boolean) => Promise<ReleaseSearchResult>>().mockRejectedValueOnce(new Error('boom')).mockResolvedValue(found)
  mountModal(load)
  const alert = await screen.findByRole('alert')
  expect(alert).toHaveTextContent('The search failed.')
  fireEvent.click(within(alert).getByRole('button', { name: 'Try again' }))
  await screen.findByRole('table')
  // Try again skips the cache, as Search again does.
  expect(load.mock.calls).toEqual([[false], [true]])
})

test('Manual Search: no row of the table has a blur layer of its own, so a long answer paints', async () => {
  server(true)
  mountModal()
  const rows = (await screen.findByRole('table')).querySelector('tbody')!
  // Popovers are not painted until they open, so their menu material costs nothing.
  expect(rows.querySelectorAll('[data-material]:not([popover])')).toHaveLength(0)
})

test('Manual Search: a cached answer says how old it is, from the oldest fetch', async () => {
  server(true)
  const ago = (min: number) => new Date(Date.now() - min * 60_000).toISOString()
  mountModal(vi.fn(async () => ({ ...found, indexers_cached: [
    { indexer_id: 'i1', indexer_name: 'Alpha', fetched_at: ago(5) },
    { indexer_id: 'i2', indexer_name: 'Beta', fetched_at: ago(25) },
  ] })))
  expect(await screen.findByText('Cached results from 25 min ago')).toBeInTheDocument()
  cleanup()
  mountModal()
  await screen.findByRole('table')
  expect(screen.queryByText(/Cached results/)).toBeNull()
})

test('Manual Search from an episode menu asks moss for that episode', async () => {
  const moss = server(true, { 'POST /api/v1/admin/episodes/e2/release-search': [200, found] })
  mount(series)
  fireEvent.click(within(await openRowMenu('Second')).getByRole('menuitem', { name: 'Manual Search' }))
  const dialog = await screen.findByRole('dialog', { name: 'Manual Search' })
  await within(dialog).findByRole('table')
  expect(moss.posts()).toEqual([{ method: 'POST', path: '/api/v1/admin/episodes/e2/release-search', body: undefined }])
})

test('Manual Search is a modal on a wide screen and a bottom sheet with a grab bar at phone width, the name and Search again in its body', async () => {
  server(true)
  mountModal()
  const wide = (await screen.findByRole('dialog', { name: 'Manual Search' })).querySelector('.drawer')!
  expect(wide).toHaveClass('drawer-modal')
  expect(wide.querySelector('.drawer-head')).toHaveTextContent('Search again')
  cleanup()

  phoneWidth()
  server(true)
  mountModal()
  const sheet = (await screen.findByRole('dialog', { name: 'Manual Search' })).querySelector('.drawer')!
  expect(sheet).toHaveClass('drawer-bottom')
  expect(sheet).not.toHaveClass('drawer-modal')
  expect(sheet.querySelector('.drawer-grab')).toBeTruthy()
  expect(sheet.querySelector('.drawer-head')).not.toHaveTextContent('Search again')
  const head = sheet.querySelector('.drawer-body .rs-head') as HTMLElement
  expect(head).toHaveTextContent('Ashfall · S1 E2')
  expect(within(head).getByRole('button', { name: 'Search again' })).toBeTruthy()
  await screen.findByRole('table')
  expect(sheet.querySelector('.rs-scroll .rs-grab-col')).toBeTruthy()
})
