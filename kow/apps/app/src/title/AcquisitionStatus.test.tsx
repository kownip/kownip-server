// The title page's download and request status: the lane on a row, the selected row's progress button and actions, the
// season chips' counts in the table view, the refresh after an import, and the phone's episode sheet.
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
import { acquisitionTiming, resetImports, type TitleAcquisition } from './acquisition'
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

const series = { kind: 'series', series: { id: 's1', library_id: 'l1', title: 'Ashfall', year: 2024, external_ids: { tvdb: '81189' }, genres: [], seasons: [{ id: 'se1', number: 1 }, { id: 'se2', number: 2 }], ratings: [] } } as unknown as LoadedTitle

// Season 1: episode 1 is held, 2 and 3 are not, 4 has not aired. Season 2: its one episode is held.
const owned = (id: string, season: number, number: number) => ({ id, series_id: 's1', season_number: season, number, title: `Ep ${number}`, availability: 'available', playable: true, files: [] })
const guide = {
  seasons: [{ number: 1, title: 'Season 1' }, { number: 2, title: 'Season 2' }],
  items: [
    owned('e1', 1, 1),
    { id: 'e2', series_id: 's1', season_number: 1, number: 2, title: 'Second', availability: 'missing' },
    { id: 'e3', series_id: 's1', season_number: 1, number: 3, title: 'Third', availability: 'missing' },
    { id: 'e4', series_id: 's1', season_number: 1, number: 4, title: 'Fourth', availability: 'unaired' },
    owned('e21', 2, 1),
  ],
}
const guideImported = { ...guide, items: guide.items.map((e) => (e.id === 'e2' ? owned('e2', 1, 2) : e)) }

const live = { status: 'downloading', total_bytes: 1_400_000_000, remaining_bytes: 810_000_000, eta_seconds: 240, message: null, seeding: false }
const grab = (over: object = {}) => ({
  id: 'g1', state: 'downloading', release_title: 'Ashfall.S01E02.1080p.WEB', indexer_name: 'NZBgeek', client_name: 'SABnzbd', protocol: 'usenet',
  size: 1_400_000_000, quality: 'webdl-1080p', quality_name: 'WEBDL-1080p', created_at: '2026-11-27T11:50:00Z', message: null, live, client_error: null, can_pause: true, researching: false, ...over,
})
const request = (over: object = {}) => ({ id: 'r1', state: 'grabbed', user_id: 'u1', requested_by: 'Ada', mine: true, created_at: '2026-11-27T11:00:00Z', searched_at: null,
  searching: false, reason: null, next_search_at: null, job_id: null, episodes_total: null, episodes_covered: null, ...over })
const downloading: TitleAcquisition[] = [{ season: 1, episodes: [2], request: null, grab: grab() as never }]

type Call = { method: string; url: string }
const json = (status: number, body?: unknown) => new Response(body === undefined ? null : JSON.stringify(body), { status })

/** A fake moss: the signed-in user, the acquisition list (`set` changes it) and 204 for actions. */
function server(is_admin: boolean, list: TitleAcquisition[]) {
  const calls: Call[] = []
  let items = list
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    const path = String(url).split('?')[0]!
    calls.push({ method, url: String(url) })
    if (path.endsWith('/auth/me')) return json(200, { id: 'u1', username: 'ada', display_name: 'Ada', is_admin })
    if (path === '/api/v1/titles/s1/acquisition' || path === '/api/v1/titles/m1/acquisition') return json(200, { items })
    if (method !== 'GET') return json(204)
    return json(404, { error: { code: 'not_found', message: 'no' } })
  }))
  return { calls, actions: () => calls.filter((c) => c.method !== 'GET'), set: (next: TitleAcquisition[]) => { items = next } }
}

function mount(title: LoadedTitle = series) {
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

const row = (key: string) => document.querySelector<HTMLElement>(`.td-ep[data-ep="${key}"]`)!
/** Waits for the row's lane, then selects the row. */
async function selectRow(key: string) {
  await waitFor(() => expect(row(key).querySelector('.acq-lane')).toBeInTheDocument())
  fireEvent.click(row(key).querySelector('.td-pick')!)
  await waitFor(() => expect(row(key)).toHaveClass('is-sel'))
  return row(key)
}
const phoneWidth = () => vi.stubGlobal('matchMedia', vi.fn((query: string) => ({ matches: query.includes('max-width'), media: query, addEventListener: vi.fn(), removeEventListener: vi.fn() })))

beforeEach(() => {
  vi.stubGlobal('scrollTo', vi.fn())
  localStorage.clear()
  localStorage.setItem('kow.tip.slash', '1')
  vi.mocked(loadSeriesEpisodes).mockReset()
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guide as never)
  resetImports()
  acquisitionTiming.pollMs = 5000
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const importFailed: TitleAcquisition[] = [{ season: 1, episodes: [2], request: null, grab: grab({ state: 'import_failed', message: 'No episode matches', live: { ...live, status: 'completed' } }) as never }]

test('a download named after another film offers Import Anyway', async () => {
  const moss = server(true, [{ ...importFailed[0]!, grab: { ...importFailed[0]!.grab!, other_title: true } }])
  mount()
  const sel = await selectRow('1-2')
  expect(within(sel).queryByRole('button', { name: 'Retry Import' })).toBeNull()
  fireEvent.click(within(sel).getByRole('button', { name: 'Import Anyway' }))
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'POST', url: '/api/v1/admin/grabs/g1/import?anyway=true' }]))
})

test('a failed import shows the reason, with Try another release and Retry import for an administrator', async () => {
  const moss = server(true, importFailed)
  mount()
  const sel = await selectRow('1-2')
  // The row has no card and no Details button: the status pill opens the status dialog.
  expect(sel.querySelector('.acq-card')).toBeNull()
  expect(within(sel).queryByRole('button', { name: /^Details/ })).toBeNull()
  fireEvent.click(within(sel).getByRole('button', { name: 'Retry Import' }))
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'POST', url: '/api/v1/admin/grabs/g1/import' }]))
  const pill = within(sel).getByRole('button', { name: 'Status: Import Failed' })
  expect(pill).toHaveAttribute('data-tone', 'fail')
  fireEvent.click(pill)
  const dialog = await screen.findByRole('dialog', { name: /E2/ })
  expect(within(dialog).getByRole('status')).toHaveTextContent('No episode matches')
  expect(dialog.querySelector('.acq-stage[data-state="failed"]')).toHaveTextContent('Import Failed')
  expect(within(dialog).getByRole('button', { name: 'Open in Downloads' })).toBeInTheDocument()
  expect(within(dialog).queryByRole('button', { name: /Episode details/ })).toBeNull()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Try Another Release' }))
  await waitFor(() => expect(moss.actions()).toContainEqual({ method: 'DELETE', url: '/api/v1/admin/grabs/g1?blocklist=search' }))
})

test('the "…" menu holds every action of the selected row, and Status opens the status dialog', async () => {
  server(true, importFailed)
  mount()
  const sel = await selectRow('1-2')
  fireEvent.click(within(sel).getByRole('button', { name: /^Actions for/ }))
  const menu = await screen.findByRole('menu')
  const names = within(menu).getAllByRole('menuitem').map((i) => i.textContent)
  for (const b of within(sel.querySelector('.td-acts')!).getAllByRole('button')) {
    const name = b.getAttribute('aria-label') ?? b.textContent
    if (name?.startsWith('Status:')) continue
    expect(names).toContain(name)
  }
  expect(names).toContain('Details')
  fireEvent.click(within(menu).getByRole('menuitem', { name: 'Status' }))
  expect(await screen.findByRole('dialog', { name: /E2/ })).toBeInTheDocument()
})

test('Cancel download asks as Sonarr does: a running download starts on Remove and Do not blocklist', async () => {
  const moss = server(true, [{ season: 1, episodes: [2], request: request() as never, grab: grab() as never }])
  mount()
  const sel = await selectRow('1-2')
  fireEvent.click(within(sel).getByRole('button', { name: 'Cancel Download…' }))
  const ask = await screen.findByRole('alertdialog', { name: 'Cancel this download?' })
  expect(within(ask).getByRole('radio', { name: /^Remove from/ })).toBeChecked()
  expect(within(ask).getByRole('radio', { name: /^Do Not Blocklist/ })).toBeChecked()
  fireEvent.click(within(ask).getByRole('button', { name: 'Cancel Download' }))
  // moss cancels the request itself when the release is not blocked.
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'DELETE', url: '/api/v1/admin/grabs/g1?removal=remove&blocklist=none' }]))
})

test('Cancel download on a failed import starts on Blocklist and search; Blocklist only and Leave in the client can be chosen', async () => {
  const moss = server(true, importFailed)
  mount()
  const sel = await selectRow('1-2')
  fireEvent.click(within(sel).getByRole('button', { name: 'Cancel Download…' }))
  const ask = await screen.findByRole('alertdialog', { name: 'Cancel this download?' })
  expect(within(ask).getByRole('radio', { name: /^Blocklist and Search/ })).toBeChecked()
  fireEvent.click(within(ask).getByRole('radio', { name: /^Blocklist Only/ }))
  fireEvent.click(within(ask).getByRole('radio', { name: /^Leave in/ }))
  fireEvent.click(within(ask).getByRole('button', { name: 'Cancel Download' }))
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'DELETE', url: '/api/v1/admin/grabs/g1?removal=ignore&blocklist=only' }]))
})

test('the actions follow the stage: Pause while it downloads, nothing to cancel while it imports', async () => {
  server(true, downloading)
  mount()
  let sel = await selectRow('1-2')
  expect(within(sel).getByRole('button', { name: 'Pause Download' })).toBeInTheDocument()
  expect(within(sel).queryByRole('button', { name: 'Try Another Release' })).toBeNull()
  cleanup()
  server(true, [{ season: 1, episodes: [2], request: null, grab: grab({ state: 'importing', live: { ...live, status: 'completed' } }) as never }])
  mount()
  sel = await selectRow('1-2')
  expect(within(sel).queryByRole('button', { name: 'Cancel Download…' })).toBeNull()
  expect(within(sel).queryByRole('button', { name: 'Pause Download' })).toBeNull()
})

test('the season chips show their counts in the table only, and the season\'s summary shows in both views', async () => {
  server(true, downloading)
  mount()
  const summary = () => expect(document.querySelector('.td-count')).toHaveTextContent('1 of 3 in the library · 1 on the way')
  await waitFor(summary)
  expect(screen.getByRole('button', { name: 'Season 1' })).toHaveTextContent(/^Season 1$/)
  fireEvent.click(await screen.findByRole('radio', { name: 'Table' }))
  expect(await screen.findByRole('button', { name: 'Season 1, 1 of 3' })).toHaveTextContent('1/3')
  summary()
  fireEvent.click(screen.getByRole('radio', { name: 'List' }))
  expect(await screen.findByRole('button', { name: 'Season 1' })).toHaveTextContent(/^Season 1$/)
})

test('when a grab goes away the episodes are read again, and the imported row says Added just now', async () => {
  acquisitionTiming.pollMs = 20
  const moss = server(true, downloading)
  mount()
  await waitFor(() => expect(row('1-2')).toHaveClass('has-acq'))
  const reads = vi.mocked(loadSeriesEpisodes).mock.calls.length
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guideImported as never)
  moss.set([])
  await waitFor(() => expect(vi.mocked(loadSeriesEpisodes).mock.calls.length).toBeGreaterThan(reads))
  await waitFor(() => expect(row('e2')).toBeInTheDocument())
  expect(row('e2')).not.toHaveClass('has-acq')
  expect(row('e2').querySelector('.td-m')).toHaveTextContent('Added just now')
})

test('phone: the row says how far the download is, and the sheet shows the status pill and the labelled actions, Pause among them', async () => {
  phoneWidth()
  const moss = server(true, downloading)
  mount()
  const item = await waitFor(() => {
    const el = document.querySelector<HTMLElement>('.td-pep[data-ep="1-2"]')
    expect(el?.querySelector('.acq-pstatus')).toBeInTheDocument()
    return el!
  })
  expect(item.querySelector('.acq-pstatus')).toHaveTextContent('Downloading · 42% · 4 min')
  expect(item).toHaveClass('is-missing')
  expect(item).not.toHaveClass('is-coming')
  expect(item.querySelector('.acq-pbar')).toBeInTheDocument()
  expect(item.querySelector('.acq-still')).toBeInTheDocument()
  fireEvent.click(within(item).getByRole('button', { name: /Second/ }))
  const sheet = await screen.findByRole('dialog')
  const actions = within(sheet).getByRole('group', { name: 'Download Actions' })
  expect(within(actions).getAllByRole('button').map((b) => b.getAttribute('aria-label'))).toEqual(['Pause Download', 'Cancel Download…', 'Open in Downloads'])
  fireEvent.click(within(sheet).getByRole('button', { name: 'Pause Download' }))
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'POST', url: '/api/v1/admin/grabs/g1/pause' }]))
})

/** One item for episode 2 of season 1 with this grab or request. */
const at = (over: Partial<TitleAcquisition>): TitleAcquisition[] => [{ season: 1, episodes: [2], request: null, grab: null, ...over } as TitleAcquisition]
const lane = async () => {
  await waitFor(() => expect(row('1-2').querySelector('.acq-lane')).toBeInTheDocument())
  return row('1-2').querySelector<HTMLElement>('.acq-lane')!
}

test('a checking release shows Verifying, the step, the percent and a filled bar', async () => {
  server(true, at({ grab: grab({ live: { ...live, status: 'checking', step: 'Reading PAR2', step_percent: 40, eta_seconds: 120 } }) as never }))
  mount()
  const l = await lane()
  expect(l).toHaveTextContent('Verifying')
  expect(l).toHaveTextContent('Reading PAR2 · 40% · 2 min left')
  const bar = l.querySelector<HTMLElement>('.acq-bar')!
  expect(bar).toHaveAttribute('data-bar', 'progress')
  expect(bar.firstElementChild).toHaveStyle({ width: '40%' })
})

test('a wanted request between searches shows Not found yet, the reason and the next try; an administrator gets Search now', async () => {
  const next = new Date(Date.now() + 5 * 3600_000).toISOString()
  const moss = server(true, at({ request: request({ state: 'wanted', searching: false, reason: 'no releases were found', next_search_at: next }) as never }))
  mount()
  const l = await lane()
  expect(l).toHaveTextContent('Not Found Yet')
  expect(l).toHaveTextContent('No releases were found · Tries again in 5 h')
  // Nothing moves, so the lane has no bar.
  expect(l.querySelector('.acq-bar')).toBeNull()
  const r = await selectRow('1-2')
  fireEvent.click(within(r).getByRole('button', { name: 'Status: Not Found Yet' }))
  const dialog = await screen.findByRole('dialog', { name: /E2/ })
  expect(within(dialog).getByRole('status')).toHaveTextContent('No releases were found')
  fireEvent.click(within(r).getByRole('button', { name: 'Search Now' }))
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'POST', url: '/api/v1/admin/requests/r1/search' }]))
})

test('a wait for the Usenet provider: Verifying, the step and the next try, with a hatched bar', async () => {
  const waiting = grab({ live: { status: 'checking', total_bytes: 1_400_000_000, remaining_bytes: 0, eta_seconds: 120, message: null, seeding: false, step: 'Waiting for the Usenet provider', step_percent: 0 } })
  server(false, at({ grab: waiting as never }))
  mount()
  const l = await lane()
  expect(l).toHaveTextContent('Verifying')
  expect(l).toHaveTextContent('Waiting for the Usenet provider · retrying in 2 min')
  expect(l).not.toHaveTextContent('%')
  expect(l.querySelector('.acq-bar')).toHaveAttribute('data-bar', 'indeterminate')
})

test('a release that waits for its turn says so, with no percent and no bar', async () => {
  for (const [status, step, why] of [['checking', 'Waiting to verify', 'Other releases are checked first'], ['queued', 'Waiting to download', 'Other releases are downloaded first']] as const) {
    cleanup()
    const held = grab({ live: { status, total_bytes: 1_400_000_000, remaining_bytes: 700_000_000, eta_seconds: null, message: null, seeding: false, step, step_percent: null } })
    server(false, at({ grab: held as never }))
    mount()
    const l = await lane()
    expect(l).toHaveTextContent(step)
    expect(l).toHaveTextContent(why)
    expect(l).not.toHaveTextContent('%')
    expect(l.querySelector('.acq-bar')).toBeNull()
  }
})

test('a repair and an extraction are named, with their percent', async () => {
  const work = grab({ live: { status: 'checking', total_bytes: 1_400_000_000, remaining_bytes: 0, eta_seconds: null, message: null, seeding: false, step: 'Extracting', step_percent: 40 } })
  server(false, at({ grab: work as never }))
  mount()
  const l = await lane()
  expect(l).toHaveTextContent('Extracting')
  expect(l).toHaveTextContent('Unpacking the archive · 40%')
  expect(l).not.toHaveTextContent('Verifying')
})

test('when the search after a failed grab ends, the row does not say Added just now', async () => {
  acquisitionTiming.pollMs = 20
  const moss = server(true, at({ grab: grab({ state: 'failed', live: null, researching: true }) as never }))
  mount()
  await waitFor(() => expect(row('1-2')).toHaveClass('has-acq'))
  moss.set([])
  await waitFor(() => expect(row('1-2')).not.toHaveClass('has-acq'))
  expect(document.body).not.toHaveTextContent('Added just now')
})

const film = { kind: 'movie', movie: { id: 'm1', library_id: 'l1', title: 'Dune', year: 2021, genres: [], runtime_s: 7000, files: [], spoken_languages: [], production_companies: [], production_countries: [], keywords: [], ratings: [] } } as unknown as LoadedTitle
const filmItem = (over: Partial<TitleAcquisition>): TitleAcquisition[] => [{ season: null, episodes: [], request: null, grab: null, ...over } as TitleAcquisition]

test('film: the download shows in the place of Play, with its card under the hero', async () => {
  server(false, filmItem({ request: request() as never, grab: grab({ release_title: 'Dune.2021.1080p' }) as never }))
  mount(film)
  const bar = await screen.findByRole('progressbar', { name: 'Downloading 42%' })
  expect(bar).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: /^Play/ })).not.toBeInTheDocument()
  const card = screen.getByRole('region', { name: 'Download Status' })
  expect(card).toHaveTextContent('Dune.2021.1080p')
  expect(card).toHaveTextContent('Downloading 42%')
})

test('film: a request waiting for approval says so, and its requester can cancel it', async () => {
  const moss = server(false, filmItem({ request: request({ state: 'pending' }) as never }))
  mount(film)
  await screen.findByRole('region', { name: 'Download Status' })
  expect(screen.getAllByText('Waiting for Approval').length).toBeGreaterThan(0)
  fireEvent.click(screen.getByRole('button', { name: 'Cancel Request' }))
  await waitFor(() => expect(moss.actions()).toEqual([{ method: 'DELETE', url: '/api/v1/requests/r1' }]))
})

test('phone film: the status replaces the Play row', async () => {
  phoneWidth()
  server(false, filmItem({ grab: grab({ state: 'importing', live: null }) as never }))
  mount(film)
  const main = await waitFor(() => {
    const el = document.querySelector<HTMLElement>('.acq-sheet-main')
    expect(el).toBeInTheDocument()
    return el!
  })
  fireEvent.click(within(main).getByRole('button', { name: 'Status: Importing' }))
  const drawer = await screen.findByRole('dialog', { name: 'Status' })
  expect(drawer.querySelector('.drawer-bottom')).toBeInTheDocument()
  expect(drawer).toHaveTextContent('Dune')
  expect(drawer).toHaveTextContent('Adding the file to your library')
})

/** The phone's episode sheet of episode 2, open. */
async function openSheet() {
  fireEvent.click(await waitFor(() => {
    const el = document.querySelector<HTMLElement>('.td-pep[data-ep="1-2"] .acq-pstatus')
    expect(el).toBeInTheDocument()
    return el!.closest('button')!
  }))
  return screen.findByRole('dialog', { name: 'S1 · E2' })
}

test('phone: the status pill opens the status in a bottom sheet at every stage of a download, and closing it returns to the episode', async () => {
  for (const [status, name] of [['queued', 'Sent to SABnzbd'], ['downloading', 'Downloading 42%, 4 min left'], ['paused', 'Paused · 42%'], ['checking', 'Verifying, 4 min left'], ['failed', 'Download Failed']] as const) {
    cleanup()
    phoneWidth()
    const moss = server(true, at({ grab: grab({ live: { ...live, status } }) as never }))
    mount()
    const sheet = await openSheet()
    const pill = within(sheet).getByRole('button', { name: `Status: ${name}` })
    expect(pill).toHaveAttribute('aria-haspopup', 'dialog')
    fireEvent.click(pill)
    const drawer = await screen.findByRole('dialog', { name: 'Status' })
    expect(drawer.querySelector('.drawer-bottom')).toBeInTheDocument()
    expect(drawer).toHaveTextContent('Ashfall.S01E02.1080p.WEB')
    fireEvent.keyDown(drawer, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Status' })).toBeNull()
    expect(sheet).toBeInTheDocument()
    expect(moss.actions()).toEqual([])
  }
})

test('phone: Cancel download asks over the status sheet, and Escape closes only the question', async () => {
  phoneWidth()
  server(true, downloading)
  mount()
  const sheet = await openSheet()
  fireEvent.click(within(sheet).getByRole('button', { name: /^Status:/ }))
  const drawer = await screen.findByRole('dialog', { name: 'Status' })
  fireEvent.click(within(drawer).getByRole('button', { name: 'Cancel Download…' }))
  const ask = await screen.findByText('Cancel this download?')
  fireEvent.keyDown(ask, { key: 'Escape' })
  await waitFor(() => expect(screen.queryByText('Cancel this download?')).toBeNull())
  expect(screen.getByRole('dialog', { name: 'Status' })).toBeInTheDocument()
})

test('phone: Approve and Search now keep the main button, and the summary opens the status', async () => {
  for (const [over, name, url] of [[{ state: 'pending' }, 'Approve', 'approve'], [{ state: 'wanted', reason: 'no releases were found' }, 'Search Now', 'search']] as const) {
    cleanup()
    phoneWidth()
    const moss = server(true, at({ request: request(over) as never }))
    mount()
    const sheet = await openSheet()
    expect(within(sheet).queryByRole('button', { name: /^Status:/ })).toBeNull()
    fireEvent.click(within(sheet).getByRole('button', { name: /^(Waiting for Approval|Not Found Yet)/ }))
    expect(await screen.findByRole('dialog', { name: 'Status' })).toBeInTheDocument()
    expect(moss.actions()).toEqual([])
    fireEvent.click(sheet.querySelector('.acq-sheet-main button')!)
    // Search now says at once that it searches.
    expect(sheet.querySelector('.acq-sheet-main')).toHaveTextContent(name === 'Search Now' ? 'Searching' : name)
    await waitFor(() => expect(moss.actions()[0]!.url).toMatch(new RegExp(`/r1/${url}$`)))
  }
})

test('phone: the status sheet closes when the episode arrives in the library', async () => {
  phoneWidth()
  acquisitionTiming.pollMs = 20
  const moss = server(true, downloading)
  mount()
  fireEvent.click(within(await openSheet()).getByRole('button', { name: /^Status:/ }))
  await screen.findByRole('dialog', { name: 'Status' })
  vi.mocked(loadSeriesEpisodes).mockResolvedValue(guideImported as never)
  moss.set([])
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Status' })).toBeNull())
  expect(screen.getByRole('dialog', { name: 'S1 · E2' })).toBeInTheDocument()
})

test.each([['wide', false], ['phone', true]])('%s film: Search now turns into Searching until moss answers', async (_, phone) => {
  if (phone) phoneWidth()
  server(true, filmItem({ request: request({ state: 'wanted', searching: false, reason: 'no releases were found' }) as never }))
  const answer = fetch
  let done = () => {}
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    if (init?.method === 'POST') await new Promise<void>((resolve) => { done = resolve })
    return answer(url, init)
  }))
  mount(film)
  fireEvent.click(await screen.findByRole('button', { name: 'Search Now' }))
  expect(await screen.findByRole('button', { name: 'Searching' })).toBeDisabled()
  expect(screen.queryByRole('button', { name: 'Search Now' })).toBeNull()
  await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true))
  done()
  expect(await screen.findByRole('button', { name: 'Search Now' })).toBeEnabled()
})
